//! Subscriptions bought in Google Play and the App Store (DESIGN "Plans"). Like
//! Stripe's, they only ever extend the plan of the account they were bought for,
//! except that a refund or revocation ends it. One table, `store_subs`, keeps each
//! subscription's account and how far it has paid.

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use rustls_pki_types::{CertificateDer, UnixTime};
use serde_json::{Value, json};

use super::*;

/// How long a Play payment still pending holds back other sales (`play_refresh`).
const PENDING_HOLD: u64 = 3 * 86400;

/// What a store says a subscription pays for.
#[derive(Debug, PartialEq)]
pub(crate) enum Paid {
    /// Until then (seconds since 1970).
    Until(u64),
    /// Nothing yet: it's in the store's free trial until then. Free time never stacks
    /// (as a Stripe trial's free invoice), so this ties the subscription and extends nothing.
    Free(u64),
    /// Nothing any more: refunded, revoked, expired or on hold for a failed payment.
    /// With the end of the period refunded or revoked, if the store says which: an
    /// earlier period's refund leaves the one paid for now alone.
    Ended(Option<u64>),
}

/// Whether `record` took a store's word.
#[derive(Debug, PartialEq)]
pub(crate) enum Took {
    Yes,
    /// It was signed before one already taken, so it changed nothing.
    Stale,
    /// It pays for no account here, or for another one (logged).
    No,
}

/// Google Play's side: the app, what it sells, and the service account that may read its purchases.
#[derive(Clone, Debug)]
pub struct Play {
    pub package: String,
    /// The subscription product ids a plan is sold under.
    pub products: Vec<String>,
    pub email: String,
    /// The service account's RSA key (PKCS#8 DER).
    pub key: Vec<u8>,
    pub token_uri: String,
    /// The secret Pub/Sub's push URL carries (`?secret=`).
    pub rtdn_secret: Option<String>,
}

impl Play {
    /// From `PLAINTEXT_PLAY_SERVICE_ACCOUNT` (the service account's JSON key file, as text).
    pub fn new(package: String, products: Vec<String>, service_account: &str, rtdn_secret: Option<String>) -> Result<Self, &'static str> {
        let bad = "PLAINTEXT_PLAY_SERVICE_ACCOUNT is the service account's JSON key, as Google Cloud downloads it";
        let sa: Value = serde_json::from_str(service_account).map_err(|_| bad)?;
        let pem = sa["private_key"].as_str().ok_or(bad)?;
        let b64: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
        let key = STANDARD.decode(b64.trim()).map_err(|_| bad)?;
        ring::signature::RsaKeyPair::from_pkcs8(&key).map_err(|_| bad)?;
        Ok(Play {
            package,
            products,
            email: sa["client_email"].as_str().ok_or(bad)?.to_owned(),
            key,
            token_uri: sa["token_uri"].as_str().unwrap_or("https://oauth2.googleapis.com/token").to_owned(),
            rtdn_secret,
        })
    }
}

/// The App Store's side: the app and what it sells.
#[derive(Clone, Debug)]
pub struct Apple {
    pub bundle_id: String,
    /// The subscription product ids a plan is sold under.
    pub products: Vec<String>,
}

// ---------- Recording ----------

/// Records what `store` says subscription `id` pays for (as of `signed`, in
/// milliseconds: anything older than what it already took, even before it forgot
/// the subscription with its account, is ignored), and extends
/// or ends the plan of the account it's tied to. Only `may_tie` (the account
/// proved it bought it, or a purchase it replaces was tied to it) ties it to
/// `named`, the account its purchase names, the first time, or moves it there
/// from an account it no longer pays for. One that pays for no account, or for
/// another one, is logged and changes nothing (`Took::No`).
pub(crate) fn record(db: &Transaction, store: &str, id: &str, named: Option<&[u8]>, may_tie: bool, signed: u64, paid: Paid) -> R<Took> {
    let signed = signed.min(i64::MAX as u64);
    let row: Option<(Vec<u8>, u64, bool, u64)> = db
        .query_row("SELECT account_id, until, paid, signed FROM store_subs WHERE store = ? AND id = ?", [store, id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()
        .map_err(db_err)?;
    let t = now();
    let (acct, old, had_paid) = match row {
        Some((a, until, _, s)) if named.is_some_and(|n| n != a.as_slice()) => {
            let n = named.unwrap_or_default();
            if !may_tie || until > t {
                eprintln!("{store}: subscription {id} pays for account {}, but now names account {}: sort it out by hand", hex::encode(&a), hex::encode(n));
                return Ok(Took::No);
            }
            // A notice older than one already taken: a transaction the account it moved from kept from before a refund, say.
            if signed < s {
                return Ok(Took::Stale);
            }
            // It pays for nothing there any more: the account that bought it anew gets it.
            if db.execute("UPDATE store_subs SET account_id = ?3, until = 0, paid = 0, first_paid = NULL, retrying = 0 WHERE store = ?1 AND id = ?2 AND EXISTS (SELECT 1 FROM accounts WHERE id = ?3 AND kind = 'human')", params![store, id, n]).map_err(db_err)? == 0 {
                return Ok(Took::No);
            }
            eprintln!("{store}: subscription {id} moved from account {} to account {}, which bought it again", hex::encode(&a), hex::encode(n));
            (n.to_vec(), 0, false)
        }
        // A notice older than one already taken (a retried delivery, a JWS kept from before a refund).
        Some((_, _, _, s)) if signed < s => return Ok(Took::Stale),
        Some((a, until, p, _)) => (a, until, p),
        None => {
            // Forgotten with an account deleted since, or refunded before any account took it: only a
            // word signed after the last one taken then, or the refund, counts (not a transaction kept
            // from before it). A refund is kept for that, even one that ties nothing; a new purchase's notice
            // isn't, so the app's own transaction, signed before it, still ties it.
            let gone: Option<u64> = db.query_row("SELECT signed FROM store_gone WHERE store = ? AND id = ?", [store, id], |r| r.get(0)).optional().map_err(db_err)?;
            if gone.is_some_and(|g| signed <= g) {
                return Ok(Took::Stale);
            }
            // Only a refund of a period not over yet: an earlier one's transactions pay for nothing now anyway, and the one paid for now stands.
            if let Paid::Ended(end) = paid
                && end.is_none_or(|e| e.saturating_add(BILLING_GRACE) >= t)
            {
                db.execute(
                    "INSERT INTO store_gone(store, id, signed) VALUES(?1, ?2, ?3) ON CONFLICT(store, id) DO UPDATE SET signed = MAX(signed, excluded.signed)",
                    params![store, id, signed],
                )
                .map_err(db_err)?;
            }
            let Some(n) = named.filter(|_| may_tie) else {
                // A notification before the app sent it: it counts once the app does (the stores refund an unacknowledged Play purchase).
                eprintln!("{store}: subscription {id} isn't tied to an account yet{}", if named.is_none() { ", and names none" } else { "" });
                return Ok(Took::No);
            };
            if db.execute("INSERT INTO store_subs(store, id, account_id) SELECT ?1, ?2, id FROM accounts WHERE id = ?3 AND kind = 'human'", params![store, id, n]).map_err(db_err)? == 0 {
                eprintln!("{store}: subscription {id} names account {}, which isn't a person here: refund it in the store", hex::encode(n));
                return Ok(Took::No);
            }
            (n.to_vec(), 0, false)
        }
    };
    db.execute("UPDATE store_subs SET signed = MAX(signed, ?3) WHERE store = ?1 AND id = ?2", params![store, id, signed]).map_err(db_err)?;
    match paid {
        Paid::Until(end) => {
            let until = end.saturating_add(BILLING_GRACE).min(i64::MAX as u64);
            db.execute("UPDATE store_subs SET until = MAX(until, ?3), paid = 1, first_paid = COALESCE(first_paid, unixepoch()) WHERE store = ?1 AND id = ?2", params![store, id, until]).map_err(db_err)?;
            // As Stripe's payments do: a trial turns `personal`, and a plan only ever lasts longer.
            let n = db
                .execute(
                    "UPDATE plans SET name = CASE name WHEN 'trial' THEN 'personal' ELSE name END, quota = CASE name WHEN 'trial' THEN NULL ELSE quota END,
                       until = MAX(until, ?2) WHERE account_id = ?1",
                    params![acct, until],
                )
                .map_err(db_err)?;
            if n == 0 {
                eprintln!("{store}: subscription {id} pays for account {}, which has no plan (the server's quota for good)", hex::encode(&acct));
            }
            if db.query_row("SELECT disabled FROM accounts WHERE id = ?", [&acct], |r| r.get(0)).unwrap_or(false) {
                eprintln!("{store}: subscription {id} pays for account {}, which is disabled: only the person can cancel it in the store, or refund it there", hex::encode(&acct));
            }
        }
        Paid::Free(end) => {
            db.execute("UPDATE store_subs SET until = MAX(until, ?3) WHERE store = ?1 AND id = ?2", params![store, id, end.min(i64::MAX as u64)]).map_err(db_err)?;
        }
        // A refund of a period before the one paid for now.
        Paid::Ended(Some(end)) if end.saturating_add(BILLING_GRACE) < old => {
            eprintln!("{store}: subscription {id} of account {} had an earlier period refunded or revoked: the one paid for now stands", hex::encode(&acct));
        }
        Paid::Ended(_) => {
            db.execute("UPDATE store_subs SET until = MIN(until, ?3) WHERE store = ?1 AND id = ?2", params![store, id, t]).map_err(db_err)?;
            // Only a plan this subscription had paid up to ends now, and no earlier
            // than what the account's other payments still reach: a trial or an
            // admin's plan that lasts longer is left alone.
            if had_paid && old > t {
                let n = db
                    .execute(
                        "UPDATE plans SET until = MIN(until, MAX(?3,
                           COALESCE((SELECT MAX(until) FROM store_subs WHERE account_id = ?1 AND paid = 1 AND NOT (store = ?4 AND id = ?5)), 0),
                           COALESCE((SELECT MAX(until) FROM billing WHERE account_id = ?1), 0)))
                         WHERE account_id = ?1 AND until IS NOT NULL AND until <= ?2",
                        params![acct, old, t, store, id],
                    )
                    .map_err(db_err)?;
                if n > 0 {
                    eprintln!("{store}: subscription {id} of account {} was refunded, revoked or put on hold, so its plan ends now", hex::encode(&acct));
                }
            }
        }
    }
    Ok(Took::Yes)
}

/// The Stripe subscriptions of the account store subscription `id` pays for now,
/// forgotten here so `cancel_subscriptions` cancels them once (after the commit):
/// one subscription at a time, so a Stripe renewal still retrying after its plan
/// lapsed doesn't charge again for time the store sold. Each is forgotten once Stripe
/// has cancelled it (`stripe_forget`), so a cancel that failed is tried again with the store's next word.
pub(crate) fn stripe_replaced(db: &Transaction, store: &str, id: &str) -> R<Vec<(String, Option<String>)>> {
    db.prepare(
        "SELECT customer, subscription FROM billing WHERE subscription IS NOT NULL
           AND account_id = (SELECT account_id FROM store_subs WHERE store = ?1 AND id = ?2 AND paid = 1 AND until > ?3)",
    )
    .map_err(db_err)?
    .query_map(params![store, id, now()], |r| Ok((r.get(0)?, r.get(1)?)))
    .map_err(db_err)?
    .collect::<Result<_, _>>()
    .map_err(db_err)
}

/// Whether a store subscription pays for account `id` now, or may yet bill it (retrying a
/// charge, a free trial or a pending Play payment): then a Stripe checkout completed from a
/// link handed out before is cancelled, one subscription at a time.
pub(crate) fn store_holds(db: &Connection, id: &[u8]) -> R<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM store_subs WHERE account_id = ? AND (retrying = 1 OR until > ?))", params![id, now()], |r| r.get(0))
        .map_err(db_err)
}

/// `stripe_replaced`'s subscriptions that `cancel_subscriptions` settled, forgotten.
fn stripe_forget(db: &Mutex<Connection>, settled: Vec<(String, String)>) {
    let conn = lock(db);
    for (customer, sub) in settled {
        if let Err(e) = conn.execute("UPDATE billing SET subscription = NULL WHERE customer = ? AND subscription = ?", [&customer, &sub]) {
            eprintln!("stripe: couldn't forget cancelled subscription {sub} of customer {customer} ({e}): it's cancelled again with the store's next word");
        }
    }
}

/// Whether the store is retrying subscription `id`'s failed renewal (Play's grace
/// period or account hold, the App Store's billing retry), as of the word `record` just took.
pub(crate) fn set_retrying(db: &Transaction, store: &str, id: &str, retrying: bool) -> R<()> {
    db.execute("UPDATE store_subs SET retrying = ?3 WHERE store = ?1 AND id = ?2", params![store, id, retrying]).map_err(db_err)?;
    Ok(())
}

/// `GET /v1/account`'s `billed` and `manage` for account `id`: the subscription that
/// pays furthest (Stripe's or a store's), even if it has lapsed, so the person can renew it there;
/// and whether a store may yet bill it, so Stripe's checkout would bill it twice: one is
/// retrying a failed renewal, or a free trial is running.
pub(crate) fn billed(db: &Connection, cfg: &Config, id: &[u8]) -> R<(Option<String>, Option<String>, bool)> {
    let store: Option<String> = db
        .query_row(
            // A store's that never paid, isn't in a free trial and isn't retrying a charge (a pending payment, or one abandoned) bills nothing.
            "SELECT store FROM (SELECT store, until FROM store_subs WHERE account_id = ?1 AND (paid = 1 OR retrying = 1 OR until > ?2) UNION ALL SELECT 'stripe', until FROM billing WHERE account_id = ?1) ORDER BY until DESC LIMIT 1",
            params![id, now()],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_err)?;
    let manage = match store.as_deref() {
        Some("stripe") => cfg.stripe_portal.clone(),
        Some("play") => cfg.play.as_ref().map(|p| format!("https://play.google.com/store/account/subscriptions?package={}", p.package)),
        Some("apple") => Some("https://apps.apple.com/account/subscriptions".into()),
        _ => None,
    };
    let retrying = db
        .query_row("SELECT EXISTS(SELECT 1 FROM store_subs WHERE account_id = ? AND (retrying = 1 OR (paid = 0 AND until > ?)))", params![id, now()], |r| r.get(0))
        .map_err(db_err)?;
    Ok((store, manage, retrying))
}

fn web(secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder().tls_config(crate::tls()).timeout_global(Some(Duration::from_secs(secs))).http_status_as_error(false).build().into()
}

// ---------- Google Play ----------

/// The Play Developer API's access token and when it expires.
// ponytail: one service account per process (tests use one key).
static GOOGLE_TOKEN: Mutex<Option<(String, u64)>> = Mutex::new(None);

/// An access token for the Play Developer API: the service account signs a JWT
/// (RS256) and trades it at its `token_uri`.
fn google_token(p: &Play) -> Result<String, String> {
    if let Some((t, _)) = lock(&GOOGLE_TOKEN).as_ref().filter(|(_, exp)| *exp > now() + 60) {
        return Ok(t.clone());
    }
    let t = now();
    let claims = json!({"iss": p.email, "scope": "https://www.googleapis.com/auth/androidpublisher", "aud": p.token_uri, "iat": t, "exp": t + 3600});
    let msg = format!("{}.{}", URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#), URL_SAFE_NO_PAD.encode(claims.to_string()));
    let key = ring::signature::RsaKeyPair::from_pkcs8(&p.key).map_err(|e| e.to_string())?;
    let mut sig = vec![0; key.public().modulus_len()];
    key.sign(&ring::signature::RSA_PKCS1_SHA256, &ring::rand::SystemRandom::new(), msg.as_bytes(), &mut sig).map_err(|e| e.to_string())?;
    let jwt = format!("{msg}.{}", URL_SAFE_NO_PAD.encode(sig));
    let mut r = web(10)
        .post(&p.token_uri)
        .send_form([("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"), ("assertion", &jwt)])
        .map_err(|e| e.to_string())?;
    let body: Value = serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or_default();
    let token = body["access_token"].as_str().filter(|_| r.status().is_success()).ok_or_else(|| format!("Google answered {}: {}", r.status().as_u16(), body["error_description"]))?;
    *lock(&GOOGLE_TOKEN) = Some((token.to_owned(), t + body["expires_in"].as_u64().unwrap_or(3600)));
    Ok(token.to_owned())
}

/// What Play's `purchases.subscriptionsv2` says a purchase is, for this server.
#[derive(Debug, PartialEq)]
pub(crate) struct PlayState {
    /// The account its `obfuscatedAccountId` names.
    pub account: Option<Vec<u8>>,
    /// `None`: it pays for nothing yet (a payment still pending).
    pub paid: Option<Paid>,
    /// The product to acknowledge it under, if it isn't acknowledged yet.
    pub ack: Option<String>,
    /// The purchase it replaces (an upgrade, or a resubscription).
    pub linked: Option<String>,
    /// Play may bill it again: it's retrying a failed renewal (grace period, account hold), or it's paused.
    pub retrying: bool,
}

/// Reads a `SubscriptionPurchaseV2` (DESIGN "Plans"): one of `products` in `package`,
/// paid until its line items' latest `expiryTime` while it's active, in its grace
/// period or cancelled (but not yet expired), or free until then in a free-trial
/// phase (`offerPhase.freeTrial`); ended once expired, on hold or paused.
pub(crate) fn play_state(p: &Play, v: &Value, tests: bool, now: u64) -> Result<PlayState, &'static str> {
    // A license tester's purchase costs nothing: without `tests` it ties the subscription and pays for nothing.
    let test = v["testPurchase"].is_object() && !tests;
    let lines: Vec<&Value> = v["lineItems"].as_array().into_iter().flatten().filter(|l| l["productId"].as_str().is_some_and(|id| p.products.iter().any(|x| x == id))).collect();
    let Some(product) = lines.first().and_then(|l| l["productId"].as_str()) else { return Err("not a subscription this server sells") };
    let expiry = lines.iter().filter_map(|l| rfc3339(l["expiryTime"].as_str()?)).max();
    let free = lines.iter().any(|l| l["offerPhase"]["freeTrial"].is_object());
    let state = v["subscriptionState"].as_str().unwrap_or_default();
    let paid = match (state, expiry) {
        // Active ones just past their end keep it (and the grace after it) until Play says otherwise.
        ("SUBSCRIPTION_STATE_ACTIVE" | "SUBSCRIPTION_STATE_IN_GRACE_PERIOD", Some(t)) | ("SUBSCRIPTION_STATE_CANCELED", Some(t)) if t > now || state != "SUBSCRIPTION_STATE_CANCELED" => {
            Some(if free || test { Paid::Free(t) } else { Paid::Until(t) })
        }
        ("SUBSCRIPTION_STATE_ACTIVE" | "SUBSCRIPTION_STATE_IN_GRACE_PERIOD" | "SUBSCRIPTION_STATE_CANCELED" | "SUBSCRIPTION_STATE_EXPIRED" | "SUBSCRIPTION_STATE_ON_HOLD" | "SUBSCRIPTION_STATE_PAUSED" | "SUBSCRIPTION_STATE_PENDING_PURCHASE_CANCELED", _) => {
            Some(Paid::Ended(None))
        }
        // Pending: nothing paid yet.
        _ => None,
    };
    let account = v["externalAccountIdentifiers"]["obfuscatedExternalAccountId"].as_str().and_then(|a| hex::decode(a).ok()).filter(|a| a.len() == 16);
    Ok(PlayState {
        account,
        ack: (v["acknowledgementState"] == "ACKNOWLEDGEMENT_STATE_PENDING" && matches!(paid, Some(Paid::Until(_) | Paid::Free(_)))).then(|| product.to_owned()),
        paid,
        linked: v["linkedPurchaseToken"].as_str().filter(|t| !t.is_empty()).map(str::to_owned),
        // A paused one bills again once the pause ends.
        retrying: matches!(state, "SUBSCRIPTION_STATE_IN_GRACE_PERIOD" | "SUBSCRIPTION_STATE_ON_HOLD" | "SUBSCRIPTION_STATE_PAUSED"),
    })
}

/// Seconds since 1970 of a `YYYY-MM-DDThh:mm:ss[.f]Z` time, as Google's APIs write them.
fn rfc3339(s: &str) -> Option<u64> {
    let s = s.strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.splitn(3, '-').map(|x| x.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let mut t = time.split('.').next()?.splitn(3, ':').map(|x| x.parse::<i64>().ok());
    let (hh, mm, ss) = (t.next()??, t.next()??, t.next()??);
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    // Days from civil (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    u64::try_from(days * 86400 + hh * 3600 + mm * 60 + ss).ok()
}

/// A purchase token as Play makes them, so it can go in an API path as it is.
fn play_token_ok(t: &str) -> bool {
    !t.is_empty() && t.len() <= 1024 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// Asks Play about purchase `token`, records it (DESIGN "Plans") and acknowledges
/// it if it counted. `expect`: the account that must have bought it (`POST
/// /v1/billing/play`), which it may then be tied to (409 if it pays for another);
/// a notification (`None`) only updates a purchase tied already, or one replacing
/// a purchase tied to the account it names. Blocks: run it off the async runtime.
pub(crate) fn play_refresh(cfg: &Config, db: &Mutex<Connection>, token: &str, expect: Option<&[u8]>) -> R<()> {
    let p = cfg.play.as_ref().ok_or((StatusCode::NOT_FOUND, "no Google Play billing on this server"))?;
    if !play_token_ok(token) {
        return Err((BAD, "not a Google Play purchase token"));
    }
    let api = cfg.play_api.as_deref().unwrap_or("https://androidpublisher.googleapis.com");
    let base = format!("{api}/androidpublisher/v3/applications/{}/purchases", p.package);
    let unreachable = (StatusCode::BAD_GATEWAY, "couldn't reach Google Play: try again later");
    // Answers fetched earlier than one already recorded are ignored (`record`).
    let fetched = now_ms();
    let access = google_token(p).map_err(|e| {
        eprintln!("play: couldn't sign in to the Play Developer API ({e})");
        unreachable
    })?;
    let mut r = web(10).get(&format!("{base}/subscriptionsv2/tokens/{token}")).header("authorization", format!("Bearer {access}")).call().map_err(|e| {
        eprintln!("play: couldn't ask Google Play about a purchase ({e})");
        unreachable
    })?;
    let status = r.status().as_u16();
    let body = r.body_mut().read_to_string().unwrap_or_default();
    if matches!(status, 400 | 404 | 410) {
        return Err((BAD, "Google Play doesn't know this purchase"));
    }
    if status != 200 {
        eprintln!("play: Google Play answered {status} about a purchase: {}", body.chars().take(200).collect::<String>());
        return Err(unreachable);
    }
    let v: Value = serde_json::from_str(&body).map_err(|_| unreachable)?;
    let st = play_state(p, &v, cfg.store_tests, now()).map_err(|e| (BAD, e))?;
    if let Some(e) = expect
        && st.account.as_deref() != Some(e)
    {
        return Err((StatusCode::FORBIDDEN, "this purchase was made for another account"));
    }
    // A pending payment is tied once the app sends it (paying for nothing yet), so Play's
    // notification that it went through records and acknowledges it.
    // It holds back other sales (Stripe's checkout, the App Store) for a few days meanwhile, as a store retrying a charge does.
    let replaces = matches!(st.paid, Some(Paid::Until(_) | Paid::Free(_)));
    let Some(paid) = st.paid.or(expect.map(|_| Paid::Free(now() + PENDING_HOLD))) else { return Ok(()) };
    let mut replaced = vec![];
    {
        let mut conn = lock(db);
        let tx = conn.transaction().map_err(db_err)?;
        // An upgrade or resubscription stays with the account the purchase it replaces paid for.
        let before: Option<Vec<u8>> = match &st.linked {
            Some(old) => tx.query_row("SELECT account_id FROM store_subs WHERE store = 'play' AND id = ?", [old], |r| r.get(0)).optional().map_err(db_err)?,
            None => None,
        };
        let named = st.account.clone().or(before.clone());
        let may_tie = expect.is_some() || (before.is_some() && before == named);
        match record(&tx, "play", token, named.as_deref(), may_tie, fetched, paid)? {
            Took::No => return if expect.is_some() { Err((StatusCode::CONFLICT, "this subscription pays for another account")) } else { Ok(()) },
            Took::Stale => {}
            Took::Yes => {
                set_retrying(&tx, "play", token, st.retrying)?;
                replaced = stripe_replaced(&tx, "play", token)?;
            }
        }
        // The purchase it replaces pays for nothing more, and ending it mustn't end the plan.
        if let Some(old) = st.linked.as_ref().filter(|_| replaces) {
            tx.execute("UPDATE store_subs SET until = 0 WHERE store = 'play' AND id = ?", [old]).map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
    }
    stripe_forget(db, cancel_subscriptions(cfg, replaced, "a Google Play subscription pays for its account now; check whether it had paid for time still to come, and refund the overlap"));
    // Play refunds a purchase nobody acknowledges within three days. A failure is
    // answered as one, so the app (or Play's next notification) tries again.
    if let Some(product) = st.ack {
        let url = format!("{base}/subscriptions/{product}/tokens/{token}:acknowledge");
        match web(10).post(&url).header("authorization", format!("Bearer {access}")).header("content-type", "application/json").send("{}") {
            Ok(r) if r.status().is_success() => {}
            other => {
                eprintln!("play: couldn't acknowledge a purchase ({}): Play refunds it after three days unless that works", other.map(|r| r.status().to_string()).unwrap_or_else(|e| e.to_string()));
                return Err(unreachable);
            }
        }
    }
    Ok(())
}

/// `POST /v1/billing/play`: the app bought (or restored) a subscription for the caller.
pub(crate) async fn play(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    axum::Extension(limiter): axum::Extension<Arc<Limiter>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Json(req): Json<PlayPurchase>,
) -> R<StatusCode> {
    let c = caller(&lock(&db), &h)?;
    // Agents use their owner's plan.
    if !c.human {
        return Err(DENIED);
    }
    // Each check is a call to Google, under the app's API quota: only failures count (the app
    // sends a pending purchase again after every sync), and past the limit none is made.
    let key = (net(peer_ip(&cfg, &h, peer.ip())), Limit::Billing);
    if !limiter.take(key, FAILED_PURCHASES_PER_HOUR) {
        return Err((StatusCode::TOO_MANY_REQUESTS, "too many purchases that didn't check out from your address; try again in an hour"));
    }
    let done = tokio::task::spawn_blocking(move || play_refresh(&cfg, &db, &req.token, Some(&c.id))).await.map_err(db_err)?;
    if !failed_check(&done) {
        limiter.give_back(key);
    }
    done.map(|()| StatusCode::NO_CONTENT)
}

/// Whether a purchase check counts against `FAILED_PURCHASES_PER_HOUR`: only a made-up or unknown
/// purchase (400) or a server without Play billing (404). Google being down (502) isn't the
/// caller's failure, and a real purchase for another account (403, 409) is sent again after
/// every sync, which on a shared address would use up everyone's checks.
pub(crate) fn failed_check(done: &R<()>) -> bool {
    matches!(done, Err((s, _)) if *s == BAD || *s == StatusCode::NOT_FOUND)
}

/// Purchase checks one address may fail an hour.
pub(crate) const FAILED_PURCHASES_PER_HOUR: u32 = 30;

#[derive(Deserialize)]
pub(crate) struct Secret {
    secret: Option<String>,
}

/// `POST /v1/billing/play/rtdn?secret=…`: Play's real-time developer notifications,
/// pushed by Pub/Sub. A notification only says which purchase changed: what it pays
/// for comes from Play itself (`play_refresh`).
pub(crate) async fn play_rtdn(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, Query(q): Query<Secret>, body: Bytes) -> R<StatusCode> {
    let p = cfg.play.as_ref().ok_or((StatusCode::NOT_FOUND, "no Google Play billing on this server"))?;
    let want = p.rtdn_secret.as_deref().ok_or((StatusCode::NOT_FOUND, "no Google Play notifications on this server"))?;
    let got = q.secret.unwrap_or_default();
    if !bool::from(subtle::ConstantTimeEq::ct_eq(got.as_bytes(), want.as_bytes())) {
        return Err(DENIED);
    }
    let push: Value = serde_json::from_slice(&body).map_err(|_| (BAD, "not a Pub/Sub push"))?;
    let data = push["message"]["data"].as_str().and_then(|d| STANDARD.decode(d).ok()).and_then(|d| serde_json::from_slice::<Value>(&d).ok()).ok_or((BAD, "not a Play notification"))?;
    // Anything else (a test, a one-time product, another app on the topic) is answered so it isn't sent again.
    let voided = &data["voidedPurchaseNotification"];
    let token = data["subscriptionNotification"]["purchaseToken"].as_str().or(voided["purchaseToken"].as_str().filter(|_| voided["productType"] == 1));
    let Some(token) = token.filter(|_| data["packageName"] == p.package.as_str()).map(str::to_owned) else { return Ok(StatusCode::NO_CONTENT) };
    match tokio::task::spawn_blocking(move || play_refresh(&cfg, &db, &token, None)).await.map_err(db_err)? {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        // Sent again later by Pub/Sub.
        Err(e) if e.0.is_server_error() => Err(e),
        Err((_, why)) => {
            eprintln!("play: a notification's purchase isn't one to record ({why})");
            Ok(StatusCode::NO_CONTENT)
        }
    }
}

// ---------- App Store ----------

/// Apple Root CA - G3, which App Store JWS chains lead to
/// (SHA-256 63343abfb89a6a03ebb57e9b3f5fa7be7c4f5c756f3017b3a8c488c3653e9179).
const APPLE_ROOT: &[u8] = include_bytes!("apple_root_ca_g3.cer");
/// The extensions that mark Apple's App Store signing certificate and the Apple
/// Worldwide Developer Relations CA above it (as DER-encoded OIDs). Other
/// certificates under Apple's root (Apple Pay's, say) have keys developers hold.
const APPLE_LEAF_OID: &[u8] = &[0x06, 0x0a, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x63, 0x64, 0x06, 0x0b, 0x01];
const APPLE_CA_OID: &[u8] = &[0x06, 0x0a, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x63, 0x64, 0x06, 0x02, 0x01];

/// Apple's certificates' extended key usages aren't what this checks.
struct AnyUsage;

impl webpki::ExtendedKeyUsageValidator for AnyUsage {
    fn validate(&self, _: webpki::KeyPurposeIdIter<'_, '_>) -> Result<(), webpki::Error> {
        Ok(())
    }
}

/// The payload of a JWS the App Store signed: ES256 by the first certificate of its
/// `x5c`, which the second (Apple's WWDR CA) issued under `root` (Apple's) and which
/// were valid at `now`, as Apple's own App Store Server Library checks them.
// ponytail: no OCSP check of the chain, as the library's offline mode.
pub(crate) fn apple_jws(jws: &str, root: &[u8], now: u64) -> Result<Value, &'static str> {
    let bad = "not signed by the App Store";
    let mut parts = jws.split('.');
    let (Some(h), Some(p), Some(s), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { return Err(bad) };
    let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(h).map_err(|_| bad)?).map_err(|_| bad)?;
    if header["alg"] != "ES256" {
        return Err(bad);
    }
    let chain: Vec<Vec<u8>> = header["x5c"].as_array().ok_or(bad)?.iter().map(|c| c.as_str().and_then(|c| STANDARD.decode(c).ok())).collect::<Option<_>>().ok_or(bad)?;
    let [leaf, ca, _root] = &chain[..] else { return Err(bad) };
    // As an extension's id: a SEQUENCE's first element.
    let has = |der: &[u8], oid: &[u8]| der.windows(oid.len() + 2).any(|w| w[0] == 0x30 && &w[2..] == oid);
    if !has(leaf, APPLE_LEAF_OID) || !has(ca, APPLE_CA_OID) {
        return Err(bad);
    }
    let root = CertificateDer::from(root);
    let anchors = [webpki::anchor_from_trusted_cert(&root).map_err(|_| bad)?];
    let leaf = CertificateDer::from(&leaf[..]);
    let cert = webpki::EndEntityCert::try_from(&leaf).map_err(|_| bad)?;
    use webpki::ring::{ECDSA_P256_SHA256, ECDSA_P256_SHA384, ECDSA_P384_SHA256, ECDSA_P384_SHA384};
    cert.verify_for_usage(
        &[ECDSA_P256_SHA256, ECDSA_P256_SHA384, ECDSA_P384_SHA256, ECDSA_P384_SHA384],
        &anchors,
        &[CertificateDer::from(&ca[..])],
        UnixTime::since_unix_epoch(Duration::from_secs(now)),
        AnyUsage,
        None,
        None,
    )
    .map_err(|_| bad)?;
    let sig = URL_SAFE_NO_PAD.decode(s).map_err(|_| bad)?;
    let sig = ecdsa_der(&sig).ok_or(bad)?;
    cert.verify_signature(ECDSA_P256_SHA256, format!("{h}.{p}").as_bytes(), &sig).map_err(|_| bad)?;
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(p).map_err(|_| bad)?).map_err(|_| bad)
}

/// A JWS's ES256 signature (r ‖ s, 32 bytes each) as the DER sequence X.509 uses.
fn ecdsa_der(sig: &[u8]) -> Option<Vec<u8>> {
    if sig.len() != 64 {
        return None;
    }
    let int = |x: &[u8]| {
        let x = &x[x.iter().position(|&b| b != 0).unwrap_or(x.len() - 1)..];
        let pad = x[0] & 0x80 != 0;
        let mut out = vec![0x02, (x.len() + pad as usize) as u8];
        if pad {
            out.push(0);
        }
        out.extend_from_slice(x);
        out
    };
    let body = [int(&sig[..32]), int(&sig[32..])].concat();
    Some([&[0x30, body.len() as u8][..], &body].concat())
}

/// Reads a `JWSTransactionDecodedPayload` this server sells (DESIGN "Plans"): its
/// `originalTransactionId`, the account its `appAccountToken` names, and what it
/// pays for: until `expiresDate`, nothing yet in a free trial (`offerDiscountType`
/// `FREE_TRIAL`, or a `price` of 0), nothing any more once revoked.
pub(crate) fn apple_tx(a: &Apple, v: &Value, tests: bool) -> Result<(String, Option<Vec<u8>>, Paid), &'static str> {
    if v["bundleId"] != a.bundle_id.as_str() || !v["productId"].as_str().is_some_and(|p| a.products.iter().any(|x| x == p)) {
        return Err("not a subscription this server sells");
    }
    // Sandbox purchases are free (TestFlight's, and App Review's): without `tests` they tie the
    // subscription and pay for nothing, so App Review still sees its purchase go through.
    let test = match v["environment"].as_str() {
        Some("Production") => false,
        Some("Sandbox") => !tests,
        _ => return Err("a test purchase, which this server doesn't take"),
    };
    let id = v["originalTransactionId"].as_str().filter(|s| !s.is_empty() && s.len() <= 64).ok_or("no transaction id")?.to_owned();
    let account = v["appAccountToken"].as_str().and_then(|t| hex::decode(t.replace('-', "")).ok()).filter(|a| a.len() == 16);
    let end = v["expiresDate"].as_u64().ok_or("not a subscription")? / 1000;
    let paid = if v["revocationDate"].is_u64() {
        Paid::Ended(Some(end))
    } else if test || v["offerDiscountType"] == "FREE_TRIAL" || v["price"] == 0 {
        Paid::Free(end)
    } else {
        Paid::Until(end)
    };
    Ok((id, account, paid))
}

/// `cancel_subscriptions` for an App Store payment, off the async runtime.
async fn cancel_stripe(cfg: Config, db: Db, replaced: Vec<(String, Option<String>)>) {
    if !replaced.is_empty() {
        let _ = tokio::task::spawn_blocking(move || stripe_forget(&db, cancel_subscriptions(&cfg, replaced, "an App Store subscription pays for its account now; check whether it had paid for time still to come, and refund the overlap"))).await;
    }
}

fn apple_root(cfg: &Config) -> &[u8] {
    cfg.apple_root.as_deref().unwrap_or(APPLE_ROOT)
}

/// `POST /v1/billing/apple`: the app bought (or restored) a subscription for the caller.
pub(crate) async fn apple(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Json(req): Json<ApplePurchase>) -> R<StatusCode> {
    let a = cfg.apple.as_ref().ok_or((StatusCode::NOT_FOUND, "no App Store billing on this server"))?;
    let v = apple_jws(&req.transaction, apple_root(&cfg), now()).map_err(|e| (BAD, e))?;
    let (id, account, paid) = apple_tx(a, &v, cfg.store_tests).map_err(|e| (BAD, e))?;
    let replaced = {
        let mut conn = lock(&db);
        let c = caller(&conn, &h)?;
        if !c.human {
            return Err(DENIED);
        }
        if account.as_deref() != Some(&c.id[..]) {
            return Err((StatusCode::FORBIDDEN, "this purchase was made for another account"));
        }
        let tx = conn.transaction().map_err(db_err)?;
        let ended = matches!(paid, Paid::Ended(_));
        // Only a new period: Apple retries a renewal from a day before the current one ends.
        let renewed = match paid {
            Paid::Until(e) if e > now() => {
                let old: Option<u64> = tx.query_row("SELECT until FROM store_subs WHERE store = 'apple' AND id = ?", [&id], |r| r.get(0)).optional().map_err(db_err)?;
                old.is_none_or(|o| e.saturating_add(BILLING_GRACE) > o)
            }
            _ => false,
        };
        match record(&tx, "apple", &id, account.as_deref(), true, v["signedDate"].as_u64().unwrap_or(0), paid)? {
            Took::No => return Err((StatusCode::CONFLICT, "this subscription pays for another account")),
            // A revoked one retries nothing, nor one paid ahead; otherwise the transaction doesn't say (its notifications do).
            Took::Yes if ended || renewed => set_retrying(&tx, "apple", &id, false)?,
            _ => {}
        }
        let replaced = stripe_replaced(&tx, "apple", &id)?;
        tx.commit().map_err(db_err)?;
        replaced
    };
    cancel_stripe(cfg, db, replaced).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(crate) struct AppleNotification {
    #[serde(rename = "signedPayload")]
    signed_payload: String,
}

/// `POST /v1/billing/apple/notify`: App Store Server Notifications V2. Renewals
/// extend the plan (to the end of a billing grace period, if one has started);
/// refunds and revocations end it.
pub(crate) async fn apple_notify(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, Json(n): Json<AppleNotification>) -> R<StatusCode> {
    let a = cfg.apple.as_ref().ok_or((StatusCode::NOT_FOUND, "no App Store billing on this server"))?;
    let (root, t) = (apple_root(&cfg), now());
    let v = apple_jws(&n.signed_payload, root, t).map_err(|e| (BAD, e))?;
    let data = &v["data"];
    let (Some(signed), true) = (data["signedTransactionInfo"].as_str(), data["bundleId"] == a.bundle_id.as_str()) else { return Ok(StatusCode::OK) };
    let tx = apple_jws(signed, root, t).map_err(|e| (BAD, e))?;
    let (id, account, mut paid) = match apple_tx(a, &tx, cfg.store_tests) {
        Ok(x) => x,
        Err(why) => {
            eprintln!("apple: a notification's transaction isn't one to record ({why})");
            return Ok(StatusCode::OK);
        }
    };
    let renewal = match data["signedRenewalInfo"].as_str() {
        Some(r) => apple_jws(r, root, t).map_err(|e| (BAD, e))?,
        None => Value::Null,
    };
    let grace = renewal["gracePeriodExpiresDate"].as_u64().map(|g| g / 1000);
    if matches!(v["notificationType"].as_str(), Some("REFUND" | "REVOKE")) {
        // A billing grace period running after the refunded period ends with it.
        paid = Paid::Ended(tx["expiresDate"].as_u64().map(|e| (e / 1000).max(grace.unwrap_or(0))));
    }
    // A renewal that failed but is in the billing grace period still pays until it ends.
    if let (Paid::Until(until), Some(g)) = (&mut paid, grace) {
        *until = (*until).max(g);
    }
    // Apple retries a failed renewal for up to 60 days; a refund or revocation ends that.
    let retrying = renewal["isInBillingRetryPeriod"] == true && !matches!(paid, Paid::Ended(_));
    let replaced = {
        let mut conn = lock(&db);
        let dbt = conn.transaction().map_err(db_err)?;
        let mut replaced = vec![];
        // Ties nothing: the app sends its purchase itself (`apple`). The notice's own signing time orders them.
        if record(&dbt, "apple", &id, account.as_deref(), false, v["signedDate"].as_u64().unwrap_or(0), paid)? == Took::Yes {
            set_retrying(&dbt, "apple", &id, retrying)?;
            replaced = stripe_replaced(&dbt, "apple", &id)?;
        }
        dbt.commit().map_err(db_err)?;
        replaced
    };
    cancel_stripe(cfg, db, replaced).await;
    Ok(StatusCode::OK)
}

#[cfg(test)]
mod tests;

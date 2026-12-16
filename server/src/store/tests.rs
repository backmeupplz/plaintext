//! Store billing on payloads shaped as Google and Apple document them. Apple's are
//! signed by a test chain (testdata: root → "WWDR" CA → App Store signing
//! certificate, with Apple's marker extensions; `plain` lacks the leaf's), since
//! only a store listing gets real ones.

use std::io::{BufRead, Read, Write};
use std::sync::mpsc;

use super::*;

const ROOT: &[u8] = include_bytes!("testdata/root.der");
const CA: &[u8] = include_bytes!("testdata/ca.der");
const LEAF: &[u8] = include_bytes!("testdata/leaf.der");
const LEAF_KEY: &[u8] = include_bytes!("testdata/leaf.p8");
const PLAIN: &[u8] = include_bytes!("testdata/plain.der");
const PLAIN_KEY: &[u8] = include_bytes!("testdata/plain.p8");
const RSA: &str = include_str!("testdata/rsa.pem");

const ALICE: [u8; 16] = [0xa1; 16];
const BOB: [u8; 16] = [0xb0; 16];
/// 2026-12-05T00:00:00Z (the test chain is valid from 2026-12-04, 09:34).
const NOW: u64 = 1_796_428_800;

fn jws(payload: &Value, cert: &[u8], key: &[u8]) -> String {
    let header = json!({"alg": "ES256", "x5c": [STANDARD.encode(cert), STANDARD.encode(CA), STANDARD.encode(ROOT)]});
    let msg = format!("{}.{}", URL_SAFE_NO_PAD.encode(header.to_string()), URL_SAFE_NO_PAD.encode(payload.to_string()));
    let rng = ring::rand::SystemRandom::new();
    let k = ring::signature::EcdsaKeyPair::from_pkcs8(&ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING, key, &rng).unwrap();
    format!("{msg}.{}", URL_SAFE_NO_PAD.encode(k.sign(&rng, msg.as_bytes()).unwrap()))
}

/// A `JWSTransactionDecodedPayload` as Apple's documentation shows one, for `account`.
fn transaction(account: &[u8; 16], expires: u64) -> Value {
    json!({
        "transactionId": "2000000812345679",
        "originalTransactionId": "2000000812345678",
        "webOrderLineItemId": "2000000099999999",
        "bundleId": "org.getplaintext.app",
        "productId": "cloud.monthly",
        "subscriptionGroupIdentifier": "21500000",
        "purchaseDate": (expires - 30 * 86400) * 1000,
        "originalPurchaseDate": (expires - 30 * 86400) * 1000,
        "expiresDate": expires * 1000,
        "quantity": 1,
        "type": "Auto-Renewable Subscription",
        "appAccountToken": plaintext_core::api::app_account_token(account),
        "inAppOwnershipType": "PURCHASED",
        "signedDate": NOW * 1000,
        "environment": "Production",
        "transactionReason": "PURCHASE",
        "storefront": "USA",
        "storefrontId": "143441",
        "price": 990,
        "currency": "USD"
    })
}

fn apple() -> Apple {
    Apple { bundle_id: "org.getplaintext.app".into(), products: vec!["cloud.monthly".into(), "cloud.yearly".into()] }
}

fn play_cfg(api: Option<String>) -> Play {
    let sa = json!({"type": "service_account", "client_email": "billing@plaintext-test.iam.gserviceaccount.com", "private_key": RSA, "token_uri": format!("{}/token", api.as_deref().unwrap_or("http://127.0.0.1:9"))});
    Play::new("com.borodutch.plaintext".into(), vec!["cloud".into()], &sa.to_string(), Some("rtdn-secret".into())).unwrap()
}

/// A `SubscriptionPurchaseV2` as the Play Developer API's reference shows one.
fn purchase(state: &str, account: &[u8; 16], expires: &str) -> Value {
    json!({
        "kind": "androidpublisher#subscriptionPurchaseV2",
        "regionCode": "CA",
        "lineItems": [{
            "productId": "cloud",
            "expiryTime": expires,
            "autoRenewingPlan": {"autoRenewEnabled": true, "recurringPrice": {"currencyCode": "CAD", "units": "1", "nanos": 390000000}},
            "offerDetails": {"basePlanId": "monthly"},
            "latestSuccessfulOrderId": "GPA.3345-1234-5678-90123"
        }],
        "startTime": "2026-11-04T09:12:44.123Z",
        "subscriptionState": state,
        "latestOrderId": "GPA.3345-1234-5678-90123",
        "acknowledgementState": "ACKNOWLEDGEMENT_STATE_PENDING",
        "externalAccountIdentifiers": {"obfuscatedExternalAccountId": hex::encode(account)}
    })
}

fn db() -> Connection {
    let db = crate::open_db(":memory:").unwrap();
    db.execute_batch(
        "INSERT INTO accounts(id, username, kind, identity, auth_key, account_key, keyring, created) VALUES
           (x'a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1', 'alice', 'human', '', x'', x'', x'', 0),
           (x'b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0', 'bob', 'human', '', x'', x'', x'', 0);
         INSERT INTO accounts(id, username, kind, owner, identity, auth_key, account_key, keyring, created) VALUES
           (x'c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0', 'alice-bot', 'agent', 'alice', '', x'', x'', x'', 0);",
    )
    .unwrap();
    db
}

fn plan(db: &Connection, id: &[u8]) -> (String, Option<u64>, Option<u64>) {
    db.query_row("SELECT name, quota, until FROM plans WHERE account_id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
}

/// Records a store's word, signed later than any before it unless `signed` says when; whether it counted.
fn rec(db: &mut Connection, store: &str, id: &str, account: Option<&[u8]>, tie: bool, paid: Paid) -> Took {
    static CLOCK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1_000);
    rec_at(db, store, id, account, tie, CLOCK.fetch_add(1, std::sync::atomic::Ordering::Relaxed), paid)
}

fn rec_at(db: &mut Connection, store: &str, id: &str, account: Option<&[u8]>, tie: bool, signed: u64, paid: Paid) -> Took {
    let tx = db.transaction().unwrap();
    let counted = record(&tx, store, id, account, tie, signed, paid).unwrap();
    tx.commit().unwrap();
    counted
}

#[test]
fn app_account_tokens() {
    assert_eq!(plaintext_core::api::app_account_token(&[0xab; 16]), "abababab-abab-abab-abab-abababababab");
}

#[test]
fn apple_jws_chain() {
    let tx = transaction(&ALICE, NOW + 30 * 86400);
    assert_eq!(apple_jws(&jws(&tx, LEAF, LEAF_KEY), ROOT, NOW).unwrap(), tx);
    // Apple Root CA - G3 parses as a trust anchor, and didn't issue the test chain.
    webpki::anchor_from_trusted_cert(&CertificateDer::from(APPLE_ROOT)).unwrap();
    assert!(apple_jws(&jws(&tx, LEAF, LEAF_KEY), APPLE_ROOT, NOW).is_err());
    // A certificate under the right root, but not the App Store's signing one.
    assert!(apple_jws(&jws(&tx, PLAIN, PLAIN_KEY), ROOT, NOW).is_err());
    // Signed by another key than the certificate's.
    assert!(apple_jws(&jws(&tx, LEAF, PLAIN_KEY), ROOT, NOW).is_err());
    // A payload changed after signing.
    let good = jws(&tx, LEAF, LEAF_KEY);
    let parts: Vec<&str> = good.split('.').collect();
    let forged = URL_SAFE_NO_PAD.encode(transaction(&BOB, NOW + 30 * 86400).to_string());
    assert!(apple_jws(&format!("{}.{forged}.{}", parts[0], parts[2]), ROOT, NOW).is_err());
    // After the chain expires (2126), and malformed ones.
    assert!(apple_jws(&good, ROOT, 5_000_000_000).is_err());
    for bad in ["", "a.b", "a.b.c", &format!("{}.{}", good, "x")] {
        assert!(apple_jws(bad, ROOT, NOW).is_err(), "{bad}");
    }
    let header = URL_SAFE_NO_PAD.encode(json!({"alg": "none", "x5c": []}).to_string());
    assert!(apple_jws(&format!("{header}.{}.", parts[1]), ROOT, NOW).is_err());
}

#[test]
fn ecdsa_der_signatures() {
    let mut sig = [0u8; 64];
    sig[0] = 0x80;
    sig[63] = 1;
    let der = super::ecdsa_der(&sig).unwrap();
    // r gets a leading zero (it would read as negative), s loses its leading zeros.
    assert_eq!(&der[..5], &[0x30, 38, 0x02, 33, 0x00]);
    assert_eq!(&der[der.len() - 3..], &[0x02, 1, 1]);
    assert!(super::ecdsa_der(&[0; 63]).is_none());
}

#[test]
fn apple_transactions() {
    let a = apple();
    let tx = transaction(&ALICE, NOW + 30 * 86400);
    assert_eq!(apple_tx(&a, &tx, false).unwrap(), ("2000000812345678".into(), Some(ALICE.to_vec()), Paid::Until(NOW + 30 * 86400)));
    let with = |k: &str, v: Value| {
        let mut t = tx.clone();
        t[k] = v;
        t
    };
    assert_eq!(apple_tx(&a, &with("revocationDate", json!(NOW * 1000)), false).unwrap().2, Paid::Ended(Some(NOW + 30 * 86400)));
    assert_eq!(apple_tx(&a, &with("offerDiscountType", json!("FREE_TRIAL")), false).unwrap().2, Paid::Free(NOW + 30 * 86400));
    assert_eq!(apple_tx(&a, &with("price", json!(0)), false).unwrap().2, Paid::Free(NOW + 30 * 86400));
    assert!(apple_tx(&a, &with("bundleId", json!("com.example.other")), false).is_err());
    assert!(apple_tx(&a, &with("productId", json!("lifetime")), false).is_err());
    let sandbox = with("environment", json!("Sandbox"));
    // A sandbox purchase (TestFlight, App Review) ties the subscription and pays for nothing, unless the server takes tests.
    assert_eq!(apple_tx(&a, &sandbox, false).unwrap().2, Paid::Free(NOW + 30 * 86400));
    assert_eq!(apple_tx(&a, &sandbox, true).unwrap().2, Paid::Until(NOW + 30 * 86400));
    assert!(apple_tx(&a, &with("environment", json!("Xcode")), true).is_err());
    assert_eq!(apple_tx(&a, &with("appAccountToken", Value::Null), false).unwrap().1, None);
}

#[test]
fn rfc3339_times() {
    assert_eq!(super::rfc3339("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(super::rfc3339("2026-12-05T00:00:00.123Z"), Some(NOW));
    assert_eq!(super::rfc3339("2024-02-29T23:59:59Z"), Some(1_709_251_199));
    for bad in ["2026-12-04T00:00:00", "2026-13-01T00:00:00Z", "yesterday", "2026-12-04Z"] {
        assert_eq!(super::rfc3339(bad), None, "{bad}");
    }
}

#[test]
fn play_states() {
    let p = play_cfg(None);
    let later = "2027-01-04T00:00:00.5Z";
    let st = play_state(&p, &purchase("SUBSCRIPTION_STATE_ACTIVE", &ALICE, later), false, NOW).unwrap();
    assert_eq!(st, PlayState { account: Some(ALICE.to_vec()), paid: Some(Paid::Until(NOW + 30 * 86400)), ack: Some("cloud".into()), linked: None, retrying: false });
    for (s, retrying) in [("SUBSCRIPTION_STATE_IN_GRACE_PERIOD", true), ("SUBSCRIPTION_STATE_ON_HOLD", true), ("SUBSCRIPTION_STATE_PAUSED", true), ("SUBSCRIPTION_STATE_EXPIRED", false), ("SUBSCRIPTION_STATE_CANCELED", false)] {
        assert_eq!(play_state(&p, &purchase(s, &ALICE, later), false, NOW).unwrap().retrying, retrying, "{s}");
    }
    for s in ["SUBSCRIPTION_STATE_IN_GRACE_PERIOD", "SUBSCRIPTION_STATE_CANCELED"] {
        assert_eq!(play_state(&p, &purchase(s, &ALICE, later), false, NOW).unwrap().paid, Some(Paid::Until(NOW + 30 * 86400)), "{s}");
    }
    // Cancelled and past its end, expired, on hold or paused: paid for nothing now, and not acknowledged.
    let past = "2026-12-01T00:00:00Z";
    assert_eq!(play_state(&p, &purchase("SUBSCRIPTION_STATE_CANCELED", &ALICE, past), false, NOW).unwrap().paid, Some(Paid::Ended(None)));
    // Active but just past its end: Play hasn't caught up, so it keeps the end it paid for.
    assert_eq!(play_state(&p, &purchase("SUBSCRIPTION_STATE_ACTIVE", &ALICE, past), false, NOW).unwrap().paid, Some(Paid::Until(rfc3339(past).unwrap())));
    // A free trial pays for nothing yet, but is acknowledged.
    let mut v = purchase("SUBSCRIPTION_STATE_ACTIVE", &ALICE, later);
    v["lineItems"][0]["offerPhase"] = json!({"freeTrial": {}});
    let st = play_state(&p, &v, false, NOW).unwrap();
    assert_eq!((st.paid, st.ack.as_deref()), (Some(Paid::Free(NOW + 30 * 86400)), Some("cloud")));
    for s in ["SUBSCRIPTION_STATE_EXPIRED", "SUBSCRIPTION_STATE_ON_HOLD", "SUBSCRIPTION_STATE_PAUSED"] {
        let st = play_state(&p, &purchase(s, &ALICE, later), false, NOW).unwrap();
        assert_eq!((st.paid, st.ack), (Some(Paid::Ended(None)), None), "{s}");
    }
    assert_eq!(play_state(&p, &purchase("SUBSCRIPTION_STATE_PENDING", &ALICE, later), false, NOW).unwrap().paid, None);
    assert_eq!(play_state(&p, &purchase("SUBSCRIPTION_STATE_PENDING_PURCHASE_CANCELED", &ALICE, later), false, NOW).unwrap().paid, Some(Paid::Ended(None)));
    let mut v = purchase("SUBSCRIPTION_STATE_ACTIVE", &ALICE, later);
    v["acknowledgementState"] = json!("ACKNOWLEDGEMENT_STATE_ACKNOWLEDGED");
    v["linkedPurchaseToken"] = json!("old-token");
    let st = play_state(&p, &v, false, NOW).unwrap();
    assert_eq!((st.ack, st.linked.as_deref()), (None, Some("old-token")));
    v["testPurchase"] = json!({});
    assert_eq!(play_state(&p, &v, false, NOW).unwrap().paid, Some(Paid::Free(NOW + 30 * 86400)), "a license tester's pays for nothing");
    assert_eq!(play_state(&p, &v, true, NOW).unwrap().paid, Some(Paid::Until(NOW + 30 * 86400)));
    v["lineItems"][0]["productId"] = json!("lifetime");
    assert!(play_state(&p, &v, true, NOW).is_err());
    v = purchase("SUBSCRIPTION_STATE_ACTIVE", &ALICE, later);
    v["externalAccountIdentifiers"] = json!({});
    assert_eq!(play_state(&p, &v, false, NOW).unwrap().account, None);
}

#[test]
fn recording() {
    let mut db = db();
    let t = now();
    let trial = t + 10 * 86400;
    for a in [ALICE, BOB] {
        db.execute("INSERT INTO plans(account_id, name, quota, until) VALUES (?, 'trial', 1000, ?)", params![&a[..], trial]).unwrap();
    }
    let subs = |db: &Connection| -> Vec<(String, Vec<u8>, u64, bool)> {
        db.prepare("SELECT id, account_id, until, paid FROM store_subs ORDER BY id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().collect::<Result<_, _>>().unwrap()
    };
    // Only the app's own purchase ties a subscription: a notification first changes nothing.
    let end = t + 30 * 86400;
    assert_eq!(rec(&mut db, "apple", "1000", Some(&ALICE), false, Paid::Until(end)), Took::No);
    assert_eq!(plan(&db, &ALICE), ("trial".into(), Some(1000), Some(trial)));
    // A store's free trial ties it, so no Stripe checkout is offered while it runs, but adds no free time.
    assert_eq!(rec(&mut db, "apple", "1000", Some(&ALICE), true, Paid::Free(trial)), Took::Yes);
    assert_eq!(plan(&db, &ALICE), ("trial".into(), Some(1000), Some(trial)));
    assert_eq!(billed(&db, &Config::default(), &ALICE).unwrap(), (Some("apple".into()), Some("https://apps.apple.com/account/subscriptions".into()), true));
    // Paying turns the trial into `personal` with the server's quota, until the period ends plus the grace.
    assert_eq!(rec(&mut db, "apple", "1000", None, false, Paid::Until(end)), Took::Yes);
    assert_eq!(plan(&db, &ALICE), ("personal".into(), None, Some(end + BILLING_GRACE)));
    assert!(!billed(&db, &Config::default(), &ALICE).unwrap().2, "paid, so nothing to retry");
    // The store retrying a failed renewal holds Stripe's checkout back too.
    let retry = |db: &mut Connection, on: bool| {
        let tx = db.transaction().unwrap();
        set_retrying(&tx, "apple", "1000", on).unwrap();
        tx.commit().unwrap();
    };
    retry(&mut db, true);
    assert!(billed(&db, &Config::default(), &ALICE).unwrap().2);
    retry(&mut db, false);
    // An older notice never shortens it, and one signed before the last is ignored.
    assert_eq!(rec(&mut db, "apple", "1000", None, false, Paid::Until(end - 86400)), Took::Yes);
    assert_eq!(plan(&db, &ALICE).2, Some(end + BILLING_GRACE));
    assert_eq!(rec_at(&mut db, "apple", "1000", None, false, 1, Paid::Ended(None)), Took::Stale);
    assert_eq!(plan(&db, &ALICE).2, Some(end + BILLING_GRACE), "a stale refund");
    // It stays with alice while it pays for her, even when bob's app sends it.
    assert_eq!(rec(&mut db, "apple", "1000", Some(&BOB), true, Paid::Until(end + 86400)), Took::No);
    assert_eq!(plan(&db, &BOB), ("trial".into(), Some(1000), Some(trial)));
    // Neither an agent nor nobody gets one.
    assert_eq!(rec(&mut db, "play", "tok-agent", Some(&[0xc0; 16]), true, Paid::Until(end)), Took::No);
    assert_eq!(rec(&mut db, "play", "tok-none", None, true, Paid::Until(end)), Took::No);
    assert_eq!(subs(&db).len(), 1);
    // Refunding a period before the one paid for now leaves it.
    assert_eq!(rec(&mut db, "apple", "1000", None, false, Paid::Ended(Some(t - 20 * 86400))), Took::Yes);
    assert_eq!(plan(&db, &ALICE).2, Some(end + BILLING_GRACE));
    // Refunding the current one ends the plan now, though Stripe still pays for a day.
    db.execute("INSERT INTO billing(customer, account_id, until) VALUES ('cus_1', ?, ?)", params![&ALICE[..], t + 86400]).unwrap();
    assert_eq!(rec(&mut db, "apple", "1000", None, false, Paid::Ended(Some(end))), Took::Yes);
    assert_eq!(plan(&db, &ALICE).2, Some(t + 86400));
    // Stripe pays furthest now, and a refunded subscription retries nothing.
    assert_eq!(billed(&db, &Config { stripe_portal: Some("https://billing.stripe.com/p/login/x".into()), ..Default::default() }, &ALICE).unwrap(), (Some("stripe".into()), Some("https://billing.stripe.com/p/login/x".into()), false));
    db.execute("DELETE FROM billing", []).unwrap();
    assert_eq!(rec(&mut db, "apple", "1000", None, false, Paid::Ended(None)), Took::Yes);
    assert_eq!(plan(&db, &ALICE).2, Some(t + 86400), "ended once");
    // A refund reversed (signed later) pays again.
    assert_eq!(rec(&mut db, "apple", "1000", None, false, Paid::Until(end)), Took::Yes);
    assert_eq!(plan(&db, &ALICE).2, Some(end + BILLING_GRACE));
    // Once it pays for alice no more, bob can buy it anew (one Apple ID, a new account).
    db.execute("UPDATE store_subs SET until = ?", [t - 1]).unwrap();
    assert_eq!(rec(&mut db, "apple", "1000", Some(&BOB), true, Paid::Until(end + 86400)), Took::Yes);
    assert_eq!(plan(&db, &BOB), ("personal".into(), None, Some(end + 86400 + BILLING_GRACE)));
    assert_eq!(subs(&db), [("1000".into(), BOB.to_vec(), end + 86400 + BILLING_GRACE, true)]);
    // A purchase that never paid ends nothing: alice keeps her plan.
    db.execute("UPDATE plans SET until = ? WHERE account_id = ?", params![trial, &ALICE[..]]).unwrap();
    assert_eq!(rec(&mut db, "play", "tok-alice", Some(&ALICE), true, Paid::Ended(None)), Took::Yes);
    assert_eq!(plan(&db, &ALICE).2, Some(trial));
    // Nor does one whose plan lasts longer than it paid for (an admin's, say).
    assert_eq!(rec(&mut db, "play", "tok-alice", None, false, Paid::Until(t + 86400)), Took::Yes);
    db.execute("UPDATE plans SET until = ? WHERE account_id = ?", params![t + 400 * 86400, &ALICE[..]]).unwrap();
    assert_eq!(rec(&mut db, "play", "tok-alice", None, false, Paid::Ended(None)), Took::Yes);
    assert_eq!(plan(&db, &ALICE).2, Some(t + 400 * 86400));
    // A plan that never lapses stays that way.
    db.execute("UPDATE plans SET until = NULL WHERE account_id = ?", [&ALICE[..]]).unwrap();
    assert_eq!(rec(&mut db, "play", "tok-alice", None, false, Paid::Until(t + 86400)), Took::Yes);
    assert_eq!(plan(&db, &ALICE).2, None);
}

/// A transaction kept from before a refund pays for nobody again: not once the account
/// it was tied to is deleted and made anew (its id is the client's to pick), nor once the
/// subscription moved on to another account.
#[test]
fn kept_transactions() {
    let mut db = db();
    let t = now();
    let end = t + 365 * 86400;
    let erase = |db: &mut Connection| {
        let tx = db.transaction().unwrap();
        crate::erase_account(&tx, &Config::default(), &ALICE, "alice", &|_| false, false).unwrap();
        tx.commit().unwrap();
    };
    let remake = |db: &Connection| {
        db.execute("INSERT INTO accounts(id, username, kind, identity, auth_key, account_key, keyring, created) VALUES (?, 'alice', 'human', '', x'', x'', x'', 0)", [&ALICE[..]]).unwrap();
        db.execute("INSERT INTO plans(account_id, name, quota, until) VALUES (?, 'trial', 1000, ?)", params![&ALICE[..], t]).unwrap();
    };
    db.execute("INSERT INTO plans(account_id, name, quota, until) VALUES (?, 'trial', 1000, ?)", params![&ALICE[..], t]).unwrap();
    // Bought for a year (the JWS kept), then refunded.
    assert_eq!(rec_at(&mut db, "apple", "2000", Some(&ALICE), true, 10, Paid::Until(end)), Took::Yes);
    assert_eq!(rec_at(&mut db, "apple", "2000", None, false, 20, Paid::Ended(Some(end))), Took::Yes);
    erase(&mut db);
    remake(&db);
    for signed in [10, 20] {
        assert_eq!(rec_at(&mut db, "apple", "2000", Some(&ALICE), true, signed, Paid::Until(end)), Took::Stale);
    }
    assert_eq!(plan(&db, &ALICE).2, Some(t), "the kept transaction pays nothing");
    // Deleted before the refund came: the refund's notice, which ties nothing, still moves it on,
    // so a transaction signed after the last one the server took, but before the refund, pays nothing either.
    assert_eq!(rec_at(&mut db, "apple", "2000", Some(&ALICE), true, 30, Paid::Until(end)), Took::Yes);
    erase(&mut db);
    assert_eq!(rec_at(&mut db, "apple", "2000", Some(&ALICE), false, 50, Paid::Ended(Some(end))), Took::No);
    remake(&db);
    assert_eq!(rec_at(&mut db, "apple", "2000", Some(&ALICE), true, 40, Paid::Until(end)), Took::Stale);
    assert_eq!(plan(&db, &ALICE).2, Some(t));
    // Bought again since: that pays for the account made anew.
    assert_eq!(rec_at(&mut db, "apple", "2000", Some(&ALICE), true, 60, Paid::Until(end)), Took::Yes);
    assert_eq!(plan(&db, &ALICE).2, Some(end + BILLING_GRACE));
    // Refunded, then bought for bob, whom it moves to: alice's transaction from before her refund stays refunded.
    assert_eq!(rec_at(&mut db, "apple", "2000", None, false, 70, Paid::Ended(Some(end))), Took::Yes);
    db.execute("UPDATE store_subs SET until = ?", [t - 1]).unwrap();
    assert_eq!(rec_at(&mut db, "apple", "2000", Some(&BOB), true, 80, Paid::Until(end)), Took::Yes);
    assert_eq!(rec_at(&mut db, "apple", "2000", None, false, 90, Paid::Ended(Some(end))), Took::Yes);
    assert_eq!(rec_at(&mut db, "apple", "2000", Some(&ALICE), true, 60, Paid::Until(end)), Took::Stale);
    assert!(plan(&db, &ALICE).2.unwrap() <= now());
    // Refunded before any app sent it (bought with the vault locked, say): the refund's notice is
    // kept, so the transaction from before it pays for nobody when it's sent later.
    assert_eq!(rec_at(&mut db, "apple", "3000", Some(&BOB), false, 10, Paid::Ended(Some(end))), Took::No);
    assert_eq!(rec_at(&mut db, "apple", "3000", Some(&BOB), true, 5, Paid::Until(end)), Took::Stale);
    // A refund of an earlier period, before the app sent the one paid for now, leaves that to tie.
    assert_eq!(rec_at(&mut db, "apple", "3500", Some(&BOB), false, 10, Paid::Ended(Some(t - 30 * 86400))), Took::No);
    assert_eq!(rec_at(&mut db, "apple", "3500", Some(&BOB), true, 5, Paid::Until(end)), Took::Yes);
    // But a new purchase's notice coming before the app's own transaction (signed earlier) leaves it
    // to tie, after an account deletion too.
    assert_eq!(rec_at(&mut db, "apple", "4000", Some(&BOB), false, 20, Paid::Until(end)), Took::No);
    assert_eq!(rec_at(&mut db, "apple", "4000", Some(&BOB), true, 15, Paid::Until(end)), Took::Yes);
    db.execute("INSERT INTO store_gone(store, id, signed) VALUES('apple', '5000', 10)", []).unwrap();
    assert_eq!(rec_at(&mut db, "apple", "5000", Some(&BOB), false, 30, Paid::Until(end)), Took::No);
    assert_eq!(rec_at(&mut db, "apple", "5000", Some(&BOB), true, 25, Paid::Until(end)), Took::Yes);
    // While it still pays for bob, alice's is refused as before (409), not just ignored.
    assert_eq!(rec_at(&mut db, "apple", "2000", Some(&BOB), true, 100, Paid::Until(end)), Took::Yes);
    assert_eq!(rec_at(&mut db, "apple", "2000", Some(&ALICE), true, 60, Paid::Until(end)), Took::No);
}

/// A stand-in for Google's OAuth and Play Developer APIs: purchases by token, and every request it got.
fn google(purchases: Vec<(&'static str, Value)>) -> (String, mpsc::Receiver<String>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let api = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for mut conn in listener.incoming().flatten() {
            let (mut head, mut r) = (String::new(), std::io::BufReader::new(&conn));
            while r.read_line(&mut head).unwrap_or(0) > 2 && !head.ends_with("\r\n\r\n") {}
            let len = head.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok()).unwrap_or(0);
            let mut body = vec![0; len];
            let _ = r.read_exact(&mut body);
            head += &String::from_utf8_lossy(&body);
            let authed = head.contains("authorization: Bearer at-1");
            let (status, body) = if head.starts_with("POST /token ") {
                assert!(head.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion=ey"), "{head}");
                ("200 OK", json!({"access_token": "at-1", "expires_in": 3599, "token_type": "Bearer"}).to_string())
            } else if !authed {
                ("401 Unauthorized", "{}".into())
            } else if head.contains(":acknowledge ") {
                ("200 OK", "{}".into())
            } else if let Some(p) = purchases.iter().find(|(t, _)| head.starts_with(&format!("GET /androidpublisher/v3/applications/com.borodutch.plaintext/purchases/subscriptionsv2/tokens/{t} "))) {
                ("200 OK", p.1.to_string())
            } else {
                ("404 Not Found", json!({"error": {"code": 404}}).to_string())
            };
            let _ = tx.send(head);
            let _ = write!(conn, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (api, rx)
}

#[test]
fn play_purchases() {
    let next_month = "2027-01-04T00:00:00Z";
    let mut upgraded = purchase("SUBSCRIPTION_STATE_ACTIVE", &ALICE, "2027-12-04T00:00:00Z");
    upgraded["linkedPurchaseToken"] = json!("tok-alice");
    let mut pending = purchase("SUBSCRIPTION_STATE_PENDING", &ALICE, next_month);
    pending["linkedPurchaseToken"] = json!("tok-alice-2");
    let (api, calls) = google(vec![
        ("tok-alice", purchase("SUBSCRIPTION_STATE_ACTIVE", &ALICE, next_month)),
        ("tok-alice-2", upgraded),
        ("tok-revoked", purchase("SUBSCRIPTION_STATE_EXPIRED", &ALICE, next_month)),
        ("tok-bob", purchase("SUBSCRIPTION_STATE_ACTIVE", &BOB, next_month)),
        ("tok-bob-2", purchase("SUBSCRIPTION_STATE_ACTIVE", &ALICE, next_month)),
        ("tok-pending", pending),
    ]);
    let cfg = Config { play: Some(play_cfg(Some(api.clone()))), play_api: Some(api), ..Default::default() };
    let db = Mutex::new(db());
    lock(&db).execute("INSERT INTO plans(account_id, name, quota, until) VALUES (?, 'trial', 1000, ?)", params![&ALICE[..], now() + 86400]).unwrap();
    // Bob can't take alice's purchase.
    assert_eq!(play_refresh(&cfg, &db, "tok-alice", Some(&BOB)).unwrap_err().0, StatusCode::FORBIDDEN);
    assert_eq!(play_refresh(&cfg, &db, "tok-unknown", Some(&ALICE)).unwrap_err().0, BAD);
    assert_eq!(play_refresh(&cfg, &db, "../tok", Some(&ALICE)).unwrap_err().0, BAD);
    let end = rfc3339(next_month).unwrap() + BILLING_GRACE;
    play_refresh(&cfg, &db, "tok-alice", Some(&ALICE)).unwrap();
    assert_eq!(plan(&lock(&db), &ALICE), ("personal".into(), None, Some(end)));
    let seen: Vec<String> = calls.try_iter().collect();
    // Signed in once (the token is reused), and the purchase was acknowledged.
    assert_eq!(seen.iter().filter(|c| c.starts_with("POST /token ")).count(), 1, "{seen:?}");
    assert!(seen.iter().any(|c| c.starts_with("POST /androidpublisher/v3/applications/com.borodutch.plaintext/purchases/subscriptions/cloud/tokens/tok-alice:acknowledge ")));
    // An upgrade's notification may come before its app sends it: it stays with the account the purchase it replaces paid for.
    play_refresh(&cfg, &db, "tok-alice-2", None).unwrap();
    let year = rfc3339("2027-12-04T00:00:00Z").unwrap() + BILLING_GRACE;
    assert_eq!(plan(&lock(&db), &ALICE).2, Some(year));
    let subs: Vec<(String, u64)> = lock(&db).prepare("SELECT id, until FROM store_subs ORDER BY id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<Result<_, _>>().unwrap();
    assert_eq!(subs, [("tok-alice".into(), 0), ("tok-alice-2".into(), year)]);
    // An expired purchase that never paid here ends nothing.
    play_refresh(&cfg, &db, "tok-revoked", None).unwrap();
    assert_eq!(plan(&lock(&db), &ALICE).2, Some(year));
    // A notification for a purchase its app hasn't sent yet ties nothing, and isn't acknowledged (Play refunds it unless the app sends it).
    let _ = calls.try_iter().count();
    play_refresh(&cfg, &db, "tok-bob", None).unwrap();
    assert!(calls.try_iter().all(|c| !c.contains(":acknowledge")));
    assert_eq!(lock(&db).query_row("SELECT COUNT(*) FROM store_subs WHERE id = 'tok-bob'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    // Once the app sent it (tied, as a pending one is), its notification records and acknowledges it.
    lock(&db).execute("INSERT INTO store_subs(store, id, account_id) VALUES ('play', 'tok-bob', ?)", [&BOB[..]]).unwrap();
    play_refresh(&cfg, &db, "tok-bob", None).unwrap();
    assert!(calls.try_iter().any(|c| c.contains("tok-bob:acknowledge")));
    // A pending payment the app sends is tied, paying for nothing yet, and the purchase it replaces still pays.
    play_refresh(&cfg, &db, "tok-pending", None).unwrap();
    assert_eq!(lock(&db).query_row("SELECT COUNT(*) FROM store_subs WHERE id = 'tok-pending'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    play_refresh(&cfg, &db, "tok-pending", Some(&ALICE)).unwrap();
    let row: (u64, bool) = lock(&db).query_row("SELECT until, paid FROM store_subs WHERE id = 'tok-pending'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert!(!row.1 && row.0 > now() && row.0 <= now() + PENDING_HOLD, "{row:?}");
    // It pays for nothing yet, but holds back other sales for a few days: billed by Play, which may yet charge.
    lock(&db).execute("UPDATE store_subs SET account_id = ? WHERE id = 'tok-pending'", [&BOB[..]]).unwrap();
    lock(&db).execute("DELETE FROM store_subs WHERE id = 'tok-bob'", []).unwrap();
    assert_eq!(billed(&lock(&db), &cfg, &BOB).unwrap().0, Some("play".into()));
    assert!(billed(&lock(&db), &cfg, &BOB).unwrap().2);
    // One abandoned after that bills nothing: an account with only that is billed nowhere, and offered Stripe's checkout.
    lock(&db).execute("UPDATE store_subs SET until = 0 WHERE id = 'tok-pending'", []).unwrap();
    assert_eq!(billed(&lock(&db), &cfg, &BOB).unwrap(), (None, None, false));
    assert_eq!(lock(&db).query_row("SELECT until FROM store_subs WHERE id = 'tok-alice-2'", [], |r| r.get::<_, u64>(0)).unwrap(), year);
    // A purchase paying for alice already can't be tied to bob too.
    play_refresh(&cfg, &db, "tok-bob-2", Some(&ALICE)).unwrap();
    lock(&db).execute("UPDATE store_subs SET account_id = ? WHERE id = 'tok-bob-2'", [&BOB[..]]).unwrap();
    assert_eq!(play_refresh(&cfg, &db, "tok-bob-2", Some(&ALICE)).unwrap_err().0, StatusCode::CONFLICT);
}

#[test]
fn bad_service_account() {
    for sa in ["", "{}", r#"{"client_email":"a@b","private_key":"-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n"}"#] {
        assert!(Play::new("p".into(), vec![], sa, None).is_err(), "{sa}");
    }
}

/// A store payment ends the account's Stripe subscription, once: a lapsed one
/// Stripe still retries mustn't charge again for time the store sold. A free one
/// (a store trial, a test purchase) doesn't, nor does another account's.
#[test]
fn store_payment_replaces_stripe() {
    let mut db = db();
    let t = now();
    db.execute("INSERT INTO billing(customer, account_id, subscription, until) VALUES ('cus_a', ?, 'sub_a', 0), ('cus_b', ?, 'sub_b', 0)", params![&ALICE[..], &BOB[..]]).unwrap();
    let replaced = |db: &mut Connection, id: &str| {
        let tx = db.transaction().unwrap();
        let r = stripe_replaced(&tx, "apple", id).unwrap();
        tx.commit().unwrap();
        r
    };
    assert_eq!(rec(&mut db, "apple", "free", Some(&ALICE), true, Paid::Free(t + 86400)), Took::Yes);
    assert!(replaced(&mut db, "free").is_empty());
    assert_eq!(rec(&mut db, "apple", "paid", Some(&ALICE), true, Paid::Until(t + 86400)), Took::Yes);
    assert_eq!(replaced(&mut db, "paid"), vec![("cus_a".to_owned(), Some("sub_a".to_owned()))]);
    // Kept until Stripe has cancelled it, so a failed cancel is tried again; then forgotten.
    assert_eq!(replaced(&mut db, "paid").len(), 1, "tried again");
    let db = Mutex::new(db);
    stripe_forget(&db, vec![("cus_a".into(), "sub_a".into())]);
    let mut db = db.into_inner().unwrap();
    assert!(replaced(&mut db, "paid").is_empty(), "cancelled once");
    let bob: Option<String> = db.query_row("SELECT subscription FROM billing WHERE customer = 'cus_b'", [], |r| r.get(0)).unwrap();
    assert_eq!(bob.as_deref(), Some("sub_b"));
}

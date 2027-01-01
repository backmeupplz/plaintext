//! The browser extension's side of Plaintext: one signed-in account, synced
//! with `plaintext-client`'s own `Session` (the same verification, rollback
//! guards, keyring merge and problems as the CLI and apps), over `fetch`.
//!
//! JavaScript does the requests and storage; Rust does every key, seal,
//! signature and sync decision. The plain functions take any `AsyncTransport`,
//! so they're tested natively against a real server; the `Account` export wraps
//! them for JavaScript.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use base64::{Engine, engine::general_purpose::STANDARD};
use plaintext_client::plaintext_core::api::{Contents, Hex, Policy, Role, manage_page, stripe_page};
use plaintext_client::plaintext_core::crypto::{self, SecretKey};
use plaintext_client::plaintext_core::generated::History;
use plaintext_client::plaintext_core::item::Item;
use plaintext_client::plaintext_core::{self as core, Account as Keys, Vault};
use plaintext_client::{AsyncTransport, Error, Pending, Problem, Session, SignIn, import, now, now_ms, ssh};
use plaintext_client::organize::At;
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;
use zeroize::Zeroizing;

// ---------- Plain functions (tested natively) ----------

/// Sign in with the password and Secret Key, giving the Secret Key sealed under
/// the password, which is all the extension keeps between unlocks. An account
/// that needs a security key comes back `Pending` (DESIGN "Signing in with a
/// security key"), unless `trust` (this browser's token) spares it.
pub async fn add<T: AsyncTransport>(t: T, password: &str, secret_key: &str, device: &str, trust: Option<&str>) -> Result<(SignIn<T>, Vec<u8>), Error> {
    let sk = SecretKey::parse(secret_key)?;
    let s = Session::sign_in_async(t, &crypto::derive(password, &sk), device, trust).await?;
    Ok((s, crypto::seal_secret_key(password, &sk)))
}

/// Unlock with just the password. `Tampered` means it didn't match; a 401
/// means it opened the Secret Key but was changed on another device since.
pub async fn unlock<T: AsyncTransport>(t: T, password: &str, sealed_secret_key: &[u8], device: &str, trust: Option<&str>) -> Result<SignIn<T>, Error> {
    let sk = crypto::open_secret_key(password, sealed_secret_key)?;
    Session::sign_in_async(t, &crypto::derive(password, &sk), device, trust).await
}

/// What the extension asks the security key itself, through WebAuthn: the RP ID
/// (this server's host as typed, never the server's word), the challenge, and
/// only the credentials made for that RP ID, ids in base64.
pub fn key_request<T: AsyncTransport>(p: &Pending<T>) -> Value {
    let rp = p.rp_id();
    let allow: Vec<_> = p.needed.keys.iter().filter(|k| k.rp_id == rp).map(|k| &k.id).collect();
    json!({ "rpId": rp, "challenge": p.needed.challenge, "allow": allow })
}

/// What `storage.session` holds while unlocked, so the background can pick the
/// session up again after the browser suspends it. Never written to disk.
pub fn session_state<T: AsyncTransport>(s: &Session<T>) -> Value {
    json!({ "token": s.token, "account_id": hex::encode(s.account.id), "account_key": hex::encode(&s.account.account_key[..]) })
}

fn stored(state: &Value) -> Result<(String, Keys), Error> {
    let bad = || Error::Refused("the stored session is damaged; unlock again".into());
    let field = |k: &str| state[k].as_str().ok_or_else(bad);
    let id: [u8; 16] = hex::decode(field("account_id")?).ok().and_then(|v| v.try_into().ok()).ok_or_else(bad)?;
    let key: [u8; 32] = hex::decode(field("account_key")?).ok().and_then(|v| v.try_into().ok()).ok_or_else(bad)?;
    Ok((field("token")?.into(), Keys { id, account_key: Zeroizing::new(key) }))
}

/// A security key's copy of a session (DESIGN "Security keys"): its Account Key
/// and token, sealed under HKDF of the key's PRF output for credential `cred`.
pub fn seal_for_key(state: &Value, output: &[u8], cred: &[u8]) -> Result<Vec<u8>, Error> {
    let (token, keys) = stored(state)?;
    let output: &[u8; 32] = output.try_into().map_err(|_| Error::Refused("the security key's secret has the wrong length".into()))?;
    Ok(crypto::seal_for_security_key(output, &keys.id, cred, &keys.account_key, &token))
}

/// The session state a security key's copy holds. `Tampered`: another key's
/// output, or a copy that isn't this account's.
pub fn open_for_key(account_id: &str, output: &[u8], cred: &[u8], sealed: &[u8]) -> Result<Value, Error> {
    let id: [u8; 16] = hex::decode(account_id).ok().and_then(|v| v.try_into().ok()).ok_or(core::Error::Tampered)?;
    let output: &[u8; 32] = output.try_into().map_err(|_| core::Error::Tampered)?;
    let (key, token) = crypto::open_for_security_key(output, &id, cred, sealed)?;
    Ok(json!({ "token": &*token, "account_id": account_id, "account_key": hex::encode(&key[..]) }))
}

/// *Unlock with a PIN* (DESIGN "Unlocking with a PIN"): the open accounts' sessions (`session_state`, by the
/// extension's name for the account) sealed under `pin`, for `storage.session`, and `pin` sealed under each account's
/// key, which may be kept on disk to seal them again (`pin_arm`).
pub fn pin_set(pin: &str, sessions: &BTreeMap<String, String>) -> Result<Value, Error> {
    if let Some(why) = core::pin::refused(pin) {
        return Err(Error::Refused(why.into()));
    }
    let kept = sessions
        .iter()
        .map(|(k, state)| {
            let (_, a) = stored(&serde_json::from_str(state).unwrap_or_default())?;
            Ok((k, STANDARD.encode(core::pin::keep(&a.id, &a.account_key, pin))))
        })
        .collect::<Result<BTreeMap<_, _>, Error>>()?;
    let raw = Zeroizing::new(serde_json::to_vec(sessions).expect("plain data"));
    Ok(json!({ "kept": kept, "sealed": STANDARD.encode(core::pin::seal(pin, &raw)) }))
}

/// `pin_set` with the PIN one of the open accounts keeps (`kept`), or None when none of them opens its copy.
pub fn pin_arm(kept: &BTreeMap<String, String>, sessions: &BTreeMap<String, String>) -> Result<Option<Value>, Error> {
    let pin = sessions.iter().find_map(|(k, state)| {
        let (_, a) = stored(&serde_json::from_str(state).ok()?).ok()?;
        core::pin::kept(&a.id, &a.account_key, &STANDARD.decode(kept.get(k)?).ok()?)
    });
    pin.map(|pin| pin_set(&pin, sessions)).transpose()
}

/// The sessions `pin_set` sealed, as the JSON it was given. `Tampered`: the wrong PIN.
pub fn pin_open(pin: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    Ok(core::pin::open(pin, sealed)?)
}

pub async fn resume<T: AsyncTransport>(t: T, state: &Value) -> Result<Session<T>, Error> {
    let (token, keys) = stored(state)?;
    Session::resume_async(t, token, keys).await
}

/// Pick the session up with no network, from `session_state` and this
/// device's `local_state`; the next sync checks it with the server.
pub fn restore<T: AsyncTransport>(t: T, state: &Value, local: &Value) -> Result<Session<T>, Error> {
    let (token, keys) = stored(state)?;
    let keyring = local["keyring"].as_str().and_then(|b| STANDARD.decode(b).ok()).ok_or(Error::NotFound("this device's copy".into()))?;
    let mut s = Session::restore(t, token, keys, &keyring)?;
    load_vaults(&mut s, local);
    Ok(s)
}

/// This device's own copies, sealed with the Account Key, as `cli/src/state.rs`
/// keeps them: every vault (hidden ones too) for the rollback guard, and the
/// keyring so a server can't erase pins. `storage.local` holds this.
pub fn local_state<T: AsyncTransport>(s: &Session<T>) -> Value {
    let vaults: BTreeMap<String, String> = s.vaults.iter().chain(&s.hidden).map(|(id, v)| (id.to_string(), STANDARD.encode(v.snapshot(&s.account)))).collect();
    let hidden: Vec<String> = s.hidden.keys().map(|id| id.to_string()).collect();
    json!({ "keyring": STANDARD.encode(s.keyring_snapshot()), "vaults": vaults, "hidden": hidden })
}

/// Load `local_state` after signing in, before the first sync. Copies that
/// don't open (another account's, damaged) are skipped.
pub async fn load_local<T: AsyncTransport>(s: &mut Session<T>, state: &Value) -> Result<(), Error> {
    load_vaults(s, state);
    match state["keyring"].as_str().map(|b| STANDARD.decode(b)) {
        Some(Ok(blob)) => s.merge_local_keyring_async(&blob).await,
        _ => Ok(()),
    }
}

fn load_vaults<T: AsyncTransport>(s: &mut Session<T>, state: &Value) {
    for (id, blob) in state["vaults"].as_object().into_iter().flatten() {
        if let (Ok(id), Some(Ok(blob))) = (id.parse::<Hex>(), blob.as_str().map(|b| STANDARD.decode(b)))
            && let Ok(v) = Vault::restore(&s.account, id, &blob)
        {
            // Vaults the server had stopped listing stay out of sight (and keep their guard).
            let hidden = state["hidden"].as_array().is_some_and(|h| h.iter().any(|x| x.as_str() == Some(&id.to_string())));
            if hidden { s.hidden.insert(id, v) } else { s.vaults.insert(id, v) };
        }
    }
}

fn generated(keys: &Keys, sealed: Option<&str>, now: u64) -> (History, bool) {
    // A copy that doesn't open is lost already: the next value used starts afresh.
    sealed.and_then(|b| STANDARD.decode(b).ok()).and_then(|b| History::open(keys, &b, now).ok()).unwrap_or_default()
}

/// Note that a generated `value` was used, for the page or website `site`: the history to keep in place of `sealed`.
pub fn generated_add(keys: &Keys, sealed: Option<&str>, now: u64, value: &str, username: bool, site: &str) -> Option<String> {
    let (mut h, _) = generated(keys, sealed, now);
    h.add(now, value, username, site).then(|| STANDARD.encode(h.seal(keys)))
}

/// `{list: [{at, value, username, site}], sealed}`, latest first. `sealed`: the copy to keep now that something in it was
/// too old, "" for none at all, or null when it stays as it is.
pub fn generated_list(keys: &Keys, sealed: &str, now: u64) -> Value {
    let (h, went) = generated(keys, Some(sealed), now);
    let list: Vec<_> = h.0.iter().map(|g| json!({ "at": g.at, "value": g.value, "username": g.username, "site": g.site })).collect();
    let keep = went.then(|| if h.0.is_empty() { String::new() } else { STANDARD.encode(h.seal(keys)) });
    json!({ "list": list, "sealed": keep })
}

/// The usernames and email addresses in the person's Identity items, `[{value, title}]` (`core::generated::own_names`).
pub fn own_names<T: AsyncTransport>(s: &Session<T>) -> Value {
    let names = core::generated::own_names(s.items(None, false).filter(|(v, ..)| s.trusted_vault(v)).map(|(.., it)| it));
    names.into_iter().map(|(value, title)| json!({ "value": value, "title": title })).collect()
}

/// The built-in logo an item's tile shows (`plaintext_client::brands`, UI.md "Icons"), or "".
pub fn brand(it: &Item) -> &'static str {
    plaintext_client::brands::brand_of(it).map_or("", |b| b.slug.as_str())
}

/// How `slug`'s tile is drawn, in light mode and dark (`Brand::tile`), with `#rrggbb` colors: `{slug, title, w, h,
/// path, layers: [{color, path}], light: {fill, glyph, border}, dark}`. None for a slug no brand has.
pub fn brand_tile(slug: &str) -> Option<Value> {
    let b = plaintext_client::brands::brand(slug)?;
    let hex = |c: u32| format!("#{c:06x}");
    let mode = |dark| {
        let t = b.tile(dark);
        json!({ "fill": hex(t.fill), "glyph": hex(t.glyph), "border": t.border.map(hex) })
    };
    let layers: Vec<Value> = b.layers.iter().map(|l| json!({ "color": format!("#{}", l.color.to_lowercase()), "path": l.path })).collect();
    Some(json!({ "slug": b.slug, "title": b.title, "w": b.w, "h": b.h, "path": b.path, "layers": layers, "light": mode(false), "dark": mode(true) }))
}

pub(crate) fn writable<T: AsyncTransport>(s: &Session<T>, v: &Vault) -> bool {
    v.role(s.username(), now()).is_some_and(|r| r >= Role::Writer)
}

/// The popup's list: no secrets (of a card, its network and last four digits), the page's logins first, then favorites, then
/// by title. `query` filters as the apps' search does.
pub fn list<T: AsyncTransport>(s: &Session<T>, page: Option<&str>, query: &str) -> Vec<Value> {
    let mut out: Vec<(bool, &Item, Value)> = Vec::new();
    let query = core::link::Query::new(query);
    for (vid, v) in &s.vaults {
        let writable = writable(s, v);
        for (iid, it) in v.items() {
            if it.archived || !query.finds(vid, iid, it) {
                continue;
            }
            let here = page.is_some_and(|p| it.matches_page(p));
            let row = json!({
                "vault": vid.to_string(), "id": iid.to_string(), "vault_name": v.meta.name, "kind": it.kind,
                "subtitle": matches!(it.kind.as_str(), "card" | "identity").then(|| it.subtitle()),
                "title": it.title, "username": it.username, "url": it.urls.first(), "favorite": it.favorite, "brand": brand(it),
                "here": here, "has_password": !it.password.is_empty(), "has_totp": !it.totp.is_empty(), "sign_in": core::signin::provider(it), "writable": writable,
                "passkeys": page.map(|p| crate::passkeys::on(it, p)).unwrap_or_default(),
            });
            out.push((here, it, row));
        }
    }
    out.sort_by_cached_key(|(here, it, _)| (!here, !it.favorite, it.title.to_lowercase()));
    out.into_iter().map(|(_, _, v)| v).collect()
}

pub(crate) fn find<'a, T: AsyncTransport>(s: &'a Session<T>, vault: &str, id: &str) -> Result<(Hex, Hex, &'a Item), Error> {
    let nf = || Error::NotFound("item".into());
    let (vid, iid): (Hex, Hex) = (vault.parse().map_err(|_| nf())?, id.parse().map_err(|_| nf())?);
    let it = s.vaults.get(&vid).and_then(|v| v.get(&iid)).ok_or_else(nf)?;
    Ok((vid, iid, it))
}

/// The username and password to fill into `page`, only if the item is saved
/// for that site (or that subdomain). The caller has already checked the page
/// is the tab's top frame.
pub fn fill<T: AsyncTransport>(s: &Session<T>, vault: &str, id: &str, page: &str) -> Result<Value, Error> {
    let (_, _, it) = find(s, vault, id)?;
    if !it.matches_page(page) {
        return Err(Error::Refused(format!("{} isn't saved for this site", it.title)));
    }
    Ok(json!({ "username": it.username, "password": it.password }))
}

/// An item as the pages show and edit it (`core::signin::tidy`).
fn shown(mut it: Item) -> Value {
    core::signin::tidy(&mut it.sections);
    serde_json::to_value(it).expect("serializable")
}

/// A whole item, for the item view and copy buttons in the extension's own pages.
pub fn item<T: AsyncTransport>(s: &Session<T>, vault: &str, id: &str) -> Result<Value, Error> {
    let (_, _, it) = find(s, vault, id)?;
    Ok(shown(it.clone()))
}

/// `Session::save_offer`.
pub fn save_offer<T: AsyncTransport>(s: &Session<T>, page: &str, username: &str, password: &str) -> &'static str {
    s.save_offer(page, username, password)
}

/// `Session::save_target`.
pub fn save_target<T: AsyncTransport>(s: &Session<T>, page: &str, username: &str) -> Option<String> {
    s.save_target(page, username)
}

/// `Session::save_vault`.
pub fn save_vault<T: AsyncTransport>(s: &Session<T>, page: &str, username: &str) -> Option<String> {
    s.save_vault(page, username)
}

/// Save a login submitted on `page` (`Session::login_to_save`).
pub async fn save_login<T: AsyncTransport>(s: &mut Session<T>, page: &str, username: &str, password: &str) -> Result<Value, Error> {
    let (vid, iid, item, _) = s.login_to_save(page, username, password)?;
    s.put_item_async(&vid, iid, item).await?;
    Ok(json!({ "vault": vid.to_string(), "id": iid.to_string() }))
}

/// Offer a login only on its URLs' subdomains (or again on their whole site).
pub async fn set_exact_host<T: AsyncTransport>(s: &mut Session<T>, vault: &str, id: &str, exact: bool) -> Result<(), Error> {
    let (vid, iid, it) = find(s, vault, id)?;
    if !writable(s, &s.vaults[&vid]) {
        return Err(Error::Refused("you can only view this vault, so this login can't be changed".into()));
    }
    let mut it = it.clone();
    let next = Item { exact_host: exact, ..it.clone() };
    it.edit(next, now_ms());
    s.put_item_async(&vid, iid, it).await
}

/// Pull, verify, merge and push every vault, giving the problems the user
/// should see. As in the CLI, a vault that couldn't push (out of storage, or
/// another device got there first) is a warning, not a failed sync: its change
/// stays on this device and goes at the next sync, and the rest still count.
/// A problem's `leave` names the vault it offers to leave with `leave`, never one of your own;
/// its `unsent` names the vault whose changes it says can't be sent (you may
/// only read it now, or it isn't shared with you any more), for
/// `unsent_changes` and `discard_changes`.
pub async fn sync<T: AsyncTransport>(s: &mut Session<T>) -> Result<Vec<Problem>, Error> {
    let r = s.sync_async().await;
    let mut problems = s.problems.clone();
    match r {
        Ok(()) => {}
        // A lapsed plan's 507 (DESIGN "Plans") waits for a renewal, not for room. Only
        // another account's comes here: this account's own is already one of `s.problems`.
        Err(Error::Server(507, msg)) if msg.contains("plan") => problems.push(format!("A change is kept on this device: {msg}").into()),
        Err(Error::Server(507, msg)) => problems.push(format!("A change is kept on this device until there's room: {msg}").into()),
        Err(Error::Server(413, msg)) => problems.push(format!("A change is kept on this device, but it's too big to send: {msg}").into()),
        Err(Error::Server(409, msg)) => problems.push(format!("A change is kept on this device and sent at the next sync: {msg}").into()),
        Err(e) => return Err(e),
    }
    Ok(problems)
}

/// The account's plan as of the last sync (DESIGN "Plans"), `{name, until, lapsed, checkout}`,
/// or null on servers without plans and for accounts that have none, which show nothing about
/// plans. `until` is seconds since 1970 or null (never ends); `lapsed`: read-only until it's
/// renewed, by the server's clock. `checkout` is where to pay, naming the account, only when
/// it's a Stripe page (`stripe_page`), since any server can send one and the app names its host.
/// `billed` says where its subscription was bought ("stripe", "play" or "apple", or null), and
/// `manage` where to manage it, only when it's Stripe's portal or a store's page (`manage_page`).
pub fn plan<T: AsyncTransport>(s: &Session<T>) -> Value {
    json!(s.plan.as_ref().map(|p| json!({
        "name": core::api::safe_text(&p.name, 40, false), "until": p.until, "lapsed": s.lapsed,
        "checkout": s.checkout.as_deref().filter(|u| stripe_page(u)),
        "billed": s.billed, "manage": s.manage.as_deref().filter(|u| manage_page(u)),
    })))
}

fn vault_id(vault: &str) -> Result<Hex, Error> {
    vault.parse().map_err(|_| Error::NotFound("vault".into()))
}

/// This device's changes to a vault that haven't reached the server, to show
/// before `discard_changes` drops them: `{name, unlisted, changed: [title],
/// deleted, renamed}`. `unlisted`: it isn't shared with you any more, so this
/// device has the only copy and the popup can't show its items.
pub fn unsent_changes<T: AsyncTransport>(s: &Session<T>, vault: &str) -> Result<Value, Error> {
    let (v, unlisted) = s.unsendable_changes(&vault_id(vault)?)?;
    let name = if v.meta.name.is_empty() { vault } else { &v.meta.name };
    let changed: Vec<&str> = v.changed().map(|(_, i)| if i.title.is_empty() { "(untitled)" } else { &i.title }).collect();
    Ok(json!({ "name": name, "unlisted": unlisted, "changed": changed, "deleted": v.deleted(), "renamed": v.meta_changed() }))
}

/// Drop them (the vault is downloaded again) and the sync problem about them. Returns how many.
pub async fn discard_changes<T: AsyncTransport>(s: &mut Session<T>, vault: &str) -> Result<usize, Error> {
    // Only if the server still says they can't be sent.
    s.discard_unsendable_async(&vault_id(vault)?).await
}

/// What leaving a vault would do, to say before it happens (`plaintext_client::LeaveCheck`).
pub async fn leave_check<T: AsyncTransport>(s: &Session<T>, vault: &str) -> Result<Value, Error> {
    Ok(json!(s.leave_check_async(&vault_id(vault)?).await?))
}

/// Stop using a vault, with your agents, also one this device can't open (by
/// the id a sync problem gave). It's deleted if nobody else uses it.
pub async fn leave<T: AsyncTransport>(s: &mut Session<T>, vault: &str) -> Result<(), Error> {
    let id = vault_id(vault)?;
    s.leave_vault_async(&id).await
}

// ---------- The web app (web/; DESIGN "The web app") ----------

/// What signing up hands back: the Secret Key always, once the account exists,
/// even if signing in right after failed (`session` is then that error and
/// `warning` says so); also when Plaintext couldn't confirm who sent the invite.
pub struct Signup<T: AsyncTransport> {
    pub secret_key: String,
    pub session: Result<Session<T>, Error>,
    pub warning: Option<String>,
}

/// Make an account (`invite`: an invite code, or the server's setup code for the
/// first account), sign in and sync, as the apps do. `t` makes a transport: a
/// failed sign-in right after signup is tried once more.
pub async fn signup<T: AsyncTransport>(t: impl Fn() -> T, username: &str, password: &str, invite: Option<&str>, device: &str) -> Result<Signup<T>, Error> {
    let invite = invite.map(str::trim).filter(|c| !c.is_empty());
    let (sk, s) = Session::signup_async(t(), username.trim(), password, invite, device).await?;
    let secret_key = sk.encode();
    let mut s = match s {
        Ok(s) => s,
        Err(_) => match Session::login_async(t(), &crypto::derive(password, &sk), device).await {
            Ok(s) => s,
            Err(e) => {
                let mut warning = format!("Your account was created, but signing in failed ({e}). Save your Emergency Kit, then sign in with your password.");
                if invite.is_some_and(|c| c.contains('.')) {
                    warning.push_str(" Plaintext couldn't confirm who invited you either: compare fingerprints with them in person before you share anything.");
                }
                return Ok(Signup { secret_key, session: Err(e), warning: Some(warning) });
            }
        },
    };
    // Checked after the account exists, so a mismatch never costs the Secret Key.
    let warning = match invite.filter(|c| c.contains('.')) {
        Some(c) => s.trust_inviter_async(c).await.err().map(|e| {
            format!("Plaintext couldn't confirm who invited you ({e}). Someone may be listening in: compare fingerprints in person before you share anything with them.")
        }),
        None => None,
    };
    let _ = s.sync_async().await;
    Ok(Signup { secret_key, session: Ok(s), warning })
}

/// A code this browser shows for a signed-in phone to scan (DESIGN "Signing in by
/// showing a code"): its mailbox on `server`, the address `t` reaches.
pub async fn start_pairing<T: AsyncTransport>(t: T, server: &str, device: &str) -> Result<plaintext_client::Pairing<T>, Error> {
    plaintext_client::Pairing::start_async(t, server, device).await.map_err(|e| match e {
        Error::Server(404 | 405, _) => Error::Refused("This server can't show a sign-in code yet: its operator needs to update it.".into()),
        e => e,
    })
}

/// Waits about 20 seconds for a signed-in device to answer: `{server, username,
/// secret_key}` (then ask for the password), or `None` to wait again.
pub async fn wait_pairing<T: AsyncTransport>(p: &plaintext_client::Pairing<T>) -> Result<Option<Value>, Error> {
    match p.wait_async().await {
        Ok(r) => Ok(r.map(|(username, secret_key)| json!({ "server": p.code.server, "username": username, "secret_key": secret_key }))),
        Err(Error::Server(404, _)) => Err(Error::Refused("This code expired: show a new one.".into())),
        Err(Error::Core(_)) => Err(Error::Refused("The answer to this code didn't come from a device that scanned it: show a new one.".into())),
        Err(e) => Err(e),
    }
}

/// Right after signup, while the password is still in hand: a login for the
/// account in its Account vault (UI.md "First run"), with `kit`, the Emergency
/// Kit's PDF (`kit::pdf`), attached. Gives whether the kit got attached: a failed
/// upload still saves the login, as in the apps.
pub async fn save_account_login<T: AsyncTransport>(s: &mut Session<T>, server: &str, password: &str, secret_key: &str, kit: Option<&[u8]>) -> Result<bool, Error> {
    s.save_account_login_async(server, password, secret_key, kit).await
}

/// Every vault this device can open: `{id, name, role, writable, items, default, account, members}`
/// (`account`: the Account vault, never shared), the default vault first, then by name.
pub fn vaults<T: AsyncTransport>(s: &Session<T>) -> Vec<Value> {
    let default = s.default_vault().ok();
    let mut out: Vec<_> = s.vaults.values().collect();
    out.sort_by_cached_key(|v| (Some(v.id) != default, v.meta.name.to_lowercase()));
    out.into_iter()
        .map(|v| {
            let role = v.role(s.username(), now());
            let items = v.items().filter(|(_, it)| !it.archived).count(); // as the list counts: not archived or deleted
            json!({ "id": v.id.to_string(), "name": v.meta.name, "role": role, "writable": writable(s, v), "items": items, "default": Some(v.id) == default, "account": s.is_my_account_vault(v), "members": v.roster.as_ref().map_or(0, |r| r.members.len()),
                "templates": core::template::list(&v.meta).into_iter().map(|(id, t)| { let mut j = json!(t); j["id"] = json!(id); j }).collect::<Vec<_>>() })
        })
        .collect()
}

/// The web app's list (no secrets). `which`: `all` (not archived), `archive`,
/// or `deleted` (Recently Deleted, latest first); `vault`: one vault's only.
/// Favorites come first, then by title.
pub fn items<T: AsyncTransport>(s: &Session<T>, query: &str, which: &str, vault: Option<&str>) -> Vec<Value> {
    let mut out: Vec<(&Item, Value)> = Vec::new();
    let query = core::link::Query::new(query);
    for (vid, v) in &s.vaults {
        if vault.is_some_and(|id| id != vid.to_string()) {
            continue;
        }
        let writable = writable(s, v);
        for (iid, it) in v.items() {
            let shown = match which {
                "deleted" => it.is_trashed(),
                "archive" => !it.is_trashed() && it.archived,
                _ => !it.archived,
            };
            if shown && query.finds(vid, iid, it) {
                out.push((it, row(v, vid, iid, it, writable)));
            }
        }
    }
    if which == "deleted" {
        out.sort_by_key(|(it, _)| std::cmp::Reverse(it.trashed));
    } else {
        out.sort_by_cached_key(|(it, _)| (!it.favorite, it.title.to_lowercase()));
    }
    out.into_iter().map(|(_, v)| v).collect()
}

/// One item of the web app's lists (`items`).
fn row(v: &Vault, vid: &Hex, iid: &Hex, it: &Item, writable: bool) -> Value {
    json!({
        "vault": vid.to_string(), "id": iid.to_string(), "vault_name": v.meta.name, "kind": it.kind, "icon": it.icon, "title": it.title,
        "subtitle": it.subtitle(), "username": it.username, "url": it.urls.first(), "favorite": it.favorite, "writable": writable,
        "brand": brand(it), "has_password": !it.password.is_empty(), "has_totp": !it.totp.is_empty(), "trashed": it.trashed, "updated": it.updated,
        "tags": it.tags, "placed": core::place::placed(it),
    })
}

/// *Nearby*: the items matching `query`, as in `items`, whose location is within a kilometer of a position (and the
/// `accuracy` it may be off by, in meters), the closest first, each with its distance in `meters`.
pub fn nearby<T: AsyncTransport>(s: &Session<T>, lat: f64, lon: f64, accuracy: f64, query: &str) -> Vec<Value> {
    let query = core::link::Query::new(query);
    let mut out: Vec<(f64, Value)> = vec![];
    for (vid, v) in &s.vaults {
        let writable = writable(s, v);
        for (iid, it) in v.items().filter(|(iid, it)| !it.archived && query.finds(vid, iid, it)) {
            if let Some(m) = core::place::near(it, (lat, lon), accuracy) {
                let mut r = row(v, vid, iid, it, writable);
                r["meters"] = json!(m);
                out.push((m, r));
            }
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|(_, r)| r).collect()
}

/// The items that belong with this one (`Session::related`), linked from either end, by title, each as in `items`
/// with `archived`.
pub fn related<T: AsyncTransport>(s: &Session<T>, vault: &str, id: &str) -> Result<Value, Error> {
    let (vid, iid, _) = find(s, vault, id)?;
    let v = &s.vaults[&vid];
    let w = writable(s, v);
    Ok(s.related(&vid, &iid)
        .into_iter()
        .map(|(i, it)| {
            let mut r = row(v, &vid, &i, it, w);
            r["archived"] = it.archived.into();
            r
        })
        .collect())
}

/// Link items of the same vault to this one (`on`), or take the links off (`Session::set_related_async`).
pub async fn set_related<T: AsyncTransport>(s: &mut Session<T>, vault: &str, id: &str, others: &[String], on: bool) -> Result<(), Error> {
    let vid = writable_vault(s, vault)?;
    let (_, iid, _) = find(s, vault, id)?;
    let others = others.iter().map(|o| item_id(o)).collect::<Result<Vec<_>, _>>()?;
    kept(s.set_related_async(&vid, iid, &others, on).await)
}

/// The item a link names (`core::link`), as in `items`, if this account has it, Archive and Recently Deleted included:
/// only to show it, since any page can open a link.
pub fn linked<T: AsyncTransport>(s: &Session<T>, link: &str) -> Option<Value> {
    let (vid, iid) = core::link::parse(link)?;
    let it = s.linked(&vid, &iid)?;
    let v = &s.vaults[&vid];
    let mut r = row(v, &vid, &iid, it, writable(s, v));
    (r["archived"], r["deleted"]) = ((it.archived && !it.is_trashed()).into(), it.is_trashed().into());
    Some(r)
}

fn writable_vault<T: AsyncTransport>(s: &Session<T>, vault: &str) -> Result<Hex, Error> {
    let vid = vault_id(vault)?;
    match s.vaults.get(&vid) {
        Some(v) if writable(s, v) => Ok(vid),
        Some(_) => Err(Error::Refused("you can only view this vault, so its items can't be changed".into())),
        None => Err(Error::NotFound("vault".into())),
    }
}

/// A change that didn't reach the server because of the network or the server
/// itself (not a refusal) stays on this device and goes out with the next sync,
/// as in the apps; out of storage (507) is said, though the change waits too.
fn kept(r: Result<(), Error>) -> Result<(), Error> {
    match r {
        Err(Error::Network(_) | Error::Server(500..=506 | 508.., _)) => Ok(()),
        r => r,
    }
}

/// Save an item from the editor (the whole item as JSON, as `item` gave it, or
/// a `template` for a new one) and push it. Editing keeps the previous version
/// and password in its history. A new item's `id` comes from `newItemId` when
/// its editor opens, so saving again after a refusal that kept the change here
/// (out of storage, say) edits that copy instead of adding a second: `new` says
/// it's that editor's, so a missing item is made rather than not found (as the
/// ffi's `add_item`; an edit to an item another device deleted is refused).
/// Gives the item's id.
pub async fn put_item<T: AsyncTransport>(s: &mut Session<T>, vault: &str, id: Option<&str>, new: bool, json: &str) -> Result<String, Error> {
    let (vid, iid, item) = saved_item(s, vault, id, new, json)?;
    kept(s.put_item_async(&vid, iid, item).await)?;
    Ok(iid.to_string())
}

/// `put_item` on this device only, with no request (the editor's Save, DESIGN "Saving an item"): the page shows it at
/// once, and `push_vault` sends it. Refused only where this device already knows it may not save.
pub fn save_here<T: AsyncTransport>(s: &mut Session<T>, vault: &str, id: Option<&str>, new: bool, json: &str) -> Result<String, Error> {
    let (vid, iid, item) = saved_item(s, vault, id, new, json)?;
    s.put_item_here(&vid, iid, item)?;
    Ok(iid.to_string())
}

/// Save a template in `vault` on this device, new or changed (told by its `id`), or with no `json` delete it; `push_vault`
/// sends it (DESIGN "Item templates").
pub fn save_template<T: AsyncTransport>(s: &mut Session<T>, vault: &str, id: &str, json: Option<&str>) -> Result<(), Error> {
    let t = json.map(|j| serde_json::from_str::<Value>(j).ok().and_then(|mut v| (v.as_object_mut()?.remove("id"), serde_json::from_value(v).ok()).1));
    if t.as_ref().is_some_and(Option::is_none) {
        return Err(Error::Refused("that template is malformed".into()));
    }
    s.set_template_here(&vault_id(vault)?, id.parse().map_err(|_| Error::NotFound("template".into()))?, t.flatten())
}

/// Sync one vault, sending what `save_here` kept: a pull, then a push. Offline it waits for the next sync (`kept`).
pub async fn push_vault<T: AsyncTransport>(s: &mut Session<T>, vault: &str) -> Result<(), Error> {
    let vid = vault_id(vault)?;
    kept(s.sync_vault_async(&vid).await)
}

/// The item `put_item` saves, edited from what this device has, with where it goes.
fn saved_item<T: AsyncTransport>(s: &Session<T>, vault: &str, id: Option<&str>, new: bool, json: &str) -> Result<(Hex, Hex, Item), Error> {
    let vid = writable_vault(s, vault)?;
    let next: Item = serde_json::from_str(json).map_err(|_| Error::Refused("that item is malformed".into()))?;
    let iid = match id {
        Some(i) => i.parse().map_err(|_| Error::NotFound("item".into()))?,
        None => core::new_item_id(),
    };
    let item = match s.vaults[&vid].get(&iid) {
        Some(old) => {
            let mut it = old.clone();
            it.edit(old.edited(next), now_ms());
            it
        }
        None if !new && id.is_some() => return Err(Error::NotFound("item".into())),
        None => {
            let mut it = Item::default().edited(next);
            (it.created, it.updated) = (now_ms(), now_ms());
            it
        }
    };
    Ok((vid, iid, item))
}

/// Tag `from` renamed to `to` (or taken off, `to` None) on every item that has it in `vault`, archived ones too
/// (`Session::retag_async`): `{changed: [[vault, items]…], not: [vault…]}`, `not` the vaults with the tag where it may
/// not change items. Offline (or a server that fails), the change waits on this device for the next sync, as an edit's
/// does (`kept`), and counts as made; the web app changes one vault at a time, so one that fails stops no other.
pub async fn retag<T: AsyncTransport>(s: &mut Session<T>, vault: Option<&str>, from: &str, to: Option<&str>) -> Result<Value, Error> {
    let vault = vault.map(vault_id).transpose()?;
    let here = |s: &Session<T>| s.items(vault.as_ref(), false).filter(|(_, _, i)| i.tags.iter().any(|t| t == from)).count();
    let before = here(s);
    // No item there has it any more (a sync since the list was read): nothing left to change.
    if vault.is_some() && before == 0 {
        return Ok(json!({ "changed": [], "not": [] }));
    }
    let ids = |l: &[Hex]| l.iter().map(|v| v.to_string()).collect::<Vec<_>>();
    match s.retag_async(vault.as_ref(), from, to).await {
        Ok((changed, not)) => Ok(json!({ "changed": changed.iter().map(|(v, n)| json!([v.to_string(), n])).collect::<Vec<_>>(), "not": ids(&not) })),
        Err(Error::Network(_) | Error::Server(500..=506 | 508.., _)) if vault.is_some() && here(s) == 0 => Ok(json!({ "changed": [[vault.map(|v| v.to_string()), before]], "not": [] })),
        // The server says this account may only view it now (its copy here hadn't heard yet): the change is undone.
        Err(Error::Core(core::Error::ReadOnly)) if vault.is_some() => Ok(json!({ "changed": [], "not": [vault.map(|v| v.to_string())] })),
        Err(e) => Err(e),
    }
}

/// Favorite or archive without making a new version.
pub async fn set_flags<T: AsyncTransport>(s: &mut Session<T>, vault: &str, id: &str, favorite: bool, archived: bool) -> Result<(), Error> {
    let vid = writable_vault(s, vault)?;
    let (_, iid, it) = find(s, vault, id)?;
    let mut it = it.clone();
    it.favorite = favorite;
    it.set_archived(archived);
    kept(s.put_item_async(&vid, iid, it).await)
}

/// Move to Recently Deleted (`trashed`), or back to the list (or Archive) it was in.
pub async fn set_trashed<T: AsyncTransport>(s: &mut Session<T>, vault: &str, id: &str, trashed: bool) -> Result<(), Error> {
    let vid = writable_vault(s, vault)?;
    let (_, iid, _) = find(s, vault, id)?;
    kept(s.set_trashed_async(&vid, iid, trashed).await)
}

/// Delete for good an item in Recently Deleted.
pub async fn purge<T: AsyncTransport>(s: &mut Session<T>, vault: &str, id: &str) -> Result<(), Error> {
    let vid = writable_vault(s, vault)?;
    let (_, iid, _) = find(s, vault, id)?;
    kept(s.purge_item_async(&vid, iid).await)
}

/// Watchtower's Change (UI.md "Watchtower"): put a new password at the top of
/// the item's history, leaving the current one as it is, so going to the website
/// to change it can't lose it. The editor then opens with it.
pub async fn keep_password<T: AsyncTransport>(s: &mut Session<T>, vault: &str, id: &str, password: &str) -> Result<(), Error> {
    let vid = writable_vault(s, vault)?;
    let (_, iid, it) = find(s, vault, id)?;
    if it.is_trashed() {
        return Err(Error::Refused("this item is in Recently Deleted, so its password can't be changed".into()));
    }
    let mut it = it.clone();
    it.keep_password(password.into(), now_ms());
    kept(s.put_item_async(&vid, iid, it).await)
}

/// What Watchtower looks at in a session: every item it can see, with whether
/// you may change it. `watchtower` and `breaches` take these from every account.
pub fn watch_rows<T: AsyncTransport>(s: &Session<T>) -> impl Iterator<Item = (Hex, Hex, &Item, bool)> {
    s.vaults.iter().flat_map(move |(vid, v)| {
        let w = writable(s, v);
        v.items().map(move |(iid, it)| (*vid, *iid, it, w))
    })
}

/// Watchtower over every account's rows (`key` says whose; `core::tools::watch`), with the breached sites (`sites`,
/// empty while the breach check is off): `{list, off, duplicates, reused}`.
///
/// - `list` is `[{key, vault, id, title, subtitle, kind, findings, reused_with, writable, brand}]`, by title. `findings`
///   are `Finding`'s names, without what the item dismissed (`Item::watchtower_exclusions`). An `expiring` one has
///   `expires` (Unix ms, 10:00 UTC, that day in local time) and `expired`, a `breached_site` one `breach` (`{name,
///   date}`), and a `duplicate` one `copies`, how many others look like it.
/// - `off`: the items with something dismissed (`set_dismissed`) that would show otherwise, the same way, with those as
///   `findings`. One that isn't true any more (a one-time code since) isn't among them.
/// - `duplicates` is `[{key, vault, writable, passwords_differ, items: [{id, title, subtitle, kind, updated, brand}]}]`,
///   each group in one vault, the item to keep first.
/// - `reused` is `[{items, same}]`, a group per password, each of its items as in `duplicates` with its own `key`, `vault`
///   and `writable`. `same`: those of them that are one login saved more than once (`core::tools::reused_groups`).
pub fn watchtower<'a>(rows: impl IntoIterator<Item = (&'a str, Hex, Hex, &'a Item, bool)>, sites: &core::findings::SiteBreaches) -> Value {
    use core::tools::{Finding, Flagged};
    let now = now_ms();
    let found = core::tools::watch(writable_first(rows).map(|(k, v, i, it, w)| ((k, w), v, i, it)), core::tools::Now { ms: now, breaches: sites });
    let row = |f: &Flagged<(&str, bool)>, findings: &[Finding]| {
        let mut r = json!({
            "key": f.key.0, "vault": f.vault.to_string(), "id": f.id.to_string(), "title": f.item.title, "subtitle": f.item.subtitle(),
            "kind": f.item.kind, "findings": findings, "reused_with": f.reused_with, "writable": f.key.1,
            "brand": brand(f.item),
        });
        if let Some(e) = f.expires {
            (r["expires"], r["expired"]) = (json!(e), json!(f.expired(now)));
        }
        if let Some(b) = &f.breach {
            r["breach"] = json!({ "name": b.name, "date": core::tools::on_the_day(b.date) });
        }
        if f.copy_count() > 0 {
            r["copies"] = json!(f.copy_count());
        }
        r
    };
    // One the apps don't offer to dismiss, dismissed by another app, stays out.
    let off = |f: &Flagged<(&str, bool)>| f.dismissed.iter().copied().filter(Finding::dismissible).collect::<Vec<_>>();
    let groups = core::tools::duplicate_groups(&found).into_iter().map(|g| {
        let passwords: BTreeSet<&str> = g.iter().map(|f| f.item.password.as_str()).filter(|p| !p.is_empty()).collect();
        let items: Vec<Value> = g
            .iter()
            .map(|f| json!({ "id": f.id.to_string(), "title": f.item.title, "subtitle": f.item.subtitle(), "kind": f.item.kind, "updated": f.item.updated, "brand": brand(f.item) }))
            .collect();
        json!({ "key": g[0].key.0, "vault": g[0].vault.to_string(), "writable": g[0].key.1, "passwords_differ": passwords.len() > 1, "items": items })
    });
    let some = |l: &[&Flagged<(&str, bool)>]| {
        l.iter()
            .map(|f| json!({ "key": f.key.0, "vault": f.vault.to_string(), "writable": f.key.1, "id": f.id.to_string(), "title": f.item.title, "subtitle": f.item.subtitle(), "kind": f.item.kind, "updated": f.item.updated, "brand": brand(f.item) }))
            .collect::<Vec<_>>()
    };
    json!({
        "list": found.iter().filter(|f| !f.findings.is_empty()).map(|f| row(f, &f.findings)).collect::<Vec<_>>(),
        "off": found.iter().map(|f| (f, off(f))).filter(|(_, o)| !o.is_empty()).map(|(f, o)| row(f, &o)).collect::<Vec<_>>(),
        "duplicates": groups.collect::<Vec<_>>(),
        "reused": core::tools::reused_groups(&found).iter().map(|g| json!({ "items": some(&g.items), "same": some(&g.same) })).collect::<Vec<_>>(),
    })
}

/// A Watchtower finding dismissed on items of one vault (a group of copies, else one), or shown again (UI.md
/// "Watchtower" → Dismissing): saved with the item, so it holds on every device, without a new version. Only what the
/// apps offer to dismiss.
pub async fn set_dismissed<T: AsyncTransport>(s: &mut Session<T>, vault: &str, ids: &[String], finding: &str, dismissed: bool, sites: &core::findings::SiteBreaches) -> Result<(), Error> {
    let vid = writable_vault(s, vault)?;
    let ids = ids.iter().map(|id| find(s, vault, id).map(|(_, iid, _)| iid)).collect::<Result<Vec<_>, _>>()?;
    let f = core::tools::Finding::ALL.into_iter().find(|f| f.name() == finding && f.dismissible()).ok_or(Error::Refused("that can't be dismissed".into()))?;
    kept(s.set_dismissed_async(&vid, &ids, f, dismissed, sites).await)
}

/// Make one item of several (`organize::merge_across`, as the apps' `merge_batch`), each named by which of `s` it's in,
/// its vault and its id. In one vault it waits here offline, like any change. Otherwise an error means the
/// others stayed where they were, and each of the `others` gets its own result: one that failed stayed where it was, once `keep` had all of it.
pub async fn merge_items<T: AsyncTransport>(s: &mut [&mut Session<T>], keep: At, others: &[At]) -> Result<Vec<Result<(), Error>>, Error> {
    for (n, v, _) in others.iter().chain([&keep]) {
        writable_vault(s[*n], &v.to_string())?;
    }
    let r = plaintext_client::organize::merge_across_async(s, keep, others).await;
    if others.iter().all(|o| o.1 == keep.1) {
        kept(r.map(drop))?;
        return Ok(vec![Ok(()); others.len()]);
    }
    r
}

/// What merging `items` would do, to ask which one to keep: `{items, passwords_differ}`, the one changed last first,
/// each `{at, id, title, subtitle, updated, readers}` with its place in `items` and who would see something new if it's
/// the one kept (`organize::merge_readers`). Items that aren't here (any more) are left out.
pub fn merge_preview<T: AsyncTransport>(s: &[&Session<T>], items: &[At]) -> Value {
    // An item two accounts see counts once.
    let mut seen = BTreeSet::new();
    let mut found: Vec<(usize, &At, &Item)> = items.iter().enumerate().filter_map(|(at, i)| Some((at, i, s[i.0].vaults.get(&i.1)?.get(&i.2)?))).filter(|(_, i, _)| seen.insert((i.1, i.2))).collect();
    found.sort_by_key(|(_, _, it)| std::cmp::Reverse(it.updated));
    let passwords: BTreeSet<&str> = found.iter().map(|(_, _, it)| it.password.as_str()).filter(|p| !p.is_empty()).collect();
    let access: Vec<_> = s.iter().map(|s| plaintext_client::organize::Access::of(s)).collect();
    let readers = plaintext_client::organize::merge_readers(&access.iter().collect::<Vec<_>>(), &found.iter().map(|(_, i, it)| (i.0, i.1, i.2, *it)).collect::<Vec<_>>());
    let row = |((at, i, it), readers): (&(usize, &At, &Item), Vec<String>)| json!({ "at": at, "id": i.2.to_string(), "title": it.title, "subtitle": it.subtitle(), "updated": it.updated, "readers": readers });
    json!({ "items": found.iter().zip(readers).map(row).collect::<Vec<_>>(), "passwords_differ": passwords.len() > 1 })
}

/// An item two accounts see (a vault they share) counts as the first one's, so
/// the one that may change it comes first: Change goes through that account.
fn writable_first<'a>(rows: impl IntoIterator<Item = (&'a str, Hex, Hex, &'a Item, bool)>) -> impl Iterator<Item = (&'a str, Hex, Hex, &'a Item, bool)> {
    let mut rows: Vec<_> = rows.into_iter().collect();
    rows.sort_by_key(|r| !r.4);
    rows.into_iter()
}

/// The opt-in breach check over those rows (archived ones skipped), through `t`
/// (Have I Been Pwned, `plaintext_client::BREACH_API`): `[{key, vault, id, title,
/// subtitle, count, writable, updated}]` for each item whose password it has seen, by
/// title. `updated` tells a result from a password changed since (an edit sets it).
/// Each password is asked about once, and only 5 characters of its hash leave; never one of `own`, the accounts' own
/// logins' passwords (`Session::own_passwords`).
pub async fn breaches<'a, T: AsyncTransport>(t: &T, rows: impl IntoIterator<Item = (&'a str, Hex, Hex, &'a Item, bool)>, own: &BTreeSet<String>) -> Result<Vec<Value>, Error> {
    let mut seen = BTreeSet::new();
    let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
    let mut out = Vec::new();
    for (key, vid, iid, it, writable) in writable_first(rows) {
        if it.archived || it.password.is_empty() || own.contains(&it.password) || !seen.insert((vid, iid)) {
            continue;
        }
        let n = match counts.get(it.password.as_str()) {
            Some(n) => *n,
            None => *counts.entry(&it.password).or_insert(plaintext_client::breach_count_async(t, &it.password).await?),
        };
        if n > 0 {
            out.push((it.title.to_lowercase(), json!({ "key": key, "vault": vid.to_string(), "id": iid.to_string(), "title": it.title, "subtitle": it.subtitle(), "count": n, "writable": writable, "updated": it.updated, "brand": brand(it) })));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out.into_iter().map(|(_, v)| v).collect())
}

/// An item's History (UI.md "Item detail"): `[{updated, version, changes}]`, one per save, newest first: the item as
/// it is now (`version` null), then each earlier version (`version`: its index in `history`, for `version` and
/// `restore_version`). Each change is `[template, name, value]` (`plaintext_client::changes`; a line that has no
/// value, or that a newer core wrote, comes as `[line, null, null]`), for the page to put in its language. A change
/// never carries a secret's value (`Item::changes`).
pub fn history<T: AsyncTransport>(s: &Session<T>, vault: &str, id: &str) -> Result<Value, Error> {
    let (_, _, it) = find(s, vault, id)?;
    let line = |l: &String| match plaintext_client::changes::change_line(l) {
        Some((tpl, Some((name, v)))) => json!([tpl, name, v]),
        Some((tpl, None)) => json!([tpl, null, null]),
        None => json!([l, null, null]),
    };
    let rows = it.history_lines().into_iter().enumerate();
    Ok(rows.map(|(i, (updated, lines))| json!({ "updated": updated, "version": i.checked_sub(1), "changes": lines.iter().map(line).collect::<Vec<_>>() })).collect())
}

/// An earlier version of an item (`index` into its `history`), as `item` gives an item, to show it as it was.
pub fn version<T: AsyncTransport>(s: &Session<T>, vault: &str, id: &str, index: usize) -> Result<Value, Error> {
    let (_, _, it) = find(s, vault, id)?;
    let v = it.version(index).ok_or_else(|| Error::NotFound("that version".into()))?;
    Ok(shown(v))
}

/// An item's passkeys, `{passkeys: [{credential_id, rp_id, user_name, created}], unreadable}`: the id in base64, as
/// `remove_passkey` takes it, never the private key, and how many an import couldn't read
/// (`Item::unreadable_passkeys`).
pub fn passkeys<T: AsyncTransport>(s: &Session<T>, vault: &str, id: &str) -> Result<Value, Error> {
    let (_, _, it) = find(s, vault, id)?;
    let list: Vec<Value> = it.passkeys.iter().map(|p| json!({ "credential_id": p.credential_id, "rp_id": p.rp_id, "user_name": p.user_name, "created": p.created })).collect();
    Ok(json!({ "passkeys": list, "unreadable": it.unreadable_passkeys() }))
}

/// Delete a passkey (`credential_id` in base64, as `passkeys` gives it) from an item. Passkeys aren't versioned, so
/// it's gone for good (from the item's earlier versions too), and the site won't take it again.
pub async fn remove_passkey<T: AsyncTransport>(s: &mut Session<T>, vault: &str, id: &str, credential_id: &str) -> Result<(), Error> {
    let vid = writable_vault(s, vault)?;
    let (_, iid, it) = find(s, vault, id)?;
    let cid = STANDARD.decode(credential_id).ok().filter(|c| it.passkeys.iter().any(|p| p.credential_id.0 == *c)).ok_or_else(|| Error::NotFound("that passkey".into()))?;
    kept(s.remove_passkey_async(&vid, iid, &cid).await)
}

/// Bring back an earlier version of an item (`index` into its `history`); the
/// current one goes into the history in turn. Offline, as any edit, it waits here.
pub async fn restore_version<T: AsyncTransport>(s: &mut Session<T>, vault: &str, id: &str, index: usize) -> Result<(), Error> {
    let vid = writable_vault(s, vault)?;
    let (_, iid, _) = find(s, vault, id)?;
    kept(s.restore_version_async(&vid, iid, index).await)
}

/// Attach a file to an item, as the apps do: up to the server first, then into the
/// item, without a new version (attachments change only on their own; see
/// `Item::edited`). Once the file is up, the item's change is `kept` like any edit.
/// Gives what to say when it's attached only on this device: the file filled the account.
pub async fn attach_file<T: AsyncTransport>(s: &mut Session<T>, vault: &str, id: &str, name: &str, data: &[u8]) -> Result<Option<String>, Error> {
    let vid = writable_vault(s, vault)?;
    let (_, iid, it) = find(s, vault, id)?;
    if it.is_trashed() {
        return Err(Error::Refused("it's in Recently Deleted: restore it first".into()));
    }
    if data.len() > core::MAX_ATTACHMENT {
        return Err(Error::Refused("attachments can be up to 64 MB".into()));
    }
    let f = s.upload_file_async(&vid, name, data).await.map_err(|e| match e {
        // A proxy in front of the server (nginx takes 1 MB by default) answers in a page of its own.
        Error::Server(413, m) if serde_json::from_str::<Value>(&m).is_err() => Error::Refused("the server won't take a file this big".into()),
        // Too big for the server, the account full, or anything else it answered: in the server's words,
        // never a proxy's page. A 401 stays one: the session ended.
        e @ Error::Server(code, _) if code != 401 => Error::Refused(sentence(e)),
        e => e,
    })?;
    // The latest copy: the upload took a while, and a sync may have changed the item meanwhile.
    let (_, _, it) = find(s, vault, id)?;
    let mut it = it.clone();
    it.files.push(f);
    match kept(s.put_item_async(&vid, iid, it).await) {
        // Held back (the file itself filled the account, say): the item waits here with it, as any such change does.
        Err(e) if e.held_back() => Ok(Some(match e {
            Error::Server(507, _) => format!("{} It goes to the server once there's room.", sentence(e)),
            Error::Server(409, _) => "Another device kept changing this vault. It goes to the server with a later sync.".into(),
            _ => "The server won't take this vault's changes in one request, so it stays here until it does.".into(),
        })),
        r => r.map(|()| None),
    }
}

/// Take an attachment (by its id) off an item. The file stays on the server until
/// a later sync collects it, since another device may still bring the item back with it.
pub async fn remove_file<T: AsyncTransport>(s: &mut Session<T>, vault: &str, id: &str, file: &str) -> Result<(), Error> {
    let vid = writable_vault(s, vault)?;
    let (_, iid, it) = find(s, vault, id)?;
    if !it.files.iter().any(|f| f.id.to_string() == file) {
        return Err(Error::NotFound("that attachment".into()));
    }
    let mut it = it.clone();
    it.files.retain(|f| f.id.to_string() != file);
    kept(s.put_item_async(&vid, iid, it).await)
}

/// An attachment's contents, checked against the hash its item holds.
pub async fn download_file<T: AsyncTransport>(s: &Session<T>, vault: &str, id: &str, file: &str) -> Result<Vec<u8>, Error> {
    let (vid, _, it) = find(s, vault, id)?;
    let f = it.files.iter().find(|f| f.id.to_string() == file).ok_or_else(|| Error::NotFound("that attachment".into()))?;
    s.download_file_async(&vid, f).await.map_err(|e| match e {
        // Not a password matter, whatever the core's words say.
        Error::Core(core::Error::Tampered) => Error::Refused("this file isn't what its item expects: it may have been changed on the server".into()),
        e @ Error::Server(code, _) if code != 401 => Error::Refused(sentence(e)),
        e => e,
    })
}

/// Move an item to another vault, also another account's (`to`; `None`: this
/// one's), as the apps do: its attachments go up to the new vault again, the new
/// copy is pushed, and only then is the original deleted, if a pull shows it as
/// it was copied (an edit on another device meanwhile keeps both). Never `kept`:
/// the copy has to be on the server before the original goes. Gives the new id;
/// an error comes with `true` when it's the other account's (`to`), whose
/// session may have ended rather than this one's.
// ponytail: no record of a move cut short (the apps' `finish_moves`): a lock or a lost
// connection between the copy and the delete leaves both copies, never neither.
pub async fn move_item<T: AsyncTransport>(from: &mut Session<T>, to: Option<&mut Session<T>>, vault: &str, id: &str, to_vault: &str) -> Result<String, (bool, Error)> {
    let (nid, vid, iid, hash) = copy_for_move(from, to, vault, id, to_vault).await?;
    let gone = async {
        from.pull_async(&vid).await?;
        // false: another device changed it since the copy, so it stays.
        match from.vaults.get(&vid).and_then(|v| v.get(&iid)).map(|i| plaintext_client::item_hash(i) == hash) {
            Some(true) => from.delete_original_async(&vid, iid).await.map(|_| true),
            Some(false) => Ok(false),
            None => Ok(true),
        }
    };
    match gone.await {
        Ok(true) => Ok(nid.to_string()),
        Ok(false) => Err((
            false,
            Error::Refused("another device changed it while it was being moved, so it's in both vaults now: the one here has the latest change".into()),
        )),
        // This account's session ended: said as such (it locks), the copy stays.
        Err(e @ Error::Server(401, _)) => Err((false, e)),
        Err(e) => Err((false, both_copies(&e))),
    }
}

/// A move whose copy landed and whose original stayed: said so, since the web app keeps no record to finish it.
fn both_copies(e: &Error) -> Error {
    let why = said(e);
    Error::Refused(format!("it was copied there, but the original couldn't be deleted ({why}), so it's in both vaults now. Delete this one once you've checked the copy"))
}

/// `move_item` up to the new copy being on the server: its id, and the original's vault, id and hash.
async fn copy_for_move<T: AsyncTransport>(from: &mut Session<T>, to: Option<&mut Session<T>>, vault: &str, id: &str, to_vault: &str) -> Result<(Hex, Hex, Hex, String), (bool, Error)> {
    let mine = |e: Error| (false, e);
    let (vid, iid, _) = find(from, vault, id).map_err(mine)?;
    let tid = vault_id(to_vault).map_err(mine)?;
    if to.is_none() && tid == vid {
        return Err(mine(Error::Refused("it's in that vault already".into())));
    }
    // The freshest roster, so a writer removed meanwhile isn't left with a copy in each place.
    from.writable_async(&vid).await.map_err(mine)?;
    let mut it = find(from, vault, id).map_err(mine)?.2.clone();
    let hash = plaintext_client::item_hash(&it);
    let mut files = Vec::new();
    for f in &it.files {
        files.push((f.name.clone(), Zeroizing::new(from.download_file_async(&vid, f).await.map_err(mine)?)));
    }
    it.files.clear();
    let nid = core::new_item_id();
    plaintext_client::organize::carry_related(&mut [(vid, iid, nid, &mut it)]);
    let other = to.is_some();
    let t = match to {
        Some(t) => t,
        None => &mut *from,
    };
    let theirs = |e: Error| (other, e);
    if !t.vaults.contains_key(&tid) {
        return Err(theirs(Error::NotFound("vault".into())));
    }
    t.writable_async(&tid).await.map_err(theirs)?;
    for (name, data) in &files {
        it.files.push(t.upload_file_async(&tid, name, data).await.map_err(theirs)?);
    }
    t.put_new_async(&tid, nid, it).await.map_err(theirs)?;
    Ok((nid, vid, iid, hash))
}

/// Many items of this account (`(vault, item)`) moved to one vault, this account's or another's (`to`), each one's
/// attachments re-encrypted there: the apps' `move_items` (DESIGN "Moving and deleting many items"), with the same
/// steps from the client (`moving_async`, `put_new_many_async`, `remove_moved_async`), so a batch takes a few requests
/// however many items there are. `progress` hears each step as it starts: `{"step":"checking"}`, `{"step":"files",
/// "done":0,"total":3}` (one file at a time), `{"step":"copying"}`, `{"step":"removing"}`. Gives each item's new id,
/// or why it stayed, in the order given; an error comes with `true` when it's the other account's (`to`).
// ponytail: no record of a move cut short, as `move_item`: a lock or a lost connection between the copy and the
// delete leaves both copies, never neither.
pub async fn move_items<T: AsyncTransport>(from: &mut Session<T>, to: Option<&mut Session<T>>, items: &[(Hex, Hex)], to_vault: &str, progress: impl Fn(Value)) -> Vec<Result<String, (bool, Error)>> {
    let other = to.is_some();
    let mut out: Vec<Option<Result<String, (bool, Error)>>> = vec![None; items.len()];
    let done = |out: Vec<Option<Result<String, (bool, Error)>>>| out.into_iter().map(|r| r.unwrap_or(Err((false, Error::NotFound("item".into()))))).collect();
    progress(json!({"step": "checking"}));
    let checked = from.moving_async(items).await;
    let target = writable_vault(to.as_deref().unwrap_or(from), to_vault);
    let mut moving = Vec::new();
    for (at, (&(vid, iid), c)) in items.iter().zip(checked).enumerate() {
        match (c, &target) {
            (Err(e), _) => out[at] = Some(Err((false, e))),
            (Ok(_), Err(e)) => out[at] = Some(Err((other, e.clone()))),
            (Ok(_), Ok(tid)) if !other && *tid == vid => out[at] = Some(Err((false, Error::Refused("it's in that vault already".into())))),
            (Ok((item, hash)), Ok(_)) => moving.push((at, vid, iid, item, hash)),
        }
    }
    let Ok(tid) = target else { return done(out) };
    // One file at a time, so a big batch never holds every attachment at once.
    let (total, mut n) = (moving.iter().map(|m| m.3.files.len()).sum::<usize>(), 0);
    let mut copies = Vec::new();
    'items: for (at, vid, iid, mut item, hash) in moving {
        for f in std::mem::take(&mut item.files) {
            progress(json!({"step": "files", "done": n, "total": total}));
            n += 1;
            let data = match from.download_file_async(&vid, &f).await {
                Ok(d) => Zeroizing::new(d),
                Err(e) => {
                    out[at] = Some(Err((false, e)));
                    continue 'items;
                }
            };
            match to.as_deref().unwrap_or(from).upload_file_async(&tid, &f.name, &data).await {
                Ok(f) => item.files.push(f),
                Err(e) => {
                    out[at] = Some(Err((other, e)));
                    continue 'items;
                }
            }
        }
        copies.push((at, vid, iid, core::new_item_id(), item, hash));
    }
    if copies.is_empty() {
        return done(out);
    }
    progress(json!({"step": "copying"}));
    plaintext_client::organize::carry_related(&mut copies.iter_mut().map(|c| (c.1, c.2, c.3, &mut c.4)).collect::<Vec<_>>());
    let new: Vec<(Hex, Item)> = copies.iter_mut().map(|c| (c.3, std::mem::take(&mut c.4))).collect();
    let (r, landed) = match to {
        Some(t) => t.put_new_many_async(&tid, new).await,
        None => from.put_new_many_async(&tid, new).await,
    };
    // A copy that didn't land: its original stays where it is.
    for c in copies.iter().filter(|c| !landed.contains(&c.3)) {
        out[c.0] = Some(Err((other, r.clone().err().unwrap_or(Error::Server(507, "not sent".into())))));
    }
    copies.retain(|c| landed.contains(&c.3));
    progress(json!({"step": "removing"}));
    let mut by_vault: BTreeMap<Hex, Vec<_>> = BTreeMap::new();
    for c in &copies {
        by_vault.entry(c.1).or_default().push(c);
    }
    for (vid, cs) in by_vault {
        let originals: Vec<(Hex, String)> = cs.iter().map(|c| (c.2, c.5.clone())).collect();
        for (c, r) in cs.iter().zip(from.remove_moved_async(&vid, &originals).await) {
            out[c.0] = Some(match r {
                // Another device changed the original after the copy, so both stay: said so, as `move_item` does.
                Ok(()) if from.vaults.get(&vid).is_some_and(|v| v.get(&c.2).is_some()) => Err((
                    false,
                    Error::Refused("another device changed it while it was being moved, so it's in both vaults now: the one here has the latest change".into()),
                )),
                Ok(()) => Ok(c.3.to_string()),
                // This account's session ended: said as such (it locks), the copy stays.
                Err(e @ Error::Server(401, _)) => Err((false, e)),
                Err(e) => Err((false, both_copies(&e))),
            });
        }
    }
    done(out)
}

/// Many items of this account (`(vault, item)`) to Recently Deleted (`trashed`) or back, one change per vault
/// (`trash_items_async`, as the apps' `trash_items`): each one's result, in the order given. Offline, or with the
/// server failing, a change stays here and goes with the next sync, as `set_trashed`'s does.
pub async fn trash_items<T: AsyncTransport>(s: &mut Session<T>, items: &[(Hex, Hex)], trashed: bool) -> Vec<Result<(), Error>> {
    let read_only = |r| match r {
        Err(Error::Core(core::Error::ReadOnly)) => Err(Error::Refused("you can only view this vault, so its items can't be changed".into())),
        r => r,
    };
    s.trash_items_async(items, trashed).await.into_iter().map(kept).map(read_only).collect()
}

/// The account's devices: `[{id, device, created, current}]`.
pub async fn sessions<T: AsyncTransport>(s: &Session<T>) -> Result<Value, Error> {
    let mut list = s.sessions_async().await?;
    // Named by whoever signed in: shown as plain text, without control or direction-changing characters.
    for d in &mut list {
        d.device = core::api::safe_text(&d.device, 200, false);
    }
    Ok(json!(list))
}

/// A code a new device shows (DESIGN "Signing in by showing a code"), scanned here: its
/// mailbox, refused unless it's on this account's server and its keys and device name are
/// the ones the code commits to. Show who asks (`device`, `ip`), then `answer_pairing`.
pub async fn pairing_request<T: AsyncTransport>(s: &Session<T>, code: &str) -> Result<plaintext_client::PairingRequest, Error> {
    s.pairing_request_async(code).await.map_err(|e| match e {
        Error::Server(404, _) => Error::Refused("that code expired or was already used: show a new one on the new device".into()),
        Error::Core(core::Error::Tampered) => Error::Refused("the server changed what that code asks for, so it wasn't used".into()),
        e => server_said(e),
    })
}

/// Sign the new device in: this account's server, username and the Secret Key that
/// `password` opens from `sealed`, sealed to the keys `req` checked. It still needs the
/// password. `Tampered`: not the password; the Secret Key never leaves Rust.
pub async fn answer_pairing<T: AsyncTransport>(s: &Session<T>, req: &plaintext_client::PairingRequest, password: &str, sealed: &[u8]) -> Result<(), Error> {
    let sk = crypto::open_secret_key(password, sealed)?;
    s.answer_pairing_async(req, &sk).await.map_err(|e| match e {
        Error::Server(404, _) => Error::Refused("that code expired or was already used: show a new one on the new device".into()),
        e => from_server(server_said(e)),
    })
}

/// The Secret Key, from the copy sealed under the password that the web app
/// keeps: for the Emergency Kit and Add a device. `Tampered`: not the password.
pub fn open_secret_key(password: &str, sealed: &[u8]) -> Result<String, Error> {
    Ok(crypto::open_secret_key(password, sealed)?.encode())
}

/// Whether `password` opens `sealed` (`Tampered` if not), for steps that only check
/// it's you: the Secret Key it opens is dropped (and wiped) here, never handed to JavaScript.
pub fn check_password(password: &str, sealed: &[u8]) -> Result<(), Error> {
    crypto::open_secret_key(password, sealed).map(drop).map_err(Error::from)
}

/// The sealed Secret Key, sealed under `new` instead of `old`: what to keep once
/// the password is changed (`change_password`).
pub fn reseal_secret_key(old: &str, new: &str, sealed: &[u8]) -> Result<Vec<u8>, Error> {
    Ok(crypto::seal_secret_key(new, &crypto::open_secret_key(old, sealed)?))
}

/// Change the account's password (DESIGN "Changing the password"). `sealed` is the
/// Secret Key sealed under `old`, so a wrong `old` changes nothing (`Tampered`).
/// The server signs out every other device; this one stays signed in.
pub async fn change_password<T: AsyncTransport>(s: &Session<T>, old: &str, new: &str, sealed: &[u8]) -> Result<(), Error> {
    let sk = crypto::open_secret_key(old, sealed)?;
    s.change_password_async(&crypto::derive(old, &sk), &sk, new).await.map_err(from_server)
}

/// A session's error past the password check: a `Tampered` there is the server's
/// (a damaged keyring, say), which `password_err` mustn't take for a wrong password.
fn from_server(e: Error) -> Error {
    match e {
        Error::Core(core::Error::Tampered) => Error::Refused("something the server sent doesn't check out, so nothing was changed".into()),
        e => e,
    }
}

/// The account's security keys for sign-in (DESIGN "Signing in with a security
/// key"): `{keys: [{id, name, rp_id, added}], codes_left, direct_only, let_in}`.
pub async fn signin_keys<T: AsyncTransport>(s: &Session<T>) -> Result<Value, Error> {
    Ok(json!(s.signin_keys_async().await?))
}

/// What a new sign-in key is asked, before `change_signin_keys` adds it with the
/// same `ts`: the RP ID this server's address gives (never the server's word),
/// and the challenge its proof answers.
pub fn signin_key_challenge<T: AsyncTransport>(s: &Session<T>, ts: u64) -> Value {
    json!({ "rpId": crypto::rp_id(&s.t.login_host()), "ts": ts, "challenge": STANDARD.encode(crypto::signin_key_add_challenge(&s.account.id, ts)) })
}

/// Add or remove a sign-in key, make new recovery codes or set direct-only
/// (`action`: a `SigninKeyAction` as JSON), signed by the login key that
/// `password` and the Secret Key it opens from `sealed` give: `{codes, trust}`,
/// the codes to show once and, after adding a key, this browser's new token.
pub async fn change_signin_keys<T: AsyncTransport>(s: &Session<T>, password: &str, sealed: &[u8], ts: u64, action: &str) -> Result<Value, Error> {
    let action: core::api::SigninKeyAction = serde_json::from_str(action).map_err(|_| Error::Refused("that change to the security keys is malformed".into()))?;
    let sk = crypto::open_secret_key(password, sealed)?;
    Ok(json!(s.change_signin_keys_async(&crypto::derive(password, &sk), ts, &action).await.map_err(from_server)?))
}

/// What to say before deleting the account: whether the server limits storage
/// (then a shared vault it pays for may go with it), whether it has a plan, and where
/// that plan is billed (a store's subscription isn't cancelled with the account).
pub async fn delete_check<T: AsyncTransport>(s: &Session<T>) -> Value {
    // Asked fresh, as the apps do; the last sync's word if that fails.
    match s.call_async::<core::api::AccountResponse>("GET", "/v1/account", None::<&()>).await {
        Ok(a) => json!({ "limited": a.limited(), "plan": a.plan.is_some(), "billed": a.billed }),
        Err(_) => json!({ "limited": s.limited(), "plan": s.plan.is_some(), "billed": s.billed }),
    }
}

/// Delete the account for good (`Session::delete_account`), once `username` is
/// typed as it is, as the CLI asks, and the password opens `sealed`.
pub async fn delete_account<T: AsyncTransport>(s: &mut Session<T>, password: &str, sealed: &[u8], username: &str) -> Result<(), Error> {
    if username.trim() != s.username() {
        return Err(Error::Refused("that isn't this account's username, so nothing was deleted".into()));
    }
    let sk = crypto::open_secret_key(password, sealed)?;
    s.delete_account_async(&crypto::derive(password, &sk)).await.map_err(from_server)
}

/// The admin deletes `username`'s disabled account for good, with the admin's own `password`.
pub async fn delete_user<T: AsyncTransport>(s: &Session<T>, username: &str, password: &str, sealed: &[u8]) -> Result<(), Error> {
    let sk = crypto::open_secret_key(password, sealed)?;
    s.delete_user_async(username, &crypto::derive(password, &sk)).await.map_err(from_server)
}

// ---------- Sharing, people and the Inbox (UI.md "Vaults and sharing", "Inbox") ----------

fn role_of(role: &str) -> Result<Role, Error> {
    match role {
        "reader" => Ok(Role::Reader),
        "writer" => Ok(Role::Writer),
        "owner" => Ok(Role::Owner),
        _ => Err(Error::Refused("that isn't a role: reader, writer or owner".into())),
    }
}

fn item_id(id: &str) -> Result<Hex, Error> {
    id.parse().map_err(|_| Error::NotFound("that item".into()))
}

/// A new vault of your own. Gives its id.
pub async fn create_vault<T: AsyncTransport>(s: &mut Session<T>, name: &str) -> Result<String, Error> {
    Ok(s.create_vault_async(name).await?.to_string())
}

pub async fn rename_vault<T: AsyncTransport>(s: &mut Session<T>, vault: &str, name: &str) -> Result<(), Error> {
    s.rename_vault_to_async(&vault_id(vault)?, name).await
}

/// A vault's members (`Session::members`): `[{username, role, expires, verified, fingerprint, me}]`.
pub fn members<T: AsyncTransport>(s: &Session<T>, vault: &str) -> Result<Value, Error> {
    let list = s.members(&vault_id(vault)?)?;
    Ok(json!(list.iter().map(|m| json!({"username": m.username, "role": m.role, "expires": m.expires, "verified": m.verified, "fingerprint": m.fingerprint, "me": m.is_me})).collect::<Vec<_>>()))
}

/// Give someone access (`role`: reader, writer or owner; `expires`: seconds since 1970).
/// Lowering a role replaces the vault key, as removing them does.
pub async fn share_vault<T: AsyncTransport>(s: &mut Session<T>, vault: &str, username: &str, role: &str, expires: Option<u64>) -> Result<(), Error> {
    let role = role_of(role)?;
    s.share_vault_async(&vault_id(vault)?, &username.trim().to_lowercase(), role, expires).await
}

/// `share_vault` that only adds, without expiry (`Session::add_member`): refused
/// when the synced roster gives `username` access already.
pub async fn add_member<T: AsyncTransport>(s: &mut Session<T>, vault: &str, username: &str, role: &str) -> Result<(), Error> {
    let role = role_of(role)?;
    s.add_member_async(&vault_id(vault)?, &username.trim().to_lowercase(), role).await
}

/// Remove someone and replace the vault key.
pub async fn revoke<T: AsyncTransport>(s: &mut Session<T>, vault: &str, username: &str) -> Result<(), Error> {
    s.revoke_async(&vault_id(vault)?, username).await
}

/// Find someone by exact username before sharing or sending: `{username, fingerprint,
/// verified}`, pinning their keys on first sight. `KeyChanged` if the server's keys
/// for them differ from the pinned ones.
pub async fn find_person<T: AsyncTransport>(s: &mut Session<T>, username: &str) -> Result<Value, Error> {
    let username = username.trim().to_lowercase();
    let fingerprint = s.person_fingerprint_async(&username).await?;
    Ok(json!({ "username": username, "fingerprint": fingerprint, "verified": username == s.username() || s.is_verified(&username) }))
}

/// Your own fingerprint and the code others scan to verify you: `{fingerprint, code}`.
pub fn me<T: AsyncTransport>(s: &Session<T>) -> Value {
    json!({ "username": s.username(), "fingerprint": s.me().fingerprint(), "code": s.my_verify_code(), "admin": s.admin })
}

/// The account's People page (`Session::people_page_async`): `{people: [{username, group: team|invited|other|disabled,
/// verified, agent, owner, admin, disabled, member, vaults: [{id, name, role, expires, manage}]}], links: [{id, link,
/// expires, team, vaults: [name]}], admin, teams, link, seat: none|unpaid|free|buy|full, next_seats}`, `teams` as
/// `team_json` gives it or null when the server has none, `role` null for a vault they could be given. `links`: its invite
/// links for `server` that nobody has used, `link` null when this device doesn't have it.
pub async fn people_page<T: AsyncTransport>(s: &Session<T>, server: &str) -> Result<Value, Error> {
    use plaintext_client::{PersonGroup, Seat};
    let p = s.people_page_async().await.map_err(server_said)?;
    let people: Vec<Value> = p
        .people
        .iter()
        .map(|r| {
            let group = match r.group() {
                PersonGroup::Team => "team",
                PersonGroup::Invited => "invited",
                PersonGroup::Other => "other",
                PersonGroup::Disabled => "disabled",
            };
            let vaults: Vec<Value> = r.vaults.iter().map(|v| json!({ "id": v.vault.to_string(), "name": s.vaults.get(&v.vault).map(|x| x.meta.name.as_str()), "role": v.role, "expires": v.expires, "manage": v.manage })).collect();
            json!({ "username": r.username, "group": group, "verified": r.verified, "agent": r.is_agent, "owner": r.owner, "admin": r.admin, "disabled": r.disabled,
                "member": r.member.as_ref().map(|m| member_json(s, m)), "vaults": vaults })
        })
        .collect();
    let links: Vec<Value> = p
        .links
        .iter()
        .map(|l| {
            let vaults: Vec<&str> = l.vaults.iter().filter_map(|(id, _)| Some(s.vaults.get(id)?.meta.name.as_str())).collect();
            json!({ "id": l.id.to_string(), "link": l.code.as_ref().map(|c| plaintext_client::invite_link(server.trim().trim_end_matches('/'), c)), "expires": l.expires, "team": l.team, "vaults": vaults })
        })
        .collect();
    let seat = match p.seat {
        Seat::NoTeam => "none",
        Seat::Unpaid => "unpaid",
        Seat::Free => "free",
        Seat::Buy => "buy",
        Seat::Full => "full",
    };
    Ok(json!({ "people": people, "links": links, "admin": p.admin, "teams": if p.teams { team_json(s, &p.view) } else { Value::Null }, "link": p.link, "seat": seat, "next_seats": p.next_seats }))
}

/// *Add people*: `what` is `{username, team, seats, vaults: [{id, role}]}`, for `Session::add_person_async`, or without
/// `username` for `add_by_link_async`, which gives the invite link for `server`. The server's refusals come in its words.
pub async fn add_people<T: AsyncTransport>(s: &mut Session<T>, server: &str, what: &str) -> Result<Option<String>, Error> {
    let w: Value = serde_json::from_str(what).map_err(|_| Error::Refused(format!("add whom? {what}")))?;
    let mut vaults = Vec::new();
    for v in w["vaults"].as_array().into_iter().flatten() {
        vaults.push((vault_id(v["id"].as_str().unwrap_or(""))?, role_of(v["role"].as_str().unwrap_or(""))?));
    }
    let (team, seats) = (w["team"] == true, w["seats"].as_u64().and_then(|n| u32::try_from(n).ok()));
    match w["username"].as_str() {
        Some(name) => s.add_person_async(name, team, seats, &vaults).await.map(|()| None),
        None => s.add_by_link_async(team, seats, &vaults).await.map(|code| Some(plaintext_client::invite_link(server.trim().trim_end_matches('/'), &code))),
    }
    .map_err(server_said)
}

/// Who to offer by name for a vault (`Session::people_to_add_async`), as `people` lists them.
pub async fn people_to_add<T: AsyncTransport>(s: &Session<T>, vault: &str) -> Result<Value, Error> {
    Ok(people_json(&s.people_to_add_async(&vault_id(vault)?).await?))
}

fn people_json(list: &[plaintext_client::Person]) -> Value {
    json!(list.iter().map(|p| json!({"username": p.username, "agent": p.is_agent, "owner": p.owner, "admin": p.admin, "disabled": p.disabled, "verified": p.verified})).collect::<Vec<_>>())
}

/// Send an item to someone's inbox (`Session::send_item_async`).
pub async fn send_item<T: AsyncTransport>(s: &mut Session<T>, vault: &str, id: &str, to: &str, expires: Option<u64>) -> Result<(), Error> {
    s.send_item_async(&vault_id(vault)?, &item_id(id)?, to, expires).await
}

/// What a link to an item can carry, to pick from: `[{id, label, secret}]` (`Item::share_parts`).
pub fn share_parts<T: AsyncTransport>(s: &Session<T>, vault: &str, id: &str) -> Result<Value, Error> {
    let it = s.vaults.get(&vault_id(vault)?).and_then(|v| v.get(&item_id(id).ok()?)).ok_or(Error::NotFound("that item".into()))?;
    Ok(json!(it.share_parts()))
}

/// A link to an item with only `parts` of it (`Session::link_item_async`), on the default link page.
pub async fn link_item<T: AsyncTransport>(s: &Session<T>, server: &str, vault: &str, id: &str, parts: &[String], expires_in: u64, one_view: bool) -> Result<String, Error> {
    s.link_item_async("", server.trim().trim_end_matches('/'), &vault_id(vault)?, &item_id(id)?, Some(parts), expires_in, one_view).await
}

/// The links this account made that still open, newest first (`Session::links_async`): `[{id, title, shows, url,
/// expires, views_left}]`; `title` and `url` null for one an app from before titles were kept made.
pub async fn links<T: AsyncTransport>(s: &Session<T>) -> Result<Value, Error> {
    let list = s.links_async().await?;
    Ok(json!(
        list.into_iter()
            .map(|l| {
                let n = l.note.as_ref();
                json!({"id": l.id.to_string(), "title": n.map(|n| &n.title), "shows": n.map(|n| n.shows.as_slice()).unwrap_or_default(), "url": n.map(|n| &n.url), "expires": l.expires, "views_left": l.views_left})
            })
            .collect::<Vec<_>>()
    ))
}

/// Stop one of this account's links from opening (`Session::delete_link_async`).
pub async fn delete_link<T: AsyncTransport>(s: &Session<T>, id: &str) -> Result<(), Error> {
    s.delete_link_async(&item_id(id)?).await
}

/// The Inbox: the teams inviting the account, as of its last sync, then its messages, newest first
/// (`Session::inbox_entries_async`): `[{id, from, verified, agent, expires, team | item | text | unreadable}]`; `agent`: it's
/// from one of your own agents; `team`: the team's name, and `id` is what `team_do` joins or declines.
pub async fn inbox<T: AsyncTransport>(s: &mut Session<T>) -> Result<Value, Error> {
    let list = s.inbox_entries_async().await?;
    let invites = s.team_invites.iter().map(|i| json!({"id": i.team.to_string(), "from": i.owner, "verified": false, "agent": false, "expires": null, "team": i.name}));
    Ok(json!(
        invites
            .chain(list.into_iter().map(|e| {
                let mut v = json!({"id": e.id.map(|i| i.to_string()), "from": e.from, "verified": e.verified, "agent": e.from_agent_of_mine, "expires": e.expires});
                match e.content {
                    Ok(plaintext_client::plaintext_core::Content::Item(i)) => v["item"] = serde_json::to_value(*i).expect("serializable"),
                    Ok(plaintext_client::plaintext_core::Content::Request(t)) => v["text"] = json!(t),
                    Err(why) => v["unreadable"] = json!(why),
                }
                v
            }))
            .collect::<Vec<_>>()
    ))
}

/// Save an inbox item into `vault` (the default vault when `None`) and remove the message. Gives the new id.
pub async fn save_message<T: AsyncTransport>(s: &mut Session<T>, id: &str, vault: Option<&str>) -> Result<String, Error> {
    let into = vault.map(vault_id).transpose()?;
    Ok(s.save_message_async(&item_id(id)?, into).await?.to_string())
}

// ---------- Agents and the audit log (UI.md "Agents") ----------

/// This account's agents (`Session::agents_async`): `[{name, disabled, organizer, access: [{vault, vault_name, role,
/// expires, policy}], last_active, activity, more_activity, children: [{name, parent, vault, items, level, ask, expires,
/// last_active}]}]`, times in seconds since 1970, `activity` its latest events (see `event`) in `lang`.
pub async fn agents<T: AsyncTransport>(s: &Session<T>, lang: &str) -> Result<Value, Error> {
    let list = s.agents_async().await.map_err(server_said)?;
    Ok(json!(
        list.into_iter()
            .map(|mut a| {
                let events = std::mem::take(&mut a.activity);
                let mut v = json!(a);
                v["activity"] = json!(events.into_iter().map(|e| event(e, lang)).collect::<Vec<_>>());
                v
            })
            .collect::<Vec<_>>()
    ))
}

/// Something an agent did in a vault you own: `{seq, ts, vault_name, action, text}`, `text` the whole line, its name
/// first, in `lang`, as the ffi gives the apps (`AgentEvent`).
fn event(e: plaintext_client::AgentEvent, lang: &str) -> Value {
    use plaintext_client::l10n;
    let vault_name = if e.vault_missing { l10n::lookup(l10n::NO_VAULT, lang) } else { e.vault_name };
    json!({ "seq": e.seq, "ts": e.ts, "vault_name": vault_name, "action": e.action, "text": e.line.say(lang) })
}

/// The page of agent `name`'s activity in the vaults you own before event `before` (its `seq`): `{events, more}`.
pub async fn agent_activity<T: AsyncTransport>(s: &Session<T>, name: &str, before: Option<u64>, lang: &str) -> Result<Value, Error> {
    let (events, more) = s.agent_activity_async(name, before, plaintext_client::ACTIVITY_PAGE).await.map_err(server_said)?;
    Ok(json!({ "events": events.into_iter().map(|e| event(e, lang)).collect::<Vec<_>>(), "more": more }))
}

/// Delete agent `name`'s activity in the vaults you own; each vault's log says it was cleared.
pub async fn clear_agent_activity<T: AsyncTransport>(s: &Session<T>, name: &str) -> Result<(), Error> {
    s.clear_agent_activity_async(name).await.map_err(server_said)
}

/// Remove child agent `name` (`PARENT.NAME`) of one of this account's agents for good: its key stops working and its
/// vault of copies goes (`Session::remove_child_async`).
pub async fn remove_child<T: AsyncTransport>(s: &mut Session<T>, name: &str) -> Result<(), Error> {
    s.remove_child_async(name).await.map_err(server_said)
}

/// Your agents' sessions waiting for you to let them into a vault that asks you first (DESIGN "Agents"), oldest first:
/// `[{id, agent, vault, vault_name, asked, session}]`, `vault_name` empty when this device hasn't the vault, `asked` in
/// seconds since 1970, `session` the code the agent shows where it waits.
pub async fn approvals<T: AsyncTransport>(s: &Session<T>) -> Result<Value, Error> {
    let list = s.approvals_async().await.map_err(server_said)?;
    Ok(json!(
        list.into_iter()
            .map(|a| json!({ "id": a.id.to_string(), "agent": a.agent, "vault": a.vault.to_string(), "vault_name": s.vault_title(&a.vault).unwrap_or_default(), "asked": a.asked, "session": a.session }))
            .collect::<Vec<_>>()
    ))
}

/// Let one of `approvals`' sessions into its vault (for as long as an approval lasts), or turn it down. False: it
/// isn't waiting any more (the session ended, or it asked again), so there's nothing to answer.
pub async fn answer_approval<T: AsyncTransport>(s: &Session<T>, id: &str, allow: bool) -> Result<bool, Error> {
    match s.answer_approval_async(&item_id(id)?, allow).await {
        Err(Error::Server(404, _) | Error::NotFound(_)) => Ok(false),
        r => r.map(|()| true).map_err(server_said),
    }
}

/// What an agent may do in a vault (`Policy` as the apps send it: `{contents, changes, tags, ask, compare}`), with
/// compare kept to names only, as `Policy::parse` keeps it (DESIGN "Agents").
fn policy_of(v: Value) -> Result<Policy, Error> {
    let mut p: Policy = serde_json::from_value(v).map_err(|_| Error::Refused("bad JSON from the extension".into()))?;
    p.compare &= p.contents == Contents::Names;
    Ok(p)
}

/// Make an agent with access to each of `vaults` (`[{vault, policy}]`, see `policy_of`), for `expires_in` seconds or
/// for good, as the apps do (`Session::new_agent_with_async`): `{key, warning}`, the key shown once. Once the agent
/// exists its key always comes back; what failed after that is the warning.
pub async fn create_agent<T: AsyncTransport>(s: &mut Session<T>, name: &str, vaults: &str, expires_in: Option<u32>) -> Result<Value, Error> {
    let list: Vec<Value> = serde_json::from_str(vaults).map_err(|_| Error::Refused("bad JSON from the extension".into()))?;
    let grants = list.into_iter().map(|g| Ok((vault_id(g["vault"].as_str().unwrap_or_default())?, policy_of(g["policy"].clone())?))).collect::<Result<Vec<_>, Error>>()?;
    if !core::identity::valid_username(&name.trim().to_lowercase()) {
        return Err(Error::Refused("a name has lowercase letters, digits, dots, dashes or underscores".into()));
    }
    let expires = expires_in.map(|e| now() + u64::from(e));
    let (key, warning) = s.new_agent_with_async(name, &grants, false, expires, |e| said(&e)).await.map_err(|e| match e {
        // Its answer may be what got lost, with the agent made: the list says.
        Error::Network(_) => Error::Refused(format!("Couldn't reach your Plaintext server, so it may or may not have made {}. Look for it in your agents before you try again.", name.trim().to_lowercase())),
        e => server_said(e),
    })?;
    Ok(json!({ "key": key, "warning": warning }))
}

/// Give one of this account's agents `vault` as `policy` says (see `policy_of`), or change what it may do there, until
/// `expires` (seconds since 1970) or for good (`Session::set_agent_access_async`).
pub async fn set_agent_access<T: AsyncTransport>(s: &mut Session<T>, vault: &str, name: &str, policy: &str, expires: Option<u64>) -> Result<(), Error> {
    let policy = policy_of(serde_json::from_str(policy).map_err(|_| Error::Refused("bad JSON from the extension".into()))?)?;
    s.set_agent_access_async(&vault_id(vault)?, name, policy, expires).await.map_err(server_said)
}

/// Turn off one of this account's agents for good (`Session::disable_agent_async`).
pub async fn disable_agent<T: AsyncTransport>(s: &Session<T>, name: &str) -> Result<(), Error> {
    s.disable_agent_async(name).await.map_err(server_said)
}

/// A vault's activity, newest first, as the server keeps it (the last 1,000; owners
/// only): `[{ts, username, action, text}]`, `ts` in seconds, `action` in the apps' words, with the titles of the items it
/// names, and `text` the whole line, their name first, in `lang` (`de`, `pt-BR`: the page's).
pub async fn audit<T: AsyncTransport>(s: &Session<T>, vault: &str, lang: &str) -> Result<Value, Error> {
    let id = vault_id(vault)?;
    let log = s.audit_async(&id).await.map_err(server_said)?;
    Ok(json!(log.into_iter().map(|e| {
        let username = core::api::safe_text(&e.username, 64, false);
        let line = s.describe_line(&id, &username, &e.action, &e.items, &e.deleted);
        json!({ "ts": e.ts, "username": username, "action": core::api::safe_text(&line.predicate(), 200, false), "text": line.say(lang) })
    }).collect::<Vec<_>>()))
}

// ---------- Teams (DESIGN "Teams", UI.md "People") ----------

/// The account's team and the teams inviting it: `{team: {id, name, owner, is_owner, seats, asked, until, paid, members:
/// [{username, joined, last_active, covered, verified, is_me}], invited, checkout, manage, bought} | null, invites:
/// [{team, name, owner}]}`, times in seconds since 1970 (`last_active` null: never). Members see no `members`, `invited`
/// or `checkout`, and `manage` only if they bought its subscription (a former owner, whose leaving cancels it).
fn team_json<T: AsyncTransport>(s: &Session<T>, v: &core::api::TeamView) -> Value {
    let team = v.team.as_ref().map(|t| {
        let members: Vec<Value> = t.members.iter().map(|m| member_json(s, m)).collect();
        json!({ "id": t.id.to_string(), "name": t.name, "owner": t.owner, "is_owner": t.owner == s.username(), "seats": t.seats, "asked": t.asked, "until": t.until, "paid": t.paid, "bought": t.bought,
            "members": members, "invited": t.invited, "checkout": t.checkout, "manage": t.manage })
    });
    let invites: Vec<Value> = v.invites.iter().map(|i| json!({ "team": i.team.to_string(), "name": i.name, "owner": i.owner })).collect();
    json!({ "team": team, "invites": invites })
}

fn member_json<T: AsyncTransport>(s: &Session<T>, m: &core::api::TeamMember) -> Value {
    let me = m.username == s.username();
    json!({ "username": m.username, "joined": m.joined, "last_active": (m.last_active > 0).then_some(m.last_active / 1000), "covered": m.covered, "verified": me || s.is_verified(&m.username), "is_me": me })
}

/// One change to teams, as the CLI's `plaintext team` makes them, by `action`: `create` (`arg`
/// `{name, seats}`), `delete`, `uninvite` (a username), `take_back` (an invite link nobody has used, by its id), `join` and `decline` (a team id), `remove` (a username),
/// `vaults` (a username: the vaults you own that list them, as this device last verified them, which removing them
/// offers to `revoke`), `leave`, `seats` (a number) and `owner` (a username). The server's refusals come in its words.
pub async fn team_do<T: AsyncTransport>(s: &mut Session<T>, action: &str, arg: &str) -> Result<Value, Error> {
    let person = arg.trim().to_lowercase();
    let id = || arg.parse::<Hex>().map_err(|_| Error::Refused("that isn't a team".into()));
    let done = match action {
        "create" => {
            let a: Value = serde_json::from_str(arg).map_err(|_| Error::Refused("a team needs a name and seats".into()))?;
            let seats = a["seats"].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
            s.create_team_async(a["name"].as_str().unwrap_or("").trim(), seats).await.map(|_| Value::Null)
        }
        "delete" => s.delete_team_async().await.map(|_| Value::Null),
        "uninvite" => s.team_uninvite_async(&person).await.map(|_| Value::Null),
        "take_back" => s.take_back_invite_async(&id()?).await.map(|_| Value::Null),
        "join" => s.join_team_async(&id()?).await.map(|_| Value::Null),
        "decline" => s.decline_team_async(&id()?).await.map(|_| Value::Null),
        "remove" => s.remove_team_member_async(&person).await.map(|_| Value::Null),
        "vaults" => return Ok(json!(s.team_vaults(&person).iter().map(Hex::to_string).collect::<Vec<_>>())),
        "leave" => s.leave_team_async().await.map(|_| Value::Null),
        "seats" => s.set_team_seats_async(arg.trim().parse().map_err(|_| Error::Refused("seats are a number".into()))?).await.map(|_| Value::Null),
        "owner" => s.set_team_owner_async(&person).await.map(|_| Value::Null),
        _ => return Err(Error::Refused("not a team action".into())),
    };
    done.map_err(server_said)
}

/// An error for people: a server's in its own words.
fn said(e: &Error) -> String {
    match e {
        Error::Server(_, m) => server_text(m),
        e => e.to_string(),
    }
}

/// A server's refusal (a name that's taken, a vault you don't own) as `refused`, in its words;
/// its session ending (401) and its own failures stay what they are.
fn server_said(e: Error) -> Error {
    match e {
        Error::Server(code @ 400..500, m) if code != 401 => Error::Refused(server_words(&m)),
        e => e,
    }
}

/// A QR code as one SVG path of unit squares on a `size` grid (no quiet zone).
pub fn qr_path(text: &str) -> Option<(usize, String)> {
    let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M).ok()?;
    let size = code.width();
    let mut d = String::new();
    for (i, c) in code.to_colors().iter().enumerate() {
        if *c == qrcode::Color::Dark {
            d.push_str(&format!("M{} {}h1v1h-1z", i % size, i / size));
        }
    }
    Some((size, d))
}

/// The text of the first QR code in a greyscale picture (`width` × `height` bytes).
pub fn read_qr(width: usize, height: usize, luma: &[u8]) -> Option<String> {
    if width == 0 || width.checked_mul(height) != Some(luma.len()) {
        return None;
    }
    let mut img = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| luma[y * width + x]);
    img.detect_grids().into_iter().find_map(|g| g.decode().ok().map(|(_, text)| text))
}

/// A file the person picked, read as `format` (`1pux`, `bitwarden`, `csv` or `cxf`, see `import::Format`).
fn read_import(format: &str, data: &[u8]) -> Result<Vec<import::Imported>, Error> {
    let format = import::Format::named(format).ok_or_else(|| Error::Refused("Plaintext can't import that kind of file.".into()))?;
    format.parse(data).map_err(|e| Error::Refused(format!("Couldn't import that file: {}.", e.0)))
}

/// What importing a file would do, before anything is written (`Session::import_plan`): each vault in it as
/// `{name, items, attachments, bytes, vault}`, where `vault` is the vault of ours it goes to, or null for a new
/// one named `name` (on a Personal or unnamed part, null means this device can't name the default vault).
pub fn import_preview<T: AsyncTransport>(s: &Session<T>, format: &str, data: &[u8]) -> Result<Value, Error> {
    let parsed = read_import(format, data)?;
    let parts = s.import_plan(&parsed);
    Ok(parts.into_iter().map(|p| json!({"name": p.name, "items": p.items, "attachments": p.attachments, "bytes": p.bytes, "vault": p.to.map(|v| v.to_string())})).collect())
}

/// One step of an import as JavaScript gets it: `{stage, done, total, bytes, bytesTotal, vault}`, `stage` being
/// `vaults`, `items`, `attachments` or `sync` (`client::ImportProgress`).
pub fn import_step(p: &plaintext_client::ImportProgress) -> Value {
    use plaintext_client::ImportStage::*;
    let stage = match p.stage {
        Vaults => "vaults",
        Items => "items",
        Attachments => "attachments",
        Sync => "sync",
    };
    json!({"stage": stage, "done": p.done, "total": p.total, "bytes": p.bytes, "bytesTotal": p.bytes_total, "vault": p.vault})
}

/// Import a file the person picked, as the apps do (`Session::import_progress_async`): `format` as `read_import`
/// takes it. Everything goes into `vault`, or with none into our vaults named as in the file (made if needed).
/// `progress` hears each step (`import_step`) and stops it before the next item by answering false. The items are
/// in this device's copy before anything is pushed, so a push or upload that fails is a `warning` to show, not an
/// error: `{items, warning, incomplete, stopped, skipped}` (`incomplete`: something isn't on the server or was left
/// out, more than links between items; `skipped`: attachments left out after an upload failed).
pub async fn import_items<T: AsyncTransport>(s: &mut Session<T>, format: &str, data: &[u8], vault: Option<&str>, progress: impl FnMut(&plaintext_client::ImportProgress) -> bool) -> Result<Value, Error> {
    let parsed = read_import(format, data)?;
    let into = vault.map(|v| writable_vault(s, v)).transpose()?;
    let unread = import::unread(&parsed);
    let r = s.import_progress_async(parsed, into, progress).await?;
    let (items, stopped, skipped) = (r.items, r.stopped, r.skipped.len());
    let incomplete = r.incomplete(unread);
    Ok(json!({"items": items, "incomplete": incomplete, "warning": r.warning(unread, format == "cxf", sentence), "stopped": stopped, "skipped": skipped}))
}

/// An error as a sentence for people, as the apps word it before an import's advice.
fn sentence(e: Error) -> String {
    match e {
        Error::Network(_) => return "Couldn't reach your Plaintext server.".into(),
        Error::Server(401, _) => return "Your session ended.".into(),
        // Only the server's own words: a proxy's error page or an empty answer would say nothing useful.
        Error::Server(code, m) => {
            let ours = serde_json::from_str::<Value>(&m).is_ok_and(|v| v["error"].as_str().is_some_and(|e| !e.trim().is_empty()));
            return if ours { server_words(&m) } else { format!("Your Plaintext server answered {code}.") };
        }
        _ => {}
    }
    let s = e.to_string();
    let mut c = s.chars();
    let first: String = c.next().map(|f| f.to_uppercase().collect()).unwrap_or_default();
    format!("{first}{}{}", c.as_str(), if s.ends_with('.') { "" } else { "." })
}

/// One vault's items, or every vault's, outside Recently Deleted (archived ones
/// too), as unencrypted Bitwarden JSON, like `plaintext export`.
pub fn export_items<T: AsyncTransport>(s: &Session<T>, vault: Option<&str>) -> Result<String, Error> {
    let vault = vault.map(vault_id).transpose()?;
    if vault.is_some_and(|v| !s.vaults.contains_key(&v)) {
        return Err(Error::NotFound("vault".into()));
    }
    let items: Vec<&Item> = s.items(vault.as_ref(), false).map(|(_, _, i)| i).collect();
    Ok(serde_json::to_string_pretty(&import::to_bitwarden(&items)).expect("JSON"))
}

/// A short code JavaScript can branch on, next to the message for people.
pub fn code(e: &Error) -> &'static str {
    match e {
        Error::Core(core::Error::Tampered) => "tampered",
        Error::Core(core::Error::BadSecretKey) => "bad_secret_key",
        Error::Core(core::Error::KeyChanged(_)) => "key_changed",
        Error::Core(_) => "core",
        Error::Server(401, _) => "signed_out",
        Error::Server(..) => "server",
        Error::Network(_) => "network",
        Error::NotFound(_) => "not_found",
        Error::Refused(_) => "refused",
    }
}

// ---------- JavaScript ----------

/// Requests go through one JavaScript function, `fetch(method, url, token, body)`
/// resolving to `[status, Uint8Array]`, which uses the browser's `fetch` with
/// redirects refused, no cookies, a timeout and a size cap (extension/lib/net.js).
pub(crate) struct Fetch {
    base: String,
    f: js_sys::Function,
}

impl AsyncTransport for Fetch {
    async fn fetch(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>), Error> {
        let args = js_sys::Array::new();
        args.push(&method.into());
        args.push(&format!("{}{path}", self.base).into());
        args.push(&token.map_or(JsValue::NULL, JsValue::from));
        args.push(&body.map_or(JsValue::UNDEFINED, |b| js_sys::Uint8Array::from(&b[..]).into()));
        let net = |e: JsValue| Error::Network(e.dyn_ref::<js_sys::Error>().map_or_else(|| "request failed".into(), |e| String::from(e.message())));
        let promise = self.f.apply(&JsValue::NULL, &args).map_err(net)?;
        let resp = wasm_bindgen_futures::JsFuture::from(js_sys::Promise::from(promise)).await.map_err(net)?;
        let resp = js_sys::Array::from(&resp);
        let status = resp.get(0).as_f64().ok_or_else(|| Error::Network("no status".into()))? as u16;
        Ok((status, js_sys::Uint8Array::new(&resp.get(1)).to_vec()))
    }

    fn login_host(&self) -> String {
        crypto::server_host(&self.base)
    }

    /// A timer's turn (not a microtask's), so the page draws and takes clicks meanwhile. None in a hidden page,
    /// which draws nothing and whose timers can wait up to a minute, or where there's no page.
    async fn pause(&self) {
        let get = |o: &JsValue, k: &str| js_sys::Reflect::get(o, &k.into()).unwrap_or(JsValue::UNDEFINED);
        let doc = get(&js_sys::global(), "document");
        if doc.is_undefined() || get(&doc, "hidden").is_truthy() {
            return;
        }
        let p = js_sys::Promise::new(&mut |resolve, _| {
            let timer = js_sys::Reflect::get(&js_sys::global(), &"setTimeout".into()).ok().and_then(|f| f.dyn_into::<js_sys::Function>().ok());
            if timer.is_none_or(|f| f.call2(&JsValue::NULL, &resolve, &0.into()).is_err()) {
                let _ = resolve.call0(&JsValue::NULL);
            }
        });
        let _ = wasm_bindgen_futures::JsFuture::from(p).await;
    }
}

pub(crate) fn js_err(e: Error) -> JsValue {
    let err = js_sys::Error::new(&e.to_string());
    err.set_name(code(&e));
    err.into()
}

type Cell = Rc<RefCell<Option<Session<Fetch>>>>;

/// One signed-in account. Calls must not overlap (the extension queues them);
/// one that does fails with `busy` instead of corrupting state.
#[wasm_bindgen]
pub struct Account(Cell);

fn transport(server: &str, fetch: js_sys::Function) -> Fetch {
    Fetch { base: server.trim().trim_end_matches('/').into(), f: fetch }
}

fn busy() -> JsValue {
    let e = js_sys::Error::new("another call is still running");
    e.set_name("busy");
    e.into()
}

/// What a move says when the other account's session ended (`target_signed_out`).
const TARGET_ENDED: &str = "The session of the account you moved it to ended. Unlock Plaintext again.";

/// `[[vault, id], …]` from JavaScript.
fn pairs(json: &str) -> Result<Vec<(Hex, Hex)>, JsValue> {
    let bad = || js_err(Error::Refused("bad JSON from the extension".into()));
    let list: Vec<(String, String)> = serde_json::from_str(json).map_err(|_| bad())?;
    list.iter().map(|(v, i)| Ok((v.parse().map_err(|_| bad())?, i.parse().map_err(|_| bad())?))).collect()
}

/// Each item's result for JavaScript: what it gave, or `{message, name}` (`code`, or `target_signed_out` for a session of
/// the other account, `true`, that ended).
fn outcomes(rs: impl Iterator<Item = Result<Value, (bool, Error)>>) -> String {
    let row = |r: Result<Value, (bool, Error)>| match r {
        Ok(v) => v,
        Err((true, Error::Server(401, _))) => json!({ "message": TARGET_ENDED, "name": "target_signed_out" }),
        Err((_, e)) => json!({ "message": e.to_string(), "name": code(&e) }),
    };
    Value::from(rs.map(row).collect::<Vec<_>>()).to_string()
}

pub(crate) fn parse(json: &str) -> Result<Value, JsValue> {
    serde_json::from_str(json).map_err(|_| js_err(Error::Refused("bad JSON from the extension".into())))
}

#[wasm_bindgen]
impl Account {
    /// Sign in for the first time on this browser. Resolves to the account;
    /// `sealedSecretKey()` then gives what to keep in `storage.local`.
    pub async fn add(fetch: js_sys::Function, server: String, password: String, secret_key: String, device: String, trust: Option<String>) -> Result<SignInResult, JsValue> {
        let (s, sealed) = add(transport(&server, fetch), &password, &secret_key, &device, trust.as_deref()).await.map_err(js_err)?;
        Ok(SignInResult::new(s, &server, STANDARD.encode(sealed)))
    }

    pub async fn unlock(fetch: js_sys::Function, server: String, password: String, sealed_secret_key: String, device: String, trust: Option<String>) -> Result<SignInResult, JsValue> {
        let sealed = STANDARD.decode(&sealed_secret_key).map_err(|_| js_err(core::Error::Tampered.into()))?;
        let s = unlock(transport(&server, fetch), &password, &sealed, &device, trust.as_deref()).await.map_err(|e| match e {
            // The password opened the Secret Key, so it's the one this browser
            // knew, but the server refused it: most likely changed on another
            // device (a clock that's off or a disabled account look the same).
            Error::Server(401, _) => {
                let err = js_sys::Error::new("The server didn't accept this password. If you changed it on another device, open Settings and add the account again with the new password and your Secret Key, without signing out first, so changes on this device are kept. Otherwise check that this computer's clock is right.");
                err.set_name("password_changed");
                err.into()
            }
            e => js_err(e),
        })?;
        Ok(SignInResult::new(s, &server, sealed_secret_key))
    }

    pub async fn resume(fetch: js_sys::Function, server: String, session_state: String) -> Result<Account, JsValue> {
        let s = resume(transport(&server, fetch), &parse(&session_state)?).await.map_err(js_err)?;
        Ok(Account(Rc::new(RefCell::new(Some(s)))))
    }

    /// Pick up a session with no network (see `restore`).
    pub fn restore(fetch: js_sys::Function, server: String, session_state: String, local_state: String) -> Result<Account, JsValue> {
        let s = restore(transport(&server, fetch), &parse(&session_state)?, &parse(&local_state)?).map_err(js_err)?;
        Ok(Account(Rc::new(RefCell::new(Some(s)))))
    }

    pub(crate) fn take(&self) -> Result<Session<Fetch>, JsValue> {
        self.0.borrow_mut().take().ok_or_else(busy)
    }

    /// What `take` took.
    pub(crate) fn put_back(&self, s: Session<Fetch>) {
        *self.0.borrow_mut() = Some(s);
    }

    pub(crate) fn with<R>(&self, f: impl FnOnce(&Session<Fetch>) -> R) -> Result<R, JsValue> {
        self.0.borrow().as_ref().map(f).ok_or_else(busy)
    }

    pub fn username(&self) -> Result<String, JsValue> {
        self.with(|s| s.username().to_string())
    }

    #[wasm_bindgen(js_name = sessionState)]
    pub fn session_state(&self) -> Result<String, JsValue> {
        self.with(|s| session_state(s).to_string())
    }

    /// The account's id in hex, which `sessionState` also carries beside the Account Key.
    #[wasm_bindgen(js_name = accountId)]
    pub fn account_id(&self) -> Result<String, JsValue> {
        self.with(|s| hex::encode(s.account.id))
    }

    /// What opens this account's history of generated values.
    pub fn generated(&self) -> Result<Generated, JsValue> {
        self.with(|s| Generated(Keys { id: s.account.id, account_key: s.account.account_key.clone() }))
    }

    /// See `own_names`, as JSON.
    #[wasm_bindgen(js_name = ownNames)]
    pub fn own_names(&self) -> Result<String, JsValue> {
        self.with(|s| own_names(s).to_string())
    }

    /// Just the session token, for the web app's logout: `sessionState` also
    /// carries the Account Key, which mustn't linger in JS strings.
    pub fn token(&self) -> Result<String, JsValue> {
        self.with(|s| s.token.clone())
    }

    #[wasm_bindgen(js_name = localState)]
    pub fn local_state(&self) -> Result<String, JsValue> {
        self.with(|s| local_state(s).to_string())
    }

    #[wasm_bindgen(js_name = loadLocal)]
    pub async fn load_local(&self, state: String) -> Result<(), JsValue> {
        let state = parse(&state)?;
        let mut s = self.take()?;
        let r = load_local(&mut s, &state).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `sync`: resolves to the problems, a JSON list of `{text, leave, vault, unsent}`
    /// (`leave`: the id of the vault it offers to leave, `vault`: the one it's
    /// about, `unsent`: the one whose changes it says can't be sent; any may be
    /// null).
    pub async fn sync(&self) -> Result<String, JsValue> {
        let mut s = self.take()?;
        let r = sync(&mut s).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|p| json!(p).to_string()).map_err(js_err)
    }

    /// The server's notice as of the last sync, `{id, text, url}` (`url` may be
    /// null), or null: show it once, as plain text from the server, and
    /// `dismissNotice` when the person has read it.
    pub fn notice(&self) -> Result<String, JsValue> {
        self.with(|s| json!(s.notice.as_ref().map(|n| json!({"id": n.id, "text": n.text, "url": n.url}))).to_string())
    }

    /// See `plan`, as JSON.
    pub fn plan(&self) -> Result<String, JsValue> {
        self.with(|s| plan(s).to_string())
    }

    /// The person has read the notice: no device shows it again.
    #[wasm_bindgen(js_name = dismissNotice)]
    pub async fn dismiss_notice(&self, id: String) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = s.dismiss_notice_async(&id).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    #[wasm_bindgen(js_name = unsentChanges)]
    pub fn unsent_changes(&self, vault: String) -> Result<String, JsValue> {
        self.with(|s| unsent_changes(s, &vault).map(|v| v.to_string()))?.map_err(js_err)
    }

    #[wasm_bindgen(js_name = discardChanges)]
    pub async fn discard_changes(&self, vault: String) -> Result<u32, JsValue> {
        let mut s = self.take()?;
        let r = discard_changes(&mut s, &vault).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|n| n as u32).map_err(js_err)
    }

    pub fn list(&self, page: Option<String>, query: String) -> Result<String, JsValue> {
        self.with(|s| json!(list(s, page.as_deref(), &query)).to_string())
    }

    pub fn fill(&self, vault: String, id: String, page: String) -> Result<String, JsValue> {
        self.with(|s| fill(s, &vault, &id, &page).map(|v| v.to_string()))?.map_err(js_err)
    }

    pub fn item(&self, vault: String, id: String) -> Result<String, JsValue> {
        self.with(|s| item(s, &vault, &id).map(|v| v.to_string()))?.map_err(js_err)
    }

    #[wasm_bindgen(js_name = saveOffer)]
    pub fn save_offer(&self, page: String, username: String, password: String) -> Result<String, JsValue> {
        self.with(|s| save_offer(s, &page, &username, &password).to_string())
    }

    #[wasm_bindgen(js_name = saveTarget)]
    pub fn save_target(&self, page: String, username: String) -> Result<Option<String>, JsValue> {
        self.with(|s| save_target(s, &page, &username))
    }

    #[wasm_bindgen(js_name = saveVault)]
    pub fn save_vault(&self, page: String, username: String) -> Result<Option<String>, JsValue> {
        self.with(|s| save_vault(s, &page, &username))
    }

    #[wasm_bindgen(js_name = saveLogin)]
    pub async fn save_login(&self, page: String, username: String, password: String) -> Result<String, JsValue> {
        let mut s = self.take()?;
        let r = save_login(&mut s, &page, &username, &password).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `leave_check`: resolves to `{name, others, only_owner, unsent, may_delete, own_login}` as JSON.
    #[wasm_bindgen(js_name = leaveCheck)]
    pub async fn leave_check(&self, vault: String) -> Result<String, JsValue> {
        let s = self.take()?;
        let r = leave_check(&s, &vault).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `leave`.
    #[wasm_bindgen(js_name = leaveVault)]
    pub async fn leave_vault(&self, vault: String) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = leave(&mut s, &vault).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    #[wasm_bindgen(js_name = setExactHost)]
    pub async fn set_exact_host(&self, vault: String, id: String, exact: bool) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = set_exact_host(&mut s, &vault, &id, exact).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }
}

#[wasm_bindgen]
pub struct SignInResult {
    account: Option<Account>,
    pending: Option<PendingSignIn>,
    sealed: String,
}

impl SignInResult {
    fn new(s: SignIn<Fetch>, server: &str, sealed: String) -> Self {
        match s {
            SignIn::Done(s) => SignInResult { account: Some(Account(Rc::new(RefCell::new(Some(s))))), pending: None, sealed },
            SignIn::Key(p) => SignInResult { account: None, pending: Some(PendingSignIn::new(p, server)), sealed },
        }
    }
}

#[wasm_bindgen]
impl SignInResult {
    /// The account, unless it needs a security key; can be taken once.
    pub fn account(&mut self) -> Option<Account> {
        self.account.take()
    }
    /// The sign-in waiting for a security key, if the account needs one; can be taken once.
    pub fn pending(&mut self) -> Option<PendingSignIn> {
        self.pending.take()
    }
    #[wasm_bindgen(js_name = sealedSecretKey)]
    pub fn sealed_secret_key(&self) -> String {
        self.sealed.clone()
    }
}

/// A sign-in waiting for the account's security key (DESIGN "Signing in with a
/// security key"): `finish` with the key's answer to `request`, or with a
/// recovery code, or after the approval page (`page`) took the key's answer.
#[wasm_bindgen]
pub struct PendingSignIn {
    p: Rc<RefCell<Option<Pending<Fetch>>>>,
    base: String,
    trust: RefCell<String>,
}

impl PendingSignIn {
    fn new(p: Pending<Fetch>, server: &str) -> Self {
        PendingSignIn { p: Rc::new(RefCell::new(Some(p))), base: server.trim().trim_end_matches('/').into(), trust: RefCell::default() }
    }
}

#[wasm_bindgen]
impl PendingSignIn {
    /// What to keep in `storage.session` (memory only: it holds the Account Unlock
    /// Key) so the background can finish after the browser stopped it.
    pub fn state(&self) -> Result<String, JsValue> {
        Ok(self.p.borrow().as_ref().ok_or_else(busy)?.state().to_string())
    }

    pub fn restore(fetch: js_sys::Function, server: String, state: String) -> Result<PendingSignIn, JsValue> {
        let p = Pending::restore(transport(&server, fetch), &parse(&state)?).map_err(js_err)?;
        Ok(PendingSignIn::new(p, &server))
    }

    /// What to ask the security key for with `navigator.credentials.get`
    /// (`key_request`), as JSON.
    pub fn request(&self) -> Result<String, JsValue> {
        Ok(key_request(self.p.borrow().as_ref().ok_or_else(busy)?).to_string())
    }

    /// The approval page's address, for browsers that won't let the extension
    /// ask the key for this server.
    pub fn page(&self) -> Result<String, JsValue> {
        Ok(format!("{}{}", self.base, self.p.borrow().as_ref().ok_or_else(busy)?.page()))
    }

    /// Sign in with the key's answer (`assertion`, JSON `{id, client_data,
    /// auth_data, signature}` in base64), a recovery code, or neither once the
    /// approval page has the key's answer (until then this fails with `not_approved`).
    pub async fn finish(&self, recovery: Option<String>, assertion: Option<String>) -> Result<Account, JsValue> {
        let assertion = assertion.map(|a| serde_json::from_str(&a)).transpose().map_err(|_| js_err(Error::Refused("The security key's answer is malformed.".into())))?;
        let mut p = self.p.borrow_mut().take().ok_or_else(busy)?;
        let r = p.finish_async(assertion, recovery.as_deref().filter(|c| !c.trim().is_empty())).await;
        let signed_in = p.signed_in();
        *self.p.borrow_mut() = Some(p);
        let (s, trust) = r.map_err(|e| {
            let (name, text) = match &e {
                Error::Server(409, _) => ("not_approved", "Your security key hasn't approved this sign-in yet. Open the approval page, touch your key there, then continue.".into()),
                Error::Server(401, m) if m.contains("recovery code") => ("bad_code", "That recovery code is wrong or already used.".into()),
                Error::Server(401, m) if m.contains("too long") => ("expired", "This sign-in took too long. Unlock again to start over.".into()),
                // The server refused the key's answer, and says why (not set up for this account, a copied key).
                Error::Server(401, m) if !signed_in => ("key_refused", m.chars().take(1).flat_map(char::to_uppercase).chain(m.chars().skip(1)).chain(['.']).collect()),
                _ => (code(&e), e.to_string()),
            };
            let err = js_sys::Error::new(&text);
            err.set_name(name);
            JsValue::from(err)
        })?;
        *self.trust.borrow_mut() = trust;
        Ok(Account(Rc::new(RefCell::new(Some(s)))))
    }

    /// After `finish`: the token that spares this browser the key next time.
    pub fn trust(&self) -> String {
        self.trust.borrow().clone()
    }
}

/// The web app's side of an account (see "The web app" above).
#[wasm_bindgen]
impl Account {
    /// Make an account and sign in (see `signup`). `secretKey()` always gives the
    /// Secret Key; `account()` is null if signing in right after failed, and
    /// `warning()` then says why.
    pub async fn signup(fetch: js_sys::Function, server: String, username: String, password: String, invite: Option<String>, device: String) -> Result<SignupResult, JsValue> {
        let r = signup(|| transport(&server, fetch.clone()), &username, &password, invite.as_deref(), &device).await.map_err(js_err)?;
        let sealed = STANDARD.encode(crypto::seal_secret_key(&password, &SecretKey::parse(&r.secret_key).map_err(|e| js_err(e.into()))?));
        Ok(SignupResult { account: r.session.ok().map(|s| Account(Rc::new(RefCell::new(Some(s))))), secret_key: r.secret_key, sealed, warning: r.warning })
    }

    /// See `save_account_login`: with the kit's PDF, dated `date` (as people read it).
    #[wasm_bindgen(js_name = saveAccountLogin)]
    pub async fn save_account_login(&self, server: String, password: String, secret_key: String, date: String) -> Result<bool, JsValue> {
        let mut s = self.take()?;
        let pdf = Zeroizing::new(kit::pdf(&secret_key, &server, s.username(), &date));
        let r = save_account_login(&mut s, &server, &password, &secret_key, Some(&pdf)).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `vaults`, as JSON.
    pub fn vaults(&self) -> Result<String, JsValue> {
        self.with(|s| json!(vaults(s)).to_string())
    }

    /// See `items`, as JSON.
    pub fn items(&self, query: String, which: String, vault: Option<String>) -> Result<String, JsValue> {
        self.with(|s| json!(items(s, &query, &which, vault.as_deref())).to_string())
    }

    /// See `nearby`, as JSON.
    pub fn nearby(&self, lat: f64, lon: f64, accuracy: f64, query: String) -> Result<String, JsValue> {
        self.with(|s| json!(nearby(s, lat, lon, accuracy, &query)).to_string())
    }

    /// See `related`, as JSON.
    pub fn related(&self, vault: String, id: String) -> Result<String, JsValue> {
        self.with(|s| related(s, &vault, &id))?.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `set_related`.
    #[wasm_bindgen(js_name = setRelated)]
    pub async fn set_related(&self, vault: String, id: String, others: Vec<String>, on: bool) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = set_related(&mut s, &vault, &id, &others, on).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `linked`, as JSON.
    pub fn linked(&self, link: String) -> Result<Option<String>, JsValue> {
        self.with(|s| linked(s, &link).map(|v| v.to_string()))
    }

    /// See `put_item`.
    #[wasm_bindgen(js_name = putItem)]
    pub async fn put_item(&self, vault: String, id: Option<String>, new: bool, item: String) -> Result<String, JsValue> {
        let mut s = self.take()?;
        let r = put_item(&mut s, &vault, id.as_deref(), new, &item).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `save_template`.
    #[wasm_bindgen(js_name = saveTemplate)]
    pub fn save_template(&self, vault: String, id: String, template: Option<String>) -> Result<(), JsValue> {
        let mut b = self.0.borrow_mut();
        let s = b.as_mut().ok_or_else(busy)?;
        save_template(s, &vault, &id, template.as_deref()).map_err(js_err)
    }

    /// See `save_here`.
    #[wasm_bindgen(js_name = saveHere)]
    pub fn save_here(&self, vault: String, id: Option<String>, new: bool, item: String) -> Result<String, JsValue> {
        let mut b = self.0.borrow_mut();
        let s = b.as_mut().ok_or_else(busy)?;
        save_here(s, &vault, id.as_deref(), new, &item).map_err(js_err)
    }

    /// See `push_vault`.
    #[wasm_bindgen(js_name = pushVault)]
    pub async fn push_vault(&self, vault: String) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = push_vault(&mut s, &vault).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    #[wasm_bindgen(js_name = setFlags)]
    pub async fn set_flags(&self, vault: String, id: String, favorite: bool, archived: bool) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = set_flags(&mut s, &vault, &id, favorite, archived).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `retag`, as JSON.
    pub async fn retag(&self, vault: Option<String>, from: String, to: Option<String>) -> Result<String, JsValue> {
        let mut s = self.take()?;
        let r = retag(&mut s, vault.as_deref(), &from, to.as_deref()).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    #[wasm_bindgen(js_name = setTrashed)]
    pub async fn set_trashed(&self, vault: String, id: String, trashed: bool) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = set_trashed(&mut s, &vault, &id, trashed).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    pub async fn purge(&self, vault: String, id: String) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = purge(&mut s, &vault, &id).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `import_preview`, as JSON. The file's bytes are wiped here once it's read.
    #[wasm_bindgen(js_name = importPreview)]
    pub fn import_preview(&self, format: String, data: Vec<u8>) -> Result<String, JsValue> {
        let data = Zeroizing::new(data);
        self.with(|s| import_preview(s, &format, &data))?.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `import_items`, as JSON. The file's bytes are wiped here once it's read. `progress`, if given, is
    /// called with each step as an object (`import_step`) while the session is taken: it may only update the
    /// page, and returning `false` stops the import (a throw doesn't).
    #[wasm_bindgen(js_name = importItems)]
    pub async fn import_items(&self, format: String, data: Vec<u8>, vault: Option<String>, progress: Option<js_sys::Function>) -> Result<String, JsValue> {
        let data = Zeroizing::new(data);
        let mut s = self.take()?;
        let tell = |p: &plaintext_client::ImportProgress| {
            let Some(f) = &progress else { return true };
            let step = js_sys::JSON::parse(&import_step(p).to_string()).unwrap_or(JsValue::NULL);
            f.call1(&JsValue::NULL, &step).map_or(true, |v| v.as_bool() != Some(false))
        };
        let r = import_items(&mut s, &format, &data, vault.as_deref(), tell).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `export_items`.
    #[wasm_bindgen(js_name = exportItems)]
    pub fn export_items(&self, vault: Option<String>) -> Result<String, JsValue> {
        self.with(|s| export_items(s, vault.as_deref()))?.map_err(js_err)
    }

    /// See `keep_password`.
    #[wasm_bindgen(js_name = keepPassword)]
    pub async fn keep_password(&self, vault: String, id: String, password: String) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = keep_password(&mut s, &vault, &id, &password).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `history`, as JSON.
    pub fn history(&self, vault: String, id: String) -> Result<String, JsValue> {
        self.with(|s| history(s, &vault, &id).map(|v| v.to_string()))?.map_err(js_err)
    }

    /// See `version`, as JSON.
    pub fn version(&self, vault: String, id: String, index: u32) -> Result<String, JsValue> {
        self.with(|s| version(s, &vault, &id, index as usize).map(|v| v.to_string()))?.map_err(js_err)
    }

    /// See `passkeys`, as JSON.
    pub fn passkeys(&self, vault: String, id: String) -> Result<String, JsValue> {
        self.with(|s| passkeys(s, &vault, &id).map(|v| v.to_string()))?.map_err(js_err)
    }

    /// See `remove_passkey`.
    #[wasm_bindgen(js_name = removePasskey)]
    pub async fn remove_passkey(&self, vault: String, id: String, credential_id: String) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = remove_passkey(&mut s, &vault, &id, &credential_id).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `set_dismissed`.
    #[wasm_bindgen(js_name = setDismissed)]
    pub async fn set_dismissed(&self, vault: String, ids: Vec<String>, finding: String, dismissed: bool, sites: &BreachedSites) -> Result<(), JsValue> {
        let sites = sites.0.clone();
        let mut s = self.take()?;
        let r = set_dismissed(&mut s, &vault, &ids, &finding, dismissed, &sites).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `restore_version`.
    #[wasm_bindgen(js_name = restoreVersion)]
    pub async fn restore_version(&self, vault: String, id: String, index: u32) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = restore_version(&mut s, &vault, &id, index as usize).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `attach_file`.
    #[wasm_bindgen(js_name = attachFile)]
    pub async fn attach_file(&self, vault: String, id: String, name: String, data: Vec<u8>) -> Result<Option<String>, JsValue> {
        let data = Zeroizing::new(data);
        let mut s = self.take()?;
        let r = attach_file(&mut s, &vault, &id, &name, &data).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `remove_file`.
    #[wasm_bindgen(js_name = removeFile)]
    pub async fn remove_file(&self, vault: String, id: String, file: String) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = remove_file(&mut s, &vault, &id, &file).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `download_file`.
    #[wasm_bindgen(js_name = downloadFile)]
    pub async fn download_file(&self, vault: String, id: String, file: String) -> Result<js_sys::Uint8Array, JsValue> {
        let s = self.take()?;
        let r = download_file(&s, &vault, &id, &file).await;
        *self.0.borrow_mut() = Some(s);
        // Copied out for JavaScript, then wiped here: wasm memory outlives a lock.
        r.map(|d| js_sys::Uint8Array::from(&Zeroizing::new(d)[..])).map_err(js_err)
    }

    /// See `move_item`: `to` is the account whose vault `toVault` is (this one, or another).
    #[wasm_bindgen(js_name = moveItem)]
    pub async fn move_item(&self, vault: String, id: String, to: &Account, to_vault: String) -> Result<String, JsValue> {
        // The other account's session ended: `target_signed_out`, so the page ends that one, not this.
        let err = |(other, e): (bool, Error)| match e {
            Error::Server(401, _) if other => {
                let err = js_sys::Error::new(TARGET_ENDED);
                err.set_name("target_signed_out");
                JsValue::from(err)
            }
            e => js_err(e),
        };
        if Rc::ptr_eq(&self.0, &to.0) {
            let mut s = self.take()?;
            let r = move_item(&mut s, None, &vault, &id, &to_vault).await;
            *self.0.borrow_mut() = Some(s);
            return r.map_err(err);
        }
        let mut s = self.take()?;
        let Some(mut t) = to.0.borrow_mut().take() else {
            *self.0.borrow_mut() = Some(s);
            return Err(busy());
        };
        let r = move_item(&mut s, Some(&mut t), &vault, &id, &to_vault).await;
        *self.0.borrow_mut() = Some(s);
        *to.0.borrow_mut() = Some(t);
        r.map_err(err)
    }

    /// See `move_items`: `items` is `[[vault, id], …]` of this account, `to` the account whose vault `toVault` is (this
    /// one, or another), `progress` hears each step as JSON. Gives `[{id} | {message, name}]` in the order given, with
    /// the name `target_signed_out` where the other account's session ended.
    #[wasm_bindgen(js_name = moveItems)]
    pub async fn move_items(&self, items: String, to: &Account, to_vault: String, progress: js_sys::Function) -> Result<String, JsValue> {
        let items = pairs(&items)?;
        let say = |v: Value| drop(progress.call1(&JsValue::NULL, &JsValue::from_str(&v.to_string())));
        let r = if Rc::ptr_eq(&self.0, &to.0) {
            let mut s = self.take()?;
            let r = move_items(&mut s, None, &items, &to_vault, say).await;
            *self.0.borrow_mut() = Some(s);
            r
        } else {
            let mut s = self.take()?;
            let Some(mut t) = to.0.borrow_mut().take() else {
                *self.0.borrow_mut() = Some(s);
                return Err(busy());
            };
            let r = move_items(&mut s, Some(&mut t), &items, &to_vault, say).await;
            *self.0.borrow_mut() = Some(s);
            *to.0.borrow_mut() = Some(t);
            r
        };
        Ok(outcomes(r.into_iter().map(|r| r.map(|id| json!({ "id": id })))))
    }

    /// See `trash_items`: `items` is `[[vault, id], …]` of this account. Gives `[null | {message, name}]` in the order given.
    #[wasm_bindgen(js_name = trashItems)]
    pub async fn trash_items(&self, items: String, trashed: bool) -> Result<String, JsValue> {
        let items = pairs(&items)?;
        let mut s = self.take()?;
        let r = trash_items(&mut s, &items, trashed).await;
        *self.0.borrow_mut() = Some(s);
        Ok(outcomes(r.into_iter().map(|r| r.map(|()| Value::Null).map_err(|e| (false, e)))))
    }

    /// See `sessions`, as JSON.
    pub async fn sessions(&self) -> Result<String, JsValue> {
        let s = self.take()?;
        let r = sessions(&s).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// Sign out another device (an id from `sessions`).
    #[wasm_bindgen(js_name = endSession)]
    pub async fn end_session(&self, id: String) -> Result<(), JsValue> {
        let s = self.take()?;
        let r = s.end_session_async(&id).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `pairing_request`: who asks, to show before `answerPairing`.
    #[wasm_bindgen(js_name = pairingRequest)]
    pub async fn pairing_request(&self, code: String) -> Result<PairingAsk, JsValue> {
        let s = self.take()?;
        let r = pairing_request(&s, &code).await;
        *self.0.borrow_mut() = Some(s);
        r.map(PairingAsk).map_err(js_err)
    }

    /// See `answer_pairing` (`sealed`: base64): `wrong_password` if `password` doesn't open it.
    #[wasm_bindgen(js_name = answerPairing)]
    pub async fn answer_pairing(&self, ask: &PairingAsk, password: String, sealed: String) -> Result<(), JsValue> {
        let sealed = b64(&sealed)?;
        let s = self.take()?;
        let r = answer_pairing(&s, &ask.0, &password, &sealed).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(password_err)
    }

    /// See `change_password` (`sealed`: base64). The server's refusal of the
    /// current password is `wrong_password`, never `signed_out`: the session lives on.
    #[wasm_bindgen(js_name = changePassword)]
    pub async fn change_password(&self, old: String, new: String, sealed: String) -> Result<(), JsValue> {
        let sealed = b64(&sealed)?;
        let s = self.take()?;
        let r = change_password(&s, &old, &new, &sealed).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(password_err)
    }

    /// See `signin_keys`, as JSON.
    #[wasm_bindgen(js_name = signinKeys)]
    pub async fn signin_keys(&self) -> Result<String, JsValue> {
        let s = self.take()?;
        let r = signin_keys(&s).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `signin_key_challenge`, as JSON `{rpId, ts, challenge}`.
    #[wasm_bindgen(js_name = signinKeyChallenge)]
    pub fn signin_key_challenge(&self) -> Result<String, JsValue> {
        self.with(|s| signin_key_challenge(s, now_ms()).to_string())
    }

    /// See `change_signin_keys` (`sealed`: base64), as JSON `{codes, trust}`.
    #[wasm_bindgen(js_name = changeSigninKeys)]
    pub async fn change_signin_keys(&self, password: String, sealed: String, ts: f64, action: String) -> Result<String, JsValue> {
        let sealed = b64(&sealed)?;
        let s = self.take()?;
        let r = change_signin_keys(&s, &password, &sealed, ts as u64, &action).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(password_err)
    }

    /// See `delete_check`, as JSON `{limited, plan, billed}`.
    #[wasm_bindgen(js_name = deleteCheck)]
    pub async fn delete_check(&self) -> Result<String, JsValue> {
        let s = self.take()?;
        let r = delete_check(&s).await;
        *self.0.borrow_mut() = Some(s);
        Ok(r.to_string())
    }

    /// See `delete_account` (`sealed`: base64). The server's refusals (the only
    /// owner of a vault others use, say) come as `refused`, in its words.
    #[wasm_bindgen(js_name = deleteAccount)]
    pub async fn delete_account(&self, password: String, sealed: String, username: String) -> Result<(), JsValue> {
        let sealed = b64(&sealed)?;
        let mut s = self.take()?;
        let r = delete_account(&mut s, &password, &sealed, &username).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(password_err)
    }

    /// See `create_vault`.
    #[wasm_bindgen(js_name = createVault)]
    pub async fn create_vault(&self, name: String) -> Result<String, JsValue> {
        let mut s = self.take()?;
        let r = create_vault(&mut s, &name).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    #[wasm_bindgen(js_name = renameVault)]
    pub async fn rename_vault(&self, vault: String, name: String) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = rename_vault(&mut s, &vault, &name).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `members`, as JSON.
    pub fn members(&self, vault: String) -> Result<String, JsValue> {
        self.with(|s| members(s, &vault).map(|v| v.to_string()))?.map_err(js_err)
    }

    /// See `share_vault` (`expires`: seconds since 1970, or null).
    #[wasm_bindgen(js_name = shareVault)]
    pub async fn share_vault(&self, vault: String, username: String, role: String, expires: Option<f64>) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = share_vault(&mut s, &vault, &username, &role, expires.map(|e| e as u64)).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `add_member`.
    #[wasm_bindgen(js_name = addMember)]
    pub async fn add_member(&self, vault: String, username: String, role: String) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = add_member(&mut s, &vault, &username, &role).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    pub async fn revoke(&self, vault: String, username: String) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = revoke(&mut s, &vault, &username).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `find_person`, as JSON.
    #[wasm_bindgen(js_name = findPerson)]
    pub async fn find_person(&self, username: String) -> Result<String, JsValue> {
        let mut s = self.take()?;
        let r = find_person(&mut s, &username).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// After comparing fingerprints in person.
    #[wasm_bindgen(js_name = markVerified)]
    pub async fn mark_verified(&self, username: String) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = s.mark_verified_async(&username).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// Someone's scanned code (`Session::verify_scanned_async`). Gives their username.
    #[wasm_bindgen(js_name = verifyScanned)]
    pub async fn verify_scanned(&self, code: String) -> Result<String, JsValue> {
        let mut s = self.take()?;
        let r = s.verify_scanned_async(&code).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `me`, as JSON.
    pub fn me(&self) -> Result<String, JsValue> {
        self.with(|s| me(s).to_string())
    }

    /// See `people_page`, as JSON.
    #[wasm_bindgen(js_name = peoplePage)]
    pub async fn people_page(&self, server: String) -> Result<String, JsValue> {
        let s = self.take()?;
        let r = people_page(&s, &server).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `people_to_add`, as JSON.
    #[wasm_bindgen(js_name = peopleToAdd)]
    pub async fn people_to_add(&self, vault: String) -> Result<String, JsValue> {
        let s = self.take()?;
        let r = people_to_add(&s, &vault).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `add_people`.
    #[wasm_bindgen(js_name = addPeople)]
    pub async fn add_people(&self, server: String, what: String) -> Result<Option<String>, JsValue> {
        let mut s = self.take()?;
        let r = add_people(&mut s, &server, &what).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// Admins disable anyone; owners disable their agents.
    #[wasm_bindgen(js_name = disableUser)]
    pub async fn disable_user(&self, username: String) -> Result<(), JsValue> {
        let s = self.take()?;
        let r = s.disable_user_async(&username).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// The admin turns a disabled account back on, only that one: its agents stay off.
    #[wasm_bindgen(js_name = enableUser)]
    pub async fn enable_user(&self, username: String) -> Result<(), JsValue> {
        let s = self.take()?;
        let r = s.enable_user_async(&username).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// The admin deletes a disabled account for good. `password` and `sealed` (base64) are the admin's own.
    #[wasm_bindgen(js_name = deleteUser)]
    pub async fn delete_user(&self, username: String, password: String, sealed: String) -> Result<(), JsValue> {
        let sealed = b64(&sealed)?;
        let s = self.take()?;
        let r = delete_user(&s, &username, &password, &sealed).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(password_err)
    }

    /// See `send_item` (`expires`: seconds since 1970, or null).
    #[wasm_bindgen(js_name = sendItem)]
    pub async fn send_item(&self, vault: String, id: String, to: String, expires: Option<f64>) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = send_item(&mut s, &vault, &id, &to, expires.map(|e| e as u64)).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `share_parts`, as JSON.
    #[wasm_bindgen(js_name = shareParts)]
    pub fn share_parts(&self, vault: String, id: String) -> Result<String, JsValue> {
        self.with(|s| share_parts(s, &vault, &id).map(|v| v.to_string()))?.map_err(js_err)
    }

    /// See `link_item` (`parts`: ids from `share_parts`; `expires_in`: seconds from now).
    #[wasm_bindgen(js_name = linkItem)]
    pub async fn link_item(&self, server: String, vault: String, id: String, parts: Vec<String>, expires_in: f64, one_view: bool) -> Result<String, JsValue> {
        let s = self.take()?;
        let r = link_item(&s, &server, &vault, &id, &parts, expires_in as u64, one_view).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `links`, as JSON.
    pub async fn links(&self) -> Result<String, JsValue> {
        let s = self.take()?;
        let r = links(&s).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `delete_link`.
    #[wasm_bindgen(js_name = deleteLink)]
    pub async fn delete_link(&self, id: String) -> Result<(), JsValue> {
        let s = self.take()?;
        let r = delete_link(&s, &id).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `inbox`, as JSON.
    pub async fn inbox(&self) -> Result<String, JsValue> {
        let mut s = self.take()?;
        let r = inbox(&mut s).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `save_message`.
    #[wasm_bindgen(js_name = saveMessage)]
    pub async fn save_message(&self, id: String, vault: Option<String>) -> Result<String, JsValue> {
        let mut s = self.take()?;
        let r = save_message(&mut s, &id, vault.as_deref()).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// Dismiss an inbox message.
    #[wasm_bindgen(js_name = dismissMessage)]
    pub async fn dismiss_message(&self, id: String) -> Result<(), JsValue> {
        let id = item_id(&id).map_err(js_err)?;
        let s = self.take()?;
        let r = s.delete_message_async(&id).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }
}

/// Agents and the audit log (see "Agents and the audit log" above).
#[wasm_bindgen]
impl Account {
    /// See `agents`, as JSON.
    pub async fn agents(&self, lang: String) -> Result<String, JsValue> {
        let s = self.take()?;
        let r = agents(&s, &lang).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `agent_activity`, as JSON (`before`: an event's `seq`).
    #[wasm_bindgen(js_name = agentActivity)]
    pub async fn agent_activity(&self, name: String, before: Option<f64>, lang: String) -> Result<String, JsValue> {
        let s = self.take()?;
        let r = agent_activity(&s, &name, before.map(|b| b as u64), &lang).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `clear_agent_activity`.
    #[wasm_bindgen(js_name = clearAgentActivity)]
    pub async fn clear_agent_activity(&self, name: String) -> Result<(), JsValue> {
        let s = self.take()?;
        let r = clear_agent_activity(&s, &name).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `remove_child`.
    #[wasm_bindgen(js_name = removeChild)]
    pub async fn remove_child(&self, name: String) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = remove_child(&mut s, &name).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `approvals`, as JSON.
    pub async fn approvals(&self) -> Result<String, JsValue> {
        let s = self.take()?;
        let r = approvals(&s).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `answer_approval`.
    #[wasm_bindgen(js_name = answerApproval)]
    pub async fn answer_approval(&self, id: String, allow: bool) -> Result<bool, JsValue> {
        let s = self.take()?;
        let r = answer_approval(&s, &id, allow).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `create_agent`: `{key, warning}` as JSON.
    #[wasm_bindgen(js_name = createAgent)]
    pub async fn create_agent(&self, name: String, vaults: String, expires_in: Option<u32>) -> Result<String, JsValue> {
        let mut s = self.take()?;
        let r = create_agent(&mut s, &name, &vaults, expires_in).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `set_agent_access` (`policy` as JSON, `expires`: seconds since 1970, or null).
    #[wasm_bindgen(js_name = setAgentAccess)]
    pub async fn set_agent_access(&self, vault: String, name: String, policy: String, expires: Option<f64>) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = set_agent_access(&mut s, &vault, &name, &policy, expires.map(|e| e as u64)).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `disable_agent`.
    #[wasm_bindgen(js_name = disableAgent)]
    pub async fn disable_agent(&self, name: String) -> Result<(), JsValue> {
        let s = self.take()?;
        let r = disable_agent(&s, &name).await;
        *self.0.borrow_mut() = Some(s);
        r.map_err(js_err)
    }

    /// See `team_do`: what it gives, as JSON.
    #[wasm_bindgen(js_name = teamDo)]
    pub async fn team_do(&self, action: String, arg: String) -> Result<String, JsValue> {
        let mut s = self.take()?;
        let r = team_do(&mut s, &action, &arg).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `audit`, as JSON.
    pub async fn audit(&self, vault: String, lang: String) -> Result<String, JsValue> {
        let s = self.take()?;
        let r = audit(&s, &vault, &lang).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }
}

/// Have I Been Pwned's refusal, never the vault server's: no signing out on its 401.
fn breach_err(e: Error) -> JsValue {
    let err = js_sys::Error::new(&e.to_string());
    err.set_name(if matches!(e, Error::Server(..)) { "server" } else { code(&e) });
    err.into()
}

/// Items of one or more accounts made into one (`merge_items`): `add` each account, then name an item by which one it's
/// in (the first added is 0), its vault and its id, `[0, "…", "…"]`.
#[wasm_bindgen]
#[derive(Default)]
pub struct Merge(Vec<Cell>);

#[wasm_bindgen]
impl Merge {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Merge {
        Merge::default()
    }

    pub fn add(&mut self, account: &Account) {
        self.0.push(account.0.clone());
    }

    /// See `merge_preview`: `items` is `[[n, vault, id], …]`.
    pub fn preview(&self, items: &str) -> Result<String, JsValue> {
        let items = self.places(items)?;
        let held: Vec<_> = self.0.iter().map(|c| c.borrow()).collect();
        let s = held.iter().map(|c| c.as_ref().ok_or_else(busy)).collect::<Result<Vec<_>, _>>()?;
        Ok(merge_preview(&s, &items).to_string())
    }

    /// See `merge_items`: `items` is `[[n, vault, id], …]`, the one to keep first. Gives `[null | {message, name}]` for
    /// each of the others.
    pub async fn run(&self, items: String) -> Result<String, JsValue> {
        let items = self.places(&items)?;
        let mut held = vec![];
        for c in &self.0 {
            match c.borrow_mut().take() {
                Some(s) => held.push(s),
                None => break,
            }
        }
        let r = if held.len() == self.0.len() && !items.is_empty() { Some(merge_items(&mut held.iter_mut().collect::<Vec<_>>(), items[0], &items[1..]).await) } else { None };
        for (c, s) in self.0.iter().zip(held) {
            *c.borrow_mut() = Some(s);
        }
        let r = r.ok_or_else(busy)?.map_err(js_err)?;
        Ok(outcomes(r.into_iter().map(|r| r.map(|()| Value::Null).map_err(|e| (false, e)))))
    }

    fn places(&self, json: &str) -> Result<Vec<At>, JsValue> {
        let bad = || js_err(Error::Refused("bad JSON from the extension".into()));
        let list: Vec<(usize, String, String)> = serde_json::from_str(json).map_err(|_| bad())?;
        list.iter().map(|(n, v, i)| Ok((Some(*n).filter(|n| *n < self.0.len()).ok_or_else(bad)?, v.parse().map_err(|_| bad())?, i.parse().map_err(|_| bad())?))).collect()
    }
}

/// Have I Been Pwned's list of breached sites (`plaintext_client::breached_sites`), for `Watchtower::report`: the whole
/// list, so nobody learns which sites a person has.
#[wasm_bindgen]
#[derive(Default)]
pub struct BreachedSites(Rc<core::findings::SiteBreaches>);

#[wasm_bindgen]
impl BreachedSites {
    /// None of them, while the breach check is off.
    #[wasm_bindgen(constructor)]
    pub fn new() -> BreachedSites {
        BreachedSites::default()
    }

    /// `fetch` as in `Watchtower::breaches`.
    pub async fn load(fetch: js_sys::Function) -> Result<BreachedSites, JsValue> {
        let t = transport(plaintext_client::SITES_API, fetch);
        plaintext_client::breached_sites_async(&t).await.map(|l| BreachedSites(Rc::new(l))).map_err(breach_err)
    }
}

/// Watchtower over every unlocked account (UI.md "Watchtower"): `add` each one,
/// then `report`, or `breaches` for the opt-in breach check. It holds a copy of
/// their items, so `free` it once done; it never holds an account, so a breach
/// check doesn't keep the accounts busy while it waits on the network.
#[wasm_bindgen]
#[derive(Default)]
pub struct Watchtower {
    rows: Vec<(String, Hex, Hex, Item, bool)>,
    own: BTreeSet<String>,
    sites: Rc<core::findings::SiteBreaches>,
}

#[wasm_bindgen]
impl Watchtower {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Watchtower {
        Watchtower::default()
    }

    /// An account's items, under its `key`.
    pub fn add(&mut self, key: String, account: &Account) -> Result<(), JsValue> {
        let (rows, own): (Vec<_>, _) = account.with(|s| (watch_rows(s).map(|(v, i, it, w)| (key.clone(), v, i, it.clone(), w)).collect(), s.own_passwords()))?;
        self.rows.extend(rows);
        self.own.extend(own);
        Ok(())
    }

    /// Look for breached sites too, by this list.
    #[wasm_bindgen(js_name = breachedSites)]
    pub fn breached_sites(&mut self, sites: &BreachedSites) {
        self.sites = sites.0.clone();
    }

    fn rows(&self) -> impl Iterator<Item = (&str, Hex, Hex, &Item, bool)> {
        self.rows.iter().map(|(k, v, i, it, w)| (k.as_str(), *v, *i, it, *w))
    }

    /// See `watchtower`, as JSON.
    pub fn report(&self) -> String {
        watchtower(self.rows(), &self.sites).to_string()
    }

    /// See `breaches`, as JSON. `fetch` is `fetch(method, url)` resolving to
    /// `[status, Uint8Array]`; one that throws (Plaintext locked) stops it.
    pub async fn breaches(&self, fetch: js_sys::Function) -> Result<String, JsValue> {
        let t = transport(plaintext_client::BREACH_API, fetch);
        breaches(&t, self.rows(), &self.own).await.map(|v| json!(v).to_string()).map_err(breach_err)
    }
}

/// A server's error body (`{"error": "..."}`) as its plain words.
fn server_text(raw: &str) -> String {
    serde_json::from_str::<Value>(raw).ok().and_then(|v| v["error"].as_str().map(String::from)).unwrap_or_else(|| raw.trim().into())
}

/// `server_text`, capitalized, as a sentence.
fn server_words(raw: &str) -> String {
    let m = server_text(raw);
    let mut c = m.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect::<String>() + ".")
}

/// Changing the password or deleting the account: a password the sealed Secret
/// Key doesn't open is `wrong_password`; one it opens but the server refuses
/// (changed already, here or elsewhere) is `password_refused`; any other 401 is
/// the session ending, `signed_out`. The server's refusals (409: the only owner of
/// a vault others use, say; 403: a session the security key didn't approve itself)
/// come as `refused`, in its words.
fn password_err(e: Error) -> JsValue {
    let named = |name: &str, text: &str| {
        let err = js_sys::Error::new(text);
        err.set_name(name);
        JsValue::from(err)
    };
    match e {
        Error::Core(core::Error::Tampered) => named("wrong_password", "That's not this account's password. Check it, then try again."),
        Error::Server(401, m) if m.contains("re-enter") => named(
            "password_refused",
            "The server didn't take this password: it may have been changed already, here or on another device, or this computer's clock is off. Lock Plaintext, then unlock it with the newest password.",
        ),
        Error::Server(403 | 409, m) => js_err(Error::Refused(server_words(&m))),
        e => js_err(e),
    }
}

#[wasm_bindgen]
pub struct SignupResult {
    account: Option<Account>,
    secret_key: String,
    sealed: String,
    warning: Option<String>,
}

#[wasm_bindgen]
impl SignupResult {
    /// The signed-in account, unless signing in right after signup failed; can be taken once.
    pub fn account(&mut self) -> Option<Account> {
        self.account.take()
    }
    #[wasm_bindgen(js_name = secretKey)]
    pub fn secret_key(&self) -> String {
        self.secret_key.clone()
    }
    #[wasm_bindgen(js_name = sealedSecretKey)]
    pub fn sealed_secret_key(&self) -> String {
        self.sealed.clone()
    }
    pub fn warning(&self) -> Option<String> {
        self.warning.clone()
    }
}

/// A code this browser shows to be signed in from a signed-in phone: show
/// `code()` as a QR code, then `wait()` until it gives the sign-in.
#[wasm_bindgen]
pub struct Pairing(plaintext_client::Pairing<Fetch>);

#[wasm_bindgen]
impl Pairing {
    pub async fn start(fetch: js_sys::Function, server: String, device: String) -> Result<Pairing, JsValue> {
        start_pairing(transport(&server, fetch), &server, &device).await.map(Pairing).map_err(js_err)
    }

    /// What the signed-in device scans.
    pub fn code(&self) -> String {
        self.0.code.encode()
    }

    /// See `wait_pairing`: the sign-in as JSON, or undefined to wait again.
    pub async fn wait(&self) -> Result<Option<String>, JsValue> {
        Ok(wait_pairing(&self.0).await.map_err(js_err)?.map(|v| v.to_string()))
    }
}

/// A new device's code, checked by `Account.pairingRequest`: who asks.
#[wasm_bindgen]
pub struct PairingAsk(plaintext_client::PairingRequest);

#[wasm_bindgen]
impl PairingAsk {
    /// The name the new device gave, as plain text.
    pub fn device(&self) -> String {
        self.0.device.clone()
    }
    /// The address it asked from, as the server saw it ("" for a loopback one).
    pub fn ip(&self) -> String {
        self.0.ip.clone()
    }
}

/// The item kinds the editor offers, in picker order: `[[id, name]]` as JSON.
#[wasm_bindgen(js_name = itemKinds)]
pub fn item_kinds() -> String {
    json!(core::item::KINDS.iter().map(|(id, name, _)| [id, name]).collect::<Vec<_>>()).to_string()
}

/// The id for a new item, made when its editor opens: see `put_item`.
#[wasm_bindgen(js_name = newItemId)]
pub fn new_item_id() -> String {
    core::new_item_id().to_string()
}

/// *Copy item link* (UI.md): the address that opens an item, in the web app at `page` or, without it, in the apps.
#[wasm_bindgen(js_name = itemLink)]
pub fn item_link(page: Option<String>, vault: String, id: String) -> Option<String> {
    Some(core::link::item_link(page.as_deref(), &vault.parse().ok()?, &id.parse().ok()?))
}

/// Whether this is an item link, in either form.
#[wasm_bindgen(js_name = isItemLink)]
pub fn is_item_link(link: String) -> bool {
    core::link::parse(&link).is_some()
}

/// A new, empty item of `kind` with its built-in fields, as JSON.
#[wasm_bindgen(js_name = itemTemplate)]
pub fn item_template(kind: String) -> String {
    serde_json::to_string(&core::item::template(&kind)).expect("serializable")
}

/// Settings' *New logins fill only on their subdomain* (on until the page says): what `itemTemplate`, `itemFromTemplate`
/// and `saveLogin` give a new login.
#[wasm_bindgen(js_name = setNewLoginsExact)]
pub fn set_new_logins_exact(on: bool) {
    core::item::set_new_logins_exact(on);
}

/// A new, empty item from someone's template (one of `vaults`' `templates`), as JSON.
#[wasm_bindgen(js_name = itemFromTemplate)]
pub fn item_from_template(template: String) -> Result<String, JsValue> {
    let t: core::template::Template = serde_json::from_str(&template).map_err(|_| js_err(Error::Refused("that template is malformed".into())))?;
    Ok(json!(t.item()).to_string())
}

/// *Save as template*: a new template with this item's fields, never what's in them, as JSON, to change and save.
#[wasm_bindgen(js_name = templateFromItem)]
pub fn template_from_item(item: String) -> Result<String, JsValue> {
    let it: Item = serde_json::from_str(&item).map_err(|_| js_err(Error::Refused("that item is malformed".into())))?;
    let mut j = json!(core::template::Template::of(&it));
    j["id"] = json!(core::new_item_id());
    Ok(j.to_string())
}

/// The pictures a template can have, in picker order: `[[id, name]]` as JSON.
#[wasm_bindgen(js_name = templateIcons)]
pub fn template_icons() -> String {
    json!(core::template::ICONS).to_string()
}

/// What to call a kind that isn't built in (`core::template::own_kind`), as it is, never translated.
#[wasm_bindgen(js_name = ownKind)]
pub fn own_kind(kind: String) -> Option<String> {
    core::template::own_kind(&kind)
}

/// What to keep for what was typed in a `date` or `month_year` field (`core::dates::read`). `sample` is how the browser
/// writes 22 November 2033 as a short date.
#[wasm_bindgen(js_name = dateRead)]
pub fn date_read(kind: &str, text: &str, sample: &str) -> String {
    core::dates::read(kind, text, sample)
}

/// How a kept one is shown for editing, in that format (`core::dates`).
#[wasm_bindgen(js_name = dateShown)]
pub fn date_shown(kind: &str, value: &str, sample: &str) -> String {
    core::dates::show(kind, value, sample)
}

/// What to type there, such as `DD/MM/YYYY`.
#[wasm_bindgen(js_name = dateHint)]
pub fn date_hint(kind: &str, sample: &str) -> String {
    core::dates::hint(kind, sample)
}

fn b64(s: &str) -> Result<Vec<u8>, JsValue> {
    STANDARD.decode(s).map_err(|_| js_err(core::Error::Tampered.into()))
}

/// Seal a session (`Account.sessionState()`) for a security key: its PRF
/// output and credential id in base64. The copy, in base64.
#[wasm_bindgen(js_name = sealForKey)]
pub fn js_seal_for_key(session_state: String, output: String, cred: String) -> Result<String, JsValue> {
    Ok(STANDARD.encode(seal_for_key(&parse(&session_state)?, &b64(&output)?, &b64(&cred)?).map_err(js_err)?))
}

/// The session state in a security key's copy, for `Account.resume`. Fails
/// with `tampered` if this key's output doesn't open it.
#[wasm_bindgen(js_name = openForKey)]
pub fn js_open_for_key(account_id: String, output: String, cred: String, sealed: String) -> Result<String, JsValue> {
    Ok(open_for_key(&account_id, &b64(&output)?, &b64(&cred)?, &b64(&sealed)?).map_err(js_err)?.to_string())
}

/// See `pin_set`; `sessions` is `{account: sessionState}` as JSON, and so is the answer, `{kept, sealed}`.
#[wasm_bindgen(js_name = pinSet)]
pub fn js_pin_set(pin: String, sessions: String) -> Result<String, JsValue> {
    Ok(pin_set(&Zeroizing::new(pin), &by_account(&sessions)?).map_err(js_err)?.to_string())
}

/// See `pin_arm`.
#[wasm_bindgen(js_name = pinArm)]
pub fn js_pin_arm(kept: String, sessions: String) -> Result<Option<String>, JsValue> {
    Ok(pin_arm(&by_account(&kept)?, &by_account(&sessions)?).map_err(js_err)?.map(|v| v.to_string()))
}

/// See `pin_open`.
#[wasm_bindgen(js_name = pinOpen)]
pub fn js_pin_open(pin: String, sealed: String) -> Result<String, JsValue> {
    let raw = pin_open(&Zeroizing::new(pin), &b64(&sealed)?).map_err(js_err)?;
    String::from_utf8(raw.to_vec()).map_err(|_| js_err(core::Error::Tampered.into()))
}

fn by_account(json: &str) -> Result<BTreeMap<String, String>, JsValue> {
    serde_json::from_str(json).map_err(|_| js_err(core::Error::Tampered.into()))
}

/// A password from the generator: `{"type":"random","length":20,"digits":true,"symbols":true}`,
/// `{"type":"memorable","words":4,"separator":"-","capitalize":false,"number":false}`
/// (`number` is optional) or `{"type":"pin","length":6}`; or a username, `{"type":"username"}`.
#[wasm_bindgen]
pub fn generate(recipe: String) -> Result<String, JsValue> {
    let r = serde_json::from_str(&recipe).map_err(|_| js_err(Error::Refused("bad recipe".into())))?;
    Ok(core::tools::generate(&r))
}

/// What opens an account's history of generated values (DESIGN "Generated values"), on its own so a call that holds the
/// account (a sync) never holds it up. JavaScript keeps the sealed copy (`sealed`, base64), one per account.
#[wasm_bindgen]
pub struct Generated(Keys);

#[wasm_bindgen]
impl Generated {
    /// From `Account.sessionState()`.
    pub fn restore(session_state: String) -> Result<Generated, JsValue> {
        Ok(Generated(stored(&parse(&session_state)?).map_err(js_err)?.1))
    }

    /// See `generated_add`: the copy to keep now, or null when there's nothing to keep.
    pub fn add(&self, sealed: Option<String>, value: String, username: bool, site: String) -> Option<String> {
        generated_add(&self.0, sealed.as_deref(), now(), &value, username, &site)
    }

    /// See `generated_list`, as JSON.
    pub fn list(&self, sealed: String) -> String {
        generated_list(&self.0, &sealed, now()).to_string()
    }
}

/// Estimated strength in bits, for the meter.
#[wasm_bindgen]
pub fn strength(password: String) -> f64 {
    core::tools::strength_bits(&password)
}

/// See `brand`: the logo for an item (as JSON; its `title`, `urls`, `kind` and `sections` are enough), or "".
#[wasm_bindgen(js_name = itemBrand)]
pub fn item_brand(item: String) -> String {
    serde_json::from_str::<Item>(&item).map_or("", |it| brand(&it)).to_string()
}

/// `core::card::shown_sections`: an item's sections (JSON) as its page shows them, a card's Type saying its network.
#[wasm_bindgen(js_name = shownSections)]
pub fn shown_sections(kind: String, sections: String) -> String {
    let s: Vec<core::item::Section> = serde_json::from_str(&sections).unwrap_or_default();
    json!(core::card::shown_sections(&kind, &s)).to_string()
}

/// `core::signin::PROVIDERS`: what a field of type `sign_in` offers to pick, JSON.
#[wasm_bindgen(js_name = signInProviders)]
pub fn sign_in_providers() -> String {
    json!(core::signin::PROVIDERS).to_string()
}

/// `core::card::fill_type`: an item's sections (JSON) after its card's number changed in the editor.
#[wasm_bindgen(js_name = fillCardType)]
pub fn fill_card_type(kind: String, sections: String) -> String {
    let mut s: Vec<core::item::Section> = serde_json::from_str(&sections).unwrap_or_default();
    core::card::fill_type(&kind, &mut s);
    json!(s).to_string()
}

/// `core::address::split`: an item's sections (JSON) as an editor opens them, a card's address in separate fields.
#[wasm_bindgen(js_name = splitAddress)]
pub fn split_address(kind: String, sections: String) -> String {
    let mut s: Vec<core::item::Section> = serde_json::from_str(&sections).unwrap_or_default();
    core::address::split(&kind, &mut s);
    json!(s).to_string()
}

/// See `brand_tile`, as JSON.
#[wasm_bindgen(js_name = brandTile)]
pub fn js_brand_tile(slug: String) -> Option<String> {
    brand_tile(&slug).map(|v| v.to_string())
}

/// Whether talking to `url` would expose sign-ins to the network (plain http
/// outside this machine and private networks).
#[wasm_bindgen(js_name = insecureUrl)]
pub fn insecure_url(url: String) -> bool {
    plaintext_client::insecure_url(&url)
}

/// See `open_secret_key` (`sealed`: base64).
#[wasm_bindgen(js_name = openSecretKey)]
pub fn js_open_secret_key(password: String, sealed: String) -> Result<String, JsValue> {
    open_secret_key(&password, &b64(&sealed)?).map_err(password_err)
}

/// See `reseal_secret_key`, in base64.
#[wasm_bindgen(js_name = resealSecretKey)]
pub fn js_reseal_secret_key(old: String, new: String, sealed: String) -> Result<String, JsValue> {
    Ok(STANDARD.encode(reseal_secret_key(&old, &new, &b64(&sealed)?).map_err(password_err)?))
}

/// The sign-in code another device scans: see `plaintext_client::device_code`.
#[wasm_bindgen(js_name = deviceCode)]
pub fn device_code(server: String, username: String, secret_key: String) -> String {
    plaintext_client::device_code(&server, &username, &secret_key)
}

/// A sign-in code's `{server, username, secret_key}` as JSON, or null if it isn't one.
#[wasm_bindgen(js_name = parseDeviceCode)]
pub fn parse_device_code(code: String) -> Option<String> {
    let (server, username, secret_key) = plaintext_client::parse_device_code(&code)?;
    Some(json!({ "server": server, "username": username, "secret_key": secret_key }).to_string())
}

/// See `qr_path`: `{size, path}` as JSON, or null if the text doesn't fit a QR code.
#[wasm_bindgen(js_name = qrCode)]
pub fn qr_code(text: String) -> Option<String> {
    qr_path(&text).map(|(size, path)| json!({ "size": size, "path": path }).to_string())
}

/// A Wi-Fi item's (JSON) code for a phone's camera, as JSON: `{text}` to draw with `qrCode`, or `{}` for a network that
/// signs people in one by one, which no code can hold. Null when it isn't one, or has no name or password yet.
#[wasm_bindgen(js_name = wifiCode)]
pub fn wifi_code(item: &str) -> Option<String> {
    Some(match core::wifi::code(&serde_json::from_str(item).ok()?)? {
        core::wifi::Code::Text(text) => json!({ "text": text }),
        core::wifi::Code::Enterprise => json!({}),
    }.to_string())
}

/// `core::place::moved`: a location field's value with these coordinates instead of its own.
#[wasm_bindgen(js_name = locationMoved)]
pub fn location_moved(value: &str, lat: f64, lon: f64) -> String {
    core::place::moved(value, lat, lon)
}

/// Whether a location field's value has coordinates, which *Nearby* goes by.
#[wasm_bindgen(js_name = locationPlaced)]
pub fn location_placed(value: &str) -> bool {
    core::place::parse(value).1.is_some()
}

/// The location's page on openstreetmap.org, to open when asked. Null when it's empty.
#[wasm_bindgen(js_name = locationLink)]
pub fn location_link(value: &str) -> Option<String> {
    core::place::link(value, "osm")
}

/// A new Ed25519 key as an OpenSSH file. RSA comes from the browser (web/core.js): made here it would hold the page up for
/// seconds.
#[wasm_bindgen(js_name = sshGenerate)]
pub fn ssh_generate() -> String {
    ssh::generate(ssh::Kind::Ed25519).private().to_string()
}

/// A private key in any format, opened with its passphrase if it has one ("" until asked), as JSON: `{key}` (an OpenSSH
/// file without a passphrase), `{passphrase: "needed" | "wrong"}` or `{error}`.
#[wasm_bindgen(js_name = sshImport)]
pub fn ssh_import(text: &str, passphrase: &str) -> String {
    match ssh::Key::import(text, passphrase) {
        Ok(k) => json!({ "key": *k.private() }),
        Err(ssh::Refused::Passphrase) => json!({ "passphrase": "needed" }),
        Err(ssh::Refused::WrongPassphrase) => json!({ "passphrase": "wrong" }),
        Err(ssh::Refused::Why(why)) => json!({ "error": why }),
    }.to_string()
}

/// An item (JSON) with `key` (`sshImport`'s or `sshGenerate`'s) in its field at `section`, `field`, and the public key and
/// fingerprint next to it. `was` is what that field held when the key was asked for: if the field moved meanwhile it's found
/// by that, and if it's gone or was changed the item comes back as it is.
#[wasm_bindgen(js_name = sshFill)]
pub fn ssh_fill(item: &str, section: usize, field: usize, was: &str, key: &str) -> Option<String> {
    let mut it: Item = serde_json::from_str(item).ok()?;
    ssh::fill(&mut it, Some((section, field, was)), &ssh::Key::parse(key).ok()?);
    serde_json::to_string(&it).ok()
}

/// What an item (JSON) shows of its SSH key beyond its own fields, as JSON: `{public, fingerprint, file}`, the first two
/// null where the item has them. Null without a private key that can be read.
#[wasm_bindgen(js_name = sshShown)]
pub fn ssh_shown(item: &str) -> Option<String> {
    let s = ssh::shown(&serde_json::from_str(item).ok()?)?;
    Some(json!({ "public": s.public, "fingerprint": s.fingerprint, "file": s.file_name }).to_string())
}

/// An item's (JSON) private key as an OpenSSH file, without a passphrase.
#[wasm_bindgen(js_name = sshFile)]
pub fn ssh_file(item: &str) -> Option<String> {
    Some(ssh::Key::of(&serde_json::from_str(item).ok()?)?.ok()?.private().to_string())
}

/// The largest file `attachFile` takes, in bytes.
#[wasm_bindgen(js_name = maxAttachment)]
pub fn max_attachment() -> f64 {
    core::MAX_ATTACHMENT as f64
}

/// Whether `code` is a verification code (`plaintext_client::verify_code`), for the scanner.
#[wasm_bindgen(js_name = isVerifyCode)]
pub fn is_verify_code(code: String) -> bool {
    plaintext_client::parse_verify_code(&code).is_some()
}

/// Whether `code` is one a new device shows to be signed in from here, for the scanner.
#[wasm_bindgen(js_name = isPairingCode)]
pub fn is_pairing_code(code: String) -> bool {
    plaintext_client::PairingCode::parse(&code).is_some()
}

/// See `check_password` (`sealed`: base64): `wrong_password` if it doesn't open it.
#[wasm_bindgen(js_name = checkPassword)]
pub fn js_check_password(password: String, sealed: String) -> Result<(), JsValue> {
    check_password(&password, &b64(&sealed)?).map_err(password_err)
}

/// See `read_qr`.
#[wasm_bindgen(js_name = readQr)]
pub fn js_read_qr(width: u32, height: u32, luma: Vec<u8>) -> Option<String> {
    read_qr(width as usize, height as usize, &luma)
}

use plaintext_client::kit;
#[cfg(test)]
mod tests;

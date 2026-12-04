//! The browser extension's side of Plaintext: one signed-in account, synced
//! with `plaintext-client`'s own `Session` (the same verification, rollback
//! guards, keyring merge and problems as the CLI and apps), over `fetch`.
//!
//! JavaScript does the requests and storage; Rust does every key, seal,
//! signature and sync decision. The plain functions take any `AsyncTransport`,
//! so they're tested natively against a real server; the `Account` export wraps
//! them for JavaScript.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use base64::{Engine, engine::general_purpose::STANDARD};
use plaintext_client::plaintext_core::api::{Hex, Role, stripe_page};
use plaintext_client::plaintext_core::crypto::{self, SecretKey};
use plaintext_client::plaintext_core::item::Item;
use plaintext_client::plaintext_core::{self as core, Account as Keys, Vault, site};
use plaintext_client::{AsyncTransport, Error, Pending, Problem, Session, SignIn, now, now_ms};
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

fn writable<T: AsyncTransport>(s: &Session<T>, v: &Vault) -> bool {
    v.role(s.username(), now()).is_some_and(|r| r >= Role::Writer)
}

/// The popup's list: no secrets, the page's logins first, then favorites, then
/// by title. `query` filters as the apps' search does.
pub fn list<T: AsyncTransport>(s: &Session<T>, page: Option<&str>, query: &str) -> Vec<Value> {
    let mut out: Vec<(bool, &Item, Value)> = Vec::new();
    for (vid, v) in &s.vaults {
        let writable = writable(s, v);
        for (iid, it) in v.items() {
            if it.archived || (!query.is_empty() && !it.matches(query)) {
                continue;
            }
            let here = page.is_some_and(|p| it.matches_page(p));
            let row = json!({
                "vault": vid.to_string(), "id": iid.to_string(), "vault_name": v.meta.name, "kind": it.kind,
                "title": it.title, "username": it.username, "url": it.urls.first(), "favorite": it.favorite,
                "here": here, "has_password": !it.password.is_empty(), "has_totp": !it.totp.is_empty(), "writable": writable,
            });
            out.push((here, it, row));
        }
    }
    out.sort_by_cached_key(|(here, it, _)| (!here, !it.favorite, it.title.to_lowercase()));
    out.into_iter().map(|(_, _, v)| v).collect()
}

fn find<'a, T: AsyncTransport>(s: &'a Session<T>, vault: &str, id: &str) -> Result<(Hex, Hex, &'a Item), Error> {
    let nf = || Error::NotFound("item".into());
    let (vid, iid): (Hex, Hex) = (vault.parse().map_err(|_| nf())?, id.parse().map_err(|_| nf())?);
    let it = s.vaults.get(&vid).and_then(|v| v.get(&iid)).ok_or_else(nf)?;
    Ok((vid, iid, it))
}

/// The username and password to fill into `page`, only if the item is saved
/// for that site (or that exact host). The caller has already checked the page
/// is the tab's top frame.
pub fn fill<T: AsyncTransport>(s: &Session<T>, vault: &str, id: &str, page: &str) -> Result<Value, Error> {
    let (_, _, it) = find(s, vault, id)?;
    if !it.matches_page(page) {
        return Err(Error::Refused(format!("{} isn't saved for this site", it.title)));
    }
    Ok(json!({ "username": it.username, "password": it.password }))
}

/// A whole item, for the item view and copy buttons in the extension's own pages.
pub fn item<T: AsyncTransport>(s: &Session<T>, vault: &str, id: &str) -> Result<Value, Error> {
    let (_, _, it) = find(s, vault, id)?;
    Ok(serde_json::to_value(it).expect("serializable"))
}

/// The writable login a submit on `page` would update: the same username's
/// (of several, the one saved for this very host), or with no username (a
/// password-only step, a change-password form) the site's only writable login.
fn target<'a, T: AsyncTransport>(s: &'a Session<T>, page: &str, username: &str) -> Option<(Hex, Hex, &'a Item)> {
    let host = site::host(page);
    let mut found = s
        .vaults
        .iter()
        .filter(|(_, v)| writable(s, v))
        .flat_map(|(vid, v)| v.items().map(move |(iid, it)| (*vid, *iid, it)))
        .filter(|(_, _, it)| !it.archived && it.matches_page(page) && (username.is_empty() || it.username == username));
    if username.is_empty() {
        let one = found.next()?;
        return found.next().is_none().then_some(one);
    }
    found.max_by_key(|(_, _, it)| it.urls.iter().any(|u| site::host(u) == host))
}

/// What to offer after a login form was submitted on `page`: `known` (saved
/// already), `update` (another password for a saved login), `new`, or `none`
/// (no username and no single login it could be for).
pub fn save_offer<T: AsyncTransport>(s: &Session<T>, page: &str, username: &str, password: &str) -> &'static str {
    let known = s.vaults.values().flat_map(|v| v.items()).any(|(_, it)| !it.archived && it.matches_page(page) && (username.is_empty() || it.username == username) && it.password == password);
    match (known, target(s, page, username)) {
        (true, _) => "known",
        (_, Some(_)) => "update",
        _ if username.is_empty() => "none",
        _ => "new",
    }
}

/// The username of the login `save_login` would update, for the confirm.
pub fn save_target<T: AsyncTransport>(s: &Session<T>, page: &str, username: &str) -> Option<String> {
    target(s, page, username).map(|(_, _, it)| it.username.clone())
}

/// Save a login submitted on `page`: a new password for the login `target`
/// picks; otherwise a new item in this account's default vault (never one
/// someone else shared with us). With no username there must be a target.
pub async fn save_login<T: AsyncTransport>(s: &mut Session<T>, page: &str, username: &str, password: &str) -> Result<Value, Error> {
    let existing = target(s, page, username).map(|(v, i, it)| (v, i, it.clone()));
    let (vid, iid, item) = match existing {
        Some((vid, iid, mut it)) => {
            let next = Item { password: password.into(), ..it.clone() };
            it.edit(next, now_ms());
            (vid, iid, it)
        }
        None if username.is_empty() => {
            return Err(Error::Refused("there's no single saved login on this site for that password".into()));
        }
        None => {
            let host = site::host(page).ok_or_else(|| Error::Refused("this page has no web address to save".into()))?;
            let origin = page.split(['?', '#']).next().unwrap_or(page);
            let origin = origin.match_indices('/').nth(2).map_or(origin, |(i, _)| &origin[..i]);
            let now = now_ms();
            let it = Item { kind: "login".into(), title: host, username: username.into(), password: password.into(), urls: vec![origin.into()], created: now, updated: now, ..Default::default() };
            (s.default_vault()?, core::new_item_id(), it)
        }
    };
    s.put_item_async(&vid, iid, item).await?;
    Ok(json!({ "vault": vid.to_string(), "id": iid.to_string() }))
}

/// Offer a login only on its URLs' exact hosts (or again on their whole site).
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
pub fn plan<T: AsyncTransport>(s: &Session<T>) -> Value {
    json!(s.plan.as_ref().map(|p| json!({"name": p.name, "until": p.until, "lapsed": s.lapsed, "checkout": s.checkout.as_deref().filter(|u| stripe_page(u))})))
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

/// What leaving a vault would do, to say before it happens: its name (null for
/// one this device can't open), whether you're its only owner (the others keep
/// it, but nobody can add people or replace its key any more), whether it
/// has changes that haven't reached the server, which are lost, and whether it's
/// deleted for everyone if none of the others has room for it.
pub async fn leave_check<T: AsyncTransport>(s: &Session<T>, vault: &str) -> Result<Value, Error> {
    let id = vault_id(vault)?;
    let v = s.vaults.get(&id).or_else(|| s.hidden.get(&id));
    Ok(json!({
        "name": v.filter(|v| v.roster.is_some() && !v.meta.name.is_empty()).map(|v| &v.meta.name),
        "only_owner": s.leaves_ownerless_async(&id).await?,
        "unsent": v.is_some_and(|v| v.has_changes()),
        "may_delete": s.leave_may_delete_async(&id).await?,
    }))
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

/// Right after signup, while the password is still in hand: a login for the
/// account in its Personal vault (UI.md "First run"), without the kit's PDF,
/// which the web app doesn't make (it prints the kit instead).
pub async fn save_account_login<T: AsyncTransport>(s: &mut Session<T>, server: &str, password: &str, secret_key: &str) -> Result<(), Error> {
    // Signup's own sync may have failed: one more try before giving up.
    let vid = match s.default_vault() {
        Ok(v) => v,
        Err(_) => {
            s.sync_async().await?;
            s.default_vault()?
        }
    };
    let it = plaintext_client::account_login(server, s.username(), password, secret_key);
    s.put_item_async(&vid, core::new_item_id(), it).await
}

/// Every vault this device can open: `{id, name, role, writable, items, default}`,
/// the default vault first, then by name.
pub fn vaults<T: AsyncTransport>(s: &Session<T>) -> Vec<Value> {
    let default = s.default_vault().ok();
    let mut out: Vec<_> = s.vaults.values().collect();
    out.sort_by_cached_key(|v| (Some(v.id) != default, v.meta.name.to_lowercase()));
    out.into_iter()
        .map(|v| {
            let role = v.role(s.username(), now());
            let items = v.items().filter(|(_, it)| !it.archived).count(); // as the list counts: not archived or deleted
            json!({ "id": v.id.to_string(), "name": v.meta.name, "role": role, "writable": writable(s, v), "items": items, "default": Some(v.id) == default })
        })
        .collect()
}

/// The web app's list (no secrets). `which`: `all` (not archived), `archive`,
/// or `deleted` (Recently Deleted, latest first); `vault`: one vault's only.
/// Favorites come first, then by title.
pub fn items<T: AsyncTransport>(s: &Session<T>, query: &str, which: &str, vault: Option<&str>) -> Vec<Value> {
    let mut out: Vec<(&Item, Value)> = Vec::new();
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
            if !shown || (!query.is_empty() && !it.matches(query)) {
                continue;
            }
            let row = json!({
                "vault": vid.to_string(), "id": iid.to_string(), "vault_name": v.meta.name, "kind": it.kind, "title": it.title,
                "subtitle": it.subtitle(), "username": it.username, "url": it.urls.first(), "favorite": it.favorite, "writable": writable,
                "has_password": !it.password.is_empty(), "has_totp": !it.totp.is_empty(), "trashed": it.trashed, "updated": it.updated,
            });
            out.push((it, row));
        }
    }
    if which == "deleted" {
        out.sort_by_key(|(it, _)| std::cmp::Reverse(it.trashed));
    } else {
        out.sort_by_cached_key(|(it, _)| (!it.favorite, it.title.to_lowercase()));
    }
    out.into_iter().map(|(_, v)| v).collect()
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
    kept(s.put_item_async(&vid, iid, item).await)?;
    Ok(iid.to_string())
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

/// A short code JavaScript can branch on, next to the message for people.
pub fn code(e: &Error) -> &'static str {
    match e {
        Error::Core(core::Error::Tampered) => "tampered",
        Error::Core(core::Error::BadSecretKey) => "bad_secret_key",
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
struct Fetch {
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
}

fn js_err(e: Error) -> JsValue {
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

fn parse(json: &str) -> Result<Value, JsValue> {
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

    fn take(&self) -> Result<Session<Fetch>, JsValue> {
        self.0.borrow_mut().take().ok_or_else(busy)
    }

    fn with<R>(&self, f: impl FnOnce(&Session<Fetch>) -> R) -> Result<R, JsValue> {
        self.0.borrow().as_ref().map(f).ok_or_else(busy)
    }

    pub fn username(&self) -> Result<String, JsValue> {
        self.with(|s| s.username().to_string())
    }

    #[wasm_bindgen(js_name = sessionState)]
    pub fn session_state(&self) -> Result<String, JsValue> {
        self.with(|s| session_state(s).to_string())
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

    #[wasm_bindgen(js_name = saveLogin)]
    pub async fn save_login(&self, page: String, username: String, password: String) -> Result<String, JsValue> {
        let mut s = self.take()?;
        let r = save_login(&mut s, &page, &username, &password).await;
        *self.0.borrow_mut() = Some(s);
        r.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `leave_check`: resolves to `{name, only_owner, unsent, may_delete}` as JSON.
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

    /// See `save_account_login`.
    #[wasm_bindgen(js_name = saveAccountLogin)]
    pub async fn save_account_login(&self, server: String, password: String, secret_key: String) -> Result<(), JsValue> {
        let mut s = self.take()?;
        let r = save_account_login(&mut s, &server, &password, &secret_key).await;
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

    /// See `put_item`.
    #[wasm_bindgen(js_name = putItem)]
    pub async fn put_item(&self, vault: String, id: Option<String>, new: bool, item: String) -> Result<String, JsValue> {
        let mut s = self.take()?;
        let r = put_item(&mut s, &vault, id.as_deref(), new, &item).await;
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

/// A new, empty item of `kind` with its built-in fields, as JSON.
#[wasm_bindgen(js_name = itemTemplate)]
pub fn item_template(kind: String) -> String {
    serde_json::to_string(&core::item::template(&kind)).expect("serializable")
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

/// A password from the generator: `{"type":"random","length":20,"digits":true,"symbols":true}`,
/// `{"type":"memorable","words":4,"separator":"-","capitalize":false,"number":false}`
/// (`number` is optional) or `{"type":"pin","length":6}`.
#[wasm_bindgen]
pub fn generate(recipe: String) -> Result<String, JsValue> {
    let r = serde_json::from_str(&recipe).map_err(|_| js_err(Error::Refused("bad recipe".into())))?;
    Ok(core::tools::generate(&r))
}

/// Estimated strength in bits, for the meter.
#[wasm_bindgen]
pub fn strength(password: String) -> f64 {
    core::tools::strength_bits(&password)
}

/// Whether talking to `url` would expose sign-ins to the network (plain http
/// outside this machine and private networks).
#[wasm_bindgen(js_name = insecureUrl)]
pub fn insecure_url(url: String) -> bool {
    plaintext_client::insecure_url(&url)
}

#[cfg(test)]
mod tests;

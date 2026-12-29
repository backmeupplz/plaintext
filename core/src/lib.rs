//! Plaintext core: all crypto and sync rules, shared by the server, the CLI, the
//! native apps (UniFFI) and the browser extensions (WASM). Sans-IO: callers move
//! the request/response types over HTTP; nothing here touches the network.

pub mod address;
pub mod api;
pub mod card;
pub mod crypto;
pub mod dates;
pub mod feedback;
pub mod findings;
pub mod generated;
pub mod identity;
pub mod item;
pub mod link;
pub mod notes;
#[cfg(feature = "passkey")]
pub mod passkey;
pub mod pin;
pub mod place;
pub mod signin;
pub mod site;
pub mod template;
pub mod tools;
pub mod vault;
pub mod wifi;

use std::fmt;

use api::*;
use crypto::*;
use identity::{Keyring, Me, invite_proof, verify_doc};
use item::Item;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub use vault::{Vault, VaultMeta};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    BadSecretKey,
    BadInvite,
    BadUsername,
    /// Wrong password/Secret Key, or the server altered a blob.
    Tampered,
    BadSignature,
    /// The server served an older or forked state than this device has seen.
    Rollback,
    /// The server left out, added or swapped an item.
    ManifestMismatch,
    /// A user's keys differ from the ones pinned for them.
    KeyChanged(String),
    UnknownUser(String),
    NotMember,
    NotOwner,
    ReadOnly,
    PendingChanges,
    Expired,
    BadJson,
    /// An agent was shown a vault its owner never signed for.
    NotFromOwner,
    /// Owners can't expire: a roster they signed must stay verifiable forever.
    OwnerExpiry,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::BadSecretKey => f.write_str("that key is mistyped"),
            Error::BadInvite => f.write_str("that invite code is mistyped"),
            Error::BadUsername => f.write_str("usernames are 2–32 lowercase letters, digits, dots, dashes or underscores"),
            Error::Tampered => f.write_str("wrong password or Secret Key, or the data was altered"),
            Error::BadSignature => f.write_str("a signature didn't check out, so the server may have altered something"),
            Error::Rollback => f.write_str("the server sent an older or different copy than this device has seen"),
            Error::ManifestMismatch => f.write_str("the server's vault doesn't match its signed manifest"),
            Error::KeyChanged(u) => write!(f, "{u}'s keys changed since you last saw them; verify their fingerprint before trusting them"),
            Error::UnknownUser(u) => write!(f, "{u} isn't in your contacts yet"),
            Error::NotMember => f.write_str("you're not a member of this vault"),
            Error::NotOwner => f.write_str("only a vault owner can do that"),
            Error::ReadOnly => f.write_str("you can only read this vault"),
            Error::PendingChanges => f.write_str("push your pending changes first"),
            Error::Expired => f.write_str("this has expired"),
            Error::BadJson => f.write_str("malformed data"),
            Error::NotFromOwner => f.write_str("this vault wasn't shared by this agent's owner, so the agent doesn't trust it"),
            Error::OwnerExpiry => f.write_str("owners can't have an expiry; give them edit access with an expiry instead"),
        }
    }
}
impl std::error::Error for Error {}

/// Plaintext is padded to this many bytes so blob sizes don't reveal lengths.
const PAD: usize = 256;

/// Pad JSON to a multiple of `PAD` bytes; trailing whitespace is valid JSON.
pub(crate) fn pad(json: &mut Vec<u8>) {
    let padded = json.len().div_ceil(PAD).max(1) * PAD;
    json.resize(padded, b' ');
}

/// The largest sealed attachment a server stores (its `MAX_FILE`).
pub const MAX_FILE: usize = 64 << 20;
const SEAL_OVERHEAD: usize = 1 + 24 + 16;
/// The largest attachment a server takes: `MAX_FILE` less the sealing.
pub const MAX_ATTACHMENT: usize = MAX_FILE - SEAL_OVERHEAD;

/// An attachment's length after padding: Padmé (under 1/16 bigger, and only
/// O(log log n) bits of the size show), at least `PAD` bytes, and never past
/// what the server stores.
pub fn padded_file_len(len: usize) -> usize {
    if len >= MAX_ATTACHMENT {
        return len; // and no overflow for a hostile FileRef.size
    }
    let l = len.max(PAD);
    let e = l.ilog2();
    let mask = (1usize << (e - e.ilog2() - 1)) - 1;
    ((l + mask) & !mask).min(MAX_ATTACHMENT).max(len)
}

/// Seal an attachment zero-padded to `padded_file_len`. Its real size travels
/// in the item (`FileRef::size`), which `open_file` cuts it back to.
pub fn seal_file(key: &Key, vault: &Id, file: &Id, data: &[u8]) -> Vec<u8> {
    let mut padded = Zeroizing::new(Vec::with_capacity(padded_file_len(data.len())));
    padded.extend_from_slice(data);
    padded.resize(padded_file_len(data.len()), 0);
    seal(key, &ad("file", &[vault, file]), &padded)
}

/// Open an attachment and drop its padding: whatever follows `size` bytes. Files
/// sealed before padding existed are exactly `size` long and open the same way.
pub fn open_file(key: &Key, vault: &Id, file: &Id, size: u64, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    let mut data = open(key, &ad("file", &[vault, file]), blob)?;
    // Not checked against padded_file_len: other clients may pad differently.
    let size = usize::try_from(size).ok().filter(|&s| s <= data.len()).ok_or(Error::Tampered)?;
    data.truncate(size);
    Ok(data)
}

pub(crate) fn seal_json<T: Serialize>(key: &Key, ad: &[u8], v: &T) -> Vec<u8> {
    let mut json = Zeroizing::new(serde_json::to_vec(v).expect("serializable"));
    pad(&mut json);
    seal(key, ad, &json)
}

pub(crate) fn open_json<T: for<'de> Deserialize<'de>>(key: &Key, ad: &[u8], blob: &[u8]) -> Result<T, Error> {
    let raw = open(key, ad, blob)?;
    // An item nested near serde_json's limit of 128 parses alone but not inside a snapshot, which would then be
    // dropped with its rollback guard: refuse it here, like any other blob that doesn't parse.
    if json_depth(&raw) > MAX_DEPTH {
        return Err(Error::BadJson);
    }
    serde_json::from_slice(&raw).map_err(|_| Error::BadJson)
}

/// Far deeper than anything Plaintext writes (about 10): the deepest an item can be and still sit in the device's
/// snapshot, 3 levels down, under serde_json's limit (it takes 127). Older apps open a deeper one (up to 127) but
/// can't keep their snapshot of its vault, and since they capped neither imports nor the inbox, one could in theory
/// have stored it (about 120 levels of extra data); newer devices refuse that vault until it's deleted from an older one.
const MAX_DEPTH: usize = 124;

/// Whether an item nests deeper than devices open (`open_json`). Where items come in (the inbox, imports) they're
/// kept out, an edit keeps under it (`Item::edit`), and a push refuses one, so no device stores an item its other
/// devices would refuse.
pub fn too_deep(item: &Item) -> bool {
    json_depth(&serde_json::to_vec(item).expect("serializable")) > MAX_DEPTH
}

/// The deepest nesting of arrays and objects in JSON text, strings skipped.
fn json_depth(json: &[u8]) -> usize {
    let (mut depth, mut max, mut string, mut escaped) = (0usize, 0, false, false);
    for &b in json {
        match (string, escaped, b) {
            (true, true, _) => escaped = false,
            (true, false, b'\\') => escaped = true,
            (true, false, b'"') | (false, _, b'"') => string = !string,
            (false, _, b'[' | b'{') => {
                depth += 1;
                max = max.max(depth);
            }
            (false, _, b']' | b'}') => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    max
}

// ---------- Accounts ----------

/// An unlocked account on one device.
pub struct Account {
    pub id: Id,
    pub account_key: Key,
}

pub struct Signup {
    pub request: SignupRequest,
    pub account: Account,
    pub keyring: Keyring,
    pub vault: Option<Vault>,
}

fn new_account(d: &Derived, username: &str, kind: Kind, owner: Option<&Me>, invite: Option<&str>) -> Result<Signup, Error> {
    if !identity::valid_username(username) {
        return Err(Error::BadUsername);
    }
    let account = Account { id: d.account_id, account_key: random_key() };
    let mut keyring = Keyring::new(username);
    // An agent starts out trusting its owner, and only its owner: the server
    // can't stand up a look-alike owner (or anyone else) for it to obey.
    if let Some(o) = owner {
        keyring.pin(&o.username, &o.sign_pk(), &o.enc_pk(), &o.kem_pk())?;
        keyring.mark_verified(&o.username);
        keyring.owner = Some(o.username.clone());
    }
    let identity = keyring.identity(kind, owner.map(|o| o.username.clone()));
    let (vault, new_vault) = match kind {
        Kind::Human => {
            let (v, nv) = Vault::create(&keyring.me(), "Personal")?;
            keyring.default_vault = Some(v.id);
            (Some(v), Some(nv))
        }
        Kind::Agent => (None, None),
    };
    let invite = invite.map(|code| invite_proof(code, &identity)).transpose()?;
    let request = SignupRequest {
        account_id: Hex(d.account_id),
        auth_key: B64(d.auth.public()),
        account_key: B64(seal_key(&d.unlock_key, &ad("account-key", &[&d.account_id]), &account.account_key)),
        identity,
        keyring: B64(keyring.seal(&account)),
        vault: new_vault,
        invite,
        setup: None,
    };
    Ok(Signup { request, account, keyring, vault })
}

/// A new human account. Show `secret_key` once (Emergency Kit) and keep it in the
/// OS keychain. `invite` is the code from an invite link (not needed by the first
/// user of a server).
pub fn signup(username: &str, password: &str, invite: Option<&str>) -> Result<(SecretKey, Signup), Error> {
    let sk = SecretKey::generate();
    let s = new_account(&derive(password, &sk), username, Kind::Human, None, invite)?;
    Ok((sk, s))
}

/// A new agent controlled by `owner`, who pins and verifies it right away. Send
/// the request with the owner's session to `POST /v1/agents`; hand the agent its key.
pub fn create_agent(owner: &mut Keyring, name: &str) -> Result<(AgentKey, Signup), Error> {
    let key = AgentKey::generate();
    let s = new_account(&derive_agent(&key), name, Kind::Agent, Some(&owner.me()), None)?;
    owner.pin_identity(&s.request.identity)?;
    owner.mark_verified(name);
    Ok((key, s))
}

/// `host` is `crypto::server_host` of the address the client connects to.
pub fn login_request(d: &Derived, ts_ms: u64, device: &str, host: &str) -> LoginRequest {
    LoginRequest { account_id: Hex(d.account_id), ts: ts_ms, sig: B64(sign_login(d, ts_ms, host)), device: device.into(), ttl: None, keys: false, trust: None }
}

/// Decrypt the Account Key and keyring. Fails on a wrong password or Secret Key.
pub fn unlock(d: &Derived, resp: &AccountResponse) -> Result<(Account, Keyring), Error> {
    unlock_with(&d.account_id, &d.unlock_key, resp)
}

/// The Account Key alone (`unlock_with` without the keyring). Fails on a wrong password or Secret Key.
pub fn open_account(account_id: &Id, unlock_key: &Key, resp: &AccountResponse) -> Result<Account, Error> {
    let account_key = open_key(unlock_key, &ad("account-key", &[account_id]), &resp.account_key.0)?;
    Ok(Account { id: *account_id, account_key })
}

/// `unlock` with just the Account Unlock Key, which is all a sign-in waiting for
/// its security key keeps (not the login key).
pub fn unlock_with(account_id: &Id, unlock_key: &Key, resp: &AccountResponse) -> Result<(Account, Keyring), Error> {
    let account = open_account(account_id, unlock_key, resp)?;
    let keyring = Keyring::open(&account, &resp.keyring.0)?;
    if keyring.username != resp.username {
        return Err(Error::Tampered);
    }
    Ok((account, keyring))
}

/// Re-wrap the Account Key under a new password. Items, vaults and the Secret
/// Key stay as they are.
pub fn change_password(old: &Derived, account: &Account, sk: &SecretKey, new_password: &str, ts_ms: u64) -> PasswordChange {
    let new = derive(new_password, sk);
    let account_key = seal_key(&new.unlock_key, &ad("account-key", &[&account.id]), &account.account_key);
    let auth_key = new.auth.public();
    let msg = password_change_message(&account.id, ts_ms, &auth_key, &account_key);
    PasswordChange { ts: ts_ms, auth_key: B64(auth_key), account_key: B64(account_key), sig: B64(old.auth.sign_raw(&msg)) }
}

/// Proof for `DELETE /v1/account` that whoever asks knows the password (or agent key).
pub fn delete_account(d: &Derived, ts_ms: u64, host: &str) -> AccountDelete {
    AccountDelete { ts: ts_ms, sig: B64(d.auth.sign_raw(&account_delete_message(&d.account_id, ts_ms, host))), delete: vec![] }
}

/// Proof for `DELETE /v1/users/{username}` that whoever asks knows the admin's password.
pub fn delete_user(d: &Derived, username: &str, ts_ms: u64, host: &str) -> AccountDelete {
    AccountDelete { ts: ts_ms, sig: B64(d.auth.sign_raw(&crypto::user_delete_message(&d.account_id, username, ts_ms, host))), delete: vec![] }
}

/// `POST /v1/account/signin-keys`, signed by the login key for the server's host.
pub fn signin_keys_change(d: &Derived, ts_ms: u64, host: &str, action: &api::SigninKeyAction) -> api::SigninKeysChange {
    let body = serde_json::to_vec(action).expect("serializable");
    let sig = d.auth.sign_raw(&crypto::signin_keys_message(&d.account_id, ts_ms, host, &body));
    api::SigninKeysChange { ts: ts_ms, action: B64(body), sig: B64(sig) }
}

// ---------- Messages: items shared with one user, agent access requests ----------

#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Content {
    Item(Box<Item>),
    Request(String),
}

/// The sealed part of a message names both ends, so nobody holding the envelope
/// can re-sign it as someone else or redirect it.
fn message_ad(id: &Hex, from: &str, to: &str) -> Vec<u8> {
    [ad("message", &[&id.0]), from.as_bytes().to_vec(), vec![0], to.as_bytes().to_vec()].concat()
}

/// Seal `content` to a pinned contact and sign it. An item goes out as its
/// current fields only (`Item::shareable`).
pub fn send(me: &Me, keyring: &Keyring, to: &str, content: &Content, expires: Option<u64>) -> Result<Signed, Error> {
    let c = keyring.contacts.get(to).ok_or(Error::UnknownUser(to.into()))?;
    let id = Hex(random());
    let (kind, content) = match content {
        Content::Item(it) => (MessageKind::Item, Content::Item(Box::new(it.shareable()))),
        Content::Request(t) => (MessageKind::Request, Content::Request(t.clone())),
    };
    let mut json = Zeroizing::new(serde_json::to_vec(&content).expect("serializable"));
    pad(&mut json);
    let sealed = seal_to(&c.enc_pk.0, &c.kem_pk.0, &message_ad(&id, &me.username, to), &json)?;
    Ok(me.sign_doc("message", &Message { id, to: to.into(), kind, expires, sealed: B64(sealed) }))
}

/// Open a message from the inbox: the sender must be a pinned contact.
pub fn receive(keyring: &Keyring, s: &Signed, now: u64) -> Result<(Message, Content), Error> {
    let pk = keyring.sign_pk(&s.signer).ok_or(Error::UnknownUser(s.signer.clone()))?;
    let m: Message = verify_doc(s, "message", &pk)?;
    if m.to != keyring.username {
        return Err(Error::Tampered);
    }
    if m.expires.is_some_and(|e| now >= e) {
        return Err(Error::Expired);
    }
    let me = keyring.me();
    let raw = open_from(&me.enc, &me.kem, &message_ad(&m.id, &s.signer, &m.to), &m.sealed.0)?;
    // Content wraps the item one level down.
    if json_depth(&raw) > MAX_DEPTH + 1 {
        return Err(Error::BadJson);
    }
    // Only the current fields, as `send` sends them: an older or hostile sender's passkeys, files or history stay out.
    let content = match serde_json::from_slice(&raw).map_err(|_| Error::BadJson)? {
        Content::Item(it) => Content::Item(Box::new(it.shareable())),
        c => c,
    };
    Ok((m, content))
}

// ---------- Links anyone can open ----------

/// Seal an item for a link. The returned fragment goes after `#` in the URL and
/// never reaches any server. Only the item's current fields go in (`Item::shareable`).
pub fn create_link(item: &Item, expires: u64, max_views: Option<u32>) -> (NewLink, String) {
    let id = Hex(random());
    let key = random_key();
    let blob = seal_json(&key, &ad("link", &[&id.0]), &item.shareable());
    (NewLink { id, blob: B64(blob), expires, max_views, note: None }, hex::encode(&key[..]))
}

/// What a link's creator lists it by on every device of theirs: the server has only the sealed item, whose key is in
/// the link. Sealed with the Account Key beside the link (`NewLink::note`), so it goes when the link does.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LinkNote {
    pub title: String,
    /// The labels of what it shows besides the title (`SharePart::label`).
    pub shows: Vec<String>,
    /// The whole link, key included, to copy again.
    pub url: String,
}

impl LinkNote {
    /// `None` when it's over the server's limit (a giant link page address): the link then lists without a title.
    pub fn seal(&self, account: &Account, id: &Hex) -> Option<B64> {
        let blob = seal_json(&account.account_key, &ad("link-note", &[&account.id, &id.0]), self);
        (blob.len() <= api::MAX_LINK_NOTE).then_some(B64(blob))
    }

    pub fn open(account: &Account, id: &Hex, note: &[u8]) -> Result<LinkNote, Error> {
        open_json(&account.account_key, &ad("link-note", &[&account.id, &id.0]), note)
    }

    /// For a link to `item` (as it goes into the link), with room for any title and labels a person would write.
    pub fn new(item: &Item, url: &str) -> LinkNote {
        let cut = |s: &str, n: usize| if s.chars().count() > n { s.chars().take(n).chain(['…']).collect() } else { s.to_string() };
        let mut shows: Vec<String> = item.share_parts().iter().map(|p| cut(&p.label, 60)).collect();
        if shows.len() > 60 {
            shows.truncate(60);
            shows.push("…".into());
        }
        LinkNote { title: cut(&item.title, 200), shows, url: url.into() }
    }
}

pub fn open_link(id: &Hex, blob: &[u8], fragment: &str) -> Result<Item, Error> {
    let raw = hex::decode(fragment.trim()).map_err(|_| Error::Tampered)?;
    let key: Key = Zeroizing::new(raw.as_slice().try_into().map_err(|_| Error::Tampered)?);
    open_json(&key, &ad("link", &[&id.0]), blob)
}

pub fn new_item_id() -> Hex {
    Hex(random())
}

#[cfg(test)]
mod tests;

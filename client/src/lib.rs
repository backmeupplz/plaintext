//! Everything a Plaintext app does over the network, on top of the sans-IO core:
//! signing in, syncing vaults (pull, verify, merge, push, retry on conflict),
//! keeping the keyring's pins in sync, sharing and agents. Every app (CLI, MCP,
//! the UniFFI bindings for iOS/Android/desktop) uses this, so sync rules exist once.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::Path;

use plaintext_core::api::*;
use plaintext_core::crypto::{Derived, SecretKey, derive};
use plaintext_core::identity::{InviteVaults, Keyring, Me};
use plaintext_core::item::{FileRef, Item};
use plaintext_core::template::{self, Template};
use plaintext_core::{Account, Content, LinkNote, Vault, VaultMeta};
use serde::Serialize;
use serde::de::DeserializeOwned;

pub use plaintext_core;

pub mod brands;
pub mod changes;
pub mod generated;
pub mod import;
pub mod kit;
pub mod l10n;
pub mod organize;
#[cfg(not(target_arch = "wasm32"))]
pub mod pqtls;
pub mod ssh;

#[derive(Debug, Clone)]
pub enum Error {
    Core(plaintext_core::Error),
    /// The server answered with an error status.
    Server(u16, String),
    Network(String),
    NotFound(String),
    /// The client won't do it; the message says why.
    Refused(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Core(e) => e.fmt(f),
            Error::Server(code, msg) => write!(f, "server said {code}: {}", msg.chars().take(300).collect::<String>()),
            Error::Network(e) => write!(f, "couldn't reach the server: {e}"),
            Error::NotFound(what) => write!(f, "{what} not found"),
            Error::Refused(why) => f.write_str(why),
        }
    }
}
impl std::error::Error for Error {}

impl Error {
    /// The server didn't take a vault's change this time: another device changed
    /// it first (409), it was too big for one request (413) or the account is full (507).
    /// The change waits on the device for the next sync.
    pub fn held_back(&self) -> bool {
        matches!(self, Error::Server(409 | 413 | 507, _))
    }
}
impl From<plaintext_core::Error> for Error {
    fn from(e: plaintext_core::Error) -> Self {
        Error::Core(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// A checkout link as the CLI may print it: plain https, nothing that could steer a terminal. Self-hosters can
/// use a payment page of their own, so the host isn't checked here (the apps' Subscribe button checks for Stripe).
fn plain_link(u: &str) -> bool {
    u.starts_with("https://") && u.bytes().all(|b| b.is_ascii_graphic())
}

/// What `Session::import` saved. Its items are on this device even when an error is set.
#[derive(Debug, Default)]
pub struct ImportReport {
    /// The `joined` ones too.
    pub items: usize,
    /// Those of a handover from another app (`import::Imported::handed`) that were already here (`import::joined`).
    pub joined: usize,
    /// Whether passkeys came with those.
    pub joined_passkeys: bool,
    /// Attachments left out ("item title: file name") after `upload_error`.
    pub skipped: Vec<String>,
    pub upload_error: Option<Error>,
    /// The first push that failed; the items go out with the next sync.
    pub sync_error: Option<Error>,
    /// Items left out because their data nests deeper than Plaintext keeps (`plaintext_core::too_deep`).
    pub too_deep: usize,
    /// Links to related items left out: the two went to different vaults, or one isn't in the file (or is one of `too_deep`).
    pub unlinked: usize,
    /// Stopped before the end (`import_progress_async`): `items` are what it saved.
    pub stopped: bool,
}

/// One source vault of an import, as `Session::import_plan` sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportPart {
    /// Its name in the file (trimmed), or empty.
    pub name: String,
    pub items: usize,
    pub attachments: usize,
    /// The attachments' size.
    pub bytes: u64,
    /// The vault it goes to, or None for a new vault named `name`. On a Personal
    /// or unnamed part (the default vault's), None means this device can't name
    /// the default vault, not a new one.
    pub to: Option<Hex>,
}

/// What an import is doing (`Session::import_progress_async`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum ImportStage {
    /// Making the vaults it needs.
    #[default]
    Vaults,
    /// Saving the items without attachments.
    Items,
    /// Uploading attachments, saving each item once its own are up.
    Attachments,
    /// Sending each vault to the server.
    Sync,
}

/// Where an import stands: `done` of `total` in `stage` (vaults, items,
/// attachments, vaults).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportProgress {
    pub stage: ImportStage,
    pub done: usize,
    pub total: usize,
    /// Attachments: how many bytes of them are done, of `bytes_total`.
    pub bytes: u64,
    pub bytes_total: u64,
    /// Vaults and Sync: the vault being made or synced (empty once Sync is done).
    pub vault: String,
}

/// Passes on an import's progress: every Vaults and Sync step (a few per vault,
/// so a long push never shows the vault before it), each stage's first and last
/// step, and the other Items and Attachments steps at most every 100 ms.
/// Remembers a `false` from it as a stop.
struct Throttle<F> {
    progress: F,
    last: Option<ImportStage>,
    at: u64,
    stop: bool,
}

impl<F: FnMut(&ImportProgress) -> bool> Throttle<F> {
    fn send(&mut self, p: &ImportProgress) {
        let t = now_ms();
        // A clock set back counts as time gone by, so updates (and a stop) don't wait for it to catch up.
        let many = matches!(p.stage, ImportStage::Items | ImportStage::Attachments);
        if many && self.last == Some(p.stage) && p.done < p.total && t >= self.at && t - self.at < 100 {
            return;
        }
        (self.last, self.at) = (Some(p.stage), t);
        if !(self.progress)(p) {
            self.stop = true;
        }
    }
}

impl ImportReport {
    /// Whether to keep the file (or not take the warning lightly): something isn't on the server or was left out, or
    /// `unread`, as in `warning`. Links left out alone don't count: every item is in.
    pub fn incomplete(&self, unread: usize) -> bool {
        self.sync_error.is_some() || self.upload_error.is_some() || self.too_deep > 0 || unread > 0
    }

    /// What to say about the related items it couldn't link, if any.
    pub fn unlinked_note(&self) -> Option<String> {
        match self.unlinked {
            0 => None,
            1 => Some("1 related item wasn't linked: it's in another vault, or wasn't imported.".into()),
            n => Some(format!("{n} related items weren't linked: they're in other vaults, or weren't imported.")),
        }
    }

    /// What to say about the items that were already here, if any.
    pub fn joined_note(&self) -> Option<&'static str> {
        (self.joined > 0).then_some(if self.joined_passkeys { import::JOINED_PASSKEYS } else { import::JOINED })
    }

    /// What to tell the person after an import, if anything: a push or an upload
    /// that failed (`say` words the error as the app does), and the credentials it
    /// couldn't read (`unread`, from `import::unread`) or link. `cxf`: the items came
    /// from another app (Credential Exchange), not a file.
    pub fn warning(self, unread: usize, cxf: bool, say: impl Fn(Error) -> String) -> Option<String> {
        let (mut warning, unlinked, joined) = (Vec::new(), self.unlinked_note(), self.joined_note());
        if let Some(e) = self.sync_error {
            warning.push(format!("{} The items are saved on this device and go to the server with the next sync.", say(e)));
        }
        if let Some(e) = self.upload_error {
            warning.push(format!("{} These attachments weren't uploaded; add them to their items: {}.", say(e), self.skipped.join(", ")));
        }
        if !warning.is_empty() {
            warning.push(if cxf { "Don't import from that app again: it would add the items twice." } else { "Don't import this file again: it would add the items twice." }.into());
        }
        if unread > 0 {
            let what = match (cxf, unread) {
                (true, 1) => "1 credential couldn't be imported: an attachment, whose contents don't come along, or a passkey or other kind Plaintext can't read.".to_string(),
                (true, n) => format!("{n} credentials couldn't be imported: attachments, whose contents don't come along, or passkeys and other kinds Plaintext can't read."),
                (false, 1) => "1 passkey or item couldn't be read.".to_string(),
                (false, n) => format!("{n} passkeys or items couldn't be read."),
            };
            warning.push(format!("{what} What {} kept with {} item's data.", if unread == 1 { "it holds is" } else { "they hold is" }, if unread == 1 { "its" } else { "each" }));
        }
        match self.too_deep {
            0 => {}
            1 => warning.push("1 item was left out: its data nests deeper than Plaintext keeps.".into()),
            n => warning.push(format!("{n} items were left out: their data nests deeper than Plaintext keeps.")),
        }
        warning.extend(unlinked);
        warning.extend(joined.map(String::from));
        (!warning.is_empty()).then(|| warning.join("\n"))
    }
}

/// Past this many bytes of items (and manifest), a push or key rotation stages its
/// items in parts of about this size, well under the server's 32 MiB request limit.
/// Without a quota, a push carries at most four such parts of added and edited
/// items (64 MiB, what such a server lets a member stage beyond the vault's
/// items); more go in further pushes.
const STAGE_PAST: usize = 16 << 20;

/// Past this many bytes, a sync saving the sealed keyring first drops pins nothing needs (`prune_contacts`), well under the
/// server's 16 MiB cap, which a keyring that only grew would otherwise hit and never be saved again.
const KEYRING_BUDGET: usize = 12 << 20;

/// Why `share_vault` refused the Account vault (`check_share`).
const ACCOUNT_UNSHARED: &str = "Your Account vault can't be shared: it holds the login for your Plaintext account, with its Secret Key.";
/// Why `check_share` refused the vault made at signup: its key may still open the account's own login.
const PERSONAL_NOT_READY: &str =
    "Your Personal vault can't be shared yet: your Plaintext account's own login has to move out of it into your Account vault first, and that hasn't finished. Sync and try again.";
/// In a vault's details (`VaultMeta::extra`), sealed under its key: this is the account's Account vault
/// (DESIGN "The account's own login").
const ACCOUNT_MARK: &str = "account";
/// In the Account vault's details: the first key epoch of the Personal vault whose key never sealed the account's login.
const PERSONAL_EPOCH: &str = "personal_epoch";

/// Why a pull gave up: the vault kept changing between its pages (`pull_pages_async`).
const BUSY: &str = "it kept changing while it was pulled (someone kept writing to it); try again in a moment";

/// An inbox message as opened, or why it couldn't be.
pub type Received = std::result::Result<(Message, Content), plaintext_core::Error>;

pub fn now() -> u64 {
    now_ms() / 1000
}

#[cfg(not(target_arch = "wasm32"))]
pub fn now_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now().duration_since(UNIX_EPOCH).expect("clock after 1970").as_millis() as u64
}

/// `SystemTime` panics in the browser; ask JavaScript.
#[cfg(target_arch = "wasm32")]
pub fn now_ms() -> u64 {
    js_sys::Date::now() as u64
}

/// The login a new account saves for itself in its Personal vault right after
/// signup, like 1Password's own account item: username, password, the server as
/// its website (that host only) and the Secret Key in a concealed field (the apps attach the
/// Emergency Kit PDF too). A copy in the vault can't open the vault, so the kit
/// still has to be kept outside it.
pub fn account_login(server: &str, username: &str, password: &str, secret_key: &str) -> Item {
    use plaintext_core::item::{Field, Section};
    let field = Field { label: "Secret Key".into(), kind: "concealed".into(), value: secret_key.into(), extra: Default::default() };
    Item {
        kind: "login".into(),
        title: format!("Plaintext ({})", plaintext_core::crypto::server_host(server)),
        username: username.into(),
        password: password.into(),
        urls: vec![server.into()],
        // Only on the server's own host (and under it), never elsewhere on its site (the landing page, a blog).
        exact_host: true,
        sections: vec![Section { title: String::new(), fields: vec![field] }],
        created: now_ms(),
        updated: now_ms(),
        ..Default::default()
    }
}

const DEVICE: &str = "plaintext:device:";

/// The code another device scans (or the Emergency Kit's QR) to sign in:
/// `plaintext:device:<username>:<Secret Key>:<server>`. Android reads it too.
pub fn device_code(server: &str, username: &str, secret_key: &str) -> String {
    format!("{DEVICE}{username}:{secret_key}:{server}")
}

/// `device_code`'s server (as written: check it as a typed address), username and
/// Secret Key, if it's one with a valid username and Secret Key.
pub fn parse_device_code(code: &str) -> Option<(String, String, String)> {
    let mut parts = code.trim().strip_prefix(DEVICE)?.splitn(3, ':');
    let (username, sk, server) = (parts.next()?, parts.next()?, parts.next()?);
    let sk = SecretKey::parse(sk).ok()?;
    plaintext_core::identity::valid_username(username).then(|| (server.into(), username.into(), sk.encode()))
}

const PAIR: &str = "plaintext:pair:";

/// The code a new device shows for a signed-in one to scan (DESIGN "Signing in by
/// showing a code"): `plaintext:pair:<mailbox id>:<secret>:<hash of its keys and
/// name>:<server>`, all hex but the server.
#[derive(Clone)]
pub struct PairingCode {
    pub server: String,
    pub id: Hex,
    pub secret: zeroize::Zeroizing<[u8; 16]>,
    pub hash: [u8; 16],
}

impl PairingCode {
    pub fn encode(&self) -> String {
        format!("{PAIR}{}:{}:{}:{}", self.id, hex::encode(*self.secret), hex::encode(self.hash), self.server)
    }

    /// The code's parts, if it's one (its server as written: check it as a typed address).
    pub fn parse(code: &str) -> Option<PairingCode> {
        let mut parts = code.trim().strip_prefix(PAIR)?.splitn(4, ':');
        let id = parts.next()?.parse().ok()?;
        let (mut secret, mut hash) = (zeroize::Zeroizing::new([0u8; 16]), [0u8; 16]);
        hex::decode_to_slice(parts.next()?, &mut secret[..]).ok()?;
        hex::decode_to_slice(parts.next()?, &mut hash).ok()?;
        let server = parts.next().filter(|s| !s.is_empty())?.into();
        Some(PairingCode { server, id, secret, hash })
    }
}

/// A new device's open pairing mailbox: show `code`, then `wait` until a signed-in
/// device answers. It expires after five minutes (the server's), so show a new one then.
pub struct Pairing<T: AsyncTransport> {
    t: T,
    key: plaintext_core::crypto::PairingKey,
    token: String,
    pub code: PairingCode,
}

impl<T: AsyncTransport> Pairing<T> {
    /// `server` is the address the person typed, which `t` reaches; `device` names this
    /// device on the signed-in one.
    pub async fn start_async(t: T, server: &str, device: &str) -> Result<Self> {
        let key = plaintext_core::crypto::PairingKey::generate();
        let pk = key.public();
        let started: PairingStarted = call_async(&t, "POST", "/v1/pairing", None, Some(&PairingStart { pk: B64(pk.clone()), device: device.into() })).await?;
        let code = PairingCode { server: server.into(), id: started.id, secret: key.secret.clone(), hash: plaintext_core::crypto::pairing_hash(&pk, device) };
        Ok(Pairing { t, key, token: started.token, code })
    }

    /// Waits up to about 20 seconds for the answer: the username and Secret Key, or
    /// `None` to wait again. A 404 means the code expired or was answered elsewhere.
    pub async fn wait_async(&self) -> Result<Option<(String, String)>> {
        let path = format!("/v1/pairing/{}/take", self.code.id);
        let taken: PairingTaken = call_async(&self.t, "POST", &path, None, Some(&PairingTake { token: self.token.clone() })).await?;
        let Some(sealed) = taken.sealed else { return Ok(None) };
        let pt = self.key.open(&self.code.id.0, &sealed.0)?;
        let (server, username, sk) = std::str::from_utf8(&pt).ok().and_then(parse_device_code).ok_or(Error::Core(plaintext_core::Error::Tampered))?;
        // The phone sealed it for this very server; anything else isn't its answer.
        if plaintext_core::crypto::server_host(&server) != self.t.login_host() {
            return Err(Error::Core(plaintext_core::Error::Tampered));
        }
        Ok(Some((username, sk)))
    }
}

impl<T: Transport> Pairing<T> {
    pub fn start(t: T, server: &str, device: &str) -> Result<Self> {
        block_on(Self::start_async(t, server, device))
    }

    pub fn wait(&self) -> Result<Option<(String, String)>> {
        block_on(self.wait_async())
    }
}

/// A scanned pairing code's mailbox, checked against the code (`Session::pairing_request`):
/// show who's asking, then `Session::answer_pairing` with this very request.
pub struct PairingRequest {
    pub code: PairingCode,
    pk: Vec<u8>,
    /// The new device's name, as it gave it.
    pub device: String,
    /// The address it opened the mailbox from, as the server saw it.
    pub ip: String,
}

const VERIFY: &str = "plaintext:verify:";
const INVITE: &str = "plaintext:invite:";

/// The code someone scans to verify you: `plaintext:verify:<username>:<fingerprint
/// without spaces>`. Android reads it too.
pub fn verify_code(username: &str, fingerprint: &str) -> String {
    format!("{VERIFY}{username}:{}", fingerprint.replace(' ', ""))
}

/// `verify_code`'s username and fingerprint, if it's one.
pub fn parse_verify_code(code: &str) -> Option<(String, String)> {
    let (username, fp) = code.trim().strip_prefix(VERIFY)?.split_once(':')?;
    (plaintext_core::identity::valid_username(username) && !fp.is_empty()).then(|| (username.into(), fp.into()))
}

/// An invite as a link or QR: `plaintext:invite:<code>:<server>`.
pub fn invite_link(server: &str, code: &str) -> String {
    format!("{INVITE}{code}:{server}")
}

/// `invite_link`'s server (if it names one) and code. A bare code (or a server
/// setup code) parses too, without a server.
pub fn parse_invite_link(link: &str) -> Option<(Option<String>, String)> {
    let link = link.trim();
    if let Some(rest) = link.strip_prefix(INVITE) {
        let (code, server) = rest.split_once(':')?;
        return Some((Some(server.into()), code.into()));
    }
    (!link.is_empty() && !link.contains(char::is_whitespace)).then(|| (None, link.into()))
}

/// A vault member, as `Session::members` lists them.
#[derive(Debug, Clone, PartialEq)]
pub struct VaultMember {
    pub username: String,
    pub role: Role,
    /// Unix seconds; `None` never.
    pub expires: Option<u64>,
    pub verified: bool,
    /// Empty if their keys aren't pinned here yet.
    pub fingerprint: String,
    pub is_me: bool,
}

/// A site's request for a new passkey, as far as where to keep it goes.
pub struct NewPasskey<'a> {
    pub rp_id: &'a str,
    /// The site's own name for itself, the new login's title when there is one.
    pub rp_name: &'a str,
    pub user_handle: &'a [u8],
    pub user_name: &'a str,
}

impl NewPasskey<'_> {
    /// What a new login for it is called.
    pub fn title(&self) -> &str {
        if self.rp_name.is_empty() { self.rp_id } else { self.rp_name }
    }
}

/// One place a new passkey can go, as the prompts list them (DESIGN "Where it's saved"). `passkey_target_async` takes
/// the one picked.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct PasskeyPlace {
    /// Whose vault it is, in an app's own words for its accounts (the caller fills it in).
    pub account: String,
    pub vault: String,
    pub vault_name: String,
    /// The login's id, or "" for a new login.
    pub item: String,
    pub title: String,
    pub username: String,
    /// The vault's other members, agents included: whoever gets the passkey too.
    pub others: Vec<String>,
    /// `passkey_fit`; a new login's says nothing.
    pub fit: u8,
    /// Picked until the person picks another.
    pub picked: bool,
    /// Not what was searched for: here only for `order_passkey_places`, which would else pick a new login over it.
    pub aside: bool,
}

/// How well an item suits a new passkey, 0 best: it holds one for this user already (the new one goes next to it, since
/// the site may never take the new one), it's their login there with the very username, their login with the username
/// written another way (`findings::same_user`), another item for the site, any other login. None: it can't take one.
pub fn passkey_fit(it: &Item, new: &NewPasskey) -> Option<u8> {
    let page = format!("https://{}", new.rp_id);
    // By host alone: a passkey is good on any port, and on every host under its `rp_id`, so one for google.com belongs
    // in a login that fills only on accounts.google.com too.
    let here = || plaintext_core::findings::web_hosts(it).iter().map(|h| format!("https://{h}")).any(|h| plaintext_core::site::matches(&h, &page, it.exact_host) || plaintext_core::site::matches(&page, &h, true));
    match () {
        _ if it.archived => None,
        _ if it.passkeys.iter().any(|q| q.rp_id == new.rp_id && q.user_handle.0 == new.user_handle) => Some(0),
        // Somebody's login, not a card or a note kept for the site: with no username, that would match one too.
        _ if here() => Some(if it.kind != "login" { 3 } else if it.username == new.user_name { 1 } else if plaintext_core::findings::same_user(new.rp_id, &it.username, new.user_name) { 2 } else { 3 }),
        _ => (it.kind == "login").then_some(4),
    }
}

/// The places in one vault the account may write to: its items for the site, or with a `query` every one that matches,
/// and in the account's default vault a new login. `others`: its other members.
pub fn passkey_places<'a>(vault: &Hex, name: &str, others: Vec<String>, default: bool, items: impl Iterator<Item = (&'a Hex, &'a Item)>, new: &NewPasskey, query: &str) -> Vec<PasskeyPlace> {
    let say = |s: &str| safe_text(s, 100, false);
    let place = |item: String, title: &str, username: &str, fit: u8| PasskeyPlace { account: String::new(), vault: vault.to_string(), vault_name: say(name), item, title: say(title), username: say(username), others: others.clone(), fit, picked: false, aside: false };
    let query = query.trim();
    let mut out: Vec<_> = items
        .filter_map(|(id, it)| {
            let found = query.is_empty() || it.matches(query);
            // Only one that could be picked matters unlisted, told by its user first: reading websites is slow (40 ms for
            // 5,000 logins, at each key typed).
            let theirs = || !it.passkeys.is_empty() || it.username == new.user_name || plaintext_core::findings::same_user(new.rp_id, &it.username, new.user_name);
            if !found && !(others.is_empty() && theirs()) {
                return None;
            }
            let fit = passkey_fit(it, new)?;
            let listed = if found { fit < 4 || !query.is_empty() } else { fit <= 2 };
            listed.then(|| PasskeyPlace { aside: !found, ..place(id.to_string(), &it.title, &it.username, fit) })
        })
        .collect();
    if default {
        out.push(place(String::new(), new.title(), new.user_name, 4));
    }
    out
}

/// How many logins `order_passkey_places` keeps: past that, a search finds the one.
const PLACES: usize = 50;

/// Every account's places in the order to list them, with one picked: the best fit for this user (`passkey_fit` up to 2)
/// in a vault nobody else is in, else a new login in the first account. A member of a shared vault could plant a login
/// there for the passkey, with its private key, to land in, so only the person picks one of those. The picked one is
/// first, then the best fits, then the other new logins. With a search that doesn't find the picked one, none is.
pub fn order_passkey_places(mut places: Vec<PasskeyPlace>) -> Vec<PasskeyPlace> {
    let best = places.iter().enumerate().filter(|(_, p)| !p.item.is_empty() && p.fit <= 2 && p.others.is_empty()).min_by_key(|(_, p)| p.fit).map(|(i, _)| i);
    if let Some(i) = best.or_else(|| places.iter().position(|p| p.item.is_empty())) {
        places[i].picked = true;
    }
    places.retain(|p| !p.aside);
    places.sort_by_key(|p| (!p.picked, p.item.is_empty(), p.fit, !p.others.is_empty(), p.title.to_lowercase()));
    let mut kept = 0;
    places.retain(|p| {
        kept += usize::from(!p.item.is_empty());
        p.item.is_empty() || kept <= PLACES
    });
    places
}

/// Someone on the server, as `Session::people_async` lists them.
#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub username: String,
    pub is_agent: bool,
    /// An agent's human.
    pub owner: Option<String>,
    pub admin: bool,
    pub disabled: bool,
    pub verified: bool,
}

/// An account's People page (`Session::people_page_async`).
#[derive(Debug, Clone, PartialEq)]
pub struct PeoplePage {
    /// Everyone but the account itself, by `PersonRow::group`, then by name.
    pub people: Vec<PersonRow>,
    /// The invite links it made that nobody has used yet, the oldest first.
    pub links: Vec<OpenLink>,
    /// The account is its server's admin: it may disable, enable and delete everyone here.
    pub admin: bool,
    /// The server has teams.
    pub teams: bool,
    /// The account's team and the teams inviting it.
    pub view: TeamView,
    /// Whether it may make invite links (admins; anyone on open servers).
    pub link: bool,
    pub seat: Seat,
    /// The team's seats with one more: what `add_person_async` takes to buy it.
    pub next_seats: u32,
}

/// An invite link nobody has used yet, on the People page.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenLink {
    /// What `take_back_invite_async` takes.
    pub id: Hex,
    /// Its code, for `invite_link`; `None` when its secret isn't on this device (another one made it since the last sync).
    pub code: Option<String>,
    /// Seconds since 1970.
    pub expires: u64,
    /// It also invites to the team the account owns.
    pub team: bool,
    /// The vaults whoever signs up with it gets.
    pub vaults: Vec<(Hex, Role)>,
}

/// Whether the team an account owns has room for one more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seat {
    /// It owns no team.
    NoTeam,
    /// The team never paid, so it can't invite anyone yet.
    Unpaid,
    Free,
    /// None free, and one more can be bought at once (its card pays for the team).
    Buy,
    /// None free, and seats can't be bought at once: its payment ran out, or an earlier owner's card pays.
    Full,
}

/// Where someone stands on the People page, in the order it lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PersonGroup {
    Team,
    Invited,
    Other,
    Disabled,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PersonRow {
    pub username: String,
    pub verified: bool,
    pub is_agent: bool,
    /// An agent's human.
    pub owner: Option<String>,
    pub admin: bool,
    pub disabled: bool,
    /// Invited to the account's team and not in it yet.
    pub invited: bool,
    /// In the account's team, which it owns.
    pub member: Option<TeamMember>,
    /// The vaults they're in, then none left out that the account could give them.
    pub vaults: Vec<PersonVault>,
}

impl PersonRow {
    pub fn group(&self) -> PersonGroup {
        match self {
            p if p.disabled => PersonGroup::Disabled,
            p if p.member.is_some() => PersonGroup::Team,
            p if p.invited => PersonGroup::Invited,
            _ => PersonGroup::Other,
        }
    }
}

/// A vault on someone's page: what they may do in it (None: they aren't in it, and the account could add them).
#[derive(Debug, Clone, PartialEq)]
pub struct PersonVault {
    pub vault: Hex,
    pub role: Option<Role>,
    pub expires: Option<u64>,
    /// The account may change it.
    pub manage: bool,
}

/// The seats of a team somebody is in or invited to, by name or with a link nobody has used yet. There may be more than it
/// has: its seats may be lowered to its members while invites are pending.
fn seats_taken(t: &Team) -> usize {
    t.members.len() + t.invited.len() + t.links as usize
}

/// Whether a team has a seat nobody is in or invited to (`seats_taken`).
fn free_seat(t: &Team) -> bool {
    seats_taken(t) < t.seats as usize
}

/// Whether one more seat can be bought when none is free: on our own running subscription, and only if it would be a free
/// one, so there's a point in paying for it.
fn seat_for_sale(t: &Team) -> bool {
    t.paid && t.bought && seats_taken(t) <= t.seats as usize
}

/// The seats to raise `t`, as just read, to so that there's one for one more person: none when one is free (one a failed
/// try bought, too), or the one more that `seats` agrees to, if it's enough. Never more than that one: the team may have
/// changed since the person saw what they'd pay.
fn seat_to_buy(t: &Team, seats: Option<u32>) -> Result<Option<u32>> {
    match seats {
        // A team that never paid has none, and the server says so.
        _ if free_seat(t) || t.until.is_none() => Ok(None),
        Some(n) if n == t.seats.saturating_add(1) && seat_for_sale(t) => Ok(seats),
        _ => Err(Error::Refused("no seat is free, and your team changed meanwhile: close this and try again".into())),
    }
}

/// How long the vaults picked for an invite are kept (`InviteVaults`): its week, and 30 days for a device to sync.
const INVITE_VAULTS_KEPT: u64 = 37 * 86400;

/// Pending invites a team may have at once (the server's `MAX_INVITES`).
const TEAM_INVITES_MAX: usize = 100;

/// An inbox message as the apps show it (`Session::inbox_entries_async`).
#[derive(Debug)]
pub struct InboxEntry {
    /// `None` for a message that couldn't be opened.
    pub id: Option<Hex>,
    pub from: String,
    pub verified: bool,
    pub from_agent_of_mine: bool,
    /// What it holds, or why it couldn't be opened (it failed verification or expired).
    pub content: std::result::Result<Content, String>,
    pub expires: Option<u64>,
}

/// One of the account's own share links (`Session::links`).
#[derive(Debug)]
pub struct SharedLink {
    pub id: Hex,
    /// `None`: an app from before notes made it, or it was made on a server from before.
    pub note: Option<LinkNote>,
    pub created: Option<u64>,
    pub expires: u64,
    /// `None`: no limit.
    pub views_left: Option<u32>,
}

/// What a move keeps of the original (`delete_original`): whether it changed since it was copied.
pub fn item_hash(it: &Item) -> String {
    hex::encode(plaintext_core::crypto::sha256(&serde_json::to_vec(it).unwrap_or_default()))
}

/// A login's timestamp: the server takes only one signed later than the
/// account's last login, so two logins in one millisecond mustn't share it.
fn login_ms() -> u64 {
    static LAST: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    *last = now_ms().max(*last + 1);
    *last
}

/// How requests reach the server. `Http` for real use; tests and embedders may plug in others.
pub trait Transport {
    fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)>;
    /// The server's host as the user typed it (`crypto::server_host`); logins are signed for it.
    fn host(&self) -> String;
}

/// The same, for callers that can't block: the browser extension sends through
/// `fetch` (see `wasm/`). Every `Transport` is one, so `Session`'s logic is
/// written once, async, and the blocking methods drive it to completion.
pub trait AsyncTransport {
    fn fetch(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> impl Future<Output = Result<(u16, Vec<u8>)>>;
    /// As `Transport::host`.
    fn login_host(&self) -> String;
    /// A break in a long stretch of work on this device, so a browser draws and takes clicks meanwhile (the web
    /// app's waits for a timer). Nothing elsewhere.
    fn pause(&self) -> impl Future<Output = ()> {
        std::future::ready(())
    }
}

impl<T: Transport> AsyncTransport for T {
    fn fetch(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> impl Future<Output = Result<(u16, Vec<u8>)>> {
        std::future::ready(self.send(method, path, token, body))
    }
    fn login_host(&self) -> String {
        self.host()
    }
}

/// Runs a future that a blocking `Transport` has already finished: its requests
/// complete inside `fetch`, so the first poll is the last.
fn block_on<F: Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    match f.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(v) => v,
        std::task::Poll::Pending => unreachable!("a blocking Transport never leaves a request pending"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub struct Http {
    pub base: String,
    agent: ureq::Agent,
}

#[cfg(not(target_arch = "wasm32"))]
impl Http {
    pub fn new(base: &str) -> Http {
        use std::time::Duration;
        // No redirects: a server (or a share link's server) can't bounce a request
        // to another host. Timeouts: a server that stops answering can't hang us.
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_global(Some(Duration::from_secs(600)))
            // A connection kept a minute, not 15 s, so the next action rarely pays for a new
            // one (a post-quantum TLS handshake: about three round trips more).
            .max_idle_age(Duration::from_secs(60))
            // Post-quantum key exchange first (pqtls.rs).
            .tls_config(ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(pqtls::provider()).build())
            .build()
            .into();
        Http { base: base.trim_end_matches('/').into(), agent }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Transport for Http {
    fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
        let url = format!("{}{}", self.base, path);
        let auth = token.map(|t| format!("Bearer {t}"));
        let req = ureq::http::Request::builder().method(method).uri(&url).header("content-type", "application/json");
        let req = match &auth {
            Some(a) => req.header("authorization", a),
            None => req,
        };
        let req = req.body(body.unwrap_or_default()).map_err(|e| Error::Network(e.to_string()))?;
        let mut resp = self.agent.run(req).map_err(|e| Error::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        let bytes = resp.body_mut().with_config().limit(128 << 20).read_to_vec().map_err(|e| match e {
            // Like a vault too big to pull: that vault waits, the others still sync.
            ureq::Error::BodyExceedsLimit(_) => Error::Server(413, "the server's answer is bigger than this app takes in one go".into()),
            e => Error::Network(e.to_string()),
        })?;
        Ok((status, bytes))
    }

    fn host(&self) -> String {
        plaintext_core::crypto::server_host(&self.base)
    }
}

/// The share-link page. It's static and lives apart from every vault server: whoever
/// serves the page's script could read the key in the link. Self-hosters can host
/// `docs/s/` on their own domain and use that instead.
pub const LINK_PAGE: &str = "https://getplaintext.org/s/";

pub use plaintext_core::crypto::insecure_url;

/// A username put into a request's path: only a valid one, so it can't name another route.
fn in_path(username: &str) -> Result<&str> {
    match plaintext_core::identity::valid_username(username) {
        true => Ok(username),
        false => Err(Error::Refused(format!("{username:?} isn't a username"))),
    }
}

/// Have I Been Pwned's password range API, which `breach_count` asks.
pub const BREACH_API: &str = "https://api.pwnedpasswords.com";

/// How many times a password appears in Have I Been Pwned, asked through `t`
/// (a transport for `BREACH_API`). Only the first five characters of its SHA-1
/// hash leave the device.
pub async fn breach_count_async<T: AsyncTransport>(t: &T, password: &str) -> Result<u64> {
    let (prefix, suffix) = plaintext_core::tools::breach_prefix(password);
    let (status, body) = t.fetch("GET", &format!("/range/{prefix}"), None, None).await?;
    if status != 200 {
        return Err(Error::Server(status, "the breach check isn't available right now".into()));
    }
    Ok(plaintext_core::tools::breach_count(&String::from_utf8_lossy(&body), &suffix))
}

pub fn breach_count<T: Transport>(t: &T, password: &str) -> Result<u64> {
    block_on(breach_count_async(t, password))
}

/// Have I Been Pwned itself, whose list of breached sites `breached_sites` downloads.
pub const SITES_API: &str = "https://haveibeenpwned.com";

/// Have I Been Pwned's whole list of data breaches (`SiteBreaches::parse`), through `t` (a transport for `SITES_API`).
/// It's the same request for everyone and names no site: which of them a person has is worked out on the device.
pub async fn breached_sites_async<T: AsyncTransport>(t: &T) -> Result<plaintext_core::findings::SiteBreaches> {
    let (status, body) = t.fetch("GET", "/api/v3/breaches", None, None).await?;
    let list = (status == 200).then(|| plaintext_core::findings::SiteBreaches::parse(&body)).flatten();
    list.ok_or(Error::Server(status, "the list of breached sites isn't available right now".into()))
}

pub fn breached_sites<T: Transport>(t: &T) -> Result<plaintext_core::findings::SiteBreaches> {
    block_on(breached_sites_async(t))
}

/// What the server allows before anyone signs in (open signup, setup code).
pub fn server_info<T: Transport>(t: &T) -> Result<ServerInfo> {
    call(t, "GET", "/v1/info", None, NONE)
}

fn call<T: Transport, R: DeserializeOwned>(t: &T, method: &str, path: &str, token: Option<&str>, body: Option<&impl Serialize>) -> Result<R> {
    block_on(call_async(t, method, path, token, body))
}

async fn call_async<T: AsyncTransport, R: DeserializeOwned>(t: &T, method: &str, path: &str, token: Option<&str>, body: Option<&impl Serialize>) -> Result<R> {
    let (status, bytes) = raw_async(t, method, path, token, body.map(|b| serde_json::to_vec(b).expect("serializable"))).await?;
    let bytes = if status == 204 || bytes.is_empty() { b"null".to_vec() } else { bytes };
    serde_json::from_slice(&bytes).map_err(|e| Error::Server(status, format!("unexpected response: {e}")))
}

async fn raw_async<T: AsyncTransport>(t: &T, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
    let (status, bytes) = t.fetch(method, path, token, body).await?;
    if !(200..300).contains(&status) {
        return Err(Error::Server(status, String::from_utf8_lossy(&bytes).into_owned()));
    }
    Ok((status, bytes))
}

pub const NONE: Option<&()> = None;

/// How long a file no item refers to stays on the server (`Session::collect_files`).
pub const FILE_GRACE: u64 = 7 * 24 * 3600;

/// How often `sync` lists a vault's files to collect them, in seconds.
const FILE_LIST_EVERY: u64 = 3600;

/// Why the apps can't drop changes a sync said it couldn't send: it can now.
const WRITER_AGAIN: &str = "You can write to this vault again, so these changes go out with the next sync.";

/// The longest notice text apps show, in characters (the server's `NOTICE_MAX` is in bytes).
const NOTICE_CHARS: usize = 4000;

/// The server's notice (`AccountResponse::notice`), made safe to show as plain text, since
/// the server is untrusted: no control or direction-changing characters, at most
/// `NOTICE_CHARS`, and a link only to a plain `https://` address (`notice_link_ok`). Empty, or with
/// an id the server would refuse to dismiss (over 64 bytes), it's no notice.
fn safe_notice(n: Option<&Notice>) -> Option<Notice> {
    let n = n.filter(|n| n.id.len() <= 64)?;
    let text = plaintext_core::api::safe_text(&n.text, NOTICE_CHARS, true);
    let url = n.url.clone().filter(|u| notice_link_ok(u));
    (!text.is_empty()).then(|| Notice { id: n.id.clone(), text, url })
}

/// Teams' invites made safe to show: their names as plain text, and none whose owner isn't a username.
fn safe_invites(list: &[TeamInvite]) -> Vec<TeamInvite> {
    let name = |s: &str| plaintext_core::api::safe_text(s, TEAM_NAME_MAX, false);
    list.iter().filter(|i| plaintext_core::identity::valid_username(&i.owner)).map(|i| TeamInvite { name: name(&i.name), ..i.clone() }).collect()
}

/// A vault by id prefix or name (case-insensitive). A full id wins over a vault
/// someone named like it.
fn find<'a>(name: &str, vaults: impl Iterator<Item = (&'a Hex, &'a Vault)> + Clone) -> Result<Hex> {
    let n = name.to_lowercase();
    if let Some((id, _)) = vaults.clone().find(|(id, _)| id.to_string() == n) {
        return Ok(*id);
    }
    let hits: Vec<Hex> = vaults.filter(|(id, v)| v.meta.name.to_lowercase() == n || id.to_string().starts_with(&n)).map(|(id, _)| *id).collect();
    match hits.as_slice() {
        [one] => Ok(*one),
        [] => Err(Error::NotFound(format!("vault {name}"))),
        _ => Err(Error::NotFound(format!("one vault called {name} (several match)"))),
    }
}

/// What a push did to a vault, in order (`put_item_kept`).
pub enum Step {
    /// A pull it verified and merged.
    Pulled(VaultResponse),
    /// A push (or part of one) the server took.
    Pushed(VaultPut),
}

/// The outcome of `Session::sign_in_async`.
#[allow(clippy::large_enum_variant)] // short-lived, and `Done` is the common case
pub enum SignIn<T: AsyncTransport> {
    Done(Session<T>),
    /// The account needs a security key (DESIGN "Signing in with a security key").
    Key(Pending<T>),
}

/// A signed login waiting a few minutes for the account's security key: its
/// answer, a recovery code, or the approval page (`page`) finishes it. It keeps
/// the Account Unlock Key, to open the Account Key once signed in, but not the
/// login key.
pub struct Pending<T: AsyncTransport> {
    t: Option<T>,
    account_id: plaintext_core::crypto::Id,
    unlock_key: plaintext_core::crypto::Key,
    pub needed: KeyNeeded,
    /// The session and trust token, once the server finished the sign-in, so
    /// opening the account can be retried without the key.
    done: Option<(String, String)>,
}

impl<T: AsyncTransport> Pending<T> {
    /// What to keep to pick this up in another process (the browser extension's
    /// background can be stopped while the approval page is open). As sensitive
    /// as the Account Key: keep it only in memory.
    pub fn state(&self) -> serde_json::Value {
        serde_json::json!({ "account_id": hex::encode(self.account_id), "unlock_key": hex::encode(&self.unlock_key[..]), "needed": self.needed, "done": self.done })
    }

    pub fn restore(t: T, state: &serde_json::Value) -> Result<Self> {
        let bad = || Error::Refused("this sign-in's saved state is damaged; sign in again".into());
        let hex32 = |k: &str| -> Option<Vec<u8>> { hex::decode(state.get(k)?.as_str()?).ok() };
        let account_id = hex32("account_id").and_then(|v| v.try_into().ok()).ok_or_else(bad)?;
        let unlock_key: [u8; 32] = hex32("unlock_key").and_then(|v| v.try_into().ok()).ok_or_else(bad)?;
        let needed = serde_json::from_value(state.get("needed").cloned().ok_or_else(bad)?).map_err(|_| bad())?;
        let done = state.get("done").cloned().and_then(|d| serde_json::from_value(d).ok());
        Ok(Pending { t: Some(t), account_id, unlock_key: zeroize::Zeroizing::new(unlock_key), needed, done })
    }

    /// The server finished the sign-in, but opening the account failed: `finish`
    /// again (with nothing) only opens it.
    pub fn signed_in(&self) -> bool {
        self.done.is_some()
    }

    /// Where the approval page is, after the server's address, for apps that
    /// can't talk to the key themselves: it asks the key in the browser.
    pub fn page(&self) -> String {
        format!("/v1/login/key#{}", hex::encode(&self.needed.challenge.0))
    }

    /// The key's relying party: this server's host as the user typed it, never
    /// what the server says, so a look-alike can't ask for the real server's answer.
    pub fn rp_id(&self) -> String {
        self.t.as_ref().map(|t| plaintext_core::crypto::rp_id(&t.login_host())).unwrap_or_default()
    }

    /// The account's credentials a key may answer with here: those made for `rp_id`.
    pub fn key_creds(&self) -> Vec<Vec<u8>> {
        let rp = self.rp_id();
        self.needed.keys.iter().filter(|k| k.rp_id == rp).map(|k| k.id.0.clone()).collect()
    }

    /// The clientDataJSON a key asked by this device signs: as a browser at
    /// `server` (the address as typed) would make it for this sign-in's challenge.
    pub fn key_client_data(&self, server: &str) -> Vec<u8> {
        plaintext_core::crypto::client_data("webauthn.get", &self.needed.challenge.0, &plaintext_core::crypto::origin(server))
    }

    /// Finish with the key's `assertion`, a `recovery` code, or neither once the
    /// approval page has the key's answer (until then this fails with 409, and
    /// can be tried again). Also returns the token that spares this device the
    /// key at later sign-ins (`Session::sign_in_async`'s `trust`): keep it. It's
    /// empty after a page approval, which can be phished and so earns none.
    pub async fn finish_async(&mut self, assertion: Option<Assertion>, recovery: Option<&str>) -> Result<(Session<T>, String)> {
        let t = self.t.as_ref().ok_or_else(|| Error::Refused("this sign-in is finished already".into()))?;
        if self.done.is_none() {
            let req = LoginFinish { pending: self.needed.pending.clone(), assertion, recovery: recovery.map(String::from) };
            let resp: LoginResponse = call_async(t, "POST", "/v1/login/finish", None, Some(&req)).await?;
            self.done = Some((resp.token, resp.trust.unwrap_or_default()));
        }
        let (token, trust) = self.done.clone().expect("set above");
        let (account, keyring, acct) = Session::<T>::fetch_account(t, &self.account_id, &self.unlock_key, &token).await?;
        let t = self.t.take().expect("checked above");
        Ok((Session::opened(t, token, account, keyring, &acct), trust))
    }
}

impl<T: Transport> Pending<T> {
    pub fn finish(&mut self, assertion: Option<Assertion>, recovery: Option<&str>) -> Result<(Session<T>, String)> {
        block_on(self.finish_async(assertion, recovery))
    }
}

/// A signed-in, unlocked account.
pub struct Session<T: AsyncTransport> {
    pub t: T,
    pub token: String,
    pub account: Account,
    pub keyring: Keyring,
    /// The server keyring's counter this copy last matched; `None` after `restore`.
    keyring_counter: Option<u64>,
    keyring_dirty: bool,
    /// Who this session pinned from the directory: kept when an oversized keyring drops pins (`prune_contacts`), since
    /// it's about to seal to them, show their fingerprint or mark them verified.
    pinned: BTreeSet<String>,
    pub admin: bool,
    /// The account's plan on a hosted server, as of the last account fetch (DESIGN "Plans").
    pub plan: Option<Plan>,
    /// Where to pay for a plan (`AccountResponse::checkout`), as of the last account fetch.
    pub checkout: Option<String>,
    /// Where the plan's subscription was bought (`AccountResponse::billed`), as of the last account fetch.
    pub billed: Option<String>,
    /// Where to manage that subscription (`AccountResponse::manage`), as of the last account fetch.
    pub manage: Option<String>,
    /// The store products an app may sell this account (`AccountResponse::play`, `apple`), as of the last account fetch.
    pub play: Vec<String>,
    pub apple: Vec<String>,
    /// The plan has lapsed, by the server's clock (`AccountResponse::lapsed`), as of the last account fetch.
    pub lapsed: bool,
    /// The server operator's notice this account hasn't dismissed (`AccountResponse::notice`),
    /// as of the last account fetch, made safe to show (`safe_notice`). `dismiss_notice` clears it.
    pub notice: Option<Notice>,
    /// The teams inviting this account (`AccountResponse::team_invites`), as of the last account fetch, made safe to show.
    /// Its Inbox lists them; `join_team` and `decline_team` take one off.
    pub team_invites: Vec<TeamInvite>,
    pub vaults: BTreeMap<Hex, Vault>,
    /// Vaults the server stopped listing. Their verified state is kept, so if
    /// they come back the server can't hand us an older copy as if new. Changes
    /// made here can't be sent: sync says so until `discard_changes` drops them,
    /// keeping only that guard (`Vault::forget`).
    pub hidden: BTreeMap<Hex, Vault>,
    /// Child agents' vaults we own, as a parent agent or as the person who owns the parent (DESIGN "Agents"): kept
    /// apart from `vaults`, so nothing that lists vaults or items ever shows them. Only the copy refresh and the
    /// Agents page read them; pull and push borrow them into `vaults` meanwhile (`lend`).
    child_vaults: BTreeMap<Hex, Vault>,
    /// Per vault, members whose accounts the server says were deleted.
    gone: BTreeMap<Hex, Vec<String>>,
    /// Per vault, its `VaultResponse::keep` as of the last pull.
    keep: BTreeMap<Hex, Vec<String>>,
    /// What the last `sync` couldn't do, for the user to see: vaults that didn't
    /// verify (kept as last verified, or left out if never verified) and invite
    /// conflicts. One bad vault doesn't stop the rest from syncing.
    pub problems: Vec<Problem>,
    /// Vaults whose changes the last `sync` couldn't send because we may only
    /// read them now, or the server stopped listing them (`hidden`);
    /// `discard_changes` drops the changes and the warning (`Problem::unsent`).
    pub unsendable: Vec<Hex>,
    /// For an agent: vaults the last `sync` found waiting for its owner to let this session in (DESIGN "Agents"),
    /// kept out of `vaults` until then.
    pub waiting: Vec<Hex>,
    /// `STAGE_PAST`; tests use less.
    stage_past: usize,
    /// The server has a storage quota (as of the last account fetch). Then a push
    /// isn't split (`push_async`): over the quota every push must remove items,
    /// and only the first part would carry the deletes. Assumed until a session
    /// restored offline first fetches the account. Not set by plans alone
    /// (`AccountResponse::limited`): an unlimited payer's vault refuses a big
    /// unsplit push, and a lapsed one's deletes go on their own anyway.
    quota: bool,
    /// The server limits storage, by a quota or plans (`AccountResponse::limited`),
    /// so a vault handed on needs room: leaving and deleting the account check it.
    /// Assumed, as `quota` is.
    limited: bool,
    /// When `sync` last listed each vault's files (`collect_files_due`), by this device's clock.
    files_listed: BTreeMap<Hex, u64>,
    /// The server's clock minus this device's (ms), from the last file listing:
    /// Recently Deleted's 30 days run on it and the device's (`clocks_ms`).
    clock_offset: Option<i64>,
    /// The server's keyring didn't open: the next save replaces it with `KeyringPut::keep_previous`.
    keyring_junk: bool,
    /// The account as opening the session fetched it, for `sync_opened`; any
    /// other sync drops it.
    fetched: Option<Box<AccountResponse>>,
    /// Nothing of this session is kept on the device (an app extension's): a change that fails is taken back
    /// (`change_kept_async`), or it would wait in memory and go out with a later push after the person was told it
    /// wasn't saved (or twice, once they try again).
    pub keeps_nothing: bool,
    /// For the one change after `passkey_target_async`: the vault it's for and the members its prompt named.
    named: Option<(Hex, Vec<String>)>,
}

/// Something the last sync couldn't do, in words (which may end with a CLI hint).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub text: String,
    /// The vault it suggests leaving: never one of your own, since leaving a
    /// vault nobody else uses deletes it.
    pub leave: Option<Hex>,
    /// The vault it's about, so leaving that vault drops it.
    pub vault: Option<Hex>,
    /// The vault whose changes it says can't be sent, so dropping them drops it.
    pub unsent: Option<Hex>,
}

/// What leaving a vault would do, to say before it happens (`leave_check_async`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LeaveCheck {
    /// None for a vault this device can't open.
    pub name: Option<String>,
    /// Who else can still use it, by username, as the server counts them. With nobody, leaving deletes it. None
    /// when this device can't open the vault, so it can't tell.
    pub others: Option<Vec<String>>,
    /// The others keep it, but nobody can add people or replace its key any more.
    pub only_owner: bool,
    /// Changes to it that haven't reached the server yet, which are lost.
    pub unsent: bool,
    /// It counts against us and isn't our own, or this device can't open it: if none of the others has room for it,
    /// it's deleted for everyone.
    pub may_delete: bool,
    /// It holds this account's own login (password and Secret Key), as the Account vault does.
    pub own_login: bool,
}

impl From<String> for Problem {
    fn from(text: String) -> Self {
        Problem { text, leave: None, vault: None, unsent: None }
    }
}

impl From<&str> for Problem {
    fn from(text: &str) -> Self {
        text.to_string().into()
    }
}

impl std::ops::Deref for Problem {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

/// The account's keyring as the server serves it, or, where that doesn't open with the Account Key, the one it kept
/// from before the session that wrote those bytes (`/v1/account/keyring/previous`): a stolen session token can write
/// any bytes there, but not past another session's last copy (DESIGN "Known limits"). `true` when it's the earlier
/// one, which the next keyring save puts back. Only a failure to decrypt counts: bytes that open but don't parse may
/// be a newer client's.
async fn server_keyring<T: AsyncTransport>(t: &T, token: &str, account: &Account, acct: &AccountResponse) -> Result<(Keyring, bool)> {
    let (keyring, earlier) = match Keyring::open(account, &acct.keyring.0) {
        Err(plaintext_core::Error::Tampered) => {
            let prev: B64 = match call_async(t, "GET", "/v1/account/keyring/previous", Some(token), NONE).await {
                Ok(p) => p,
                // None kept (or a server from before it kept one): it fails as it would have.
                Err(Error::Server(404, _)) => return Err(plaintext_core::Error::Tampered.into()),
                Err(e) => return Err(e),
            };
            (Keyring::open(account, &prev.0)?, true)
        }
        k => (k?, false),
    };
    if keyring.username != acct.username {
        return Err(plaintext_core::Error::Tampered.into());
    }
    Ok((keyring, earlier))
}

/// The logic, written once. Browsers call these through an `AsyncTransport`;
/// everything else uses the blocking methods below, which run the same code.
impl<T: AsyncTransport> Session<T> {
    /// Sign in with keys derived from (password, Secret Key) or an agent key.
    /// An account that needs a security key is refused: people's apps use `sign_in_async`.
    pub async fn login_async(t: T, d: &Derived, device: &str) -> Result<Self> {
        let req = plaintext_core::login_request(d, login_ms(), device, &t.login_host());
        let resp: LoginResponse = call_async(&t, "POST", "/v1/login", None, Some(&req)).await?;
        Self::open_async(t, &d.account_id, &d.unlock_key, resp.token).await
    }

    /// Sign in with (password, Secret Key). If the account needs a security key
    /// and `trust` (this device's token from an earlier such sign-in) doesn't
    /// spare it, a `Pending` sign-in comes back for the key to finish.
    pub async fn sign_in_async(t: T, d: &Derived, device: &str, trust: Option<&str>) -> Result<SignIn<T>> {
        let mut req = plaintext_core::login_request(d, login_ms(), device, &t.login_host());
        req.keys = true;
        req.trust = trust.map(String::from);
        let resp: LoginResponse = call_async(&t, "POST", "/v1/login", None, Some(&req)).await?;
        match resp.key {
            Some(needed) => Ok(SignIn::Key(Pending { t: Some(t), account_id: d.account_id, unlock_key: d.unlock_key.clone(), needed, done: None })),
            None => Ok(SignIn::Done(Self::open_async(t, &d.account_id, &d.unlock_key, resp.token).await?)),
        }
    }

    async fn open_async(t: T, account_id: &plaintext_core::crypto::Id, unlock_key: &plaintext_core::crypto::Key, token: String) -> Result<Self> {
        let (account, keyring, acct) = Self::fetch_account(&t, account_id, unlock_key, &token).await?;
        Ok(Self::opened(t, token, account, keyring, &acct))
    }

    async fn fetch_account(t: &T, account_id: &plaintext_core::crypto::Id, unlock_key: &plaintext_core::crypto::Key, token: &str) -> Result<(Account, (Keyring, bool), AccountResponse)> {
        let acct: AccountResponse = call_async(t, "GET", "/v1/account", Some(token), NONE).await?;
        let account = plaintext_core::open_account(account_id, unlock_key, &acct)?;
        let keyring = server_keyring(t, token, &account, &acct).await?;
        Ok((account, keyring, acct))
    }

    /// With `keyring.1`, the keyring is the server's earlier one (`server_keyring`), uploaded again on the next save.
    fn opened(t: T, token: String, account: Account, keyring: (Keyring, bool), acct: &AccountResponse) -> Self {
        let (keyring, keyring_dirty) = keyring;
        Session {
            t,
            token,
            account,
            keyring,
            keyring_counter: Some(acct.keyring_counter),
            keyring_dirty,
            pinned: BTreeSet::new(),
            admin: acct.admin,
            plan: acct.plan.clone(),
            // Plain https links only (the CLI prints them as they are; the apps check for Stripe's page themselves),
            // and for Manage, only Stripe's portal or a store's subscriptions page.
            checkout: acct.checkout.clone().filter(|u| plain_link(u)),
            billed: acct.billed.clone(),
            manage: acct.manage.clone().filter(|u| plaintext_core::api::manage_page(u)),
            play: acct.play.clone(),
            apple: acct.apple.clone(),
            lapsed: acct.lapsed,
            notice: safe_notice(acct.notice.as_ref()),
            team_invites: safe_invites(&acct.team_invites),
            vaults: BTreeMap::new(),
            hidden: BTreeMap::new(),
            child_vaults: BTreeMap::new(),
            gone: BTreeMap::new(), keep: BTreeMap::new(),
            problems: Vec::new(),
            unsendable: Vec::new(),
            waiting: Vec::new(),
            stage_past: STAGE_PAST,
            quota: acct.quota.is_some(),
            limited: acct.limited(),
            files_listed: BTreeMap::new(), clock_offset: None, keyring_junk: keyring_dirty,
            fetched: Some(Box::new(acct.clone())),
            keeps_nothing: false,
            named: None,
        }
    }

    /// Pick up a stored session (token + Account Key, e.g. from the OS keychain)
    /// without re-entering the password.
    pub async fn resume_async(t: T, token: String, account: Account) -> Result<Self> {
        let acct: AccountResponse = call_async(&t, "GET", "/v1/account", Some(&token), NONE).await?;
        let (keyring, keyring_dirty) = server_keyring(&t, &token, &account, &acct).await?;
        Ok(Session { t, token, account, keyring, keyring_counter: Some(acct.keyring_counter), keyring_dirty, pinned: BTreeSet::new(), admin: acct.admin, plan: acct.plan.clone(), checkout: acct.checkout.clone().filter(|u| plain_link(u)), billed: acct.billed.clone(), manage: acct.manage.clone().filter(|u| plaintext_core::api::manage_page(u)), play: acct.play.clone(), apple: acct.apple.clone(), lapsed: acct.lapsed, notice: safe_notice(acct.notice.as_ref()), team_invites: safe_invites(&acct.team_invites), vaults: BTreeMap::new(), hidden: BTreeMap::new(), child_vaults: BTreeMap::new(), gone: BTreeMap::new(), keep: BTreeMap::new(), problems: Vec::new(), unsendable: Vec::new(), waiting: Vec::new(), stage_past: STAGE_PAST, quota: acct.quota.is_some(), limited: acct.limited(), files_listed: BTreeMap::new(), clock_offset: None, keyring_junk: keyring_dirty, fetched: Some(Box::new(acct)), keeps_nothing: false, named: None })
    }

    /// Pick up a stored session with no network: the token and Account Key plus
    /// this device's own keyring copy (`keyring_snapshot`). The next `sync`
    /// checks the token and folds in whatever the server's keyring gained.
    pub fn restore(t: T, token: String, account: Account, keyring_blob: &[u8]) -> Result<Self> {
        let keyring = Keyring::open(&account, keyring_blob)?;
        // No counter yet: the first sync or keyring save merges, so pins this copy never sent go up.
        Ok(Session { t, token, account, keyring, keyring_counter: None, keyring_dirty: false, pinned: BTreeSet::new(), admin: false, plan: None, checkout: None, billed: None, manage: None, play: vec![], apple: vec![], lapsed: false, notice: None, team_invites: Vec::new(), vaults: BTreeMap::new(), hidden: BTreeMap::new(), child_vaults: BTreeMap::new(), gone: BTreeMap::new(), keep: BTreeMap::new(), problems: Vec::new(), unsendable: Vec::new(), waiting: Vec::new(), stage_past: STAGE_PAST, quota: true, limited: true, files_listed: BTreeMap::new(), clock_offset: None, keyring_junk: false, fetched: None, keeps_nothing: false, named: None })
    }

    pub async fn call_async<R: DeserializeOwned>(&self, method: &str, path: &str, body: Option<&impl Serialize>) -> Result<R> {
        call_async(&self.t, method, path, Some(&self.token), body).await
    }

    pub fn me(&self) -> Me {
        self.keyring.me()
    }

    pub fn username(&self) -> &str {
        &self.keyring.username
    }

    /// The writable login a submit on `page` would update: the same username's
    /// (of several, one in a vault nobody else is in, then the one saved for this
    /// very host), or with no username (a password-only step, a change-password
    /// form) the site's only writable login. Never one in a vault a stranger shared
    /// (`trusted_vault`): they could have put it there to be handed the password.
    fn save_target_item(&self, page: &str, username: &str) -> Option<(Hex, Hex, &Item)> {
        let host = plaintext_core::site::host(page);
        let me = self.username();
        let mut found = self
            .vaults
            .iter()
            .filter(|(vid, v)| v.role(me, now()).is_some_and(|r| r >= Role::Writer) && self.trusted_vault(vid))
            .flat_map(|(vid, v)| v.items().map(move |(iid, it)| (*vid, *iid, it)))
            .filter(|(_, _, it)| !it.archived && it.matches_page(page) && (username.is_empty() || it.username == username));
        if username.is_empty() {
            let one = found.next()?;
            return found.next().is_none().then_some(one);
        }
        found.max_by_key(|(vid, _, it)| (self.private_vault(vid), it.urls.iter().any(|u| plaintext_core::site::host(u) == host)))
    }

    /// What to offer after a login form was submitted on `page` (or a generated
    /// password was filled there): `known` (saved already), `update` (another
    /// password for a saved login), `new`, or `none` (no username and no single
    /// login it could be for).
    pub fn save_offer(&self, page: &str, username: &str, password: &str) -> &'static str {
        let known = self.vaults.values().flat_map(|v| v.items()).any(|(_, it)| !it.archived && it.matches_page(page) && (username.is_empty() || it.username == username) && it.password == password);
        match (known, self.save_target_item(page, username)) {
            (true, _) => "known",
            (_, Some(_)) => "update",
            _ if username.is_empty() => "none",
            _ => "new",
        }
    }

    /// The username of the login `login_to_save` would update, for the confirm.
    pub fn save_target(&self, page: &str, username: &str) -> Option<String> {
        self.save_target_item(page, username).map(|(_, _, it)| it.username.clone())
    }

    /// The name of the vault that login is in, when someone else is in it too: the confirm says where the
    /// password goes, since everyone in the vault gets it.
    pub fn save_vault(&self, page: &str, username: &str) -> Option<String> {
        self.save_target_item(page, username).filter(|(vid, _, _)| !self.private_vault(vid)).map(|(vid, _, _)| self.vaults[&vid].meta.name.clone())
    }

    /// The login to save for a submit on `page`, as (vault, item id, item, whether it's new): a new password for
    /// the login `save_target` names (kept in its history), otherwise a new item in this account's default vault
    /// (never one someone else shared with us). With no username there must be a target.
    pub fn login_to_save(&self, page: &str, username: &str, password: &str) -> Result<(Hex, Hex, Item, bool)> {
        if let Some((vid, iid, it)) = self.save_target_item(page, username) {
            let mut it = it.clone();
            let next = Item { password: password.into(), ..it.clone() };
            it.edit(next, now_ms());
            return Ok((vid, iid, it, false));
        }
        if username.is_empty() {
            return Err(Error::Refused("there's no single saved login on this site for that password".into()));
        }
        let host = plaintext_core::site::host(page).ok_or_else(|| Error::Refused("this page has no web address to save".into()))?;
        let origin = page.split(['?', '#']).next().unwrap_or(page);
        let origin = origin.match_indices('/').nth(2).map_or(origin, |(i, _)| &origin[..i]);
        let now = now_ms();
        let it = Item { kind: "login".into(), title: host, username: username.into(), password: password.into(), urls: vec![origin.into()], exact_host: plaintext_core::item::new_logins_exact(), created: now, updated: now, ..Default::default() };
        Ok((self.default_vault()?, plaintext_core::new_item_id(), it, true))
    }

    /// Pull every vault, verify, merge, push local changes, and sync the keyring.
    pub async fn sync_async(&mut self) -> Result<()> {
        self.sync_until_async(|| false).await.map(drop)
    }

    /// `sync_async` right after opening the session, which fetched the account
    /// already: it isn't asked for again.
    pub async fn sync_opened_async(&mut self) -> Result<()> {
        let acct = self.fetched.take();
        self.sync_with_async(acct.map(|a| *a), || false).await.map(drop)
    }

    /// `sync_async`, stopping before the next vault once `stop` says so (someone
    /// is waiting on this session, say), with the last full sync's problems
    /// still in place. Returns whether it got through.
    pub async fn sync_until_async(&mut self, stop: impl Fn() -> bool) -> Result<bool> {
        self.sync_with_async(None, stop).await
    }

    async fn sync_with_async(&mut self, acct: Option<AccountResponse>, stop: impl Fn() -> bool) -> Result<bool> {
        self.fetched = None;
        if stop() {
            return Ok(false);
        }
        let acct: AccountResponse = match acct {
            Some(a) => a,
            None => self.call_async("GET", "/v1/account", NONE).await?,
        };
        self.admin = acct.admin;
        self.quota = acct.quota.is_some();
        self.limited = acct.limited();
        self.plan = acct.plan.clone();
        self.checkout = acct.checkout.clone().filter(|u| plain_link(u));
        self.billed = acct.billed.clone();
        self.manage = acct.manage.clone().filter(|u| plaintext_core::api::manage_page(u));
        self.play = acct.play.clone();
        self.apple = acct.apple.clone();
        self.lapsed = acct.lapsed;
        self.notice = safe_notice(acct.notice.as_ref());
        self.team_invites = safe_invites(&acct.team_invites);
        // Another device (or this one, restored offline) changed the keyring: fold it in.
        if Some(acct.keyring_counter) != self.keyring_counter {
            self.merge_server_keyring(&acct)?;
        }
        // Child vaults stay apart (`child_vaults`), even if a sync stopped while one was borrowed; ones no longer listed go.
        // Only a vault that is one by its signed roster (`is_child`): a server listing a real vault there can't take
        // it out of `vaults` and its rollback guard, even after a writer put a copies list into its sealed name;
        // one listed both ways stays a real vault.
        for id in acct.child_vaults.iter().filter(|id| !acct.vaults.contains(id)) {
            if self.vaults.get(id).is_some_and(|v| self.is_child(v)) {
                self.take_back(id);
            }
        }
        // Whatever leaves `child_vaults` without being a removed child's vault keeps its state, and with it the
        // rollback guard: one the server now lists as a real vault, or a real vault it had this device pull as a
        // child's. From `hidden` the loop below takes it up again where it was.
        let left: Vec<Hex> = self.child_vaults.keys().filter(|id| !acct.child_vaults.contains(id) || acct.vaults.contains(id)).copied().collect();
        for id in left {
            let v = self.child_vaults.remove(&id).expect("listed above");
            if (v.roster.is_some() || v.counter > 0) && (acct.vaults.contains(&id) || !self.is_child(&v)) {
                self.hidden.entry(id).or_insert(v);
            }
        }
        let unlisted: Vec<Hex> = self.vaults.keys().filter(|id| !acct.vaults.contains(id)).copied().collect();
        for id in unlisted {
            let v = self.vaults.remove(&id).expect("listed above");
            self.hidden.insert(id, v);
        }
        // Copies verified before the keyring kept creators, even ones that don't open any more.
        for v in self.vaults.values().chain(self.hidden.values()) {
            self.keyring_dirty |= v.note_creator(&mut self.keyring);
        }
        let last = (std::mem::take(&mut self.problems), std::mem::take(&mut self.unsendable));
        if self.lapsed {
            self.problems.push(format!("the plan for account {} has ended, so it's read-only until the plan is renewed: reading, exporting and deleting items for good still work, and changes made meanwhile wait on this device; an account read-only for 12 months with no sign-in may be deleted, along with the vaults nobody else uses", self.username()).into());
        }
        // A vault whose account is out of storage (507) keeps its unpushed changes and
        // reports the error at the end, without holding up the other vaults. So does
        // a member removal another device raced, or one too big to send (413); the next sync retries.
        let mut full = None;
        let mut failed = vec![];
        let mut waiting = vec![];
        // Turned down for this session: kept for the next one, so not "isn't listed for you any more" either.
        let mut closed = vec![];
        for id in &acct.vaults {
            if stop() {
                (self.problems, self.unsendable) = last;
                return Ok(false);
            }
            let v = self.hidden.remove(id).unwrap_or_else(|| Vault::new(*id));
            self.vaults.entry(*id).or_insert(v);
            match self.sync_and_tidy(id).await {
                // Best effort: an older server or a role that changed mid-run just means next time.
                Ok(()) => drop(self.collect_files_due(id).await),
                // Every held-back change comes after a pull, so collecting is still safe, and
                // over quota it's what makes room for the refused change (though another
                // device may collect that change's own uploads meanwhile; DESIGN "Attachments").
                Err(e) if e.held_back() => {
                    drop(self.collect_files_due(id).await);
                    // A vault this lapsed account pays for refuses changes as lapsed: the
                    // problem above already says so, so it isn't an error on every sync.
                    // A 409 is worth retrying soon, so it's the one reported.
                    if !(self.lapsed && matches!(&e, Error::Server(507, m) if m.contains("plan")) && acct.paid.contains(id)) && !matches!(full, Some(Error::Server(409, _))) {
                        full = Some(e);
                    }
                }
                // An agent's owner hasn't let this session in yet (DESIGN "Agents"): the server sent nothing of
                // the vault, which waits, out of sight, rather than count as broken.
                Err(Error::Server(423, _)) if self.keyring.owner.is_some() => {
                    if let Some(v) = self.vaults.remove(id).filter(|v| v.counter > 0) {
                        self.hidden.insert(*id, v);
                    }
                    waiting.push(*id);
                }
                // Its owner turned this session down: the vault stays, for the next session to ask again, so
                // nothing here offers to leave it.
                Err(Error::Server(403, m)) if self.keyring.owner.is_some() && m.contains("turned this session down") => {
                    let name = self.vaults.get(id).filter(|v| v.roster.is_some()).map_or_else(|| id.to_string(), |v| v.meta.name.clone());
                    if let Some(v) = self.vaults.remove(id).filter(|v| v.counter > 0) {
                        self.hidden.insert(*id, v);
                    }
                    closed.push(*id);
                    let owner = self.keyring.approver().unwrap_or_default();
                    self.problems.push(Problem { text: format!("{owner} turned this session down for vault {name}; the next session asks again"), leave: None, vault: Some(*id), unsent: None });
                }
                // Anyone can share a vault with you (or an agent); one that doesn't
                // check out mustn't stop the others. Network and session errors still do.
                // A person is never asked about (DESIGN "Agents"): a 423 for them is a server's doing, as a 403 is.
                Err(e @ (Error::Core(_) | Error::Server(403 | 404 | 423, _) | Error::NotFound(_) | Error::Refused(_))) => {
                    let own = self.is_own(id);
                    // Never offer to leave (delete) your own vault (`leavable`).
                    // Before `self.vaults.remove` below, which `leavable` looks at.
                    let leave = self.leavable(id).then_some(*id);
                    // A vault opened before keeps its name, though it may never open again.
                    let known = self.vaults.get(id).filter(|v| v.roster.is_some()).map(|v| v.meta.name.clone());
                    let read_only = matches!(e, Error::Core(plaintext_core::Error::ReadOnly));
                    // One reset while unlisted keeps its guard for the next try.
                    if known.is_none()
                        && let Some(v) = self.vaults.remove(id).filter(|v| v.counter > 0)
                    {
                        self.hidden.insert(*id, v);
                    }
                    let busy = matches!(&e, Error::Refused(m) if m == BUSY);
                    let opened = known.is_some();
                    let name = known.unwrap_or_else(|| id.to_string());
                    match opened {
                        // A change you can't send (you only read the vault) doesn't need you to
                        // leave; the vault itself synced, so it's named below if you pay for it.
                        true if read_only => {
                            // Only pending changes make a reader's push fail.
                            self.unsendable.push(*id);
                            self.problems.push(Problem {
                                text: format!("vault {name} wasn't updated: {e}, so this device's changes to it can't be sent"),
                                leave: None,
                                vault: Some(*id),
                                unsent: Some(*id),
                            })
                        }
                        // Your own vault: a server serving an old copy mustn't talk you into deleting it.
                        // Nor a vault that was only busy: it will sync next time.
                        _ if own || busy => self.problems.push(Problem { text: format!("vault {name} wasn't updated: {e}"), leave: None, vault: Some(*id), unsent: None }),
                        _ => {
                            let paid = if acct.paid.contains(id) { "; it counts against your storage" } else { "" };
                            // The app drops a trailing " (plaintext …" hint.
                            self.problems.push(Problem {
                                text: format!("vault {name} wasn't updated: {e}{paid} (plaintext vault leave {id} if you don't want it)"),
                                leave,
                                vault: Some(*id),
                                unsent: None,
                            });
                        }
                    }
                    if !read_only {
                        failed.push(*id);
                    }
                }
                Err(e) => return Err(e),
            }
        }
        for (id, v) in self.hidden.iter().filter(|(id, v)| v.has_changes() && !waiting.contains(id) && !closed.contains(id)) {
            let name = if v.meta.name.is_empty() { id.to_string() } else { v.meta.name.clone() };
            self.problems.push(Problem {
                text: format!("vault {name} isn't listed for you any more, so this device's changes to it can't be sent unless it's shared with you again"),
                leave: None,
                vault: Some(*id),
                unsent: Some(*id),
            });
            self.unsendable.push(*id);
        }
        self.waiting = waiting;
        // Someone can make you an owner and leave, and the vault counts against you
        // from then on (DESIGN "Leaving"). Name every vault you pay for: one you aren't a
        // current member of always (your own without how to leave it), one you can open
        // but didn't create, or aren't an owner of any more, only while storage is limited
        // (or a vault you took over on purpose would be named on every sync for nothing).
        // One that failed is named above.
        // A vault an agent of ours made is ours too (DESIGN "Agents"), so it isn't named while we own it, even
        // after the agent left. Roster v0's signer is checked against the agent's pinned key (`Vault::apply`), so
        // the name is enough. Without an answer from the directory, it's named.
        // Only the creators that could be ours are looked up, one by one (not the whole directory on every sync).
        let mut creators: Vec<String> = Vec::new();
        if acct.limited() {
            for id in acct.paid.iter().filter(|id| !failed.contains(id) && !self.is_own(id)) {
                if let Some(v) = self.vaults.get(id).filter(|v| v.roster.is_some() && v.creator != self.username() && v.role(self.username(), now()) == Some(Role::Owner))
                    && self.keyring.contacts.get(&v.creator).is_some_and(|c| c.verified)
                    && !creators.contains(&v.creator)
                {
                    creators.push(v.creator.clone());
                }
            }
        }
        let mut agents: Vec<String> = Vec::new();
        for c in creators {
            if self.lookup_async(&c).await.ok().is_some_and(|u| self.my_agent(&u).is_some()) {
                agents.push(c);
            }
        }
        let agent_made = |s: &Self, v: &Vault| agents.contains(&v.creator) && v.role(s.username(), now()) == Some(Role::Owner);
        for id in acct.paid.iter().filter(|id| !failed.contains(id)) {
            let text = match self.vaults.get(id).filter(|v| v.roster.is_some()) {
                Some(v) if self.is_own(id) || !acct.limited() || agent_made(self, v) => continue,
                // You made it but were signed down from owner: it still counts against you.
                Some(v) if v.creator == self.username() => format!("vault {} counts against your storage, though you're no longer an owner of it (plaintext vault leave {id} to stop that)", v.meta.name),
                Some(v) => format!("vault {} counts against your storage, though {} created it (plaintext vault leave {id} to stop that)", v.meta.name, v.creator),
                None if self.is_own(id) => {
                    // The full id too: `vault leave` can't find a vault it doesn't list by name.
                    let name = self.hidden.get(id).filter(|v| v.roster.is_some()).map_or_else(|| id.to_string(), |v| format!("{} ({id})", v.meta.name));
                    format!("vault {name} counts against your storage, but the server isn't listing it for you (unless you were taken out of it, don't leave it for that: a server can hide a vault on purpose)")
                }
                None => {
                    // The name this device last saw, if it kept the vault (`hidden`).
                    let name = self.hidden.get(id).map(|v| v.meta.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| id.to_string());
                    format!("vault {name} counts against your storage, but only an agent of yours is in it, or your access expired (plaintext vault leave {id} to stop that)")
                }
            };
            // Ahead of what else this sync says about the vault, so an app showing
            // one problem shows the one that can offer to leave it.
            let at = self.problems.iter().position(|p| p.vault == Some(*id)).unwrap_or(self.problems.len());
            self.problems.insert(at, Problem { text, leave: self.leavable(id).then_some(*id), vault: Some(*id), unsent: None });
        }
        // Child vaults (pull and push only: their members never change) and their copies, which follow their originals.
        // A real vault kept in `hidden` (verified or a rollback guard, no copies list) stays there; a child vault that landed there moves over.
        let real = |v: &Vault| (v.roster.is_some() || v.counter > 0) && !self.is_child(v);
        let kids: Vec<Hex> = acct.child_vaults.iter().filter(|id| !acct.vaults.contains(id) && !self.vaults.contains_key(id) && !self.hidden.get(id).is_some_and(real)).copied().collect();
        for id in &kids {
            if let Some(v) = self.hidden.remove(id) {
                self.child_vaults.entry(*id).or_insert(v);
            }
            if stop() {
                (self.problems, self.unsendable) = last;
                return Ok(false);
            }
            self.child_vaults.entry(*id).or_insert_with(|| Vault::new(*id));
            self.lend(id);
            let r = self.sync_vault_async(id).await;
            self.take_back(id);
            match r {
                Ok(()) => {}
                Err(e @ (Error::Server(401, _) | Error::Network(_))) => return Err(e),
                // A parent waits in its child vault while it waits in a vault the copies come from (DESIGN
                // "Agents"), which says so itself: the copies are left as they are.
                Err(Error::Server(423, _)) if self.keyring.owner.is_some() => failed.push(*id),
                Err(Error::Server(403, m)) if self.keyring.owner.is_some() && m.contains("turned this session down") => failed.push(*id),
                Err(e) => {
                    failed.push(*id);
                    self.problems.push(format!("a child agent's vault wasn't updated: {e}").into());
                }
            }
        }
        if let Err(e) = self.refresh_copies_async(&acct.vaults, &failed, acct.parents_ask).await {
            match e {
                e @ (Error::Server(401, _) | Error::Network(_)) => return Err(e),
                e => self.problems.push(format!("child agents' copies weren't updated: {e}").into()),
            }
        }
        // An expired member left listed because removing them would move the vault onto
        // this account, which has no room (`keep`), keeps the key they had: only the
        // server says why, so say so.
        let me = self.username().to_string();
        for (id, v) in self.vaults.iter().filter(|(_, v)| v.role(&me, now()) == Some(Role::Owner)) {
            let keep = self.keep.get(id).map(Vec::as_slice).unwrap_or_default();
            for m in v.roster.iter().flat_map(|r| &r.members).filter(|m| keep.contains(&m.username) && m.expires.is_some_and(|e| now() >= e)) {
                self.problems.push(Problem {
                    text: format!("vault {}: access for {} expired, but removing them would move the vault onto your account, which has no room for it, so they stay listed with the key they had until you make room", v.meta.name, m.username),
                    leave: None,
                    vault: Some(*id),
                    unsent: None,
                });
            }
        }
        // Users who joined with our invites get verified through their proof, and the vaults picked for them.
        let before = self.keyring.invite_vaults.len();
        self.keyring.invite_vaults.retain(|_, v| v.until > now());
        self.keyring_dirty |= self.keyring.invite_vaults.len() != before;
        for v in self.keyring.invite_vaults.values_mut() {
            // Deleted, left, or no longer ours to share.
            let ours = |id: &Hex| acct.vaults.contains(id) && self.vaults.get(id).is_none_or(|v| v.roster.is_none() || v.role(&me, now()) == Some(Role::Owner));
            let before = v.vaults.len();
            v.vaults.retain(|id, _| ours(id));
            self.keyring_dirty |= v.vaults.len() != before;
        }
        if !self.keyring.invites.is_empty() || self.keyring.invite_vaults.values().any(|v| !v.vaults.is_empty()) {
            let users = self.users_async().await?;
            let (done, conflicts) = self.keyring.verify_invitees(&users);
            self.keyring_dirty |= !done.is_empty();
            for n in conflicts {
                self.problems.push(format!(
                    "someone signed up with your invite as {n}, but you already had different keys for {n}; compare fingerprints in person (plaintext user verify {n} --fingerprint …)"
                ).into());
            }
            for (invite, name, vault, role, since) in self.keyring.invitees_vaults(&users) {
                if stop() {
                    break;
                }
                // Not opened here yet.
                if self.vaults.get(&vault).is_none_or(|v| v.roster.is_none()) {
                    continue;
                }
                match self.share_invited_async(&vault, &name, role, since).await {
                    // In it already (another device of ours was first): done too.
                    r if r.is_ok() || self.vaults.get(&vault).is_some_and(|v| v.role(&name, now()).is_some()) => {
                        if let Some(v) = self.keyring.invite_vaults.get_mut(&invite) {
                            v.vaults.remove(&vault);
                            self.keyring_dirty = true;
                        }
                    }
                    Err(e @ (Error::Server(401, _) | Error::Network(_))) => return Err(e),
                    // Another device of ours is sharing it right now: the next sync sees what came of it.
                    Err(Error::Server(409, m)) if m.contains("roster changed") => {}
                    Err(e) => {
                        let title = self.vaults.get(&vault).map(|v| v.meta.name.clone()).unwrap_or_default();
                        self.problems.push(Problem { text: format!("{name} joined with your invite, but vault {title} isn't shared with them yet: {e}"), leave: None, vault: Some(vault), unsent: None });
                    }
                    Ok(()) => {}
                }
            }
        }
        // Best effort: until it's done the login stays where it was, and sharing that vault tries again. Not when Personal
        // failed to sync, nor a vault this device can't open (it may be an Account vault it would make again).
        let unsure = failed.iter().any(|id| Some(*id) == self.personal() || !self.vaults.contains_key(id));
        if !self.lapsed && !unsure && !stop() {
            drop(self.move_account_login_async(false).await);
            // Only when every vault synced: one that failed may look empty here and hold the login.
            if failed.is_empty() {
                drop(self.drop_spare_account_vaults_async().await);
            }
        }
        // Every listed vault was tried, so the rosters here are the account's (one that failed and never opened has
        // nobody to keep pinned).
        self.save_keyring_with(true).await?;
        full.map_or(Ok(true), Err)
    }

    /// Whether a problem may offer to leave vault `id` (`Problem::leave`): never our
    /// own, and with no verified roster here, only a vault none of our devices ever
    /// verified (an agent's, say) or one the keyring's checkpoint says isn't ours
    /// (`checked_own`). Without that a device can't tell which of the others we
    /// created, and a server can hide one to get it offered.
    // ponytail: a server that also serves a fresh device an older keyring (without the
    // vault's checkpoint, or from before we were made an owner again) gets past this,
    // and a forged record it then uploads (with a roster version above the real
    // checkpoint's) reaches devices that have no record for that vault yet; the CLI
    // hint (#998) has the same ceiling.
    fn leavable(&self, id: &Hex) -> bool {
        let here = self.vaults.get(id).or_else(|| self.hidden.get(id)).is_some_and(|v| v.roster.is_some());
        !self.is_own(id) && (here || self.checked_own(id) == Some(false) || !self.keyring.rosters.contains_key(id))
    }

    /// `is_own` as of the roster the keyring checkpoints for vault `id`, which some
    /// device of ours verified (`Keyring::creators`), if it's recorded.
    fn checked_own(&self, id: &Hex) -> Option<bool> {
        let (_, creator, owner) = self.keyring.creators.get(id).filter(|c| self.keyring.rosters.get(id) == Some(&c.0))?;
        Some(if creator == self.username() { *owner } else { self.keyring.default_vault == Some(*id) })
    }

    /// Whether vault `id` is our own, as far as this device can tell: one we created
    /// whose roster, as last verified here, lists us as an owner, or the one made at
    /// signup unless we created it and were demoted since (with another creator, or no
    /// verified roster). The same goes for the roster a device of ours verified last
    /// (`checked_own`) where that says it's ours, or this device has no copy. Sync never
    /// suggests leaving (deleting) it.
    fn is_own(&self, id: &Hex) -> bool {
        let me = self.username();
        let signup = self.keyring.default_vault == Some(*id);
        // Never below what a device of ours verified last: a copy here may be older.
        if self.checked_own(id) == Some(true) {
            return true;
        }
        match self.vaults.get(id).or_else(|| self.hidden.get(id)) {
            // We signed the signup vault's first roster, so a chain under its id that names
            // another creator (served to a device without its checkpoint, #1001) is forged.
            Some(v) if v.roster.is_some() => if v.creator == me { v.role(me, now()) == Some(Role::Owner) } else { signup },
            // A vault reset to its rollback guard (`discard_changes`) names a creator only if
            // it was ours. With no copy, what a device of ours last verified decides, and
            // failing that, the signup vault counts.
            v => v.filter(|v| v.counter > 0).map_or_else(|| self.checked_own(id).unwrap_or(signup), |v| v.creator == me),
        }
    }

    /// See `pull`.
    pub async fn pull_async(&mut self, id: &Hex) -> Result<()> {
        self.pull_kept_async(id).await.map(drop)
    }

    /// `pull_async`, returning the response it verified and merged.
    async fn pull_kept_async(&mut self, id: &Hex) -> Result<VaultResponse> {
        let v = self.vaults.get(id).ok_or(Error::NotFound("vault".into()))?;
        let resp = self.pull_pages_async(v).await?;
        let v = self.vaults.get_mut(id).expect("checked above");
        self.keyring_dirty |= v.apply(&resp, &mut self.keyring, now())?;
        self.gone.insert(*id, resp.gone.clone());
        self.keep.insert(*id, resp.keep.clone());
        // An older app's snapshot with changes pending, and no manifest pulled to
        // fix its `base`s: fetch the latest one. If that fails, the push sends
        // everything at once, as that app did; a manifest other than the one
        // verified here is a rollback.
        if let Some(q) = v.exact_base_query()
            && let Ok(resp) = self.call_async::<VaultResponse>("GET", &format!("/v1/vaults/{id}?{q}"), NONE).await
        {
            self.vaults.get_mut(id).expect("checked above").exact_base_from(&resp)?;
        }
        Ok(resp)
    }

    /// Every page of a pull, joined into one response for `Vault::apply`. Pages
    /// must all show the vault at one counter: if it moves on midway, start over.
    async fn pull_pages_async(&self, v: &Vault) -> Result<VaultResponse> {
        let id = v.id;
        'pull: for _ in 0..5 {
            let mut all: Option<VaultResponse> = None;
            // A server that sends pages that don't move the pull on would keep a device asking forever.
            let mut asked = std::collections::HashSet::new();
            loop {
                let q = v.pull_query(all.as_ref())?;
                if !asked.insert(q.clone()) {
                    return Err(plaintext_core::Error::Tampered.into());
                }
                let page: VaultResponse = match self.call_async("GET", &format!("/v1/vaults/{id}?{q}"), NONE).await {
                    // Waiting won't make it smaller: report this vault, sync the others.
                    Err(Error::Server(413, m)) => return Err(Error::Refused(format!("too big to pull ({m})"))),
                    Err(Error::Server(409, _)) if all.is_some() => continue 'pull,
                    r => r?,
                };
                let a = match &mut all {
                    None => all.insert(page),
                    Some(a) if a.counter != page.counter => continue 'pull,
                    Some(a) => {
                        a.rosters.extend(page.rosters);
                        a.manifests.extend(page.manifests);
                        a.items.extend(page.items);
                        (a.key, a.gone, a.keep, a.more) = (page.key, page.gone, page.keep, page.more);
                        a.sealed = page.sealed.or(a.sealed.take());
                        a
                    }
                };
                if !a.more {
                    return Ok(all.expect("set above"));
                }
            }
        }
        // Not a held-back change: nothing was pulled, so nothing may be collected on its strength.
        Err(Error::Refused(BUSY.into()))
    }

    /// `Vault::listed_since`, with the server's rosters.
    async fn listed_since_async(&self, id: &Hex, since: u64, username: &str) -> Result<bool> {
        let v = self.vaults.get(id).ok_or(Error::NotFound("that vault".into()))?;
        let last = v.roster.as_ref().map_or(0, |r| r.version);
        let mut rosters: Vec<plaintext_core::api::Signed> = vec![];
        while since + (rosters.len() as u64) < last {
            let page: VaultResponse = self.call_async("GET", &format!("/v1/vaults/{id}?since={}&roster={}", v.counter, since + rosters.len() as u64), NONE).await?;
            if page.rosters.is_empty() {
                break;
            }
            rosters.extend(page.rosters);
        }
        // One made meanwhile isn't in the copy here yet.
        rosters.truncate(last.saturating_sub(since) as usize);
        Ok(v.listed_since(since, &rosters, username)?)
    }

    async fn sync_and_tidy(&mut self, id: &Hex) -> Result<()> {
        self.sync_vault_async(id).await?;
        self.remove_members_async(id, None).await
    }

    /// Pull, then push pending changes.
    pub async fn sync_vault_async(&mut self, id: &Hex) -> Result<()> {
        self.pull_async(id).await?;
        self.push_async(id).await
    }

    /// The earlier and the later of this device's clock and the server's (as of the
    /// last file listing; until one, the device's alone). Recently Deleted stamps and
    /// clamps by the later and purges by the earlier, so one wrong clock can make an
    /// item stay longer, never shorter.
    pub fn clocks_ms(&self) -> (u64, u64) {
        let (device, server) = (now_ms(), now_ms().saturating_add_signed(self.clock_offset.unwrap_or(0)));
        (device.min(server), device.max(server))
    }

    /// With the server's clock fresh from a file listing, right after a sync's
    /// pull (and push): delete for good what Recently Deleted has kept for 30
    /// days, and take items an older app unarchived out of it for good (their
    /// `trashed` would send them back, with the old date, once archived again).
    /// The caller is a writer; a reader's changes could never be sent. The pull
    /// came first, so an item restored elsewhere meanwhile stays, and if a
    /// restore lands before this push, the delete gives way to it. Returns
    /// whether anything changed.
    fn tidy_trash(&mut self, id: &Hex) -> bool {
        let (early, now) = self.clocks_ms();
        let Some(v) = self.vaults.get_mut(id) else { return false };
        let due: Vec<Hex> = v.items().filter(|(_, i)| i.trash_expired(early)).map(|(i, _)| *i).collect();
        let stale: Vec<(Hex, Item)> = v.items().filter(|(_, i)| i.trashed > 0 && !i.archived).map(|(i, it)| (*i, it.clone())).collect();
        // Stamped by a clock running ahead of both: its 30 days start now instead.
        // (A minute's slack: the listing tells the time in whole seconds.)
        let ahead: Vec<(Hex, Item)> = v.items().filter(|(_, i)| i.is_trashed() && i.trashed > now + 60_000).map(|(i, it)| (*i, it.clone())).collect();
        let changed = !due.is_empty() || !stale.is_empty() || !ahead.is_empty();
        for i in due {
            v.delete(i);
        }
        for (i, mut it) in stale {
            it.untrash();
            v.put(i, it);
        }
        for (i, mut it) in ahead {
            // On the hour, so writers clamping it at once agree and make no conflict copy.
            it.trashed = now - now % 3_600_000;
            v.put(i, it);
        }
        changed
    }

    /// Pull a vault and refuse if we may only read it. A reader's sync never
    /// pushes, so a change made anyway would stay on this device without a word.
    /// Offline it passes, so the change waits for the next sync, unless the
    /// roster we already have says we only read. An offline pull's error comes
    /// back inside (Ok(Err)) for the caller.
    async fn check_async(&mut self, id: &Hex) -> Result<Result<()>> {
        let pulled = self.pull_async(id).await;
        self.checked(id, pulled)
    }

    /// `check_async` once the pull is done.
    fn checked(&self, id: &Hex, pulled: Result<()>) -> Result<Result<()>> {
        if let Err(e) = &pulled
            && !matches!(e, Error::Network(_) | Error::Server(500..=599, _))
        {
            return pulled.map(Ok);
        }
        // A vault never pulled has no roster yet: the pull's error says more.
        if let Err(e) = self.may_write(id) {
            return if self.vaults[id].roster.is_none() { pulled.and(Err(e)) } else { Err(e) };
        }
        self.only_named(id)?;
        Ok(pulled)
    }

    /// Refused when vault `id` has a member the prompt for a new passkey didn't name (`named`), so its key never goes to
    /// somebody the person wasn't told about, even one added while it's being saved.
    fn only_named(&self, id: &Hex) -> Result<()> {
        match &self.named {
            Some((vault, names)) if vault == id && self.others_in(id).is_none_or(|o| o.iter().any(|m| !names.contains(m))) => {
                Err(Error::Refused("Someone else can open that vault now, so the passkey wasn't saved. Try again.".into()))
            }
            _ => Ok(()),
        }
    }

    /// The other members of vault `id`, safe to show; none for one never pulled.
    fn others_in(&self, id: &Hex) -> Option<Vec<String>> {
        let me = self.username();
        let roster = self.vaults.get(id)?.roster.as_ref()?;
        Some(roster.members.iter().filter(|m| m.username != me).map(|m| safe_text(&m.username, 100, false)).collect())
    }

    fn may_write(&self, id: &Hex) -> Result<()> {
        let v = self.vaults.get(id).ok_or(Error::NotFound("vault".into()))?;
        match v.role(self.username(), now()) {
            Some(r) if r >= Role::Writer => Ok(()),
            _ => Err(plaintext_core::Error::ReadOnly.into()),
        }
    }

    /// `put_item` without the network: the item is saved here at once, and the vault's next sync (`sync_vault`) sends
    /// it, merged as `put_item` would (the change is in before that sync's pull). Refused where the roster this device
    /// has says we only read; one that changed on the server meanwhile leaves it unsent, as an offline edit.
    pub fn put_item_here(&mut self, vault: &Hex, id: Hex, item: Item) -> Result<()> {
        self.may_write(vault)?;
        self.change_here(vault, |v| v.put(id, item)).map(|_| ())
    }

    /// Make a change on this device only, undone and refused where an agent's policy forbids it. Returns the vault as
    /// it was before, for `change_kept_async` to roll back to.
    fn change_here(&mut self, id: &Hex, f: impl FnOnce(&mut Vault)) -> Result<Vec<u8>> {
        let v = self.vaults.get_mut(id).ok_or(Error::NotFound("vault".into()))?;
        let before = v.snapshot(&self.account);
        // An agent's policy (DESIGN "Agents"): checked on what the change did, so no way of making one gets past it.
        let was: Option<BTreeMap<Hex, Item>> = self.keyring.owner.is_some().then(|| v.items().map(|(i, it)| (*i, it.clone())).collect());
        f(v);
        if let Some(was) = was
            && let Err(e) = self.check_change(id, &was)
        {
            let v = Vault::restore(&self.account, *id, &before)?;
            self.vaults.insert(*id, v);
            return Err(e);
        }
        Ok(before)
    }

    /// Make a change and push it; if we may only read the vault (see
    /// `check_async`), undo it and refuse. The change goes in before the pull,
    /// as with `sync_vault`, so the pull still sees another device's newer copy
    /// of the item (an edit keeps it as a conflict, a delete gives way to it).
    async fn change_async(&mut self, id: &Hex, f: impl FnOnce(&mut Vault)) -> Result<()> {
        self.change_kept_async(id, f, false).await.0
    }

    /// `change_async`, also returning the pull it merged (none if it failed), then
    /// with `log` what the push did (`Step`).
    async fn change_kept_async(&mut self, id: &Hex, f: impl FnOnce(&mut Vault), log: bool) -> (Result<()>, Vec<Step>) {
        let r = self.change_logged_async(id, f, log).await;
        self.named = None;
        r
    }

    async fn change_logged_async(&mut self, id: &Hex, f: impl FnOnce(&mut Vault), log: bool) -> (Result<()>, Vec<Step>) {
        let before = match self.change_here(id, f) {
            Ok(b) => b,
            Err(e) => return (Err(e), vec![]),
        };
        // The keyring as it was before the pulls, for an extension's undo to replay them from: one a 409's pull moved
        // past the first pull's roster would read that replay as a rollback.
        let ring = self.keeps_nothing.then(|| self.keyring.clone());
        let (pulled, resp) = match self.pull_kept_async(id).await {
            Ok(resp) => (Ok(()), Some(resp)),
            Err(e) => (Err(e), None),
        };
        let mut steps = vec![];
        // An extension's undo replays what the push did too (its 409 pulls, parts that landed).
        let logged = log || self.keeps_nothing;
        // Only the refusal is undone (and, with `keeps_nothing`, any error): after any
        // other error the change waits for the next sync, as it did before this check.
        let mut undone = false;
        let r = match self.checked(id, pulled) {
            Ok(Ok(())) => self.push_logged_async(id, logged.then_some(&mut steps)).await,
            Ok(Err(e)) => Err(e),
            Err(e @ Error::Core(plaintext_core::Error::ReadOnly)) => {
                undone = true;
                Err(self.undo_change(id, &before, resp.as_ref(), &[], None, e))
            }
            Err(e) => Err(e),
        };
        let r = match r {
            Err(e) if self.keeps_nothing && !undone => Err(self.undo_change(id, &before, resp.as_ref(), &steps, ring, e)),
            r => r,
        };
        (r, resp.map(Step::Pulled).into_iter().chain(steps).collect())
    }

    /// Take back a change `change_here` made (`before`), returning `e`. Only the change goes: the pull (`resp`), and
    /// what the push did (`steps`: its pulls, and a push of only the deletes queued here that landed) are done again,
    /// without the network, to the vault as it was before it, so what they verified (the roster, and the rollback
    /// guard) stays; checked against `ring`, a copy of the keyring from before them, when given. In an extension,
    /// conflict copies made again take the ids the live copy gave them, as a push of those may have landed
    /// unanswered. Should that fail, the change stays too (each sync says it can't be sent) rather than the guard
    /// going back; with `keeps_nothing` the vault goes instead, so the change never goes out (the next sync downloads
    /// it in full, and the next session reads it again from the device). With no response the pull failed, before
    /// `apply` or (rarely, `exact_base_from`) after it: the snapshot is then the vault's verified state, or, past
    /// that, re-applying a roster the keyring has seen reads as a rollback and that rule takes over.
    fn undo_change(&mut self, id: &Hex, before: &[u8], resp: Option<&VaultResponse>, steps: &[Step], mut ring: Option<Keyring>, e: Error) -> Error {
        let (undone, e) = match Vault::restore(&self.account, *id, before) {
            Ok(mut v) => {
                let kr = ring.as_mut().unwrap_or(&mut self.keyring);
                let replayed = resp.is_none_or(|r| v.apply(r, kr, now()).is_ok())
                    && steps.iter().all(|step| match step {
                        Step::Pulled(r) => v.apply(r, kr, now()).is_ok(),
                        // Not verified, as a pull is: only a push of what's queued here, made at this head.
                        Step::Pushed(put) => {
                            let ok = put.upserts.is_empty() && put.deletes.len() == v.deleted() && put.expected_counter == v.counter;
                            if ok {
                                v.pushed(put);
                            }
                            ok
                        }
                    });
                (replayed.then_some(v), e)
            }
            // The extension's change can't go out either way: say what failed.
            Err(_) if self.keeps_nothing => (None, e),
            Err(r) => (None, r.into()),
        };
        match undone {
            Some(mut v) => {
                if let Some(live) = self.vaults.get(id).filter(|_| self.keeps_nothing) {
                    v.adopt_ids(live);
                }
                self.vaults.insert(*id, v);
            }
            None if self.keeps_nothing => _ = self.vaults.remove(id),
            None => {}
        }
        e
    }

    /// Drop this device's changes to a vault that haven't reached the server
    /// (say, made before we became a reader) by downloading it again. The new copy
    /// must be the version this device already verified; otherwise, or if the
    /// download fails, nothing changes. Returns how many changes were dropped.
    ///
    /// A vault the server no longer lists can't be downloaded: it keeps only its
    /// rollback guard (and whether it's ours), and is downloaded in full if
    /// it's listed again.
    pub async fn discard_changes_async(&mut self, id: &Hex) -> Result<usize> {
        self.discard_async(id, false).await
    }

    /// The changes `discard_unsendable_async` would drop, and whether the server
    /// stopped listing the vault. Refused if, by the roster this device has, we
    /// may write to it: they go out with the next sync.
    pub fn unsendable_changes(&self, id: &Hex) -> Result<(&Vault, bool)> {
        if let Some(v) = self.hidden.get(id) {
            return Ok((v, true));
        }
        match self.may_write(id) {
            Ok(()) => Err(Error::Refused(WRITER_AGAIN.into())),
            Err(Error::Core(plaintext_core::Error::ReadOnly)) => Ok((&self.vaults[id], false)),
            Err(e) => Err(e),
        }
    }

    /// `discard_changes_async` for the apps, which act on a warning from an
    /// earlier sync: refused, with nothing dropped, unless the server still says
    /// the changes can't be sent (we may only read the vault, or it isn't listed
    /// for us). Offline it's refused too.
    pub async fn discard_unsendable_async(&mut self, id: &Hex) -> Result<usize> {
        self.discard_async(id, true).await
    }

    async fn discard_async(&mut self, id: &Hex, unsendable_only: bool) -> Result<usize> {
        let n = if self.hidden.contains_key(id) {
            if unsendable_only {
                let acct: AccountResponse = self.call_async("GET", "/v1/account", NONE).await?;
                if acct.vaults.contains(id) {
                    return Err(Error::Refused("This vault is shared with you again. Sync to see whether these changes can be sent.".into()));
                }
            }
            // Still ours after the reset, or the next sync would suggest leaving (deleting) it.
            let me = self.is_own(id).then(|| self.username().to_owned());
            let v = self.hidden.get_mut(id).expect("checked above");
            let n = v.changes();
            if n > 0 {
                v.forget();
                if let Some(me) = me {
                    v.creator = me;
                }
            }
            n
        } else {
            self.pull_async(id).await?;
            // Today's roster, not the one the warning came from.
            if unsendable_only && self.may_write(id).is_ok() {
                return Err(Error::Refused(WRITER_AGAIN.into()));
            }
            let n = self.vaults[id].changes();
            if n > 0 {
                // Edits overwrote, and deletes removed, the server's copies: fetch every item.
                let mut fresh = Vault::new(*id);
                let resp = self.pull_pages_async(&fresh).await?;
                let mut keyring = self.keyring.clone();
                let changed = fresh.apply(&resp, &mut keyring, now())?;
                let old = &self.vaults[id];
                if !fresh.same_head(old) {
                    // Newer: another device pushed in between. Older, or a different copy
                    // of the same version: the server is lying.
                    return Err(if fresh.counter > old.counter { Error::Refused("This vault changed meanwhile. Try again.".into()) } else { plaintext_core::Error::Rollback.into() });
                }
                // Made a writer between the two downloads: a new roster leaves the head as it was.
                if unsendable_only && fresh.role(self.username(), now()).is_some_and(|r| r >= Role::Writer) {
                    return Err(Error::Refused(WRITER_AGAIN.into()));
                }
                // The next sync uploads the keyring, as after any pull.
                self.keyring = keyring;
                self.keyring_dirty |= changed;
                self.vaults.insert(*id, fresh);
            }
            n
        };
        self.forget_unsendable(id);
        Ok(n)
    }

    /// Nothing is left to send: so is the last sync's warning about it.
    fn forget_unsendable(&mut self, id: &Hex) {
        self.unsendable.retain(|v| v != id);
        self.problems.retain(|p| p.unsent != Some(*id));
    }

    /// Push pending changes (a pull came just before), in parts if they're big
    /// (`STAGE_PAST`); on a conflict pull again and retry.
    async fn push_async(&mut self, id: &Hex) -> Result<()> {
        self.push_logged_async(id, None).await
    }

    /// `push_async`, adding what it did to `log`.
    async fn push_logged_async(&mut self, id: &Hex, mut log: Option<&mut Vec<Step>>) -> Result<()> {
        let mut conflicts = 0;
        loop {
            let me = self.me();
            let v = self.vaults.get_mut(id).ok_or(Error::NotFound("vault".into()))?;
            // Changes made while we could still write (offline, or just before a
            // demotion) can't go to a reader's vault: `push` says ReadOnly, on every
            // sync, rather than keep them without a word.
            if !v.has_changes() {
                return Ok(());
            }
            let put = v.push_part(&me, now(), if self.quota { usize::MAX } else { 4 * self.stage_past })?;
            match self.send_put_async(id, &put).await {
                // Every push carries a change, so this ends.
                Ok(()) => {
                    self.vaults.get_mut(id).expect("exists").pushed(&put);
                    if let Some(l) = log.as_mut() {
                        l.push(Step::Pushed(put));
                    }
                }
                Err(Error::Server(409, _)) if conflicts < 4 => {
                    conflicts += 1;
                    let resp = self.pull_kept_async(id).await?;
                    if let Some(l) = log.as_mut() {
                        l.push(Step::Pulled(resp));
                    }
                    self.only_named(id)?;
                }
                Err(Error::Server(409, _)) => return Err(Error::Server(409, "the vault kept changing; try again".into())),
                // Over the quota a push must remove items: send the deletes on their
                // own, so an addition that doesn't fit doesn't hold them up. Best
                // effort; the addition still waits, so the 507 is what's reported.
                Err(e @ Error::Server(507, _)) => {
                    let v = self.vaults.get_mut(id).expect("exists");
                    if v.deleted() > 0 && v.changed().next().is_some() {
                        // An older app's snapshot can't push part of its changes until a pull fixes its `base`s (`push_part`).
                        let put = v.push_part(&me, now(), 0)?;
                        if put.upserts.is_empty() && self.send_put_async(id, &put).await.is_ok() {
                            self.vaults.get_mut(id).expect("exists").pushed(&put);
                            if let Some(l) = log.as_mut() {
                                l.push(Step::Pushed(put));
                            }
                        }
                    }
                    return Err(e);
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Sends a push, staging its items first if they're too big for one request.
    async fn send_put_async(&self, id: &Hex, put: &VaultPut) -> Result<()> {
        let wire = self.staged_async(id, put).await?;
        let body = serde_json::to_vec(wire.as_ref().unwrap_or(put)).expect("serializable");
        raw_async(&self.t, "PUT", &format!("/v1/vaults/{id}"), Some(&self.token), Some(body)).await.map(drop)
    }

    /// `put` as it goes on the wire. Items too big for one request go to the
    /// server's staging area first, in parts, and the returned push commits them.
    async fn staged_async(&self, vault: &Hex, put: &VaultPut) -> Result<Option<VaultPut>> {
        let items: usize = put.upserts.iter().map(|u| u.blob.0.len()).sum();
        if put.upserts.is_empty() || items + put.sealed.0.len() <= self.stage_past {
            return Ok(None);
        }
        let stage = plaintext_core::new_item_id();
        let (mut part, mut bytes) = (Vec::new(), 0);
        for (i, u) in put.upserts.iter().enumerate() {
            part.push(u.clone());
            bytes += u.blob.0.len();
            let next = put.upserts.get(i + 1).map_or(usize::MAX, |n| n.blob.0.len());
            if bytes.saturating_add(next) > self.stage_past {
                let req = StageRequest { stage, upserts: std::mem::take(&mut part) };
                self.call_async::<()>("POST", &format!("/v1/vaults/{vault}/stage"), Some(&req)).await?;
                bytes = 0;
            }
        }
        Ok(Some(VaultPut {
            expected_counter: put.expected_counter,
            manifest: put.manifest.clone(),
            sealed: put.sealed.clone(),
            upserts: vec![],
            deletes: put.deletes.clone(),
            staged: Some(Staged { id: stage, count: put.upserts.len() as u64 }),
        }))
    }

    /// Sends a roster change, staging a key rotation's items if they're too big.
    async fn post_roster_async(&self, id: &Hex, mut update: RosterUpdate) -> Result<()> {
        if let Some(r) = &update.rotation
            && let Some(wire) = self.staged_async(id, r).await?
        {
            update.rotation = Some(wire);
        }
        self.call_async("POST", &format!("/v1/vaults/{id}/roster"), Some(&update)).await
    }

    /// Removes `who` (if given) with a new vault key. Members whose access expired,
    /// or whose accounts were deleted, go in the same roster version (the server
    /// refuses a roster naming a deleted account); without `who` that happens only
    /// on an owner's device with nothing unpushed, whichever notices first.
    async fn remove_members_async(&mut self, id: &Hex, who: Option<&str>) -> Result<()> {
        let me = self.username().to_string();
        let Some(v) = self.vaults.get(id) else { return Ok(()) };
        if who.is_none() && (v.role(&me, now()) != Some(Role::Owner) || v.has_changes()) {
            return Ok(());
        }
        let gone = self.gone.get(id).map(Vec::as_slice).unwrap_or_default();
        // Not the one the vault counts against if we've no room for it: only removing
        // them on purpose says so (507).
        let keep = self.keep.get(id).map(Vec::as_slice).unwrap_or_default();
        let mut out: Vec<&str> = v
            .roster
            .iter()
            .flat_map(|r| &r.members)
            .filter(|m| m.username != me && ((m.expires.is_some_and(|e| now() >= e) && !keep.contains(&m.username)) || gone.contains(&m.username)))
            .map(|m| m.username.as_str())
            .collect();
        out.extend(who.filter(|w| !out.contains(w)));
        if out.is_empty() {
            return Ok(());
        }
        let update = v.revoke(&self.me(), &out, now())?;
        let (out, name): (Vec<String>, String) = (out.into_iter().map(String::from).collect(), v.meta.name.clone());
        match self.post_roster_async(id, update).await {
            // `keep` came from a pull made before the payer expired, or the server's
            // clock is behind ours. The pull learns that they stay once the server
            // sees them expired (until then each sync tries again, and says so), and
            // the next sync removes the others.
            Err(Error::Server(507, m)) if who.is_none() && m.contains("onto your account") => {
                self.pull_async(id).await?;
                if !self.keep.get(id).is_some_and(|k| out.iter().any(|w| k.contains(w))) {
                    self.problems.push(Problem { text: format!("vault {name}: access for {} expired, but they weren't removed: {m}", out.join(", ")), leave: None, vault: Some(*id), unsent: None });
                }
                return Ok(());
            }
            r => r?,
        }
        self.pull_async(id).await
    }

    /// `collect_files_async` for `sync`, at most once every `FILE_LIST_EVERY` per
    /// vault: a session that keeps running (`plaintext mcp` syncs on every tool
    /// call) needn't list every file each time, and the week's grace hardly notices.
    /// The syncs in between still drop the notes of files referenced again.
    async fn collect_files_due(&mut self, vault: &Hex) -> Result<()> {
        let t = now();
        if self.files_listed.get(vault).is_some_and(|l| l.abs_diff(t) < FILE_LIST_EVERY) {
            if let Some(v) = self.vaults.get_mut(vault) {
                v.unnote_used_files();
            }
            return Ok(());
        }
        self.collect_files_async(vault, 0).await?;
        self.files_listed.insert(*vault, t);
        Ok(())
    }

    /// Delete the vault's files that no item refers to once this device has seen
    /// them so for `FILE_GRACE` (`Vault::collect_files`). They come from deleted
    /// items, edits that dropped them, and uploads whose item never got pushed;
    /// they count against the quota until then. Writers only, and only right
    /// after a pull (`sync` does that). The grace runs on the server's clock;
    /// tests move it forward by `skew` seconds.
    async fn collect_files_async(&mut self, vault: &Hex, skew: u64) -> Result<()> {
        let v = self.vaults.get(vault).ok_or(Error::NotFound("vault".into()))?;
        // Housekeeping is the people's: an agent deletes nothing for good, and one that may only add can't.
        if v.role(self.username(), now()).is_none_or(|r| r < Role::Writer) || self.keyring.owner.is_some() {
            return Ok(());
        }
        let list = self.files_async(vault).await?;
        let listed_at = now_ms();
        // A file an item here still lists but the server doesn't, deleted in the last week (by a stolen session, say),
        // comes back while the server holds it (404 once it doesn't, or from an older server).
        let listed_ids: BTreeSet<Hex> = list.files.iter().map(|f| f.id).collect();
        for f in self.vaults[vault].used_files().difference(&listed_ids) {
            match self.call_async::<()>("POST", &format!("/v1/vaults/{vault}/files/{f}/restore"), NONE).await {
                Ok(()) | Err(Error::Server(404 | 405, _)) => {}
                Err(e) => return Err(e),
            }
        }
        let listed: Vec<Hex> = list.files.into_iter().map(|f| f.id).collect();
        let due = self.vaults.get_mut(vault).expect("checked above").collect_files(&listed, list.now + skew, FILE_GRACE);
        for f in &due {
            self.call_async::<()>("DELETE", &format!("/v1/vaults/{vault}/files/{f}"), NONE).await?;
        }
        // After the files: deletes pushed now keep their items' files a week more (`used_files`).
        self.clock_offset = Some(((list.now + skew) * 1000) as i64 - listed_at as i64);
        if self.tidy_trash(vault) {
            self.push_async(vault).await?;
        }
        Ok(())
    }

    /// Every page of a vault's file listing, joined, with the first page's clock.
    async fn files_async(&self, vault: &Hex) -> Result<FileList> {
        let mut all: Option<FileList> = None;
        loop {
            let after = all.as_ref().and_then(|a| a.files.last()).map_or(String::new(), |f| format!("?after={}", f.id));
            let page: FileList = self.call_async("GET", &format!("/v1/vaults/{vault}/files{after}"), NONE).await?;
            let last = all.as_ref().and_then(|a| a.files.last()).map(|f| f.id);
            // A server whose pages don't move on would keep a device asking forever.
            if page.more && page.files.last().is_none_or(|f| last.is_some_and(|l| f.id <= l)) {
                return Err(plaintext_core::Error::Tampered.into());
            }
            let more = page.more;
            match &mut all {
                None => all = Some(page),
                Some(a) => a.files.extend(page.files),
            }
            if !more {
                let mut all = all.expect("set above");
                all.more = false;
                return Ok(all);
            }
        }
    }

    /// Fold in this device's own copy of the keyring (saved after the last run):
    /// pins it holds can't be erased by a server serving an older keyring.
    pub async fn merge_local_keyring_async(&mut self, local_blob: &[u8]) -> Result<()> {
        let mut local = Keyring::open(&self.account, local_blob)?;
        if local.username != self.keyring.username {
            return Err(plaintext_core::Error::Tampered.into());
        }
        self.keyring_dirty |= local.merge_from(&self.keyring);
        self.keyring = local;
        self.save_keyring_async().await
    }

    /// This device's copy of the keyring, sealed with the Account Key. Persist it
    /// and pass it to `merge_local_keyring` after signing in again.
    pub fn keyring_snapshot(&self) -> Vec<u8> {
        self.keyring.seal(&self.account)
    }

    /// Upload the keyring if pins changed. On a conflict, merge with the server's
    /// copy: pins are only ever added, and a pin this device made wins.
    pub async fn save_keyring_async(&mut self) -> Result<()> {
        self.save_keyring_with(false).await
    }

    /// `save_keyring_async`, and with `prune`, past the budget, first drop the pins nothing needs (`prune_contacts`).
    /// Only sync's own save prunes, once it has been through every vault the account lists: before that, the vaults
    /// here are this device's cached ones, and the members of any it hasn't seen yet would lose their pins.
    async fn save_keyring_with(&mut self, prune: bool) -> Result<()> {
        for _ in 0..5 {
            if !self.keyring_dirty {
                return Ok(());
            }
            // Restored and not yet merged: there's no counter to send, so fetch it (and fold the server's pins in) first.
            let Some(counter) = self.keyring_counter else {
                let acct: AccountResponse = self.call_async("GET", "/v1/account", NONE).await?;
                self.merge_server_keyring(&acct)?;
                continue;
            };
            let mut sealed = self.keyring.seal(&self.account);
            if prune && sealed.len() > KEYRING_BUDGET {
                // A message waiting is opened with its sender's pin; without the list, nothing is dropped.
                if let Ok(list) = self.call_async::<Vec<Signed>>("GET", "/v1/messages", NONE).await
                    && self.prune_contacts(list.into_iter().map(|s| s.signer).collect())
                {
                    sealed = self.keyring.seal(&self.account);
                }
            }
            let put = KeyringPut { expected_counter: counter, keyring: B64(sealed), keep_previous: self.keyring_junk };
            match raw_async(&self.t, "PUT", "/v1/account/keyring", Some(&self.token), Some(serde_json::to_vec(&put).expect("serializable"))).await {
                Ok(_) => {
                    self.keyring_counter = Some(counter + 1);
                    self.keyring_dirty = false;
                    self.keyring_junk = false;
                }
                Err(Error::Server(409, _)) => {
                    let acct: AccountResponse = self.call_async("GET", "/v1/account", NONE).await?;
                    self.merge_server_keyring(&acct)?;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Fold the server's keyring into ours and take its counter. One that doesn't open with our Account Key (a
    /// stolen session's bytes, DESIGN "Known limits") is replaced with ours.
    fn merge_server_keyring(&mut self, acct: &AccountResponse) -> Result<()> {
        match Keyring::open(&self.account, &acct.keyring.0) {
            Ok(server) => {
                self.keyring_dirty |= self.keyring.merge_from(&server);
                self.keyring_junk = false;
            }
            Err(plaintext_core::Error::Tampered) => (self.keyring_dirty, self.keyring_junk) = (true, true),
            Err(e) => return Err(e.into()),
        }
        self.keyring_counter = Some(acct.keyring_counter);
        Ok(())
    }

    /// Drop the pins nothing needs: unverified ones of people in no roster here (vaults, hidden ones, child agents'),
    /// with no message waiting (`waiting` names its senders) and not just pinned by this session. Only pins grow otherwise, and older apps pinned every
    /// member of every vault shared with this account, whose owners may list whoever they like. A person dropped is
    /// pinned again from the directory when next shared with. Gives whether any went.
    fn prune_contacts(&mut self, mut waiting: BTreeSet<String>) -> bool {
        let rosters = self.vaults.values().chain(self.hidden.values()).chain(self.child_vaults.values()).filter_map(|v| v.roster.as_ref());
        waiting.extend(rosters.flat_map(|r| r.members.iter().map(|m| m.username.clone())));
        waiting.extend(self.keyring.owner.iter().chain(&self.keyring.person).chain(&self.keyring.organizers).chain(&self.pinned).cloned());
        let before = self.keyring.contacts.len();
        self.keyring.contacts.retain(|name, c| c.verified || waiting.contains(name));
        let pruned = self.keyring.contacts.len() != before;
        self.keyring_dirty |= pruned;
        pruned
    }

    pub fn fingerprint(&self, username: &str) -> Option<String> {
        if username == self.username() {
            return Some(self.me().fingerprint());
        }
        let c = self.keyring.contacts.get(username)?;
        Some(plaintext_core::crypto::fingerprint(username, &c.sign_pk.0, &c.enc_pk.0, &c.kem_pk.0))
    }

    /// Find a vault by id prefix or name (case-insensitive).
    pub fn vault(&self, name: &str) -> Result<Hex> {
        find(name, self.vaults.iter())
    }

    /// Like `vault`, also among vaults the server stopped listing (`hidden`).
    pub fn vault_or_hidden(&self, name: &str) -> Result<Hex> {
        find(name, self.vaults.iter().chain(&self.hidden))
    }

    /// The vault new items go to by default: the one this account made at signup.
    /// Never a vault anyone else can read: if the server stops listing that one,
    /// this fails rather than pick another (it might be shared), so nobody can
    /// collect your new logins by hiding your vault or sharing you a "Personal".
    /// Accounts with no default recorded fall back to a vault only they are in.
    pub fn default_vault(&self) -> Result<Hex> {
        let me = self.username().to_string();
        let own = |v: &&Vault| v.creator == me && v.role(&me, now()).is_some_and(|r| r >= Role::Writer) && !self.is_my_account_vault(v);
        let found = match self.keyring.default_vault {
            Some(id) => self.vaults.get(&id).filter(own),
            None => self.vaults.values().filter(own).find(|v| v.roster.as_ref().is_some_and(|r| r.members.len() == 1)),
        };
        found.map(|v| v.id).ok_or(Error::NotFound("your default vault (the server isn't listing it); name a vault".into()))
    }

    /// One of our own vaults by name (for imports), never one shared with us, nor one
    /// we shared: any writer in it can rename it to the name an import looks for.
    pub fn own_vault(&self, name: &str) -> Option<Hex> {
        let me = self.username();
        self.vaults.values().find(|v| v.creator == me && v.meta.name.eq_ignore_ascii_case(name) && self.private_vault(&v.id) && !self.is_my_account_vault(v)).map(|v| v.id)
    }

    /// Where a new passkey can go in this account's vaults, by this device's copies (`passkey_places`), unordered:
    /// `order_passkey_places` puts the accounts' together.
    pub fn passkey_places(&self, new: &NewPasskey, query: &str) -> Vec<PasskeyPlace> {
        let default = self.default_vault().ok();
        self.vaults
            .iter()
            .filter(|(id, _)| self.may_write(id).is_ok())
            .flat_map(|(id, v)| {
                let others = self.others_in(id).unwrap_or_default();
                passkey_places(id, &v.meta.name, others, default == Some(*id), v.items(), new, query)
            })
            .collect()
    }

    /// The login the person picked for a new passkey (none: a new one), with its vault's latest copy pulled now: this
    /// device's may be behind (its last sync failed), and the stale copy plus the passkey would win the merge over a
    /// newer edit. Refused where the prompt no longer holds, rather than saved anywhere they didn't pick: the login is
    /// gone, archived or not theirs to change any more, or somebody who wasn't named (`others`) can open the vault now,
    /// which the change that saves it checks again after its own pulls (`only_named`). A new login that was `picked` for
    /// them is refused too once this account turns out to have theirs, from another device: this one was only behind.
    pub async fn passkey_target_async(&mut self, new: &NewPasskey<'_>, vault: &Hex, item: Option<&Hex>, others: &[String], picked: bool) -> Result<Option<Item>> {
        self.named = None;
        let gone = || Error::Refused("That login was deleted, moved or changed, so the passkey wasn't saved. Try again.".into());
        match self.pull_async(vault).await {
            Err(Error::Server(403 | 404, _) | Error::NotFound(_)) => return Err(gone()),
            r => r?,
        }
        if self.may_write(vault).is_err() {
            return Err(Error::Refused("You can only view that vault now, so the passkey wasn't saved. Try again.".into()));
        }
        let found = match item {
            Some(id) => Some(self.vaults.get(vault).and_then(|v| v.get(id)).filter(|it| passkey_fit(it, new).is_some()).cloned().ok_or_else(gone)?),
            None if self.default_vault()? != *vault => return Err(gone()),
            None if picked => {
                let ids: Vec<Hex> = self.vaults.keys().filter(|v| *v != vault && self.may_write(v).is_ok()).copied().collect();
                for id in ids {
                    match self.pull_async(&id).await {
                        // A vault that doesn't check out (left, revoked, tampered) doesn't stop the save, as in sync.
                        Err(Error::Core(_) | Error::Server(403 | 404, _) | Error::NotFound(_) | Error::Refused(_)) => {}
                        r => r?,
                    }
                }
                if order_passkey_places(self.passkey_places(new, "")).first().is_some_and(|p| p.picked && !p.item.is_empty()) {
                    return Err(Error::Refused("This device just got your login for this site, so the passkey wasn't saved. Try again to add it there.".into()));
                }
                None
            }
            None => None,
        };
        self.named = Some((*vault, others.to_vec()));
        if let Err(e) = self.only_named(vault) {
            self.named = None; // no save follows: not the next edit's business
            return Err(e);
        }
        Ok(found)
    }

    /// Whether this account is the only member of vault `id`, so nobody else reads what goes in.
    pub fn private_vault(&self, id: &Hex) -> bool {
        let me = self.username();
        self.vaults.get(id).and_then(|v| v.roster.as_ref()).is_some_and(|r| r.members.iter().all(|m| m.username == me))
    }

    /// Whether a save prompt may put a password the person just typed into a login already in vault `id`: a vault
    /// they made, or one where everyone else is someone they verified (an invite, a fingerprint, their own agents).
    /// Nobody is asked before being added to a vault (DESIGN "Vaults, roles and sharing"), so a stranger can share
    /// one holding a login with the person's username for a site and wait for "Update the saved password?".
    pub fn trusted_vault(&self, id: &Hex) -> bool {
        let me = self.username();
        self.vaults.get(id).is_some_and(|v| v.roster.as_ref().is_some_and(|r| v.creator == me || r.members.iter().all(|m| self.member_verified(m))))
    }

    /// Every item (vault id, item id, item) outside Recently Deleted, or only the
    /// ones in it (`trashed`). `vault` narrows it to one vault.
    pub fn items(&self, vault: Option<&Hex>, trashed: bool) -> impl Iterator<Item = (Hex, Hex, &Item)> {
        let vault = vault.copied();
        self.vaults.iter().filter(move |(id, _)| vault.is_none_or(|w| w == **id)).flat_map(move |(vid, v)| {
            // An agent limited to some tags there sees only those items (DESIGN "Agents").
            let p = self.policy(vid);
            v.items().filter(move |(_, i)| i.is_trashed() == trashed && p.covers(&i.tags)).map(move |(iid, i)| (*vid, *iid, i))
        })
    }

    /// Items outside Recently Deleted matching `query` (title, username, URL,
    /// tags, non-secret fields), or an exact id / id prefix. `vault` narrows the search.
    pub fn find(&self, query: &str, vault: Option<&Hex>) -> Vec<(Hex, Hex, &Item)> {
        self.find_in(query, vault, false)
    }

    /// `find` in Recently Deleted (`trashed`) or outside it.
    pub fn find_in(&self, query: &str, vault: Option<&Hex>, trashed: bool) -> Vec<(Hex, Hex, &Item)> {
        self.find_where(query, vault, trashed, |_| true)
    }

    /// `find_in` among the items `keep` lets through, so an exact match it leaves out doesn't hide the loose ones. An
    /// item link (`plaintext_core::link`) finds its item only.
    pub fn find_where(&self, query: &str, vault: Option<&Hex>, trashed: bool, keep: impl Fn(&Item) -> bool) -> Vec<(Hex, Hex, &Item)> {
        if let Some((v, i)) = plaintext_core::link::parse(query) {
            return self.items(vault, trashed).filter(|(vid, iid, it)| (*vid, *iid) == (v, i) && keep(it)).collect();
        }
        let q = query.to_lowercase();
        let mut exact = Vec::new();
        let mut loose = Vec::new();
        // An agent with names only there is matched on names only: notes and fields would let it learn them a
        // character at a time.
        // One that uses them without seeing is matched on what's shown, never on a secret.
        let levels: BTreeMap<Hex, Contents> = self.vaults.keys().map(|v| (*v, self.policy(v).contents)).collect();
        for (vid, iid, item) in self.items(vault, trashed).filter(|(_, _, i)| keep(i)) {
            let hit = match levels.get(&vid).copied().unwrap_or_default() {
                Contents::Names => organize::matches(item, query),
                Contents::Use => item.matches_shown(query),
                Contents::See => item.matches(query),
            };
            if iid.to_string().starts_with(&q) || item.title.to_lowercase() == q {
                exact.push((vid, iid, item));
            } else if hit {
                loose.push((vid, iid, item));
            }
        }
        if exact.is_empty() { loose } else { exact }
    }

    /// Exactly one item for `query` outside Recently Deleted, or an error naming the problem.
    pub fn one(&self, query: &str, vault: Option<&Hex>) -> Result<(Hex, Hex, Item)> {
        self.one_in(query, vault, false)
    }

    /// `one` in Recently Deleted (`trashed`) or outside it.
    pub fn one_in(&self, query: &str, vault: Option<&Hex>, trashed: bool) -> Result<(Hex, Hex, Item)> {
        let hits = self.find_in(query, vault, trashed);
        // The CLI and MCP say these, in English; the apps have their own (`open_item_link`).
        let refused = |m: &str| Error::Refused(m.into());
        match hits.as_slice() {
            [(v, i, item)] => Ok((*v, *i, (*item).clone())),
            [] => Err(match plaintext_core::link::parse(query) {
                Some((v, i)) if !trashed && self.linked(&v, &i).is_some_and(Item::is_trashed) => refused("that link's item is in Recently Deleted"),
                Some(_) => refused("that link's item isn't in this account's vaults: it may have been deleted or moved, or its vault isn't shared with you"),
                None if query.trim().get(..12).is_some_and(|p| p.eq_ignore_ascii_case("plaintext://")) => refused("that isn't a link to an item in Plaintext"),
                None => Error::NotFound(format!("item {query}")),
            }),
            _ => Err(Error::NotFound(format!("one item for {query} ({} match; be more specific)", hits.len()))),
        }
    }

    /// Exactly one item for `query`, in Recently Deleted or not, for deleting for
    /// good. A list with an exact match (id or title) beats one without; with no
    /// such tie-break, matches on both sides are refused, never settled for the live one.
    pub fn one_anywhere(&self, query: &str, vault: Option<&Hex>) -> Result<(Hex, Hex, Item)> {
        let q = query.to_lowercase();
        // An id counts from the 8 characters the CLI prints: a short word can look like hex.
        let exact = |h: &[(Hex, Hex, &Item)]| h.iter().any(|(_, i, it)| q.len() >= 8 && i.to_string().starts_with(&q) || it.title.to_lowercase() == q);
        let (live, dead) = (self.find(query, vault), self.find_in(query, vault, true));
        let trashed = match (live.is_empty(), dead.is_empty()) {
            (true, _) => true,
            (_, true) => false,
            _ if exact(&live) != exact(&dead) => exact(&dead),
            _ => return Err(Error::NotFound(format!("one item for {query} (it matches both in Recently Deleted and not; use its id)"))),
        };
        self.one_in(query, vault, trashed)
    }

    /// What this account may do in `vault` (DESIGN "Agents"): what its role allows, and for an agent, what its roster
    /// entry's policy says within that. An agent from before policies may do what its role allows; an organizer
    /// (its keyring's mark) sees names only.
    pub fn policy(&self, vault: &Hex) -> Policy {
        let me = self.username();
        let v = self.vaults.get(vault);
        let mut p = if self.keyring.owner.is_some() {
            v.and_then(|v| v.roster.as_ref()?.members.iter().find(|m| m.username == me)?.policy.clone()).unwrap_or_default()
        } else {
            Policy::default()
        };
        if v.and_then(|v| v.role(me, now())).is_none_or(|r| r < Role::Writer) {
            p.changes = Changes::None;
        }
        // Comparing values is for names only: where it may use secrets it could save a value it chose and compare it.
        p.compare &= p.contents == Contents::Names;
        if self.keyring.organizer {
            p.contents = Contents::Names;
        }
        p
    }

    /// A new item from an agent limited to some tags in `vault` gets the first, so it stays within them.
    pub fn within_tags(&self, vault: &Hex, item: &mut Item) {
        let p = self.policy(vault);
        if !p.covers(&item.tags) {
            item.tags.push(p.tags[0].clone());
        }
    }

    /// Refused, in words, unless the policy in `vault` allows `contents` and `changes`.
    pub fn need(&self, vault: &Hex, contents: Contents, changes: Changes) -> Result<()> {
        let p = self.policy(vault);
        if p.contents >= contents && p.changes >= changes {
            return Ok(());
        }
        let what = if p.contents < contents {
            if contents == Contents::See { "see secrets" } else { "use secrets" }
        } else {
            match changes {
                Changes::Add => "add items",
                Changes::Edit => "change items",
                _ => "delete items",
            }
        };
        let name = self.vaults.get(vault).map_or("that vault", |v| v.meta.name.as_str());
        Err(Error::Refused(format!("{} may not {what} in {name}: its access there is {} (its owner changes that on the Agents page)", self.username(), p.summary())))
    }

    /// An agent's change, `was` → the vault now, checked against its policy there: what it added, changed or deleted,
    /// and that everything it touched is within its tags.
    fn check_change(&self, vault: &Hex, was: &BTreeMap<Hex, Item>) -> Result<()> {
        let p = self.policy(vault);
        let v = &self.vaults[vault];
        let ids: BTreeSet<&Hex> = was.keys().chain(v.items().map(|(id, _)| id)).collect();
        for id in ids {
            let (old, new) = (was.get(id), v.get(id));
            if old == new {
                continue;
            }
            let changes = match (old, new) {
                (None, _) => Changes::Add,
                (Some(o), Some(n)) if o.is_trashed() == n.is_trashed() => Changes::Edit,
                (Some(_), Some(_)) => Changes::Delete,
                // Deleting for good is the people's: an agent's deletes go to Recently Deleted.
                (Some(_), None) => return Err(Error::Refused(format!("{} may only move items to Recently Deleted; people delete them for good", self.username()))),
            };
            self.need(vault, Contents::Names, changes)?;
            if [old, new].into_iter().flatten().any(|i| !p.covers(&i.tags)) {
                return Err(Error::Refused(format!("{} may only change items tagged {} in {}", self.username(), p.tags.join(", "), v.meta.name)));
            }
        }
        Ok(())
    }

    /// Add or replace an item and push it.
    pub async fn put_item_async(&mut self, vault: &Hex, id: Hex, item: Item) -> Result<()> {
        self.change_async(vault, |v| v.put(id, item)).await
    }

    /// Move an item to Recently Deleted (`trashed`), or back out of it, and push.
    pub async fn set_trashed_async(&mut self, vault: &Hex, id: Hex, trashed: bool) -> Result<()> {
        self.vaults.get(vault).and_then(|v| v.get(&id)).ok_or(Error::NotFound("item".into()))?;
        self.set_trashed_many_async(vault, &[id], trashed).await
    }

    /// `set_trashed_async` for many items of one vault, in one pull and one push.
    /// Ids it doesn't have are skipped.
    pub async fn set_trashed_many_async(&mut self, vault: &Hex, ids: &[Hex], trashed: bool) -> Result<()> {
        let now = self.clocks_ms().1;
        let v = self.vaults.get(vault).ok_or(Error::NotFound("vault".into()))?;
        let items: Vec<(Hex, Item)> = ids
            .iter()
            .filter_map(|id| {
                let mut it = v.get(id)?.clone();
                if trashed { it.trash(now) } else { it.untrash() }
                Some((*id, it))
            })
            .collect();
        self.change_async(vault, |v| items.into_iter().for_each(|(id, it)| v.put(id, it))).await
    }

    /// See `purge_item`.
    pub async fn purge_item_async(&mut self, vault: &Hex, id: Hex) -> Result<()> {
        if !self.vaults.get(vault).and_then(|v| v.get(&id)).is_some_and(Item::is_trashed) {
            return Err(Error::NotFound("that item in Recently Deleted".into()));
        }
        self.delete_item_async(vault, id).await
    }

    /// See `delete_item`.
    pub async fn delete_item_async(&mut self, vault: &Hex, id: Hex) -> Result<()> {
        self.change_async(vault, |v| v.delete(id)).await
    }

    /// See `signup`.
    pub async fn signup_async(t: T, username: &str, password: &str, invite: Option<&str>, device: &str) -> Result<(SecretKey, Result<Self>)> {
        // Invite codes are `id.secret`; anything else is the server's setup code (which has no dot: the server won't start with one).
        let setup = invite.filter(|c| !c.contains('.'));
        let (sk, mut s) = plaintext_core::signup(username, password, invite.filter(|c| c.contains('.')))?;
        s.request.setup = setup.map(String::from);
        call_async::<_, ()>(&t, "POST", "/v1/signup", None, Some(&s.request)).await?;
        let session = Self::login_async(t, &derive(password, &sk), device).await;
        Ok((sk, session))
    }

    /// See `trust_inviter`.
    pub async fn trust_inviter_async(&mut self, invite: &str) -> Result<()> {
        let Some((inviter, fp)) = plaintext_core::identity::invite_sender(invite) else { return Ok(()) };
        self.verify_fingerprint_async(&inviter, &fp).await.map(|_| ())
    }

    /// See `verify_fingerprint`.
    pub async fn verify_fingerprint_async(&mut self, username: &str, fingerprint: &str) -> Result<bool> {
        let want = fingerprint.replace([' ', '-'], "").to_uppercase();
        if self.fingerprint(username).is_some_and(|f| f.replace(' ', "") == want) {
            self.mark_verified_async(username).await?;
            return Ok(false);
        }
        let u = self.lookup_async(username).await?;
        let id = plaintext_core::identity::check_identity(&u.identity)?;
        if plaintext_core::crypto::fingerprint(&id.username, &id.sign_pk.0, &id.enc_pk.0, &id.kem_pk.0).replace(' ', "") != want {
            return Err(plaintext_core::Error::KeyChanged(username.into()).into());
        }
        let replaced = self.keyring.contacts.contains_key(username);
        self.keyring.repin_verified(&u.identity)?;
        self.keyring_dirty = true;
        self.save_keyring_async().await?;
        Ok(replaced)
    }

    async fn lookup_async(&self, username: &str) -> Result<UserInfo> {
        if !plaintext_core::identity::valid_username(username) {
            return Err(Error::NotFound(format!("user {username}")));
        }
        let u: UserInfo = match self.call_async("GET", &format!("/v1/users/{username}"), NONE).await {
            Err(Error::Server(404, _)) => return Err(Error::NotFound(format!("user {username}"))),
            r => r?,
        };
        if u.identity.signer != username {
            return Err(plaintext_core::Error::KeyChanged(username.into()).into());
        }
        Ok(u)
    }

    /// See `mark_verified`.
    pub async fn mark_verified_async(&mut self, username: &str) -> Result<()> {
        // Rosters pin nobody, so someone seen only in a vault's members has no pin yet: marking keys the person never
        // saw would trust whatever the directory says. Verify shows the fingerprint (`person_fingerprint`) first.
        if username != self.username() && !self.keyring.contacts.contains_key(username) {
            return Err(Error::Refused(format!("Look at {username}'s fingerprint again and compare it before marking them verified.")));
        }
        self.keyring_dirty |= self.keyring.mark_verified(username);
        self.save_keyring_async().await
    }

    pub async fn logout_async(&self) -> Result<()> {
        self.call_async("POST", "/v1/logout", NONE).await
    }

    /// The person has read the server's notice (`notice`): no device shows it again.
    pub async fn dismiss_notice_async(&mut self, id: &str) -> Result<()> {
        self.call_async::<()>("POST", "/v1/account/notice", Some(&NoticeSeen { id: id.into() })).await?;
        self.notice = self.notice.take().filter(|n| n.id != id);
        Ok(())
    }

    /// Whether the server limits storage (`AccountResponse::limited`), as of the
    /// last account fetch: then deleting the account can delete a shared vault
    /// it pays for, or be refused over one (`delete_account`).
    pub fn limited(&self) -> bool {
        self.limited
    }

    /// A pairing code a new device shows, scanned here: its mailbox, refused unless
    /// it's on this account's server (this session's token goes nowhere else) and
    /// its keys and device name are the ones the code commits to.
    pub async fn pairing_request_async(&self, code: &str) -> Result<PairingRequest> {
        let code = PairingCode::parse(code).ok_or_else(|| Error::Refused("that isn't a code from a new device's sign-in screen".into()))?;
        if plaintext_core::crypto::server_host(&code.server) != self.t.login_host() {
            return Err(Error::Refused(format!(
                "that device is signing in to {}, not this account's server: scan it from an account on that server",
                plaintext_core::crypto::server_host(&code.server)
            )));
        }
        let info: PairingInfo = self.call_async("GET", &format!("/v1/pairing/{}", code.id), NONE).await?;
        if plaintext_core::crypto::pairing_hash(&info.pk.0, &info.device) != code.hash || !plaintext_core::crypto::valid_pairing_pk(&info.pk.0) {
            return Err(Error::Core(plaintext_core::Error::Tampered));
        }
        // The new device names itself: shown as plain text.
        let device = plaintext_core::api::safe_text(&info.device, 100, false);
        let device = if device.is_empty() { "a device with no name".to_string() } else { device };
        // As the server says; one behind a proxy that doesn't pass the address on sees only its own.
        let ip = info.ip.parse::<std::net::IpAddr>().ok().filter(|ip| !ip.is_loopback()).map(|ip| ip.to_string()).unwrap_or_default();
        Ok(PairingRequest { code, pk: info.pk.0, device, ip })
    }

    /// Sign the new device in: seal this account's server, username and Secret Key
    /// to the keys `req` checked, under the code's secret. The device still needs the
    /// password (and the account's security key, if it has one).
    pub async fn answer_pairing_async(&self, req: &PairingRequest, secret_key: &SecretKey) -> Result<()> {
        if plaintext_core::crypto::account_id(secret_key) != self.account.id {
            return Err(Error::Refused("this device's copy of the Secret Key isn't this account's: sign in again with your Emergency Kit".into()));
        }
        let pt = zeroize::Zeroizing::new(device_code(&req.code.server, self.username(), &secret_key.encode()));
        let sealed = plaintext_core::crypto::seal_pairing(&req.pk, &req.code.secret, &req.code.id.0, pt.as_bytes())?;
        self.call_async::<()>("PUT", &format!("/v1/pairing/{}", req.code.id), Some(&PairingAnswer { sealed: B64(sealed) })).await
    }

    /// See `sessions`.
    pub async fn sessions_async(&self) -> Result<Vec<DeviceSession>> {
        self.call_async("GET", "/v1/sessions", NONE).await
    }

    /// Your agents' sessions waiting for you to let them into a vault they ask you first for (DESIGN "Agents"),
    /// oldest first. None from a server from before.
    pub async fn approvals_async(&self) -> Result<Vec<SessionApproval>> {
        match self.call_async("GET", "/v1/approvals", NONE).await {
            Err(Error::Server(404, _)) => Ok(vec![]),
            r => r,
        }
    }

    /// Let one of `approvals_async`'s sessions into its vault (for as long as an approval lasts), or turn it down.
    pub async fn answer_approval_async(&self, id: &Hex, allow: bool) -> Result<()> {
        self.call_async("POST", &format!("/v1/approvals/{id}"), Some(&ApprovalAnswer { allow })).await
    }

    /// For an agent that stops waiting: its session's unanswered requests leave its owner's Inbox (DESIGN "Agents").
    pub async fn withdraw_requests_async(&self) -> Result<()> {
        self.call_async("DELETE", "/v1/approvals", NONE).await
    }

    /// See `end_session`.
    pub async fn end_session_async(&self, id: &str) -> Result<()> {
        self.call_async("DELETE", &format!("/v1/sessions/{id}"), NONE).await
    }

    /// The account's security keys for sign-in (any at all means signing in needs one).
    pub async fn signin_keys_async(&self) -> Result<SigninKeys> {
        self.call_async("GET", "/v1/account/signin-keys", NONE).await
    }

    /// Add or remove a security key for sign-in, or replace the recovery codes:
    /// signed by the login key, so the password is needed. Returns new recovery
    /// codes (adding the first key, or `Codes`) to show once, and after adding a
    /// key a token that spares this device the key at sign-in.
    pub async fn change_signin_keys_async(&self, d: &Derived, ts: u64, action: &SigninKeyAction) -> Result<RecoveryCodes> {
        let req = plaintext_core::signin_keys_change(d, ts, &self.t.login_host(), action);
        self.call_async("POST", "/v1/account/signin-keys", Some(&req)).await
    }

    /// See `change_password`.
    pub async fn change_password_async(&self, old: &Derived, sk: &SecretKey, new_password: &str) -> Result<()> {
        let pc = plaintext_core::change_password(old, &self.account, sk, new_password, now_ms());
        self.call_async("POST", "/v1/account/password", Some(&pc)).await
    }

    /// See `delete_account`.
    pub async fn delete_account_async(&mut self, d: &Derived) -> Result<()> {
        // A full account (507) or a too-big change (413) can't be sent, so it goes
        // with the account; a 409 is worth a retry first.
        match self.sync_async().await {
            Ok(()) | Err(Error::Server(413 | 507, _)) => {}
            // Not the deletion's own 409s (below), which say what stands in the way.
            Err(Error::Server(409, _)) => return Err(Error::Refused("another device changed a vault just now, so nothing was deleted: try again".into())),
            Err(e) => return Err(e),
        }
        let mut blocking = Vec::new();
        for (id, v) in &self.vaults {
            if self.leaves_ownerless_async(id).await? {
                blocking.push(v.meta.name.clone());
            }
        }
        if !blocking.is_empty() {
            return Err(Error::Refused(format!(
                "you're the only owner of {}, which others use: make one of them an owner, remove them, or leave it, first",
                blocking.join(", ")
            )));
        }
        let mut req = plaintext_core::delete_account(d, now_ms(), &self.t.login_host());
        // Only a limit holds anyone to a vault. The server's list: one this device
        // never opened may be missing here.
        if self.limited {
            let acct: AccountResponse = self.call_async("GET", "/v1/account", NONE).await?;
            for id in acct.paid.iter().filter(|_| acct.limited()) {
                if !self.opens_async(id).await? {
                    req.delete.push(*id);
                }
            }
        }
        self.call_async("DELETE", "/v1/account", Some(&req)).await
    }

    /// See `writable`.
    pub async fn writable_async(&mut self, id: &Hex) -> Result<()> {
        self.check_async(id).await.map(drop)
    }

    /// Delete a passkey from an item and push. Passkeys aren't versioned, so it's
    /// gone for good, and the site won't take it again. Offline, the change waits
    /// on this device like any other.
    pub async fn remove_passkey_async(&mut self, vault: &Hex, id: Hex, credential_id: &[u8]) -> Result<()> {
        // From the server's latest copy: a stale one would be a change made before
        // another device's, and the merge gives back the passkeys such a change lacks.
        // Offline it waits here, and comes back only if the item changes elsewhere first.
        match self.pull_async(vault).await {
            Err(Error::Network(_) | Error::Server(500..=506 | 508.., _)) => {}
            r => r?,
        }
        let mut it = self.vaults.get(vault).and_then(|v| v.get(&id)).cloned().ok_or(Error::NotFound("that item".into()))?;
        let before = it.passkeys.len();
        it.passkeys.retain(|p| p.credential_id.0 != credential_id);
        if it.passkeys.len() == before {
            return Ok(());
        }
        // Earlier versions hold whole items, private keys included, and restoring
        // never brings passkeys back: drop the key from them too.
        let cid = serde_json::to_value(B64(credential_id.to_vec())).expect("JSON");
        for h in &mut it.history {
            if let Some(a) = h.get_mut("passkeys").and_then(|v| v.as_array_mut()) {
                a.retain(|p| p["credential_id"] != cid);
            }
        }
        self.put_item_async(vault, id, it).await
    }

    /// Dismiss a Watchtower finding on items of one vault (each of a group of copies, else one), or show it again, and
    /// push. It's saved with the item (`Item::watchtower_exclusions`), so it holds on every device, without a new
    /// version. Offline, it waits here like any change. `sites` is for a breached site: what's dismissed is the breaches
    /// it had then.
    pub async fn set_dismissed_async(&mut self, vault: &Hex, ids: &[Hex], finding: plaintext_core::tools::Finding, dismissed: bool, sites: &plaintext_core::findings::SiteBreaches) -> Result<()> {
        let now = plaintext_core::tools::Now { ms: self.clocks_ms().1, breaches: sites };
        let v = self.vaults.get(vault).ok_or(Error::NotFound("that item".into()))?;
        let mut items = vec![];
        for id in ids {
            let mut it = v.get(id).cloned().ok_or(Error::NotFound("that item".into()))?;
            it.exclude(&finding, dismissed, now);
            items.push((*id, it));
        }
        self.change_async(vault, |v| items.into_iter().for_each(|(id, it)| v.put(id, it))).await
    }

    /// Bring back an earlier version of an item (`index` into its `history`) and
    /// push; the current one goes into the history in turn. Attachments, related items
    /// and passkeys aren't versioned, so today's stay (a site may hold only the newest
    /// passkey). Nor is Recently Deleted: an old version from while it was there
    /// mustn't send it back, and one from before mustn't take it out.
    pub async fn restore_version_async(&mut self, vault: &Hex, id: Hex, index: usize) -> Result<()> {
        let cur = self.vaults.get(vault).and_then(|v| v.get(&id)).cloned().ok_or(Error::NotFound("that item".into()))?;
        let old = cur.history.get(index).cloned().ok_or(Error::NotFound("that version".into()))?;
        let mut old: Item = serde_json::from_value(old).map_err(|_| Error::Refused("that version is unreadable".into()))?;
        old.files = cur.files.clone();
        old.passkeys = cur.passkeys.clone();
        old.related = cur.related.clone();
        // Dismissing makes no version, so an earlier one doesn't say what's dismissed now.
        old.watchtower_exclusions = cur.watchtower_exclusions.clone();
        let archived = old.was_archived();
        (old.trashed, old.trashed_archived, old.archived) = (0, false, archived);
        if cur.is_trashed() {
            old.trash(cur.trashed);
        }
        let mut it = cur;
        it.edit(old, now_ms());
        self.put_item_async(vault, id, it).await
    }

    /// Add a new item and push it. If that fails, take it back out (its delete is
    /// harmless if the put did arrive), so trying again doesn't leave a second copy.
    pub async fn put_new_async(&mut self, vault: &Hex, id: Hex, it: Item) -> Result<()> {
        let r = self.put_new_many_async(vault, vec![(id, it)]).await.0;
        // Landed in an early part of a push that then failed (other changes split it): out
        // too, so an error still means "not added".
        if r.is_err()
            && let Some(v) = self.vaults.get_mut(vault)
            && v.get(&id).is_some()
        {
            v.delete(id);
        }
        r
    }

    /// `put_new_async` for many items, in one pull and one push (in parts if
    /// big). Also returns the ones that are on the server: a push in parts can
    /// stop partway (a 507, the network), and only the items still waiting to be
    /// sent are taken back out.
    pub async fn put_new_many_async(&mut self, vault: &Hex, items: Vec<(Hex, Item)>) -> (Result<()>, Vec<Hex>) {
        let ids: Vec<Hex> = items.iter().map(|(id, _)| *id).collect();
        let r = self.change_async(vault, |v| items.into_iter().for_each(|(id, it)| v.put(id, it))).await;
        let Some(v) = self.vaults.get_mut(vault) else { return (r, vec![]) };
        let waiting: BTreeSet<Hex> = v.changed().map(|(id, _)| *id).collect();
        let mut landed = vec![];
        // A refused put changed nothing (the item isn't there): a delete would queue a change of its own.
        for id in ids {
            if v.get(&id).is_none() {
                continue;
            }
            if waiting.contains(&id) {
                v.delete(id);
            } else {
                landed.push(id);
            }
        }
        (r, landed)
    }

    /// Delete a moved item's original now, or not at all. Unlike someone's own
    /// delete, one whose push doesn't land is taken back: a later sync would send
    /// it without the move's checks, maybe after the new copy is gone.
    pub async fn delete_original_async(&mut self, vault: &Hex, id: Hex) -> Result<()> {
        let before = self.vaults.get(vault).and_then(|v| Vault::restore(&self.account, *vault, &v.snapshot(&self.account)).ok());
        let r = self.delete_item_async(vault, id).await;
        if r.is_err()
            && let (Some(b), Some(v)) = (before, self.vaults.get_mut(vault))
        {
            v.take_back(id, &b);
        }
        r
    }

    /// Delete moved items' originals in one pull and one push: each one the pull
    /// shows as it was copied (`item_hash` still `hash`; edited elsewhere, it
    /// stays). Returns the ones whose delete landed. As in `delete_original_async`,
    /// the deletes that didn't land are taken back. A newer edit a 409's pull
    /// brings keeps its item (DESIGN "Merge"), as do sign counts alone, which the
    /// hash check sees.
    pub async fn delete_originals_async(&mut self, vault: &Hex, items: &[(Hex, String)]) -> (Result<()>, Vec<Hex>) {
        if let Err(e) = self.pull_async(vault).await.and_then(|()| self.may_write(vault)).and_then(|()| self.need(vault, Contents::Names, Changes::Delete)) {
            return (Err(e), vec![]);
        }
        let v = self.vaults.get_mut(vault).expect("pulled");
        let before = Vault::restore(&self.account, *vault, &v.snapshot(&self.account)).ok();
        let due: Vec<Hex> = items.iter().filter(|(id, hash)| v.get(id).is_some_and(|it| item_hash(it) == *hash)).map(|(id, _)| *id).collect();
        for id in &due {
            v.delete(*id);
        }
        let r = self.push_async(vault).await;
        let v = self.vaults.get_mut(vault).expect("pulled");
        // Every part of a push carries all the deletes, so they landed if any part did:
        // then there's nothing to take back.
        let gone = match (&r, &before) {
            (Ok(()), _) => due.into_iter().filter(|id| v.get(id).is_none()).collect(),
            (Err(_), Some(b)) => due.into_iter().filter(|id| !v.take_back(*id, b) && v.get(id).is_none()).collect(),
            (Err(_), None) => vec![],
        };
        (r, gone)
    }

    /// Where an import with no `into` puts a source vault named `name`: a vault we
    /// have, or (Err) the name of one it makes. "Personal" and unnamed ones go to
    /// the default vault.
    fn import_target(&self, name: &str) -> Result<std::result::Result<Hex, String>> {
        // As vaults are named (`create_vault_async` trims), so a second import finds the first's.
        let name = name.trim();
        Ok(if name.is_empty() || name.eq_ignore_ascii_case("personal") { Ok(self.default_vault()?) } else { self.own_vault(name).ok_or_else(|| name.to_string()) })
    }

    /// What `import_async` with no `into` would do with each source vault,
    /// before anything is written: its items (those it keeps), attachments and
    /// where they go (`to`: a vault we have, or None for a new one of that name;
    /// see `ImportPart::to` for Personal and unnamed parts).
    pub fn import_plan(&self, imported: &[import::Imported]) -> Vec<ImportPart> {
        imported
            .iter()
            .map(|v| {
                let kept = || v.items.iter().filter(|(it, ..)| !plaintext_core::too_deep(it));
                ImportPart {
                    name: v.name.trim().to_string(),
                    items: kept().count(),
                    attachments: kept().map(|(_, f, _)| f.len()).sum(),
                    bytes: kept().flat_map(|(_, f, _)| f).map(|(_, b)| b.len() as u64).sum(),
                    // No default vault to name (the server isn't listing it): None; the import itself says why
                    // it can't, unless everything goes into a vault chosen instead.
                    to: self.import_target(&v.name).ok().and_then(|t| t.ok()),
                }
            })
            .collect()
    }

    /// Save imported items: each source vault goes to our own vault of that name
    /// (made if needed; "Personal" and unnamed ones to the default vault), or all
    /// to `into`. Every item goes into this device's copy
    /// before anything is pushed, so a failed push loses nothing: the report
    /// carries that error, and the items go out with the next sync. Once an upload
    /// fails, the remaining attachments are left out and listed. Refused before
    /// anything changes if we may only read an existing target (see `writable`).
    /// Related items stay linked where both go to the same vault; the report counts
    /// the other links. What another app hands over (`Imported::handed`) joins the
    /// items already here instead of adding them twice.
    pub async fn import_async(&mut self, imported: Vec<import::Imported>, into: Option<Hex>) -> Result<ImportReport> {
        self.import_progress_async(imported, into, |_| true).await
    }

    /// `import_async`, telling `progress` where it stands: each vault it makes or
    /// syncs, and the items and attachments at most about ten a second. The stages come in
    /// order: vaults made, items without attachments saved, attachments uploaded
    /// (each item saved once its own are), vaults synced. `progress` returning
    /// false stops it before the next item: what's saved so far still syncs, and
    /// the report says it `stopped`.
    pub async fn import_progress_async(&mut self, imported: Vec<import::Imported>, into: Option<Hex>, progress: impl FnMut(&ImportProgress) -> bool) -> Result<ImportReport> {
        // Where each part goes: a vault we have, or (Err) one to make. Kept, so a
        // pull here that renames a vault can't send items to an unchecked one.
        let mut targets = Vec::new();
        let mut checked = Vec::new();
        let mut deep = 0;
        for v in imported {
            let to = match into {
                Some(id) => Ok(id),
                None => self.import_target(&v.name)?,
            };
            if let Ok(id) = to
                && !checked.contains(&id)
            {
                self.check_async(&id).await.map(drop)?;
                checked.push(id);
            }
            let before = v.items.len();
            let items: Vec<_> = v.items.into_iter().filter(|(it, ..)| !plaintext_core::too_deep(it)).collect();
            deep += before - items.len();
            targets.push((to, items, v.handed));
        }
        let mut tell = Throttle { progress, last: None, at: 0, stop: false };
        // The vaults first: if one can't be made, nothing is imported yet.
        let new: Vec<String> = targets.iter().filter_map(|(to, ..)| to.as_ref().err().cloned()).collect();
        let mut step = ImportProgress { stage: ImportStage::Vaults, total: new.len(), ..Default::default() };
        tell.send(&step);
        let mut made = Vec::new();
        let mut handed = BTreeSet::new();
        for (to, items, hand) in targets {
            let vid = match to {
                Ok(id) => id,
                Err(name) => {
                    step.vault = name.clone();
                    tell.send(&step);
                    let id = match self.own_vault(&name) {
                        Some(id) => id,
                        None => self.create_vault_async(&name).await?,
                    };
                    step.done += 1;
                    tell.send(&step);
                    id
                }
            };
            if hand {
                handed.extend(items.iter().map(|(.., id)| *id));
            }
            made.push((vid, items));
        }
        let mut r = ImportReport { too_deep: deep, ..Default::default() };
        // Items are only ever related within a vault, which is known now: each item's partners there, from either end.
        // The link is saved on whichever of the two is saved second, so a stop between them leaves none to nowhere.
        let landed: BTreeMap<Hex, Hex> = made.iter().flat_map(|(vid, items)| items.iter().map(|(.., id)| (*id, *vid))).collect();
        let (mut links, mut left) = (BTreeMap::<Hex, BTreeSet<Hex>>::new(), BTreeSet::new());
        for (vid, items) in &mut made {
            for (it, _, id) in items {
                for o in std::mem::take(&mut it.related).into_iter().filter(|o| o != id) {
                    if landed.get(&o) == Some(vid) {
                        links.entry(*id).or_default().insert(o);
                        links.entry(o).or_default().insert(*id);
                    } else {
                        left.insert((o.min(*id), o.max(*id)));
                    }
                }
            }
        }
        r.unlinked = left.len();
        let put = |v: Option<&mut Vault>, id: Hex, mut it: Item| {
            let v = v.ok_or(Error::NotFound("vault".into()))?;
            it.related = links.get(&id).into_iter().flatten().filter(|o| v.get(o).is_some()).copied().collect();
            v.put(id, it);
            Ok::<_, Error>(())
        };
        let mut vids: Vec<Hex> = Vec::new();
        for (vid, _) in &made {
            if !vids.contains(vid) {
                vids.push(*vid);
            }
        }
        // Then the items without attachments, which only go into this device's copy (quick), and
        // then the ones with, each once its uploads are done: the stages don't take turns, and a
        // stop never leaves an item without the attachments it got.
        let kept = made.iter().map(|(_, items)| items.len()).sum::<usize>();
        let (plain, with): (Vec<_>, Vec<_>) = made.into_iter().flat_map(|(vid, items)| items.into_iter().map(move |i| (vid, i))).partition(|(_, (_, f, _))| f.is_empty());
        let files = with.iter().flat_map(|(_, (_, f, _))| f);
        step = ImportProgress { stage: ImportStage::Items, total: plain.len(), ..Default::default() };
        let (attachments, bytes_total) = (files.clone().count(), files.map(|(_, b)| b.len() as u64).sum());
        tell.send(&step);
        let mut drawn = now_ms();
        // What was here before, by title: two of the handed-over items never join each other. Only in vaults just
        // pulled, so nothing joins an item that has changed since, or one somebody else can open by now.
        let mut here = BTreeMap::<String, Vec<(Hex, Hex)>>::new();
        if !handed.is_empty() {
            let own: Vec<Hex> = self.vaults.values().filter(|v| vids.contains(&v.id) || (self.private_vault(&v.id) && !self.is_my_account_vault(v))).map(|v| v.id).collect();
            let mut fresh = Vec::new();
            for id in own {
                if matches!(self.check_async(&id).await, Ok(Ok(()))) {
                    fresh.push(id);
                }
            }
            for (vid, id, it) in self.items(None, false).filter(|(vid, _, it)| !it.archived && fresh.contains(vid)) {
                here.entry(it.title.trim().to_string()).or_default().push((vid, id));
            }
        }
        for (vid, (it, _, id)) in plain {
            if tell.stop {
                break;
            }
            let same = here.get(it.title.trim()).filter(|_| handed.contains(&id)).and_then(|at| self.already_here(&vid, at, &it, id));
            match same {
                None => put(self.vaults.get_mut(&vid), id, it)?,
                Some((at, own, next)) => {
                    r.joined += 1;
                    if let Some(next) = next {
                        r.joined_passkeys |= !it.passkeys.is_empty();
                        self.vaults.get_mut(&at).ok_or(Error::NotFound("vault".into()))?.put(own, next);
                        if !vids.contains(&at) {
                            vids.push(at);
                        }
                    }
                }
            }
            r.items += 1;
            step.done += 1;
            tell.send(&step);
            // About ten times a second, so a browser shows the count and takes a Stop between items.
            if now_ms().wrapping_sub(drawn) >= 100 {
                self.t.pause().await;
                drawn = now_ms();
                // The next step goes through, so a Stop chosen meanwhile comes after the item it's on.
                tell.at = 0;
            }
        }
        step = ImportProgress { stage: ImportStage::Attachments, total: attachments, bytes_total, ..Default::default() };
        tell.send(&step);
        for (vid, (mut it, files, id)) in with {
            if tell.stop {
                break;
            }
            for (name, bytes) in files {
                if r.upload_error.is_none() {
                    match self.upload_file_async(&vid, &name, &bytes).await {
                        Ok(f) => it.files.push(f),
                        Err(e) => r.upload_error = Some(e),
                    }
                }
                if r.upload_error.is_some() {
                    r.skipped.push(format!("{}: {name}", it.title));
                }
                step.done += 1;
                step.bytes += bytes.len() as u64;
                tell.send(&step);
            }
            put(self.vaults.get_mut(&vid), id, it)?;
            r.items += 1;
        }
        r.stopped = tell.stop && r.items < kept;
        step = ImportProgress { stage: ImportStage::Sync, total: vids.len(), ..Default::default() };
        for vid in &vids {
            step.vault = self.vaults.get(vid).map(|v| v.meta.name.clone()).unwrap_or_default();
            tell.send(&step);
            if let Err(e) = self.sync_vault_async(vid).await {
                r.sync_error.get_or_insert(e);
            }
            step.done += 1;
        }
        step.vault.clear();
        tell.send(&step);
        Ok(r)
    }

    /// Which of the items `at` (vault, item) is `x`, which another app handed over for vault `into`, and what it
    /// becomes (`import::joined`). In `into` itself, or, when nobody else can open that one, in another vault nobody
    /// else can open either, where a new passkey may go too. Never for an agent that may not see and edit what it would
    /// be compared with.
    fn already_here(&self, into: &Hex, at: &[(Hex, Hex)], x: &Item, id: Hex) -> Option<(Hex, Hex, Option<Item>)> {
        let alone = self.private_vault(into);
        let mut found: Vec<_> = at
            .iter()
            .filter(|(vid, _)| vid == into || (alone && self.private_vault(vid)))
            .filter(|(vid, _)| self.need(vid, Contents::See, Changes::Edit).is_ok())
            .filter_map(|(vid, own)| {
                let have = self.vaults.get(vid)?.get(own)?;
                let next = import::joined(have, x, id, now_ms())?;
                Some((*vid, *own, !have.username.is_empty() && have.username == x.username, next))
            })
            .collect();
        // One that has it all first, then the one with the username, then the vault it was sent to.
        found.sort_by_key(|(vid, _, user, next)| (next.is_some(), !user, vid != into));
        // Without a username nothing says which of two it is.
        if found.len() > 1 && found[0].3.is_some() && !found[0].2 {
            return None;
        }
        found.into_iter().next().map(|(vid, own, _, next)| (vid, own, next))
    }

    /// See `upload_file`.
    pub async fn upload_file_async(&self, vault: &Hex, name: &str, data: &[u8]) -> Result<FileRef> {
        let id = plaintext_core::new_item_id();
        let key = plaintext_core::crypto::random_key();
        let blob = plaintext_core::seal_file(&key, &vault.0, &id.0, data);
        raw_async(&self.t, "PUT", &format!("/v1/vaults/{vault}/files/{id}"), Some(&self.token), Some(blob.clone())).await?;
        Ok(FileRef {
            id,
            name: plaintext_core::item::safe_file_name(name),
            size: data.len() as u64,
            key: B64(key.to_vec()),
            hash: B64(plaintext_core::crypto::sha256(&blob).to_vec()),
        })
    }

    /// See `download_file`.
    pub async fn download_file_async(&self, vault: &Hex, f: &FileRef) -> Result<Vec<u8>> {
        let (_, blob) = raw_async(&self.t, "GET", &format!("/v1/vaults/{vault}/files/{}", f.id), Some(&self.token), None).await?;
        if plaintext_core::crypto::sha256(&blob)[..] != f.hash.0[..] {
            return Err(plaintext_core::Error::Tampered.into());
        }
        let key: plaintext_core::crypto::Key = zeroize_key(&f.key.0).ok_or(Error::Core(plaintext_core::Error::Tampered))?;
        Ok(plaintext_core::open_file(&key, &vault.0, &f.id.0, f.size, &blob)?.to_vec())
    }

    /// `download_file_async`, first bringing back a file the server holds since its deletion (`collect_files_async`):
    /// for a copy whose original is deleted after, which mustn't take a 404 for gone while the file is still held.
    async fn download_held_async(&self, vault: &Hex, f: &FileRef) -> Result<Vec<u8>> {
        match self.download_file_async(vault, f).await {
            Err(e @ Error::Server(404, _)) => match self.call_async::<()>("POST", &format!("/v1/vaults/{vault}/files/{}/restore", f.id), NONE).await {
                Ok(()) => self.download_file_async(vault, f).await,
                // Not held (or a server from before holds): gone. Anything else may still be held, so it stops the move.
                Err(Error::Server(404 | 405, _)) => Err(e),
                Err(other) => Err(other),
            },
            r => r,
        }
    }

    /// Whether we're the only owner of vault `id` and others would keep using it.
    async fn leaves_ownerless_async(&self, id: &Hex) -> Result<bool> {
        let Some(v) = self.vaults.get(id) else { return Ok(false) };
        if v.role(self.username(), now()) != Some(Role::Owner) {
            return Ok(false);
        }
        let others = self.others_async(v, self.gone.get(id).map(Vec::as_slice).unwrap_or_default()).await?;
        Ok(!others.is_empty() && others.iter().all(|(_, r)| *r != Role::Owner))
    }

    /// Who would keep using vault `v` without us, as the server counts them: current members other than us, our
    /// agents, and disabled or deleted accounts (`gone`: those it named).
    async fn others_async(&self, v: &Vault, gone: &[String]) -> Result<Vec<(String, Role)>> {
        let me = self.username();
        let mut others = Vec::new();
        for m in v.roster.iter().flat_map(|r| &r.members).filter(|m| m.username != me && m.expires.is_none_or(|e| e > now()) && !gone.contains(&m.username)) {
            match self.call_async::<UserInfo>("GET", &format!("/v1/users/{}", m.username), NONE).await {
                Err(Error::Server(404, _)) => {}
                Ok(u) if u.disabled || serde_json::from_slice::<Identity>(&u.identity.body.0).is_ok_and(|i| i.owner.as_deref() == Some(me)) => {}
                Ok(_) => others.push((m.username.clone(), m.role)),
                Err(e) => return Err(e),
            }
        }
        Ok(others)
    }

    /// What leaving vault `id` would do, as the server has it now: someone may have joined or left since the last sync.
    /// Leaving our own on a server that limits storage is refused rather than deleting it for the others
    /// (see DESIGN "Leaving"), unless this device can't open it.
    pub async fn leave_check_async(&self, id: &Hex) -> Result<LeaveCheck> {
        let here = self.vaults.get(id).or_else(|| self.hidden.get(id));
        let served = self.served_async(id).await?;
        let others = match &served {
            Some((v, gone)) => Some(self.others_async(v, gone).await?),
            None => None,
        };
        let me = self.username();
        let alone = others.as_ref().is_some_and(Vec::is_empty);
        let acct: AccountResponse = self.call_async("GET", "/v1/account", NONE).await?;
        Ok(LeaveCheck {
            name: here.filter(|v| v.roster.is_some() && !v.meta.name.is_empty()).map(|v| v.meta.name.clone()),
            only_owner: !alone
                && served.as_ref().is_some_and(|(v, _)| v.role(me, now()) == Some(Role::Owner))
                && others.as_ref().is_some_and(|o| o.iter().all(|(_, r)| *r != Role::Owner)),
            unsent: here.is_some_and(|v| v.has_changes()),
            may_delete: !alone && acct.limited() && acct.paid.contains(id) && (!self.is_own(id) || served.is_none()),
            // As the server has it, or only here so far.
            own_login: served.iter().map(|(v, _)| v).chain(here).any(|v| {
                let by_name = v.only_written_by(me);
                v.items().any(|(_, it)| self.own_login(it, by_name))
            }),
            others: others.map(|o| o.into_iter().map(|(n, _)| n).collect()),
        })
    }

    /// Whether this device can open vault `id` as the server serves it now. A
    /// co-owner can leave us out of its key, or seal us or write something that
    /// doesn't open; then we can't make room in it or remove anyone, so leaving
    /// our own vault asks for it to be deleted rather than be refused.
    async fn opens_async(&self, id: &Hex) -> Result<bool> {
        Ok(self.served_async(id).await?.is_some())
    }

    /// Vault `id` as the server serves it now, and its members whose accounts are gone; None when this device can't
    /// open it.
    async fn served_async(&self, id: &Hex) -> Result<Option<(Vault, Vec<String>)>> {
        // On a copy, since this only looks; with no copy here, as a new device would.
        let mut copy = match self.vaults.get(id) {
            Some(v) => serde_json::from_slice(&zeroize::Zeroizing::new(serde_json::to_vec(v).expect("serializable"))).expect("just serialized"),
            None => Vault::new(*id),
        };
        let resp = match self.pull_pages_async(&copy).await {
            Err(Error::Core(_) | Error::Server(403 | 404, _)) => return Ok(None),
            r => r?,
        };
        Ok(copy.apply(&resp, &mut self.keyring.clone(), now()).is_ok().then_some((copy, resp.gone)))
    }

    /// Stop using a vault, along with your agents. Its owners' devices replace the
    /// key. The vault is deleted if nobody else uses it; as its only owner, you
    /// leave the others a vault whose members and key can't change any more.
    pub async fn leave_vault_async(&mut self, id: &Hex) -> Result<()> {
        if self.vaults.get(id).is_some_and(|v| self.is_my_account_vault(v)) {
            // What Personal's key owes outlives it, as the server has it now: in the other Account vault (two devices
            // made one each at once), or in the keyring, saved before the vault goes.
            self.pull_async(id).await?;
            let owed = self.owed_personal_epoch();
            let other = self.vaults.values().filter(|v| v.id != *id && self.is_my_account_vault(v)).map(|v| v.id).min();
            match (other, owed) {
                (Some(keep), Some(e)) => self.owe_personal_key_async(&keep, e).await?,
                (None, Some(e)) if self.keyring.personal_epoch < Some(e) => {
                    self.keyring.personal_epoch = Some(e);
                    self.keyring_dirty = true;
                    self.save_keyring_async().await?;
                }
                _ => {}
            }
        }
        // Only a limit holds anyone to a vault, and only the one it counts against
        // (the server's list: a device without our `creators` record can't tell).
        // (`self.limited` is a guess until the first sync of a restored session.)
        let delete = self.limited
            && {
                let acct: AccountResponse = self.call_async("GET", "/v1/account", NONE).await?;
                acct.limited() && acct.paid.contains(id)
            }
            && !self.opens_async(id).await?;
        let req = self.me().sign_doc("leave", &LeaveVault { vault_id: *id, ts: now_ms(), delete });
        self.call_async::<()>("POST", &format!("/v1/vaults/{id}/leave"), Some(&req)).await?;
        // Kept as a vault this device knows nothing about: unsent changes are
        // gone (also those to one the server stopped listing), and if someone adds
        // us again it starts afresh.
        if self.vaults.remove(id).is_some() || self.hidden.contains_key(id) {
            self.hidden.insert(*id, Vault::new(*id));
        }
        self.unsendable.retain(|v| v != id);
        self.waiting.retain(|v| v != id);
        // What the last sync said about it no longer applies.
        self.problems.retain(|p| p.vault != Some(*id));
        Ok(())
    }

    // ---------- Vaults and people ----------

    /// Make a vault of ours named `name` (trimmed; not empty).
    pub async fn create_vault_async(&mut self, name: &str) -> Result<Hex> {
        if name.trim().is_empty() {
            return Err(Error::Refused("a vault needs a name".into()));
        }
        self.create_vault_meta_async(VaultMeta { name: name.trim().into(), ..Default::default() }, None).await
    }

    /// As an agent, make a vault that's its owner's too (both owners, the owner with no limits), where it has
    /// `level` (all by default). It may only ever take access away there, its own included (DESIGN "Agents"). For a
    /// person, `create_vault_async`.
    pub async fn create_agent_vault_async(&mut self, name: &str, level: Option<Policy>) -> Result<Hex> {
        if name.trim().is_empty() {
            return Err(Error::Refused("a vault needs a name".into()));
        }
        // A person's own entry has no policy, so `level` is only ever an agent's.
        self.create_vault_meta_async(VaultMeta { name: name.trim().into(), ..Default::default() }, level).await
    }

    async fn create_vault_meta_async(&mut self, meta: VaultMeta, level: Option<Policy>) -> Result<Hex> {
        let me = self.me();
        let mut mine = me.member(Role::Owner);
        let mut members = vec![];
        // An agent's vault is its owner's too, so the person sees and manages it (DESIGN "Agents").
        if let Some(owner) = self.keyring.owner.clone() {
            let o = self.keyring.contacts.get(&owner).cloned().ok_or_else(|| Error::Refused(format!("{owner}'s keys aren't pinned here")))?;
            mine.policy = level;
            members.push(Member { username: owner, sign_pk: o.sign_pk, enc_pk: o.enc_pk, kem_pk: o.kem_pk, role: Role::Owner, expires: None, policy: None });
        }
        members.insert(0, mine);
        let (v, nv) = Vault::create_meta(&me, meta, members)?;
        self.call_async::<()>("POST", "/v1/vaults", Some(&nv)).await?;
        let id = v.id;
        self.vaults.insert(id, v);
        // Record it in the keyring now, so this account's new devices know it's a vault
        // of ours and never offer to leave (delete) it (`leavable`). Best effort: the
        // vault exists either way, and the next sync saves the keyring.
        if self.pull_async(&id).await.is_ok() {
            let _ = self.save_keyring_async().await;
        }
        Ok(id)
    }

    /// See `rename_vault`.
    pub async fn rename_vault_async(&mut self, id: &Hex, meta: VaultMeta) -> Result<()> {
        // An agent's renaming needs Edit (people who may only read get ReadOnly, below).
        if self.keyring.owner.is_some() {
            self.need(id, Contents::Names, Changes::Edit)?;
        }
        self.change_async(id, |v| v.set_meta(meta)).await
    }

    /// Give a vault a new name (trimmed), keeping the rest of its details.
    pub async fn rename_vault_to_async(&mut self, id: &Hex, name: &str) -> Result<()> {
        if name.trim().is_empty() {
            return Err(Error::Refused("a vault needs a name".into()));
        }
        let mut meta = self.vaults.get(id).ok_or(Error::NotFound("that vault".into()))?.meta.clone();
        meta.name = name.trim().into();
        self.rename_vault_async(id, meta).await
    }

    /// Every vault's templates (`template::list`), by name.
    pub fn templates(&self) -> Vec<(Hex, Hex, Template)> {
        let mut out: Vec<(Hex, Hex, Template)> = self.vaults.iter().flat_map(|(v, x)| template::list(&x.meta).into_iter().map(|(id, t)| (*v, id, t))).collect();
        out.sort_by_cached_key(|(v, id, t)| (t.name.to_lowercase(), *v, *id));
        out
    }

    /// Save a template in `vault` as `id`, or with None delete it, on this device only: the vault's next sync
    /// (`sync_vault`) sends it, as `put_item_here`'s. Whoever may change the vault's items may change its templates,
    /// but no agent: what people are asked to type, and where it's shown, is theirs to say (DESIGN "Item templates").
    pub fn set_template_here(&mut self, vault: &Hex, id: Hex, t: Option<Template>) -> Result<()> {
        if self.keyring.owner.is_some() {
            return Err(Error::Refused("only people make, change and delete templates".into()));
        }
        self.may_write(vault)?;
        let mut meta = self.vaults[vault].meta.clone();
        match t {
            Some(t) => template::put(&mut meta, id, t).map_err(|e| Error::Refused(e.into()))?,
            None if !template::remove(&mut meta, &id) => return Ok(()),
            None => {}
        }
        self.change_here(vault, |v| v.set_meta(meta)).map(|_| ())
    }

    /// Refused, when `username` isn't in it already, for the Account vault, which
    /// holds the account's own login (password and Secret Key), and for the vault
    /// made at signup until that login has moved out of it and it has a key that
    /// never sealed it (`move_account_login_async`; `check_share_async` does that
    /// first). Members a vault has (shared before this check) can still have their
    /// role changed or be removed.
    pub fn check_share(&self, id: &Hex, username: &str) -> Result<()> {
        let v = self.vaults.get(id);
        if v.is_some_and(|v| v.role(username, now()).is_some()) {
            return Ok(());
        }
        if v.is_some_and(|v| self.is_my_account_vault(v)) {
            return Err(Error::Refused(ACCOUNT_UNSHARED.into()));
        }
        if self.personal() == Some(*id) && !self.personal_clean() {
            return Err(Error::Refused(PERSONAL_NOT_READY.into()));
        }
        Ok(())
    }

    /// `check_share`, first moving the account's own login out of the vault made at signup if that's what it needs.
    pub async fn check_share_async(&mut self, id: &Hex, username: &str) -> Result<()> {
        if self.personal() == Some(*id) {
            // What our Account vaults owe as the server has it: another device may have moved the login since.
            let ours: Vec<Hex> = self.vaults.values().filter(|v| self.is_my_account_vault(v)).map(|v| v.id).collect();
            for a in ours {
                self.sync_vault_async(&a).await?;
            }
            if self.check_share(id, username).is_err() {
                self.move_account_login_async(true).await?;
            }
        }
        self.check_share(id, username)
    }

    /// Whether `v` is an Account vault of ours (DESIGN "The account's own login"): one we created and own, that
    /// nobody else could ever write in (so its details, mark and all, are ours alone), whose details mark it so. Never
    /// the vault made at signup. A mark on a vault anyone else could write in means nothing.
    pub fn is_my_account_vault(&self, v: &Vault) -> bool {
        let me = self.username();
        v.creator == me
            && v.role(me, now()) == Some(Role::Owner)
            && v.only_written_by(me)
            && self.private_vault(&v.id)
            && Some(v.id) != self.keyring.default_vault
            && v.meta.extra.get(ACCOUNT_MARK) == Some(&serde_json::Value::Bool(true))
    }

    /// For an empty Account vault `v` beside another of ours (two devices made one each at once), the one that stays:
    /// one with items, or else the lower id, so two devices never both go.
    fn spare_account_vault(&self, v: &Vault) -> Option<Hex> {
        let empty = |v: &Vault| v.items().next().is_none();
        if !empty(v) {
            return None;
        }
        self.vaults.values().filter(|o| o.id != v.id && self.is_my_account_vault(o) && (!empty(o) || o.id < v.id)).map(|o| o.id).min()
    }

    /// Leave (delete) the spare Account vaults (`spare_account_vault`).
    async fn drop_spare_account_vaults_async(&mut self) -> Result<()> {
        let spare: Vec<Hex> = self.vaults.values().filter(|v| self.is_my_account_vault(v) && self.spare_account_vault(v).is_some()).map(|v| v.id).collect();
        for id in spare {
            // Judged again as the server has it now: another device may have saved the login in it since.
            // ponytail: a login another device pushes between this check and the leave goes with the vault; a server-side
            // "delete only if empty" on leave is the upgrade.
            self.sync_vault_async(&id).await?;
            if self.vaults.get(&id).is_some_and(|v| self.spare_account_vault(v).is_some()) {
                self.leave_vault_async(&id).await?;
            }
        }
        Ok(())
    }

    /// The vault made at signup, or for an account with none recorded, where its new items go (`default_vault`).
    /// None for an agent, which has no such vault.
    fn personal(&self) -> Option<Hex> {
        if self.keyring.owner.is_some() {
            return None;
        }
        self.keyring.default_vault.or_else(|| self.default_vault().ok())
    }

    /// The Account vault: if two devices each made one at once, the lower id.
    pub fn account_vault(&self) -> Option<Hex> {
        self.vaults.values().filter(|v| self.is_my_account_vault(v)).map(|v| v.id).min()
    }

    /// The passwords of this account's own login (`own_login`, by name too: a stranger's planted copy only spares a
    /// password a check), wherever it's kept, Recently Deleted included. The breach checks of the CLI, MCP, the web app,
    /// the extension and the native apps (ffi `breach_items`) never ask about them: the account password guards
    /// everything, so not even 5 characters of its hash leave, for this or any item that shares it.
    pub fn own_passwords(&self) -> BTreeSet<String> {
        self.vaults.values().flat_map(|v| v.items()).filter(|(_, it)| !it.password.is_empty() && self.own_login(it, true)).map(|(_, it)| it.password.clone()).collect()
    }

    /// Whether `password` is one of `own_passwords`, looking only at the items that have it.
    pub fn is_own_password(&self, password: &str) -> bool {
        self.vaults.values().flat_map(|v| v.items()).any(|(_, it)| it.password == password && self.own_login(it, true))
    }

    /// `own_login` for an item kept in another account's vaults (the apps' breach check, with several accounts open).
    pub fn is_own_login(&self, it: &Item) -> bool {
        self.own_login(it, true)
    }

    /// Whether `it` is this very account's own login: it holds the account's Secret Key anywhere (a field, the
    /// notes, an earlier version, the device code), whatever its username or website became, or it's a login under
    /// this account's username on this server's host.
    /// `by_name` (a vault only we ever wrote in): a login under this account's username on this server's host counts
    /// too; where others could write, they could plant one to push their files into the Account vault.
    fn own_login(&self, it: &Item, by_name: bool) -> bool {
        let host = self.t.login_host();
        if by_name && it.username == self.username() && it.urls.iter().any(|u| plaintext_core::crypto::server_host(u) == host) {
            return true;
        }
        fn strings<'a>(v: &'a serde_json::Value, out: &mut Vec<&'a str>) {
            match v {
                serde_json::Value::String(s) => out.push(s),
                serde_json::Value::Array(a) => a.iter().for_each(|v| strings(v, out)),
                serde_json::Value::Object(o) => o.values().for_each(|v| strings(v, out)),
                _ => {}
            }
        }
        let v = serde_json::to_value(it).unwrap_or_default();
        let mut all = Vec::new();
        strings(&v, &mut all);
        // A Secret Key is "A1" and 28 more letters and digits, with dashes or spaces between groups (`SecretKey::parse`),
        // wherever it starts in the text.
        let ours_at = |s: &str, i: usize| {
            let mut n = 0;
            for (j, c) in s[i..].char_indices() {
                if c.is_ascii_alphanumeric() {
                    n += 1;
                    if n == 30 {
                        return SecretKey::parse(&s[i..=i + j]).is_ok_and(|sk| plaintext_core::crypto::account_id(&sk) == self.account.id);
                    }
                } else if c != '-' && c != ' ' {
                    return false;
                }
            }
            false
        };
        all.iter().any(|s| s.char_indices().any(|(i, _)| s[i..].get(..2).is_some_and(|p| p.eq_ignore_ascii_case("a1")) && ours_at(s, i)))
    }

    /// The vault made at signup's key epoch, and the items in it that are this account's own login.
    fn personal_logins(&self) -> Option<(u64, Vec<(Hex, Item)>)> {
        let v = self.vaults.get(&self.personal()?)?;
        let by_name = v.only_written_by(self.username());
        let logins = v.items().filter(|(_, it)| self.own_login(it, by_name)).map(|(id, it)| (*id, it.clone())).collect();
        Some((v.roster.as_ref()?.epoch, logins))
    }

    /// The first epoch of the vault made at signup whose key never sealed the account's login, as our Account vaults
    /// record it, or the keyring for one that was deleted (the highest). None when nothing says, so its key may have.
    fn owed_personal_epoch(&self) -> Option<u64> {
        self.vaults.values().filter(|v| self.is_my_account_vault(v)).map(|v| v.meta.extra.get(PERSONAL_EPOCH).and_then(|e| e.as_u64()).unwrap_or(0)).chain(self.keyring.personal_epoch).max()
    }

    /// Whether the vault made at signup may be shared: the account's login isn't in it, and its key is one that never
    /// sealed the login.
    fn personal_clean(&self) -> bool {
        match (self.owed_personal_epoch(), self.personal_logins()) {
            (Some(owed), Some((epoch, logins))) => logins.is_empty() && epoch >= owed,
            _ => false,
        }
    }

    /// The Account vault, made now if there's none. Its details say which key of Personal's never sealed the login:
    /// the next one, unless this is signup (`signup`) and Personal is as new as signup left it (empty, its first key).
    async fn account_vault_async(&mut self, signup: bool) -> Result<Hex> {
        if let Some(a) = self.account_vault() {
            return Ok(a);
        }
        let fresh = signup && self.personal().and_then(|id| self.vaults.get(&id)).is_some_and(|v| v.items().next().is_none() && v.roster.as_ref().is_some_and(|r| r.epoch == 0));
        let epoch = self.personal_logins().map_or(0, |(e, _)| e);
        let mut meta = VaultMeta { name: "Account".into(), ..Default::default() };
        meta.extra.insert(ACCOUNT_MARK.into(), true.into());
        meta.extra.insert(PERSONAL_EPOCH.into(), (if fresh { epoch } else { epoch + 1 }).into());
        self.create_vault_meta_async(meta, None).await
    }

    /// Raise the first epoch of Personal's that never sealed the login to at least `epoch`, never lowering it.
    async fn owe_personal_key_async(&mut self, account: &Hex, epoch: u64) -> Result<()> {
        let Some(v) = self.vaults.get(account) else { return Ok(()) };
        if v.meta.extra.get(PERSONAL_EPOCH).and_then(|e| e.as_u64()).unwrap_or(0) >= epoch {
            return Ok(());
        }
        let mut meta = v.meta.clone();
        meta.extra.insert(PERSONAL_EPOCH.into(), epoch.into());
        self.change_async(account, |v| v.set_meta(meta)).await
    }

    /// Move this account's own login (`own_login`) out of the vault made at signup into the Account vault, made if
    /// need be, attachments and all (one that can't be downloaded any more stays behind), then give that vault a new
    /// key: its old one sealed the login, and the server (or its backups) may keep that ciphertext for whoever gets
    /// the key next. Older clients still save the login there at signup, so every sync looks; `eager` (before
    /// sharing it) also makes the Account vault and the new key when there's no login to move. Only a person's own
    /// device, which owns the vault, does it.
    pub async fn move_account_login_async(&mut self, eager: bool) -> Result<()> {
        let Some(personal) = self.personal().filter(|_| self.keyring.owner.is_none()) else { return Ok(()) };
        if self.vaults.get(&personal).and_then(|v| v.role(self.username(), now())) != Some(Role::Owner) {
            return Ok(());
        }
        // An account with none recorded: the vault its new items go to stays Personal from now on, shared or not.
        if self.keyring.default_vault.is_none() {
            self.keyring.default_vault = Some(personal);
            self.keyring_dirty = true;
            self.save_keyring_async().await?;
        }
        let needed = |s: &Self| {
            let Some((epoch, logins)) = s.personal_logins() else { return false };
            !logins.is_empty() || s.owed_personal_epoch().map_or(eager, |owed| epoch < owed)
        };
        if !needed(self) {
            return Ok(());
        }
        // As the server has them now: a key that changed meanwhile may be the one that sealed the login.
        self.sync_vault_async(&personal).await?;
        let Some((_, logins)) = self.personal_logins() else { return Ok(()) };
        // With no login to move, one the person deleted isn't made again: the keyring says what's owed.
        let account = match self.account_vault() {
            None if logins.is_empty() && self.owed_personal_epoch().is_some() => None,
            _ => Some(self.account_vault_async(false).await?),
        };
        if let Some(a) = &account {
            self.sync_vault_async(a).await?;
        }
        let Some((epoch, logins)) = self.personal_logins() else { return Ok(()) };
        if let Some(account) = account.filter(|_| !logins.is_empty()) {
            // Owed before the login leaves: a run that stops after the delete still makes the new key next time.
            self.owe_personal_key_async(&account, epoch + 1).await?;
            // An item with its attachments by name and size: a copy's are uploaded anew, under other ids and keys.
            // A copy an earlier run left before it stopped: the same but for attachments (uploaded anew, under other ids
            // and keys), with no file the original lacks, by name and size. Gives the original's files the copy lacks.
            // Earlier versions' files too: their refs point at other ids once moved. Links stay behind (`carry_related`).
            let bare = |i: &Item| {
                let mut i = Item { files: vec![], ..i.clone() };
                i.history.iter_mut().filter_map(serde_json::Value::as_object_mut).for_each(|h| drop(h.remove("files")));
                organize::carry_related(&mut [(personal, plaintext_core::new_item_id(), plaintext_core::new_item_id(), &mut i)]);
                i
            };
            let made = |copy: &Item, it: &Item| {
                let mut left: Vec<FileRef> = it.files.clone();
                let same = bare(copy) == bare(it)
                    && copy.files.iter().all(|f| left.iter().position(|x| (&x.name, x.size) == (&f.name, f.size)).map(|i| left.swap_remove(i)).is_some());
                same.then_some(left)
            };
            let gone = |e: &Error| matches!(e, Error::Server(404, _) | Error::NotFound(_) | Error::Core(plaintext_core::Error::Tampered));
            let mut copies = Vec::new();
            'login: for (_, it) in &logins {
                let lacking: Vec<Vec<FileRef>> = self.vaults.get(&account).map(|v| v.items().filter_map(|(_, a)| made(a, it)).collect()).unwrap_or_default();
                for files in lacking {
                    // Only if what it lacks is gone from the server, as it was when that copy was made.
                    let mut ok = true;
                    for f in &files {
                        ok &= self.download_held_async(&personal, f).await.map(zeroize::Zeroizing::new).is_err_and(|e| gone(&e));
                    }
                    if ok {
                        continue 'login;
                    }
                }
                let mut it = it.clone();
                organize::carry_related(&mut [(personal, plaintext_core::new_item_id(), plaintext_core::new_item_id(), &mut it)]);
                // Its files and its earlier versions' (`Item::file_ids`), each once, all downloaded before any upload,
                // so a failed download leaves nothing behind in the Account vault.
                let history = it.history.iter().filter_map(|h| h.get("files")?.as_array()).flatten().filter_map(|f| serde_json::from_value::<FileRef>(f.clone()).ok());
                let mut files: Vec<(FileRef, zeroize::Zeroizing<Vec<u8>>)> = Vec::new();
                for f in it.files.clone().into_iter().chain(history) {
                    if files.iter().any(|(g, _)| g.id == f.id) {
                        continue;
                    }
                    match self.download_held_async(&personal, &f).await {
                        Ok(data) => files.push((f, zeroize::Zeroizing::new(data))),
                        // Gone from the server, or not what was uploaded: nothing to keep. Any other error stops
                        // before the original goes.
                        Err(e) if gone(&e) => {}
                        Err(e) => return Err(e),
                    }
                }
                let mut moved = BTreeMap::new();
                for (f, data) in files {
                    moved.insert(f.id, self.upload_file_async(&account, &f.name, &data).await?);
                }
                // Every ref to a moved file now points at its copy; one to a file that's gone is dropped (one it
                // can't read stays as it was).
                it.files = it.files.iter().filter_map(|f| moved.get(&f.id).cloned()).collect();
                for fs in it.history.iter_mut().filter_map(|h| h.get_mut("files")?.as_array_mut()) {
                    let new = |f: &serde_json::Value| match serde_json::from_value::<FileRef>(f.clone()) {
                        Ok(r) => moved.get(&r.id).and_then(|n| serde_json::to_value(n).ok()),
                        Err(_) => Some(f.clone()),
                    };
                    *fs = fs.iter().filter_map(new).collect();
                }
                copies.push((plaintext_core::new_item_id(), it));
            }
            if !copies.is_empty() {
                self.change_async(&account, |v| copies.into_iter().for_each(|(id, it)| v.put(id, it))).await?;
            }
            // Only once the server has every copy: one held back on this device (413, 507) isn't safe yet.
            if self.vaults.get(&account).is_none_or(|v| v.has_changes()) {
                return Err(Error::Refused("the account's login hasn't reached your Account vault on the server yet".into()));
            }
            let originals: Vec<(Hex, String)> = logins.iter().map(|(id, it)| (*id, item_hash(it))).collect();
            self.delete_originals_async(&personal, &originals).await.0?;
            // Its key changed between the sync above and the delete: that one sealed the login too.
            if let Some((now_epoch, _)) = self.personal_logins() {
                self.owe_personal_key_async(&account, now_epoch + 1).await?;
            }
        }
        if self.personal_logins().is_some_and(|(e, _)| self.owed_personal_epoch().is_some_and(|owed| e < owed)) {
            // A new key waits for the vault's unsent changes.
            self.sync_vault_async(&personal).await?;
            let update = self.vaults.get(&personal).expect("checked above").revoke(&self.me(), &[], now())?;
            self.post_roster_async(&personal, update).await?;
            self.pull_async(&personal).await?;
        }
        Ok(())
    }

    /// Right after signup, while the password is still at hand: save `account_login` in the Account vault, made
    /// now, with `kit`, the Emergency Kit PDF, attached. Gives whether the kit got attached: a failed upload still
    /// saves the login. On an error the login isn't saved (`put_new_async`).
    pub async fn save_account_login_async(&mut self, server: &str, password: &str, secret_key: &str, kit: Option<&[u8]>) -> Result<bool> {
        // Signup's own sync may have failed: one more try before giving up.
        if self.personal_logins().is_none() {
            self.sync_async().await?;
        }
        let vid = self.account_vault_async(true).await?;
        let mut it = account_login(server, self.username(), password, secret_key);
        if let Some(k) = kit {
            let name = format!("Plaintext Emergency Kit - {}.pdf", self.username());
            it.files.extend(self.upload_file_async(&vid, &name, k).await.ok());
        }
        let attached = !it.files.is_empty();
        self.put_new_async(&vid, plaintext_core::new_item_id(), it).await?;
        Ok(attached)
    }

    /// See `share_vault`.
    pub async fn share_vault_async(&mut self, id: &Hex, username: &str, role: Role, expires: Option<u64>) -> Result<()> {
        self.check_share_async(id, username).await?;
        self.grant_vault_async(id, username, role, expires, None, true, false, None).await
    }

    /// See `add_member`.
    pub async fn add_member_async(&mut self, id: &Hex, username: &str, role: Role) -> Result<()> {
        self.check_share_async(id, username).await?;
        self.grant_vault_async(id, username, role, None, None, true, true, None).await
    }

    /// Share a vault picked for an invite with `username`, who signed up with it, unless a roster after version `since`
    /// lists them: they had it already, and somebody may have removed them since.
    async fn share_invited_async(&mut self, id: &Hex, username: &str, role: Role, since: u64) -> Result<()> {
        self.check_share_async(id, username).await?;
        self.grant_vault_async(id, username, role, None, None, true, true, Some(since)).await
    }

    /// See `grant_vault`. With `add_only`, refused when the synced roster gives
    /// `username` access already. With `since`, nothing is shared when a roster after that version lists them.
    /// An agent's `policy` there stays as it was when none is given, with its changes as `role` allows.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn grant_vault_async(&mut self, id: &Hex, username: &str, role: Role, expires: Option<u64>, policy: Option<Policy>, check: bool, add_only: bool, since: Option<u64>) -> Result<()> {
        // As in `send_async`: an unverified pin must still be the directory's before the vault key is sealed to it.
        if !self.is_verified(username) {
            self.pin_user_async(username).await?;
        }
        // A change the server holds back (the account is full) waits; promoting
        // someone doesn't need it sent first.
        match self.sync_vault_async(id).await {
            Err(e) if !e.held_back() => return Err(e),
            _ => {}
        }
        self.remove_members_async(id, None).await?;
        let v = self.vaults.get(id).ok_or(Error::NotFound("vault".into()))?;
        // Members who left have to go first, with a new key, which waits for the unsent changes.
        if let Some(who) = self.gone.get(id).and_then(|g| g.first()).filter(|_| v.has_changes()) {
            return Err(Error::Refused(format!(
                "{who} left {} (or was deleted); its key has to change first, which needs your unsent changes to it sent (make room) or deleted",
                v.meta.name
            )));
        }
        // Again on the roster as synced: a member this device still listed may have left meanwhile.
        if check {
            self.check_share(id, username)?;
        }
        // On the very roster the grant below builds on: a server could show one they were added and removed in only after
        // an earlier check.
        if let Some(since) = since
            && self.listed_since_async(id, since, username).await?
        {
            return Ok(());
        }
        // Checked on the synced roster, not this device's snapshot: another device may have added them meanwhile.
        if add_only && v.role(username, now()).is_some() {
            return Err(Error::Refused(format!(
                "{username} already has access to {}. To change what it can do, share the vault with it again from the vault's Members.",
                v.meta.name
            )));
        }
        // Sharing the vault again from its Members (or the Inbox) keeps what an agent may see there.
        let policy = policy.or_else(|| {
            let mut p = v.roster.as_ref()?.members.iter().find(|m| m.username == username)?.policy.clone()?;
            p.changes = match role {
                Role::Reader => Changes::None,
                _ if p.changes == Changes::None => Changes::Delete,
                _ => p.changes,
            };
            Some(p)
        });
        // An owner has no policy, so the server would stop asking about its sessions without a word.
        if role == Role::Owner && policy.as_ref().is_some_and(|p| p.ask) {
            return Err(Error::Refused(format!(
                "{username} asks you first before it opens {}. An owner is never asked about, so turn Ask me first off for it before making it an owner.",
                v.meta.name
            )));
        }
        // Nor does an owner have limits: made one and then lowered again, it would come back with none.
        if role == Role::Owner && policy.as_ref().is_some_and(|p| !Policy::default().within(p)) {
            return Err(Error::Refused(format!(
                "{username} is limited in {}, and an owner can see and change everything in it. Whoever made this agent can lift its limits in Agents first: See, and Edit and delete, with no tags.",
                v.meta.name
            )));
        }
        let update = v.grant(&self.me(), &self.keyring, username, role, expires, policy.filter(|_| role != Role::Owner), now())?;
        self.post_roster_async(id, update).await?;
        self.pull_async(id).await?;
        // Record the new roster in the keyring now, so this account's other
        // devices (and new ones) can't be shown the vault from before it.
        self.save_keyring_async().await
    }

    /// See `revoke`.
    pub async fn revoke_async(&mut self, id: &Hex, username: &str) -> Result<()> {
        self.sync_vault_async(id).await?;
        self.vaults.get(id).ok_or(Error::NotFound("vault".into()))?;
        self.remove_members_async(id, Some(username)).await?;
        self.save_keyring_async().await
    }

    /// A vault's members, as its verified roster lists them: you first, then by
    /// role (owners first) and name.
    pub fn members(&self, id: &Hex) -> Result<Vec<VaultMember>> {
        let v = self.vaults.get(id).ok_or(Error::NotFound("that vault".into()))?;
        let me = self.username();
        let mut out: Vec<VaultMember> = v
            .roster
            .iter()
            .flat_map(|r| &r.members)
            .map(|m| VaultMember {
                username: m.username.clone(),
                role: m.role,
                expires: m.expires,
                verified: self.member_verified(m),
                fingerprint: plaintext_core::crypto::fingerprint(&m.username, &m.sign_pk.0, &m.enc_pk.0, &m.kem_pk.0),
                is_me: m.username == me,
            })
            .collect();
        out.sort_by_key(|m| (!m.is_me, std::cmp::Reverse(m.role), m.username.clone()));
        Ok(out)
    }

    /// Whether a vault's member is us, or someone verified (`is_verified`) under the keys the roster lists for them.
    /// Rosters aren't pinned, so another owner's vault may list a verified name with other keys.
    pub fn member_verified(&self, m: &Member) -> bool {
        m.username == self.username() || self.keyring.contacts.get(&m.username).is_some_and(|c| c.verified && (&c.sign_pk, &c.enc_pk, &c.kem_pk) == (&m.sign_pk, &m.enc_pk, &m.kem_pk))
    }

    /// Whether `username`'s keys are pinned and were compared (by fingerprint, a
    /// scanned code or an invite).
    pub fn is_verified(&self, username: &str) -> bool {
        self.keyring.contacts.get(username).is_some_and(|c| c.verified)
    }

    /// See `pin_user`.
    pub async fn pin_user_async(&mut self, username: &str) -> Result<Identity> {
        let u = self.lookup_async(username).await?;
        let before = self.keyring.contacts.contains_key(username);
        let id = self.keyring.pin_identity(&u.identity)?;
        self.keyring_dirty |= !before;
        self.pinned.insert(id.username.clone());
        self.save_keyring_async().await?;
        Ok(id)
    }

    /// Someone's fingerprint by exact username (trimmed, lowercased), pinning
    /// their keys on first sight: what Find shows before sharing or sending.
    pub async fn person_fingerprint_async(&mut self, username: &str) -> Result<String> {
        let username = username.trim().to_lowercase();
        if username != self.username() && !self.keyring.contacts.contains_key(&username) {
            self.pin_user_async(&username).await?;
        }
        self.fingerprint(&username).ok_or(Error::NotFound(format!("user {username}")))
    }

    /// The code others scan to verify you (`verify_code`).
    pub fn my_verify_code(&self) -> String {
        verify_code(self.username(), &self.me().fingerprint())
    }

    /// Someone's scanned verification code (`verify_code`): if it matches the keys
    /// the server has for them, they're pinned and verified; a mismatch changes
    /// nothing (`KeyChanged`). Gives their username.
    pub async fn verify_scanned_async(&mut self, code: &str) -> Result<String> {
        let (username, fp) = parse_verify_code(code).ok_or_else(|| Error::Refused("that isn't a Plaintext verification code".into()))?;
        self.verify_fingerprint_async(&username, &fp).await?;
        Ok(username)
    }

    /// See `users`.
    pub async fn users_async(&self) -> Result<Vec<UserInfo>> {
        self.call_async("GET", "/v1/users", NONE).await
    }

    /// The people this account may browse (`users`), by name: everyone for admins
    /// and on invite-only servers; on open servers, your invitees and agents.
    pub async fn people_async(&self) -> Result<Vec<Person>> {
        let mut out: Vec<Person> = self
            .users_async()
            .await?
            .into_iter()
            .filter_map(|u| {
                let id: Identity = serde_json::from_slice(&u.identity.body.0).ok()?;
                Some(Person { verified: self.is_verified(&id.username), is_agent: id.kind == plaintext_core::api::Kind::Agent, username: id.username, owner: id.owner, admin: u.admin, disabled: u.disabled })
            })
            .collect();
        out.sort_by(|a, b| a.username.cmp(&b.username));
        Ok(out)
    }

    /// Who a vault's Share panel offers by name: the people this account may browse, those in its team and those in its
    /// other vaults, without agents (their page gives them vaults) and without anyone in this vault already. Verified
    /// people first, then by name. Offline, it's whoever this device knows of.
    pub async fn people_to_add_async(&self, id: &Hex) -> Result<Vec<Person>> {
        let here = self.vaults.get(id).ok_or(Error::NotFound("that vault".into()))?.roster.as_ref();
        let mut out: std::collections::BTreeMap<String, Person> = self.people_async().await.unwrap_or_default().into_iter().map(|p| (p.username.clone(), p)).collect();
        let team = self.team_async().await.ok().and_then(|t| t.team);
        let team = team.iter().flat_map(|t| t.members.iter().map(|m| &m.username).chain([&t.owner]));
        let shared = self.vaults.values().filter_map(|v| v.roster.as_ref()).flat_map(|r| &r.members).filter(|m| m.policy.is_none()).map(|m| &m.username);
        for name in team.chain(shared) {
            let person = || Person { username: name.clone(), is_agent: false, owner: None, admin: false, disabled: false, verified: self.is_verified(name) };
            out.entry(name.clone()).or_insert_with(person);
        }
        let mut out: Vec<Person> = out.into_values().filter(|p| !p.is_agent && !p.disabled && p.username != self.username() && !here.is_some_and(|r| r.members.iter().any(|m| m.username == p.username))).collect();
        out.sort_by_key(|p| !p.verified);
        Ok(out)
    }

    /// See `invite`.
    pub async fn invite_async(&mut self) -> Result<String> {
        self.invite_code_async(false, &[]).await
    }

    /// An invite code; with `team`, whoever signs up with it is also invited to the
    /// team this account owns (DESIGN "Teams"). They get `vaults` too, the next time one
    /// of this account's devices syncs after they signed up.
    pub async fn invite_code_async(&mut self, team: bool, vaults: &[(Hex, Role)]) -> Result<String> {
        self.may_share(vaults)?;
        let (id, code) = self.keyring.new_invite();
        if !vaults.is_empty() {
            let secret = self.keyring.invites[&id].clone();
            let version = |id: &Hex| self.vaults.get(id).and_then(|v| v.roster.as_ref()).map_or(0, |r| r.version);
            self.keyring.invite_vaults.insert(id, InviteVaults { secret, until: now() + INVITE_VAULTS_KEPT, vaults: vaults.iter().map(|(id, role)| (*id, (*role, version(id)))).collect(), taken_back: false });
        }
        self.keyring_dirty = true;
        self.save_keyring_async().await?;
        match self.call_async::<()>("POST", "/v1/invites", Some(&NewInvite { id, team })).await {
            Ok(()) => Ok(code),
            Err(e) => {
                // Refused, so nobody can use it: it goes with the next save.
                if matches!(e, Error::Server(400..=499, _)) {
                    self.keyring.invites.remove(&id);
                    self.keyring.invite_vaults.remove(&id);
                    self.keyring_dirty = true;
                } else {
                    // It may have got through, and would hold a seat of the team with nobody knowing the link.
                    drop(self.take_back_invite_async(&id).await);
                }
                Err(e)
            }
        }
    }

    /// The invites this account made that nobody has used yet, the oldest first.
    async fn open_invites_async(&self) -> Result<Vec<OpenInvite>> {
        match self.call_async("GET", "/v1/invites", NONE).await {
            // A server from before it listed them.
            Err(Error::Server(404 | 405, _)) => Ok(vec![]),
            r => r,
        }
    }

    /// Take back an invite nobody has used (`PeoplePage::links`): nobody can sign up with it any more. The keyring gives it
    /// up first, so someone who uses it in between gets no vaults from it, and trying again after an error is safe.
    pub async fn take_back_invite_async(&mut self, id: &Hex) -> Result<()> {
        self.keyring.take_back(id, now() + INVITE_VAULTS_KEPT);
        self.keyring_dirty = true;
        self.save_keyring_async().await?;
        match self.call_async("DELETE", &format!("/v1/invites/{id}"), NONE).await {
            Err(Error::Server(404, _)) => Err(Error::Refused("someone signed up with that link already, or it expired".into())),
            r => r,
        }
    }

    /// Refused unless this account manages every one of these vaults and none is its Account vault.
    fn may_share(&self, vaults: &[(Hex, Role)]) -> Result<()> {
        for (id, _) in vaults {
            let v = self.vaults.get(id).ok_or(Error::NotFound("that vault".into()))?;
            if self.is_my_account_vault(v) {
                return Err(Error::Refused(ACCOUNT_UNSHARED.into()));
            }
            if v.role(self.username(), now()) != Some(Role::Owner) {
                return Err(Error::Refused("only someone who can manage a vault can share it".into()));
            }
        }
        Ok(())
    }

    // ---------- The People page (UI.md "People") ----------

    /// Everyone this account has to do with, for its People page: its team, whom it invited, whoever is in its vaults,
    /// and whom it may browse (`people_async`), each with the vaults they're in and those it could give them.
    pub async fn people_page_async(&self) -> Result<PeoplePage> {
        let known = self.people_async().await?;
        let (teams, view) = match self.team_async().await {
            Err(Error::Server(404, _)) => (false, TeamView::default()),
            v => (true, v?),
        };
        let link = self.admin || self.call_async::<ServerInfo>("GET", "/v1/info", NONE).await?.open;
        let links = self.open_invites_async().await?.into_iter().map(|i| {
            let vaults = self.keyring.invite_vaults.get(&i.id).into_iter().flat_map(|v| &v.vaults).map(|(id, (role, _))| (*id, *role)).collect();
            OpenLink { code: self.keyring.invite_code(&i.id), id: i.id, expires: i.expires, team: i.team, vaults }
        });
        let links = links.collect();
        let me = self.username();
        let ours = view.team.as_ref().filter(|t| t.owner == me);
        let blank = |name: &str| PersonRow {
            username: name.into(),
            verified: self.is_verified(name),
            is_agent: false,
            owner: None,
            admin: false,
            disabled: false,
            invited: false,
            member: None,
            vaults: vec![],
        };
        let mut rows: BTreeMap<String, PersonRow> = Default::default();
        // An admin sees every account, so a member of a vault without one was deleted: they go at the next sync.
        let listed: BTreeSet<String> = known.iter().map(|p| p.username.clone()).collect();
        let gone = |name: &str| self.admin && !listed.contains(name);
        let agents: BTreeSet<String> = known.iter().filter(|p| p.is_agent).map(|p| p.username.clone()).collect();
        // Agents have a page of their own; only the server's admin sees them here, to turn off someone else's or delete one.
        let mine = |p: &Person| p.verified && !p.disabled && p.owner.as_deref() == Some(me);
        for p in known.into_iter().filter(|p| !p.is_agent || (self.admin && !mine(p))) {
            rows.insert(p.username.clone(), PersonRow { is_agent: p.is_agent, owner: p.owner, admin: p.admin, disabled: p.disabled, ..blank(&p.username) });
        }
        if let Some(t) = ours {
            for m in &t.members {
                rows.entry(m.username.clone()).or_insert_with(|| blank(&m.username)).member = Some(m.clone());
            }
            for name in &t.invited {
                rows.entry(name.clone()).or_insert_with(|| blank(name)).invited = true;
            }
        }
        let mut vaults: Vec<&Vault> = self.vaults.values().filter(|v| v.roster.is_some()).collect();
        vaults.sort_by_cached_key(|v| (v.meta.name.to_lowercase(), v.id));
        for v in &vaults {
            for m in v.roster.iter().flat_map(|r| &r.members).filter(|m| m.policy.is_none() && !agents.contains(&m.username) && !gone(&m.username)) {
                rows.entry(m.username.clone()).or_insert_with(|| blank(&m.username));
            }
        }
        rows.remove(me);
        for (name, row) in rows.iter_mut().filter(|(_, r)| !r.is_agent) {
            for v in &vaults {
                let member = v.roster.iter().flat_map(|r| &r.members).find(|m| m.username == *name);
                let manage = v.role(me, now()) == Some(Role::Owner);
                if member.is_some() || (manage && !self.is_my_account_vault(v)) {
                    row.vaults.push(PersonVault { vault: v.id, role: member.map(|m| m.role), expires: member.and_then(|m| m.expires), manage });
                }
                // As the vault's own page judges it: a roster may list a verified name under other keys.
                row.verified &= member.is_none_or(|m| self.member_verified(m));
            }
        }
        let seat = match ours {
            None => Seat::NoTeam,
            Some(t) if t.until.is_none() => Seat::Unpaid,
            Some(t) if free_seat(t) => Seat::Free,
            Some(t) => if seat_for_sale(t) { Seat::Buy } else { Seat::Full },
        };
        let mut people: Vec<PersonRow> = rows.into_values().collect();
        people.sort_by_key(|p| (p.group(), p.is_agent));
        let next_seats = ours.map_or(0, |t| t.seats.saturating_add(1));
        Ok(PeoplePage { people, links, admin: self.admin, teams, link, seat, next_seats, view })
    }

    /// *Add people*, by username: with `team`, invited to the team this account owns, and `vaults` shared with them at
    /// once. Safe to run again after an error: whatever is done already is left as it is. A vault they're in with
    /// another role is an error, once the rest is shared. When no seat is free, `seats` (`PeoplePage::next_seats`) buys
    /// one, which charges the card the team's subscription bills.
    pub async fn add_person_async(&mut self, username: &str, team: bool, seats: Option<u32>, vaults: &[(Hex, Role)]) -> Result<()> {
        let username = username.trim().to_lowercase();
        in_path(&username)?;
        if username == self.username() {
            return Err(Error::Refused("that's you".into()));
        }
        self.may_share(vaults)?;
        // Nobody by that name, or other keys than the ones known: refused before anything is bought or shared.
        let agent = self.pin_user_async(&username).await?.kind == plaintext_core::api::Kind::Agent;
        if team {
            let t = self.own_team_async().await?;
            if !t.invited.contains(&username) && !t.members.iter().any(|m| m.username == username) {
                // What the server would refuse, before a seat is bought for it.
                if agent {
                    return Err(Error::Refused("an agent uses its owner's plan, so it can't be in a team".into()));
                }
                if self.lookup_async(&username).await?.disabled {
                    return Err(Error::NotFound(format!("user {username}")));
                }
                if t.invited.len() >= TEAM_INVITES_MAX {
                    return Err(Error::Refused("too many people are invited to the team: take some invites back first".into()));
                }
                if let Some(n) = seat_to_buy(&t, seats)? {
                    self.set_team_seats_async(n).await?;
                }
                self.team_invite_async(&username).await?;
            }
        }
        let mut other = Ok(());
        for (id, role) in vaults {
            if let Err(e) = self.add_member_async(id, &username, *role).await {
                match self.vaults.get(id).and_then(|v| v.role(&username, now())) {
                    None => return Err(e),
                    Some(has) if has == *role => {}
                    Some(_) => other = Err(e),
                }
            }
        }
        other
    }

    /// *Add people*, by link: `invite_code_async`, after buying a seat as `add_person_async` does.
    pub async fn add_by_link_async(&mut self, team: bool, seats: Option<u32>, vaults: &[(Hex, Role)]) -> Result<String> {
        self.may_share(vaults)?;
        let buy = if team { seat_to_buy(&self.own_team_async().await?, seats)? } else { None };
        // The server may refuse one more invite, so the seat comes after it. Without the seat nobody sees the code, and
        // it's taken back.
        let code = self.invite_code_async(team, vaults).await?;
        if let Some(n) = buy
            && let Err(e) = self.set_team_seats_async(n).await
        {
            if let Some(id) = code.split('.').next().and_then(|id| id.parse::<Hex>().ok()) {
                drop(self.take_back_invite_async(&id).await);
            }
            return Err(e);
        }
        Ok(code)
    }

    async fn own_team_async(&self) -> Result<Team> {
        self.team_async().await?.team.filter(|t| t.owner == self.username()).ok_or_else(|| Error::Refused("you don't own a team".into()))
    }

    // ---------- Teams (DESIGN "Teams") ----------

    /// This account's team and the teams inviting it, made safe to show: names as
    /// plain text, usernames only if they are ones, and payment links only to Stripe's
    /// own pages.
    pub async fn team_async(&self) -> Result<TeamView> {
        let mut v: TeamView = self.call_async("GET", "/v1/team", NONE).await?;
        let name = |s: &str| plaintext_core::api::safe_text(s, TEAM_NAME_MAX, false);
        let user = plaintext_core::identity::valid_username;
        if let Some(t) = v.team.as_mut() {
            if !user(&t.owner) {
                return Err(Error::Refused("the server named a team owner that isn't a username".into()));
            }
            t.name = name(&t.name);
            t.members.retain(|m| user(&m.username));
            t.invited.retain(|u| user(u));
            t.checkout = t.checkout.take().filter(|u| stripe_page(u));
            // A team is sold only through Stripe: its portal, never a store's page.
            t.manage = t.manage.take().filter(|u| manage_page(u) && u.starts_with("https://billing.stripe.com/"));
        }
        v.invites = safe_invites(&v.invites);
        Ok(v)
    }

    /// Make a team this account owns, paying for `seats` members (its own seat included).
    pub async fn create_team_async(&self, name: &str, seats: u32) -> Result<TeamView> {
        self.call_async::<TeamView>("POST", "/v1/team", Some(&NewTeam { name: name.into(), seats })).await?;
        self.team_async().await
    }

    /// Delete the team this account owns: its subscription is cancelled, and its members keep its cover for a while.
    pub async fn delete_team_async(&self) -> Result<()> {
        self.call_async("DELETE", "/v1/team", NONE).await
    }

    /// Invite a person (by username) to the team this account owns.
    pub async fn team_invite_async(&self, username: &str) -> Result<()> {
        self.call_async("POST", "/v1/team/invites", Some(&TeamPerson { username: username.into() })).await
    }

    /// Take back an invite to the team this account owns, with what an invite link still has to share with them.
    pub async fn team_uninvite_async(&mut self, username: &str) -> Result<()> {
        self.forget_invite_vaults_async(username).await?;
        self.call_async("DELETE", &format!("/v1/team/invites/{}", in_path(username)?), NONE).await
    }

    /// Join a team that invited this account.
    pub async fn join_team_async(&mut self, team: &Hex) -> Result<()> {
        match self.answer_team_async("/v1/team/join", team).await {
            // The server's words, for the apps to translate.
            Err(Error::Server(404, _)) => Err(Error::Refused("that team hasn't invited you".into())),
            Err(Error::Server(409, m)) if m.contains("no seat free") => Err(Error::Refused("the team has no seat free: ask its owner to add one".into())),
            Err(Error::Server(409, m)) if m.contains("in a team already") => Err(Error::Refused("you're in a team already: leave it first".into())),
            Err(Error::Server(409, m)) if m.contains("being changed") => Err(Error::Refused("the team's seats are being changed: try again in a moment".into())),
            r => r,
        }
    }

    /// Decline a team's invite. One taken back meanwhile is as good as declined.
    pub async fn decline_team_async(&mut self, team: &Hex) -> Result<()> {
        match self.answer_team_async("/v1/team/decline", team).await {
            Err(Error::Server(404, _)) => Ok(()),
            r => r,
        }
    }

    async fn answer_team_async(&mut self, path: &str, team: &Hex) -> Result<()> {
        let r = self.call_async("POST", path, Some(&TeamChoice { team: *team })).await;
        // Off the Inbox; so is one taken back meanwhile.
        if matches!(r, Ok(()) | Err(Error::Server(404, _))) {
            self.team_invites.retain(|i| i.team != *team);
        }
        r
    }

    /// Share nothing more with `username` because of the invite they signed up with (`Keyring::invite_vaults`).
    async fn forget_invite_vaults_async(&mut self, username: &str) -> Result<()> {
        // Another device may have made the invite since the last sync here.
        let acct: AccountResponse = self.call_async("GET", "/v1/account", NONE).await?;
        self.merge_server_keyring(&acct)?;
        if self.keyring.invite_vaults.values().any(|v| !v.vaults.is_empty()) {
            for u in self.users_async().await?.iter().filter(|u| u.identity.signer == username) {
                if let Some(v) = u.invite.as_ref().and_then(|i| self.keyring.invite_vaults.get_mut(&i.id)) {
                    self.keyring_dirty |= !std::mem::take(&mut v.vaults).is_empty();
                }
            }
        }
        self.save_keyring_async().await
    }

    /// Remove a member from the team this account owns. It doesn't take them out of
    /// any vault: `team_vaults` names the ones to offer, and `revoke` does that. The ones their invite still has to
    /// share with them aren't shared any more, though.
    pub async fn remove_team_member_async(&mut self, username: &str) -> Result<()> {
        if username != self.username() {
            self.forget_invite_vaults_async(username).await?;
        }
        self.call_async("DELETE", &format!("/v1/team/members/{}", in_path(username)?), NONE).await
    }

    /// Leave this account's team (an owner hands it on or deletes it instead).
    pub async fn leave_team_async(&mut self) -> Result<()> {
        let me = self.username().to_string();
        self.remove_team_member_async(&me).await
    }

    /// Change the seats of the team this account owns: once it pays, Stripe charges
    /// or credits the difference at once, and the change counts only if that goes through.
    pub async fn set_team_seats_async(&self, seats: u32) -> Result<()> {
        self.call_async("PUT", "/v1/team/seats", Some(&TeamSeats { seats })).await
    }

    /// Hand the team this account owns to another member.
    pub async fn set_team_owner_async(&self, username: &str) -> Result<()> {
        self.call_async("PUT", "/v1/team/owner", Some(&TeamPerson { username: username.into() })).await
    }

    /// The team's vaults for `username`: the vaults this account owns that list them
    /// (as this device last verified them), which a removal from the team offers to
    /// take them out of too.
    pub fn team_vaults(&self, username: &str) -> Vec<Hex> {
        let me = self.username();
        let mut out: Vec<Hex> = self
            .vaults
            .iter()
            .filter(|(_, v)| v.roster.as_ref().is_some_and(|r| r.members.iter().any(|m| m.username == me && m.role == Role::Owner) && r.members.iter().any(|m| m.username == username)))
            .map(|(id, _)| *id)
            .collect();
        out.sort();
        out
    }

    /// See `create_agent`. An organizer (`organize`) is marked in its own keyring, which its client reads at every
    /// run, and in ours, for the apps' Agents page (DESIGN "Agents").
    pub async fn create_agent_async(&mut self, name: &str, organize: bool) -> Result<(plaintext_core::crypto::AgentKey, Result<()>)> {
        let mut keyring = self.keyring.clone();
        let (key, mut s) = plaintext_core::create_agent(&mut keyring, name)?;
        if organize {
            s.keyring.organizer = true;
            keyring.organizers.insert(name.to_string());
        }
        // A child agent (made by an agent) is told who answers for it: the person who owns us (DESIGN "Agents").
        s.keyring.person = self.keyring.owner.clone();
        if organize || s.keyring.person.is_some() {
            s.request.keyring = B64(s.keyring.seal(&s.account));
        }
        if let Err(e) = self.call_async::<()>("POST", "/v1/agents", Some(&s.request)).await {
            // The request may have landed with only the answer lost: the server's entry says.
            if !self.lookup_async(name).await.is_ok_and(|u| u.identity == s.request.identity) {
                return Err(e);
            }
        }
        self.keyring = keyring;
        self.keyring_dirty = true;
        Ok((key, self.save_keyring_async().await))
    }

    /// Make an agent named `name` (lowercased) with access to one vault, as the
    /// apps did before policies (`new_agent_with_async`). An organizer (`organize`) sees names only and edits and
    /// deletes, and is marked in its keyring too (DESIGN "Agents").
    pub async fn new_agent_async(&mut self, name: &str, vault: &Hex, role: Role, organize: bool, expires: Option<u64>, words: impl Fn(Error) -> String) -> Result<(String, Option<String>)> {
        let policy = match (organize, role) {
            (true, _) => Policy { contents: Contents::Names, changes: Changes::Delete, ..Policy::default() },
            (false, Role::Reader) => Policy { changes: Changes::None, ..Policy::default() },
            _ => Policy::default(),
        };
        self.new_agent_with_async(name, &[(*vault, policy)], organize, expires, words).await
    }

    /// Make an agent named `name` (lowercased) with access to each of `vaults` as its policy there says (DESIGN
    /// "Agents"). Gives its `ptk_…` key (show it once) and, when giving it a vault failed after the agent was made, a
    /// warning that says so, with `words` for the error: the agent exists then, so its key comes back all the same.
    /// Never the Account vault (`check_share`), checked before the agent exists: one left with no vault is
    /// just litter.
    pub async fn new_agent_with_async(&mut self, name: &str, vaults: &[(Hex, Policy)], organize: bool, expires: Option<u64>, words: impl Fn(Error) -> String) -> Result<(String, Option<String>)> {
        let name = name.trim().to_lowercase();
        if vaults.is_empty() {
            return Err(Error::Refused("pick at least one vault for the agent".into()));
        }
        for (vault, _) in vaults {
            self.check_share_async(vault, &name).await?;
            // Only an owner can share, so anyone else would make an agent with no vault.
            if self.vaults.get(vault).and_then(|v| v.role(self.username(), now())) != Some(Role::Owner) {
                return Err(Error::Refused("only a vault's owners can give it to an agent".into()));
            }
        }
        // Someone we know (one of our agents, say), whose keys pinned here an agent can't take over.
        if name == self.username() || self.keyring.contacts.contains_key(&name) {
            return Err(Error::Refused(format!("{name} is taken: pick another name")));
        }
        // Sharing saves the keyring again, so its own failure is the one to tell.
        let key = self.create_agent_async(&name, organize).await?.0.encode();
        let mut failed = vec![];
        for (vault, policy) in vaults {
            if let Err(e) = self.grant_vault_async(vault, &name, policy.role(), expires, Some(policy.clone()), true, false, None).await {
                failed.push((*vault, words(e)));
            }
        }
        if failed.is_empty() {
            return Ok((key, None));
        }
        let mut warning = vec![];
        for (vault, e) in failed {
            // The roster may have gone out before the failure: read it again.
            let _ = self.pull_async(&vault).await;
            let v = self.vaults.get(&vault);
            let vname = v.map_or("a vault".to_string(), |v| v.meta.name.clone());
            warning.push(if v.and_then(|v| v.role(&name, now())).is_some() {
                format!("{name} was made and given {vname}, but finishing the share failed ({e}). The rest goes out with the next sync.")
            } else {
                format!("{name} was made, but giving it {vname} failed ({e}). Give it {vname} again from the Agents page.")
            });
        }
        Ok((key, Some(warning.join(" "))))
    }

    /// Give one of this account's agents access to `vault` as `policy` says, or change it (DESIGN "Agents"). Taking
    /// away its changes (a reader again) gives the vault a new key, as for a person.
    pub async fn set_agent_access_async(&mut self, vault: &Hex, name: &str, policy: Policy, expires: Option<u64>) -> Result<()> {
        // A person's role is shared from the vault's Members; a policy is only an agent's.
        if !self.my_agents_async().await?.iter().any(|(n, _)| n == name) {
            return Err(Error::Refused(format!("{name} isn't one of your agents")));
        }
        self.check_share_async(vault, name).await?;
        self.grant_vault_async(vault, name, policy.role(), expires, Some(policy), true, false, None).await
    }

    /// See `audit`.
    pub async fn audit_async(&self, id: &Hex) -> Result<Vec<AuditEntry>> {
        self.call_async("GET", &format!("/v1/vaults/{id}/audit"), NONE).await
    }

    /// An agent's word, in vault `vault`'s log, for what Plaintext's `tool` (one of `AUDIT_TOOLS`) did with `items`
    /// there, which the server can't tell from a pull. Only for an agent (a person's reads aren't logged).
    pub async fn report_use_async(&self, vault: &Hex, tool: &str, items: &[Hex]) -> Result<()> {
        if self.keyring.owner.is_none() {
            return Ok(());
        }
        let items: Vec<Hex> = items.iter().take(AUDIT_IDS).copied().collect();
        self.call_async("POST", &format!("/v1/vaults/{vault}/audit"), Some(&AuditUse { tool: tool.into(), items })).await
    }

    /// One page of agent `name`'s activity in the vaults we own, newest first, from before `before` (an event's
    /// `seq`), and whether more is older.
    pub async fn agent_activity_async(&self, name: &str, before: Option<u64>, limit: u32) -> Result<(Vec<AgentEvent>, bool)> {
        let mut path = format!("/v1/agents/{name}/activity?limit={limit}");
        if let Some(b) = before {
            path += &format!("&before={b}");
        }
        let page: ActivityPage = self.call_async("GET", &path, NONE).await?;
        let events = page
            .entries
            .into_iter()
            .map(|e| {
                let line = self.describe_line(&e.vault, name, &e.action, &e.items, &e.deleted);
                let vault = self.vault_title(&e.vault);
                AgentEvent { seq: e.seq, ts: e.ts, vault_missing: vault.is_none(), vault_name: vault.unwrap_or_else(|| l10n::NO_VAULT.into()), action: line.predicate(), line }
            })
            .collect();
        Ok((events, page.more))
    }

    /// Delete agent `name`'s activity in the vaults we own; each such vault's log says it was cleared.
    pub async fn clear_agent_activity_async(&self, name: &str) -> Result<()> {
        if !self.my_agents_async().await?.iter().any(|(n, _)| n == name) {
            return Err(Error::Refused(format!("{name} isn't one of your agents")));
        }
        self.call_async("DELETE", &format!("/v1/agents/{name}/activity"), NONE).await
    }

    /// An audit entry in the apps' words (`activity`), with the titles of the items it names where this device has
    /// them: "saved “GitHub” and “AWS”", "used “Deploy token” with run_with_secrets (MCP)". English: `describe_line`
    /// says it in another language.
    pub fn describe(&self, vault: &Hex, action: &str, items: &[Hex], deleted: &[Hex]) -> String {
        self.describe_line(vault, "", action, items, deleted).predicate()
    }

    /// `describe`'s line with `who` (the entry's username) first, for `Line::say`.
    pub fn describe_line(&self, vault: &Hex, who: &str, action: &str, items: &[Hex], deleted: &[Hex]) -> l10n::Line {
        l10n::describe(self.vaults.get(vault).or_else(|| self.child_vaults.get(vault)), who, action, items, deleted)
    }

    /// See `disable_user`.
    pub async fn disable_user_async(&self, username: &str) -> Result<()> {
        self.call_async("POST", &format!("/v1/users/{username}/disable"), NONE).await
    }

    /// See `enable_user`.
    pub async fn enable_user_async(&self, username: &str) -> Result<()> {
        self.call_async("POST", &format!("/v1/users/{username}/enable"), NONE).await
    }

    /// See `delete_user`.
    pub async fn delete_user_async(&self, username: &str, d: &Derived) -> Result<()> {
        let req = plaintext_core::delete_user(d, username, now_ms(), &self.t.login_host());
        match self.call_async("DELETE", &format!("/v1/users/{username}"), Some(&req)).await {
            Err(Error::Server(409, m)) if m.contains("others use a vault") => {
                Err(Error::Refused("others use a vault that only this person owns, or that none of the others has room for, so nothing was deleted: enable the account and ask them to hand it over first".into()))
            }
            // A server from before this.
            Err(Error::Server(405, _)) => Err(Error::Refused("this server can't delete other people's accounts yet: update it first".into())),
            r => r,
        }
    }

    // ---------- Sharing one item ----------

    /// See `send`.
    pub async fn send_async(&mut self, to: &str, content: &Content, expires: Option<u64>) -> Result<()> {
        // Not verified: the pin may be an older app's, taken from a roster anyone could write, so it must still be
        // what the directory says (`KeyChanged` if not) before anything is sealed to it.
        if !self.is_verified(to) {
            self.pin_user_async(to).await?;
        }
        let msg = plaintext_core::send(&self.me(), &self.keyring, to, content, expires)?;
        self.call_async("POST", "/v1/messages", Some(&msg)).await
    }

    /// Send an item to someone's inbox (exact username), sealed to their key,
    /// without its attachments (their keys alone wouldn't open them) or earlier versions.
    pub async fn send_item_async(&mut self, vault: &Hex, id: &Hex, to: &str, expires: Option<u64>) -> Result<()> {
        let mut it = self.vaults.get(vault).and_then(|v| v.get(id)).cloned().ok_or(Error::NotFound("that item".into()))?;
        it.files.clear();
        it.history.clear();
        self.send_async(&to.trim().to_lowercase(), &Content::Item(Box::new(it)), expires).await
    }

    /// See `inbox`.
    pub async fn inbox_async(&mut self) -> Result<Vec<(String, Received)>> {
        let list: Vec<Signed> = self.call_async("GET", "/v1/messages", NONE).await?;
        let mut out = Vec::new();
        for s in list {
            if !self.keyring.contacts.contains_key(&s.signer) && s.signer != self.username() {
                let _ = self.pin_user_async(&s.signer).await;
            }
            out.push((s.signer.clone(), plaintext_core::receive(&self.keyring, &s, now())));
        }
        Ok(out)
    }

    /// The Inbox as the apps show it, newest first: who sent each message, whether
    /// they're verified, and whether it's from one of your own agents: its identity
    /// says so, is signed by its own key, and has the keys you pinned and verified
    /// when you made it, so a server can't dress a person up as your agent.
    pub async fn inbox_entries_async(&mut self) -> Result<Vec<InboxEntry>> {
        let messages = self.inbox_async().await?;
        let me = self.username().to_string();
        // Only someone verified can count as your agent: the directory is asked only then.
        let asks = messages.iter().any(|(from, _)| self.is_verified(from));
        // Without the directory (it failed), none counts as your agent; the messages still show.
        let agents: Vec<String> = if !asks {
            Vec::new()
        } else {
            self.users_async()
                .await
                .unwrap_or_default()
                .into_iter()
                .filter_map(|u| plaintext_core::identity::check_identity(&u.identity).ok())
                .filter(|i| i.kind == plaintext_core::api::Kind::Agent && i.owner.as_deref() == Some(&me))
                .filter(|i| self.keyring.contacts.get(&i.username).is_some_and(|c| c.sign_pk == i.sign_pk && c.enc_pk == i.enc_pk && c.kem_pk == i.kem_pk))
                .map(|i| i.username)
                .collect()
        };
        let mut out: Vec<InboxEntry> = messages
            .into_iter()
            .map(|(from, r)| {
                let verified = self.is_verified(&from);
                let from_agent_of_mine = verified && agents.contains(&from);
                match r {
                    Ok((m, c)) => InboxEntry { id: Some(m.id), from, verified, from_agent_of_mine, content: Ok(c), expires: m.expires },
                    Err(e) => InboxEntry { id: None, from, verified, from_agent_of_mine, content: Err(e.to_string()), expires: None },
                }
            })
            .collect();
        out.reverse();
        Ok(out)
    }

    /// Save a shared item from the inbox into a vault (the default one when
    /// `None`) as a new item, then remove the message. Gives the new item's id.
    pub async fn save_message_async(&mut self, message: &Hex, into: Option<Hex>) -> Result<Hex> {
        let mut item = self
            .inbox_async()
            .await?
            .into_iter()
            .find_map(|(_, r)| match r {
                Ok((m, Content::Item(i))) if m.id == *message => Some(*i),
                _ => None,
            })
            .ok_or(Error::NotFound("that message".into()))?;
        let vid = match into {
            Some(v) => v,
            None => self.default_vault()?,
        };
        let iid = plaintext_core::new_item_id();
        (item.created, item.updated) = (now_ms(), now_ms());
        // An older app sends the whole item, from Recently Deleted too.
        item.untrash();
        self.put_new_async(&vid, iid, item).await?;
        // Saved either way: a message left behind can still be dismissed.
        let _ = self.delete_message_async(message).await;
        Ok(iid)
    }

    /// See `delete_message`.
    pub async fn delete_message_async(&self, id: &Hex) -> Result<()> {
        self.call_async("DELETE", &format!("/v1/messages/{id}"), NONE).await
    }

    /// See `create_link`.
    pub async fn create_link_async(&self, page: &str, server: &str, item: &Item, expires: u64, max_views: Option<u32>) -> Result<String> {
        let (mut link, fragment) = plaintext_core::create_link(item, expires, max_views);
        let url = format!("{}#{}/{}/{}", page.split('#').next().unwrap_or_default(), server.trim_end_matches('/'), link.id, fragment);
        link.note = LinkNote::new(item, &url).seal(&self.account, &link.id);
        self.call_async::<()>("POST", "/v1/links", Some(&link)).await?;
        Ok(url)
    }

    /// See `links`.
    pub async fn links_async(&self) -> Result<Vec<SharedLink>> {
        let list: Vec<LinkInfo> = match self.call_async("GET", "/v1/links", NONE).await {
            Err(Error::Server(404 | 405, _)) => return Err(Error::Refused("This server can't list share links yet: its operator needs to update it.".into())),
            r => r?,
        };
        // A link lasts 30 days at most, so nothing a server says makes a date no calendar has.
        let last = now() + 366 * 86400;
        let known = |l: &LinkInfo| LinkNote::open(&self.account, &l.id, &l.note.as_ref()?.0).ok();
        Ok(list.into_iter().map(|l| SharedLink { note: known(&l), id: l.id, created: l.created, expires: l.expires.min(last), views_left: l.views_left }).collect())
    }

    /// See `delete_link`.
    pub async fn delete_link_async(&self, id: &Hex) -> Result<()> {
        self.call_async("DELETE", &format!("/v1/links/{id}"), NONE).await
    }

    /// A link to an item that anyone can open until it expires (`expires_in`
    /// seconds, at most 30 days), for one view only if `one_view`. It carries no
    /// attachments, earlier versions or old passwords, and with `parts` only
    /// those (`Item::share_parts`). `page`: the link page (empty: `LINK_PAGE`).
    #[allow(clippy::too_many_arguments)]
    pub async fn link_item_async(&self, page: &str, server: &str, vault: &Hex, id: &Hex, parts: Option<&[String]>, expires_in: u64, one_view: bool) -> Result<String> {
        let it = self.vaults.get(vault).and_then(|v| v.get(id)).ok_or(Error::NotFound("that item".into()))?;
        let it = match parts {
            Some(p) => it.shareable_parts(p).ok_or(Error::Refused("this item changed since you picked its fields, so pick them again".into()))?,
            None => it.shareable(),
        };
        let page = if page.trim().is_empty() { LINK_PAGE } else { page.trim() };
        self.create_link_async(page, server, &it, now() + expires_in.min(30 * 86400), one_view.then_some(1)).await
    }

    /// This account's agents, as the directory lists them: `(name, disabled)`.
    async fn my_agents_async(&self) -> Result<Vec<(String, bool)>> {
        Ok(self.users_async().await?.iter().filter_map(|u| self.my_agent(u)).collect())
    }

    /// `(name, disabled)` when this directory entry is one of this account's agents: signed by its own key and the
    /// keys pinned and verified when it was made, so a server can't pass anyone else off as ours.
    fn my_agent(&self, u: &UserInfo) -> Option<(String, bool)> {
        let i = plaintext_core::identity::check_identity(&u.identity).ok()?;
        let ok = i.kind == Kind::Agent
            && i.owner.as_deref() == Some(self.username())
            && self.keyring.contacts.get(&i.username).is_some_and(|c| c.verified && c.sign_pk == i.sign_pk && c.enc_pk == i.enc_pk && c.kem_pk == i.kem_pk);
        ok.then_some((i.username, u.disabled))
    }

    /// Turn off one of this account's own agents for good: its key stops working
    /// everywhere. Anyone else is refused here, even for an admin, who could
    /// disable them on the server (`disable_user`).
    pub async fn disable_agent_async(&self, name: &str) -> Result<()> {
        if !self.my_agents_async().await?.iter().any(|(n, _)| n == name) {
            return Err(Error::Refused(format!("{name} isn't one of your agents")));
        }
        self.disable_user_async(name).await
    }

    /// This account's agents, each with its access to the vaults this device
    /// has and its newest activity in the vaults we own (`agent_activity`).
    /// That's best effort: activity the server won't give (an older server, say)
    /// never hides the list and its off switches.
    pub async fn agents_async(&self) -> Result<Vec<AgentInfo>> {
        let mine = self.my_agents_async().await?;
        let names: Vec<String> = mine.iter().map(|(n, _)| n.clone()).collect();
        let children = self.children_of_async(&names).await?;
        let mut pages = std::collections::HashMap::new();
        for (name, disabled) in &mine {
            // A removed agent (off, in none of our vaults) isn't listed: no request for it.
            if *disabled && !self.vaults.values().any(|v| v.roster.iter().flat_map(|r| &r.members).any(|m| m.username == *name)) {
                continue;
            }
            match self.agent_activity_async(name, None, ACTIVITY_PAGE).await {
                Ok(p) => {
                    pages.insert(name.clone(), p);
                }
                // The session ended: said, as everywhere.
                Err(e @ Error::Server(401, _)) => return Err(e),
                Err(_) => {}
            }
        }
        Ok(mine
            .into_iter()
            .map(|(name, disabled)| AgentInfo {
                access: self
                    .vaults
                    .iter()
                    .filter_map(|(id, v)| {
                        let m = v.roster.as_ref()?.members.iter().find(|m| m.username == name)?;
                        // As the agent's own client reads it (`Session::policy`).
                        let mut policy = m.policy.clone().unwrap_or_default();
                        if m.role == Role::Reader {
                            policy.changes = Changes::None;
                        }
                        if self.keyring.organizers.contains(&name) {
                            policy.contents = Contents::Names;
                        }
                        Some(AgentAccess { vault: *id, vault_name: v.meta.name.clone(), role: m.role, expires: m.expires, policy })
                    })
                    .collect(),
                last_active: pages.get(&name).and_then(|(a, _)| a.first()).map(|e| e.ts),
                more_activity: pages.get(&name).is_some_and(|(_, more)| *more),
                activity: pages.remove(&name).map(|(a, _)| a).unwrap_or_default(),
                organizer: self.keyring.organizers.contains(&name),
                children: children.iter().filter(|c| c.parent == name).cloned().collect(),
                name,
                disabled,
            })
            .collect())
    }

    // ---------- Child agents (DESIGN "Agents") ----------

    /// Child vault `id` into `vaults`, where pull and push work, until `take_back`.
    fn lend(&mut self, id: &Hex) {
        if let Some(v) = self.child_vaults.remove(id) {
            self.vaults.insert(*id, v);
        }
    }

    fn take_back(&mut self, id: &Hex) {
        if let Some(v) = self.vaults.remove(id) {
            self.child_vaults.insert(*id, v);
        }
    }

    /// `push_async` for a child vault.
    async fn push_child_async(&mut self, id: &Hex) -> Result<()> {
        self.lend(id);
        let r = self.push_async(id).await;
        self.take_back(id);
        r
    }

    /// Vault `v`'s child agent, if it's a child vault `parent` made: roster v0 signed by `parent`, and exactly
    /// `parent` and `person` (its owner) as owners, and one reader named `PARENT.NAME`. Gives the reader's entry.
    fn child_of<'a>(v: &'a Vault, parent: &str, person: &str) -> Option<&'a Member> {
        let m = &v.roster.as_ref()?.members;
        let child = m.iter().find(|m| m.role == Role::Reader)?;
        let named = child.username.strip_prefix(parent).and_then(|n| n.strip_prefix('.')).is_some_and(|n| !n.is_empty() && !n.contains('.'));
        let owner = |n: &str| m.iter().any(|m| m.username == n && m.role == Role::Owner && m.expires.is_none());
        (v.creator == parent && m.len() == 3 && named && owner(parent) && owner(person)).then_some(child)
    }

    /// Whether `v` is a child vault of this account's by what its owners signed, not by where the server lists it:
    /// the roster `child_of` asks for, made by this agent or, for a person, by someone else with the person as the
    /// other owner, and the copies list its parent wrote. A vault the person made, or one with other members, never
    /// is, whatever a writer puts in its sealed name. For a person, its maker must be someone they verified (their
    /// own agents are, from the start): a stranger can make a vault shaped like one, with them as the other owner.
    fn is_child(&self, v: &Vault) -> bool {
        let agent = self.keyring.owner.is_some();
        let parent = if agent { self.username() } else { &v.creator };
        let made_by_ours = || agent || v.roster.as_ref().and_then(|r| r.members.iter().find(|m| m.username == *parent)).is_some_and(|m| self.member_verified(m));
        (agent || v.creator != self.username()) && !Self::copies(v).is_empty() && Self::child_of(v, parent, &self.person()).is_some() && made_by_ours()
    }

    /// A vault's name as an Inbox request about it says it: for a child agent's vault, which is named after the child
    /// and is never one of ours to show (DESIGN "Agents"), whose copies it holds. None for a vault not opened here.
    pub fn vault_title(&self, id: &Hex) -> Option<String> {
        if let Some(v) = self.vaults.get(id) {
            return Some(v.meta.name.clone());
        }
        let v = self.child_vaults.get(id).filter(|v| v.roster.is_some())?;
        Some(format!("the items {} gave it", v.creator))
    }

    /// Who owns this account's agents: us, or for an agent its owner.
    fn person(&self) -> String {
        self.keyring.owner.clone().unwrap_or_else(|| self.username().to_string())
    }

    /// A child vault's copies, as its parent recorded them when it made it (`VaultMeta`'s `copies`): each original
    /// with the id of its copy, which may be gone for now (DESIGN "Agents").
    pub(crate) fn copies(v: &Vault) -> Vec<(plaintext_core::item::CopyOf, Hex)> {
        #[derive(serde::Deserialize)]
        struct Rec {
            vault: Hex,
            item: Hex,
            copy: Hex,
        }
        let recs: Vec<Rec> = v.meta.extra.get("copies").and_then(|c| serde_json::from_value(c.clone()).ok()).unwrap_or_default();
        recs.into_iter().map(|r| (plaintext_core::item::CopyOf { vault: r.vault, item: r.item }, r.copy)).collect()
    }

    /// The child agents `parents` made, from the child vaults this device has (the server keeps only those of
    /// children still on), with each one's latest read.
    async fn children_of_async(&self, parents: &[String]) -> Result<Vec<ChildInfo>> {
        let mut out = vec![];
        let person = self.person();
        for (id, v) in &self.child_vaults {
            let Some((parent, child)) = parents.iter().find_map(|p| Some((p, Self::child_of(v, p, &person)?))) else { continue };
            let last_active = match self.audit_async(id).await {
                Ok(log) => log.iter().filter(|e| e.username == child.username).map(|e| e.ts).max(),
                Err(e @ Error::Server(401, _)) => return Err(e),
                Err(_) => None,
            };
            let mut items: Vec<String> = v.items().filter(|(_, it)| it.copy_of.is_some()).map(|(_, it)| it.title.clone()).collect();
            items.sort();
            out.push(ChildInfo {
                name: child.username.clone(),
                parent: parent.clone(),
                vault: *id,
                items,
                level: child.policy.as_ref().map_or(Contents::See, |p| p.contents),
                ask: child.policy.as_ref().is_some_and(|p| p.ask),
                expires: child.expires,
                last_active,
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// This agent's child agents.
    pub async fn children_async(&self) -> Result<Vec<ChildInfo>> {
        // The server keeps a session that waits, or was turned down, out of all of them (`create_child_async`), so none
        // can be told.
        if self.keyring.owner.is_some() && self.child_vaults.values().any(|v| v.roster.is_none()) {
            let who = self.keyring.approver().unwrap_or("your owner");
            return Err(Error::Refused(format!("some of your child agents' vaults didn't open in this session, most often because {who} hasn't let it into every vault where you ask first: run it again once they do")));
        }
        self.children_of_async(&[self.username().to_string()]).await
    }

    /// As an agent, make child agent `PARENT.NAME` that can read only `items` (vault, item id), as copies in a child
    /// vault of its own, at `level` (no more than ours where each item is), until `expires` (by default, and at
    /// most, our own earliest expiry in those vaults). Gives its username and `ptk_…` key, which goes no further
    /// than the caller says (DESIGN "Agents").
    pub async fn create_child_async(&mut self, name: &str, items: &[(Hex, Hex)], level: Contents, expires: Option<u64>) -> Result<(String, plaintext_core::crypto::AgentKey)> {
        let me = self.username().to_string();
        let owner = self.keyring.owner.clone().ok_or_else(|| Error::Refused("only an agent makes child agents (people make agents)".into()))?;
        let name = name.trim().to_lowercase();
        let name = name.strip_prefix(&format!("{me}.")).unwrap_or(&name).to_string();
        let full = format!("{me}.{name}");
        if name.contains('.') || !plaintext_core::identity::valid_username(&full) {
            return Err(Error::Refused(format!("{name} won't do as a name: letters, digits, dashes and underscores, up to 32 in all with {me}.")));
        }
        if items.is_empty() {
            return Err(Error::Refused("pick at least one item for the child agent".into()));
        }
        // The server makes a child and its vault only in a session let into every vault where we ask first (and a
        // vault we wait in isn't here to copy from); which ones count only it can tell (`POST /v1/agents`'s 423).
        let who = self.keyring.approver().unwrap_or("your owner").to_string();
        let waits = || Error::Refused(format!("{who} hasn't let this session into every vault where you ask first, which a child agent's vault needs: run it again once they do"));
        if items.iter().any(|(v, _)| self.waiting.contains(v)) {
            return Err(waits());
        }
        let mut until = expires;
        // Where we ask our owner first, so does the child, with each new session (DESIGN "Agents").
        let mut ask = false;
        let mut sources: Vec<Hex> = vec![];
        let mut copies = vec![];
        for (vid, iid) in items {
            // Never a child vault's copy: those aren't among `vaults`.
            let v = self.vaults.get(vid).ok_or(Error::NotFound("that vault".into()))?;
            let it = v.get(iid).filter(|it| !it.is_trashed()).ok_or(Error::NotFound("that item".into()))?;
            let p = self.policy(vid);
            ask |= p.ask;
            if p.contents < level || !p.covers(&it.tags) {
                return Err(Error::Refused(format!("you can't give {} at that level: a child agent never sees more than you do", it.title)));
            }
            if let Some(pe) = v.roster.as_ref().and_then(|r| r.members.iter().find(|m| m.username == me)).and_then(|m| m.expires) {
                match expires {
                    Some(e) if e > pe => return Err(Error::Refused(format!("a child agent's access can't last longer than yours to {}", v.meta.name))),
                    _ => until = Some(until.map_or(pe, |u| u.min(pe))),
                }
            }
            if !sources.contains(vid) {
                sources.push(*vid);
            }
            copies.push((plaintext_core::new_item_id(), it.child_copy(*vid, *iid, level)));
        }
        if !self.keyring.contacts.contains_key(&owner) {
            return Err(Error::Refused(format!("{owner}'s keys aren't pinned here")));
        }
        let key = match self.create_agent_async(&full, false).await {
            Err(Error::Server(423, _)) => return Err(waits()),
            r => r?.0,
        };
        let made = async {
            let child_policy = Policy { contents: level, changes: Changes::None, tags: vec![], ask, compare: false };
            let contact = |n: &str| self.keyring.contacts.get(n).cloned().ok_or(Error::NotFound(n.to_string()));
            let (o, c) = (contact(&owner)?, contact(&full)?);
            let mine = self.me();
            let mut parent = mine.member(Role::Owner);
            // The copies show us no more than the originals do.
            // Nor do they offer it changes: its refresh writes them, never its tools. An owner is never asked about:
            // the server lets us in only in a session let into the vaults they come from that ask first.
            parent.policy = Some(Policy { contents: level, changes: Changes::None, tags: vec![], ask: false, compare: false });
            let members = vec![
                parent,
                Member { username: owner.clone(), sign_pk: o.sign_pk, enc_pk: o.enc_pk, kem_pk: o.kem_pk, role: Role::Owner, expires: None, policy: None },
                Member { username: full.clone(), sign_pk: c.sign_pk, enc_pk: c.enc_pk, kem_pk: c.kem_pk, role: Role::Reader, expires: until, policy: Some(child_policy) },
            ];
            let (mut v, mut nv) = Vault::create_with(&mine, &full, members)?;
            nv.sources = sources;
            self.call_async::<()>("POST", "/v1/vaults", Some(&nv)).await?;
            // Which copy is of which original, kept with the vault so a copy taken away comes back with access.
            let mut meta = v.meta.clone();
            let recs: Vec<serde_json::Value> = copies
                .iter()
                .filter_map(|(id, c)| c.copy_of.map(|o| serde_json::json!({"vault": o.vault, "item": o.item, "copy": id})))
                .collect();
            meta.extra.insert("copies".into(), recs.into());
            v.set_meta(meta);
            // Written as refresh writes them: the parent's own entry there allows its tools no changes.
            for (cid, c) in copies {
                v.put(cid, c);
            }
            let id = v.id;
            self.child_vaults.insert(id, v);
            self.push_child_async(&id).await
        }
        .await;
        if let Err(e) = made {
            // A child with no vault (or part of one) is litter. Turning it off has the server delete its vault, even
            // one whose reply never came; failing that, the server turns off a child still without a vault in an hour.
            let _ = self.disable_user_async(&full).await;
            self.child_vaults.retain(|_, v| Self::child_of(v, &me, &owner).is_none_or(|c| c.username != full));
            return Err(e);
        }
        Ok((full, key))
    }

    /// Remove child agent `name` (`PARENT.NAME`) for good, as its parent or the person who owns its parent: its key
    /// stops working and the server deletes its vault with the copies (DESIGN "Agents").
    pub async fn remove_child_async(&mut self, name: &str) -> Result<()> {
        let parent = name.rsplit_once('.').map(|(p, _)| p.to_string()).unwrap_or_default();
        let person = self.person();
        // A child by its vault (dots are allowed in any username, so the name alone could be any agent's).
        let child = self.child_vaults.values().any(|v| Self::child_of(v, &parent, &person).is_some_and(|c| c.username == name))
            // The server lets an agent turn off only its own children, whose vaults it may not open while it waits for
            // its owner in a vault their copies come from.
            || (self.keyring.owner.is_some() && parent == self.username() && self.child_vaults.values().any(|v| v.roster.is_none()));
        let ours = parent == self.username() || self.my_agents_async().await?.iter().any(|(n, _)| *n == parent);
        if !ours || !child {
            return Err(Error::Refused(format!("{name} isn't a child agent of yours or of your agents")));
        }
        self.disable_user_async(name).await?;
        // One this session couldn't open may be its: the next sync brings back those still listed.
        self.child_vaults.retain(|_, v| v.roster.is_some() && Self::child_of(v, &parent, &person).is_none_or(|c| c.username != name));
        Ok(())
    }

    /// Bring child vaults' copies in line with their originals (DESIGN "Agents"), after a sync that listed `listed`
    /// and failed on `failed`. An agent refreshes the child vaults it made; a person those of their own agents.
    /// `parents_ask`: the server holds a waiting parent out of its child vaults (`AccountResponse::parents_ask`).
    async fn refresh_copies_async(&mut self, listed: &[Hex], failed: &[Hex], parents_ask: bool) -> Result<()> {
        let me = self.username().to_string();
        let agent = self.keyring.owner.is_some();
        let person = self.person();
        // An agent's own child vaults; a person's, those their agents made (checked below). The server keeps only
        // those of children still on.
        let owned = |v: &Vault| v.role(&me, now()) == Some(Role::Owner) && !Self::copies(v).is_empty();
        if !self.child_vaults.values().any(owned) {
            return Ok(());
        }
        // For a person, which agents are theirs (against the pins).
        let parents: Vec<String> = if agent { vec![me.clone()] } else { self.my_agents_async().await?.into_iter().map(|(n, _)| n).collect() };
        let mut changed = vec![];
        for (id, v) in &self.child_vaults {
            if failed.contains(id) || !owned(v) {
                continue;
            }
            let Some((parent, child)) = parents.iter().find_map(|p| Some((p.clone(), Self::child_of(v, p, &person)?.clone()))) else { continue };
            let level = child.policy.as_ref().map_or(Contents::See, |p| p.contents);
            let copies = Self::copies(v);
            // Only the listed copies: anything else (a merge's "(conflict)" item, say) would outlive its original.
            let mut edits: Vec<(Hex, Option<Item>)> = v.items().map(|(i, _)| *i).filter(|i| !copies.iter().any(|(_, c)| c == i)).map(|i| (i, None)).collect();
            for (src, cid) in copies {
                let want = match self.vaults.get(&src.vault) {
                    // Out of reach for now, or (for a person) a vault only the agent sees: left as it is.
                    _ if failed.contains(&src.vault) => continue,
                    None if !agent || listed.contains(&src.vault) => continue,
                    None => None,
                    Some(sv) => {
                        // The parent's access there as its own client reads it (`policy`).
                        let entry = sv.roster.as_ref().and_then(|r| r.members.iter().find(|m| m.username == parent)).filter(|m| m.expires.is_none_or(|e| now() < e));
                        let mut p = entry.map(|m| m.policy.clone().unwrap_or_default());
                        if let Some(p) = p.as_mut()
                            && (self.keyring.organizers.contains(&parent) || (agent && self.keyring.organizer))
                        {
                            p.contents = Contents::Names;
                        }
                        let want = sv
                            .get(&src.item)
                            .filter(|it| !it.is_trashed() && p.as_ref().is_some_and(|p| p.contents >= level && p.covers(&it.tags)))
                            .map(|it| it.child_copy(src.vault, src.item, level));
                        // Where the parent asks first, a child that doesn't (made before children took that over)
                        // gets a copy up to date only from the parent's own sync, in a session let in: the person's
                        // would hand the child the new value unasked. So does any child on a server that lets a
                        // waiting parent read its child vaults (from before `parents_ask`). Taking one away, or values
                        // from one (a lower level), still goes. A child that asks waits as the parent does, which the
                        // server makes wait in its child vaults too until it's let into every vault where it asks
                        // whose roster we signed (`asks_owner`): the others hold it out of nothing, so neither of them.
                        let only_less = v.get(&cid).map(|h| h.child_copy(src.vault, src.item, level)) == want;
                        let child_waits = parents_ask && child.policy.as_ref().is_some_and(|p| p.ask) && (sv.creator == person || sv.owner_signed());
                        if !agent && want.is_some() && !only_less && p.as_ref().is_some_and(|p| p.ask) && !child_waits {
                            continue;
                        }
                        want
                    }
                };
                // A copy taken away comes back once the parent may give it again.
                match (want, v.get(&cid)) {
                    (Some(c), Some(have)) if c == *have => {}
                    (None, None) => {}
                    (want, _) => edits.push((cid, want)),
                }
            }
            if !edits.is_empty() {
                changed.push((*id, edits));
            }
        }
        // One that fails doesn't hold up the others; one another device of ours refreshed meanwhile (409) is
        // simply done next time.
        let mut first = Ok(());
        for (id, edits) in changed {
            let v = self.child_vaults.get_mut(&id).expect("listed above");
            for (cid, c) in edits {
                match c {
                    Some(c) => v.put(cid, c),
                    None => v.delete(cid),
                }
            }
            match self.push_child_async(&id).await {
                Err(Error::Server(409, _)) | Ok(()) => {}
                Err(e) if first.is_ok() => first = Err(e),
                Err(_) => {}
            }
        }
        first
    }
}

/// An agent's access to one vault (`Session::agents`).
#[derive(Serialize, Clone, Debug)]
pub struct AgentAccess {
    pub vault: Hex,
    pub vault_name: String,
    pub role: Role,
    /// Unix seconds.
    pub expires: Option<u64>,
    /// What it may do there, as its own client reads it.
    pub policy: Policy,
}

/// Agent events `agents` reads at first; `agent_activity` pages through the rest.
pub const ACTIVITY_PAGE: u32 = 20;

/// Something an agent did in a vault you own, newest first (`AgentInfo::activity`).
#[derive(Serialize, Clone, Debug)]
pub struct AgentEvent {
    /// Orders events across vaults: `agent_activity`'s `before`.
    pub seq: u64,
    pub ts: u64,
    pub vault_name: String,
    /// In the apps' words (`activity`).
    pub action: String,
    /// `action` with the agent's name first, to say in another language (`Line::say`).
    #[serde(skip)]
    pub line: l10n::Line,
    /// `vault_name` is `l10n::NO_VAULT`: this device doesn't have the vault.
    #[serde(skip)]
    pub vault_missing: bool,
}

/// One of this account's agents (`Session::agents`).
#[derive(Serialize, Clone, Debug)]
pub struct AgentInfo {
    pub name: String,
    pub disabled: bool,
    pub access: Vec<AgentAccess>,
    /// The latest audit entry by the agent in a vault you own (Unix seconds).
    pub last_active: Option<u64>,
    /// Its latest `ACTIVITY_PAGE` audit entries in vaults you own; `more_activity`: older ones wait (`agent_activity`).
    pub activity: Vec<AgentEvent>,
    pub more_activity: bool,
    /// An organizer: it edits, moves and deletes, and never sees contents (DESIGN "Agents").
    pub organizer: bool,
    /// The child agents it made (DESIGN "Agents").
    pub children: Vec<ChildInfo>,
}

/// A child agent (DESIGN "Agents"): `Session::children`, `AgentInfo::children`.
#[derive(Serialize, Clone, Debug)]
pub struct ChildInfo {
    /// `PARENT.NAME`.
    pub name: String,
    pub parent: String,
    /// Its child vault.
    pub vault: Hex,
    /// The titles of its copies.
    pub items: Vec<String>,
    pub level: Contents,
    /// Each new session of it waits for the person to let it in, since a vault its copies come from asks the parent
    /// first (DESIGN "Agents").
    pub ask: bool,
    /// Unix seconds.
    pub expires: Option<u64>,
    /// Its latest read (Unix seconds), from its vault's audit log.
    pub last_active: Option<u64>,
}

/// An audit entry's action in the apps' words ("saved 2 items"), to follow the username.
pub fn activity(action: &str) -> String {
    l10n::describe(None, "", action, &[], &[]).predicate()
}

impl<T: Transport> Session<T> {
    /// Create an account. The first user of a server becomes its admin and needs
    /// no invite. Show the Secret Key to the user once, then, with an invite,
    /// call `trust_inviter`.
    ///
    /// The outer error means no account was made. Once it exists the Secret Key
    /// always comes back, even if signing in right after fails (the inner error).
    pub fn signup(t: T, username: &str, password: &str, invite: Option<&str>, device: &str) -> Result<(SecretKey, Result<Self>)> {
        block_on(Self::signup_async(t, username, password, invite, device))
    }

    /// The invite code names who sent it and their fingerprint: pin and verify
    /// them if the server's directory agrees. If it doesn't, nothing is pinned and
    /// this fails with `KeyChanged`: someone may be in the middle. Setup codes
    /// name nobody and are ignored.
    pub fn trust_inviter(&mut self, invite: &str) -> Result<()> {
        block_on(self.trust_inviter_async(invite))
    }

    /// Confirm `username`'s keys against a fingerprint obtained out of band (read
    /// aloud, scanned from their screen, carried in an invite). On a match they're
    /// pinned and verified, replacing an earlier pin if the server had substituted
    /// one; otherwise nothing changes and this fails with `KeyChanged`. Returns
    /// true if an earlier, different pin was replaced.
    pub fn verify_fingerprint(&mut self, username: &str, fingerprint: &str) -> Result<bool> {
        block_on(self.verify_fingerprint_async(username, fingerprint))
    }

    /// Sign in with keys derived from (password, Secret Key) or an agent key.
    pub fn login(t: T, d: &Derived, device: &str) -> Result<Self> {
        block_on(Self::login_async(t, d, device))
    }

    pub fn sign_in(t: T, d: &Derived, device: &str, trust: Option<&str>) -> Result<SignIn<T>> {
        block_on(Self::sign_in_async(t, d, device, trust))
    }

    /// See `signin_keys_async`.
    pub fn signin_keys(&self) -> Result<SigninKeys> {
        block_on(self.signin_keys_async())
    }

    /// See `change_signin_keys_async`.
    pub fn change_signin_keys(&self, d: &Derived, ts: u64, action: &SigninKeyAction) -> Result<RecoveryCodes> {
        block_on(self.change_signin_keys_async(d, ts, action))
    }

    /// Pick up a stored session (token + Account Key, e.g. from the OS keychain)
    /// without re-entering the password.
    pub fn resume(t: T, token: String, account: Account) -> Result<Self> {
        block_on(Self::resume_async(t, token, account))
    }

    /// Open a stored session with no network: the token and Account Key from the
    /// keychain plus this device's own sealed copies in `dir` (see `save_local`).
    /// Items can be read and edited; `sync` sends the edits once the server is back.
    pub fn offline(t: T, token: String, account: Account, dir: &Path) -> Result<Self> {
        let blob = std::fs::read(dir.join("keyring.bin")).map_err(|_| Error::NotFound("this device's saved copy".into()))?;
        let keyring = Keyring::open(&account, &blob)?;
        let mut s = Session { t, token, account, keyring, keyring_counter: None, keyring_dirty: false, pinned: BTreeSet::new(), admin: false, plan: None, checkout: None, billed: None, manage: None, play: vec![], apple: vec![], lapsed: false, notice: None, team_invites: Vec::new(), vaults: BTreeMap::new(), hidden: BTreeMap::new(), child_vaults: BTreeMap::new(), gone: BTreeMap::new(), keep: BTreeMap::new(), problems: Vec::new(), unsendable: Vec::new(), waiting: Vec::new(), stage_past: STAGE_PAST, quota: true, limited: true, files_listed: BTreeMap::new(), clock_offset: None, keyring_junk: false, fetched: None, keeps_nothing: false, named: None };
        s.load_vaults(dir);
        Ok(s)
    }

    /// Load what this device saved in `dir`: its keyring copy (merged in, so pins
    /// it holds survive a server serving an older keyring) and every vault
    /// snapshot, which carries the rollback guard. Call after signing in.
    pub fn load_local(&mut self, dir: &Path) -> Result<()> {
        self.load_vaults(dir);
        match std::fs::read(dir.join("keyring.bin")) {
            Ok(blob) => self.merge_local_keyring(&blob),
            Err(_) => Ok(()),
        }
    }

    fn load_vaults(&mut self, dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for f in entries.flatten() {
            let Some(name) = f.file_name().to_str().and_then(|n| n.strip_suffix(".bin")).map(str::to_owned) else { continue };
            let (name, hidden) = name.strip_suffix(".hidden").map_or((name.as_str(), false), |n| (n, true));
            // Older builds skip these: `{id}.child` doesn't parse as an id.
            let (name, child) = name.strip_suffix(".child").map_or((name, false), |n| (n, true));
            let Ok(id) = name.parse::<Hex>() else { continue };
            if let Ok(blob) = std::fs::read(f.path())
                && let Ok(v) = Vault::restore(&self.account, id, &blob)
            {
                if child { &mut self.child_vaults } else if hidden { &mut self.hidden } else { &mut self.vaults }.insert(id, v);
            }
        }
        // A child vault left among the others (a save made while one was borrowed) stays apart.
        self.vaults.retain(|id, _| !self.child_vaults.contains_key(id));
    }

    /// Save this device's state to `dir`, sealed with the Account Key: every vault
    /// snapshot (hidden ones too, so they can't come back older, kept apart so
    /// they stay hidden when opened offline) and the keyring.
    pub fn save_local(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let write = |name: String, data: Vec<u8>| -> std::io::Result<()> {
            let tmp = dir.join(format!("{name}.tmp"));
            std::fs::write(&tmp, data)?;
            std::fs::rename(tmp, dir.join(format!("{name}.bin")))
        };
        // A child vault that's gone (its child removed) leaves no copies here.
        for f in std::fs::read_dir(dir)?.flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            if name.strip_suffix(".child.bin").and_then(|n| n.parse::<Hex>().ok()).is_some_and(|id| !self.child_vaults.contains_key(&id)) {
                let _ = std::fs::remove_file(f.path());
            }
        }
        for (kind, list) in [("", &self.vaults), (".hidden", &self.hidden), (".child", &self.child_vaults)] {
            for (id, v) in list {
                write(format!("{id}{kind}"), v.snapshot(&self.account))?;
                for other in ["", ".hidden", ".child"].into_iter().filter(|o| *o != kind) {
                    let _ = std::fs::remove_file(dir.join(format!("{id}{other}.bin")));
                }
            }
        }
        write("keyring".into(), self.keyring_snapshot())
    }

    pub fn call<R: DeserializeOwned>(&self, method: &str, path: &str, body: Option<&impl Serialize>) -> Result<R> {
        call(&self.t, method, path, Some(&self.token), body)
    }

    /// Pull every vault, verify, merge, push local changes, and sync the keyring.
    pub fn sync(&mut self) -> Result<()> {
        block_on(self.sync_async())
    }

    /// See `sync_opened_async`.
    pub fn sync_opened(&mut self) -> Result<()> {
        block_on(self.sync_opened_async())
    }

    /// See `sync_until_async`.
    pub fn sync_until(&mut self, stop: impl Fn() -> bool) -> Result<bool> {
        block_on(self.sync_until_async(stop))
    }

    /// Pull, then push pending changes.
    pub fn sync_vault(&mut self, id: &Hex) -> Result<()> {
        block_on(self.sync_vault_async(id))
    }

    /// Pull a vault and refuse if we may only read it (`check_async`).
    pub fn writable(&mut self, id: &Hex) -> Result<()> {
        block_on(self.writable_async(id))
    }

    /// See `restore_version_async`.
    pub fn restore_version(&mut self, vault: &Hex, id: Hex, index: usize) -> Result<()> {
        block_on(self.restore_version_async(vault, id, index))
    }

    /// See `set_dismissed_async`.
    pub fn set_dismissed(&mut self, vault: &Hex, ids: &[Hex], finding: plaintext_core::tools::Finding, dismissed: bool, sites: &plaintext_core::findings::SiteBreaches) -> Result<()> {
        block_on(self.set_dismissed_async(vault, ids, finding, dismissed, sites))
    }

    /// See `remove_passkey_async`.
    pub fn remove_passkey(&mut self, vault: &Hex, id: Hex, credential_id: &[u8]) -> Result<()> {
        block_on(self.remove_passkey_async(vault, id, credential_id))
    }

    /// See `put_new_async`.
    pub fn put_new(&mut self, vault: &Hex, id: Hex, it: Item) -> Result<()> {
        block_on(self.put_new_async(vault, id, it))
    }

    /// See `delete_original_async`.
    pub fn delete_original(&mut self, vault: &Hex, id: Hex) -> Result<()> {
        block_on(self.delete_original_async(vault, id))
    }

    /// See `put_new_many_async`.
    pub fn put_new_many(&mut self, vault: &Hex, items: Vec<(Hex, Item)>) -> (Result<()>, Vec<Hex>) {
        block_on(self.put_new_many_async(vault, items))
    }

    /// See `delete_originals_async`.
    pub fn delete_originals(&mut self, vault: &Hex, items: &[(Hex, String)]) -> (Result<()>, Vec<Hex>) {
        block_on(self.delete_originals_async(vault, items))
    }

    /// Pull, verify and merge a vault, without pushing.
    pub fn pull(&mut self, id: &Hex) -> Result<()> {
        block_on(self.pull_async(id))
    }

    /// Drop this device's unsent changes to a vault (`discard_changes_async`).
    pub fn discard_changes(&mut self, id: &Hex) -> Result<usize> {
        block_on(self.discard_changes_async(id))
    }

    /// Drop them only if the server still says they can't be sent (`discard_unsendable_async`).
    pub fn discard_unsendable(&mut self, id: &Hex) -> Result<usize> {
        block_on(self.discard_unsendable_async(id))
    }

    /// Fold in this device's own copy of the keyring (saved after the last run):
    /// pins it holds can't be erased by a server serving an older keyring.
    pub fn merge_local_keyring(&mut self, local_blob: &[u8]) -> Result<()> {
        block_on(self.merge_local_keyring_async(local_blob))
    }

    /// Upload the keyring if pins changed. On a conflict, merge with the server's
    /// copy: pins are only ever added, and a pin this device made wins.
    pub fn save_keyring(&mut self) -> Result<()> {
        block_on(self.save_keyring_async())
    }

    // ---------- Users ----------

    /// Everyone on the server for admins and on invite-only servers; on open
    /// (hosted) servers, only the people who joined with your invites.
    pub fn users(&self) -> Result<Vec<UserInfo>> {
        block_on(self.users_async())
    }

    /// Look a user up in the server directory and pin their keys (trust on first
    /// use; compare fingerprints to verify). Fails if they differ from a pin.
    pub fn pin_user(&mut self, username: &str) -> Result<Identity> {
        block_on(self.pin_user_async(username))
    }

    pub fn mark_verified(&mut self, username: &str) -> Result<()> {
        block_on(self.mark_verified_async(username))
    }

    /// An invite code for a new user (admins; anyone on open servers). Send it to them yourself.
    pub fn invite(&mut self) -> Result<String> {
        block_on(self.invite_async())
    }

    /// See `invite_code_async`.
    pub fn invite_code(&mut self, team: bool, vaults: &[(Hex, Role)]) -> Result<String> {
        block_on(self.invite_code_async(team, vaults))
    }

    /// See `take_back_invite_async`.
    pub fn take_back_invite(&mut self, id: &Hex) -> Result<()> {
        block_on(self.take_back_invite_async(id))
    }

    /// See `people_page_async`.
    pub fn people_page(&self) -> Result<PeoplePage> {
        block_on(self.people_page_async())
    }

    /// See `add_person_async`.
    pub fn add_person(&mut self, username: &str, team: bool, seats: Option<u32>, vaults: &[(Hex, Role)]) -> Result<()> {
        block_on(self.add_person_async(username, team, seats, vaults))
    }

    /// See `add_by_link_async`.
    pub fn add_by_link(&mut self, team: bool, seats: Option<u32>, vaults: &[(Hex, Role)]) -> Result<String> {
        block_on(self.add_by_link_async(team, seats, vaults))
    }

    /// See `team_async`.
    pub fn team(&self) -> Result<TeamView> {
        block_on(self.team_async())
    }

    pub fn create_team(&self, name: &str, seats: u32) -> Result<TeamView> {
        block_on(self.create_team_async(name, seats))
    }

    pub fn delete_team(&self) -> Result<()> {
        block_on(self.delete_team_async())
    }

    pub fn team_invite(&self, username: &str) -> Result<()> {
        block_on(self.team_invite_async(username))
    }

    pub fn team_uninvite(&mut self, username: &str) -> Result<()> {
        block_on(self.team_uninvite_async(username))
    }

    pub fn join_team(&mut self, team: &Hex) -> Result<()> {
        block_on(self.join_team_async(team))
    }

    pub fn decline_team(&mut self, team: &Hex) -> Result<()> {
        block_on(self.decline_team_async(team))
    }

    pub fn remove_team_member(&mut self, username: &str) -> Result<()> {
        block_on(self.remove_team_member_async(username))
    }

    pub fn leave_team(&mut self) -> Result<()> {
        block_on(self.leave_team_async())
    }

    pub fn set_team_seats(&self, seats: u32) -> Result<()> {
        block_on(self.set_team_seats_async(seats))
    }

    pub fn set_team_owner(&self, username: &str) -> Result<()> {
        block_on(self.set_team_owner_async(username))
    }

    pub fn disable_user(&self, username: &str) -> Result<()> {
        block_on(self.disable_user_async(username))
    }

    /// Turn a disabled account back on (admins). Their agents stay off, and what disabling ended stays ended.
    pub fn enable_user(&self, username: &str) -> Result<()> {
        block_on(self.enable_user_async(username))
    }

    /// Delete a disabled account for good (admins), its agents and the vaults nobody else uses with it. `d`: the
    /// admin's own password. Refused rather than taking a vault from people who still use it.
    pub fn delete_user(&self, username: &str, d: &Derived) -> Result<()> {
        block_on(self.delete_user_async(username, d))
    }

    /// See `people_async`.
    pub fn people(&self) -> Result<Vec<Person>> {
        block_on(self.people_async())
    }

    /// See `people_to_add_async`.
    pub fn people_to_add(&self, id: &Hex) -> Result<Vec<Person>> {
        block_on(self.people_to_add_async(id))
    }

    /// See `person_fingerprint_async`.
    pub fn person_fingerprint(&mut self, username: &str) -> Result<String> {
        block_on(self.person_fingerprint_async(username))
    }

    /// See `verify_scanned_async`.
    pub fn verify_scanned(&mut self, code: &str) -> Result<String> {
        block_on(self.verify_scanned_async(code))
    }

    /// Make an agent and pin it. Once the server has it, its key comes back even
    /// when uploading the keyring fails: that error comes with it, and the pin
    /// goes out with the next keyring save (a sync makes one). The pin is kept
    /// only once the server has the agent: a refused name may be a user's we
    /// haven't pinned, who mustn't end up verified with keys nobody holds.
    pub fn create_agent(&mut self, name: &str) -> Result<(plaintext_core::crypto::AgentKey, Result<()>)> {
        block_on(self.create_agent_async(name, false))
    }

    /// See `create_agent_async`.
    pub fn create_organizer(&mut self, name: &str) -> Result<(plaintext_core::crypto::AgentKey, Result<()>)> {
        block_on(self.create_agent_async(name, true))
    }

    /// See `new_agent_async`.
    pub fn new_agent(&mut self, name: &str, vault: &Hex, role: Role, organize: bool, expires: Option<u64>, words: impl Fn(Error) -> String) -> Result<(String, Option<String>)> {
        block_on(self.new_agent_async(name, vault, role, organize, expires, words))
    }

    /// See `new_agent_with_async`.
    pub fn new_agent_with(&mut self, name: &str, vaults: &[(Hex, Policy)], organize: bool, expires: Option<u64>, words: impl Fn(Error) -> String) -> Result<(String, Option<String>)> {
        block_on(self.new_agent_with_async(name, vaults, organize, expires, words))
    }

    /// See `set_agent_access_async`.
    pub fn set_agent_access(&mut self, vault: &Hex, name: &str, policy: Policy, expires: Option<u64>) -> Result<()> {
        block_on(self.set_agent_access_async(vault, name, policy, expires))
    }

    /// See `agents_async`.
    pub fn children(&self) -> Result<Vec<ChildInfo>> {
        block_on(self.children_async())
    }
    pub fn create_child(&mut self, name: &str, items: &[(Hex, Hex)], level: Contents, expires: Option<u64>) -> Result<(String, plaintext_core::crypto::AgentKey)> {
        block_on(self.create_child_async(name, items, level, expires))
    }
    pub fn remove_child(&mut self, name: &str) -> Result<()> {
        block_on(self.remove_child_async(name))
    }
    pub fn agents(&self) -> Result<Vec<AgentInfo>> {
        block_on(self.agents_async())
    }

    /// See `disable_agent_async`.
    pub fn disable_agent(&self, name: &str) -> Result<()> {
        block_on(self.disable_agent_async(name))
    }

    /// See `pairing_request_async`.
    pub fn pairing_request(&self, code: &str) -> Result<PairingRequest> {
        block_on(self.pairing_request_async(code))
    }

    /// See `answer_pairing_async`.
    pub fn answer_pairing(&self, req: &PairingRequest, secret_key: &SecretKey) -> Result<()> {
        block_on(self.answer_pairing_async(req, secret_key))
    }

    pub fn sessions(&self) -> Result<Vec<DeviceSession>> {
        block_on(self.sessions_async())
    }

    pub fn end_session(&self, id: &str) -> Result<()> {
        block_on(self.end_session_async(id))
    }

    pub fn withdraw_requests(&self) -> Result<()> {
        block_on(self.withdraw_requests_async())
    }

    pub fn approvals(&self) -> Result<Vec<SessionApproval>> {
        block_on(self.approvals_async())
    }

    pub fn answer_approval(&self, id: &Hex, allow: bool) -> Result<()> {
        block_on(self.answer_approval_async(id, allow))
    }

    /// End another session of this same device (one it made itself), keeping the
    /// trust that spares it the security key at sign-in, which `end_session` revokes.
    pub fn end_own_session(&self, id: &str) -> Result<()> {
        self.call("DELETE", &format!("/v1/sessions/{id}?keep_trust=1"), NONE)
    }

    pub fn change_password(&self, old: &Derived, sk: &SecretKey, new_password: &str) -> Result<()> {
        block_on(self.change_password_async(old, sk, new_password))
    }

    /// Delete this account for good, with its agents, inbox and share links.
    /// Vaults nobody else uses are deleted; shared ones stay with the others,
    /// whose owners' devices replace the key. Needs the password again (`d`):
    /// the session token alone can't delete an account. Refused while this
    /// account is the only owner of a vault others use, or created and still owns
    /// one that none of the others has room for and that this device can open (one
    /// it can't open is deleted instead).
    pub fn delete_account(&mut self, d: &Derived) -> Result<()> {
        block_on(self.delete_account_async(d))
    }

    pub fn logout(&self) -> Result<()> {
        block_on(self.logout_async())
    }

    pub fn dismiss_notice(&mut self, id: &str) -> Result<()> {
        block_on(self.dismiss_notice_async(id))
    }

    // ---------- Vaults ----------

    /// See `create_vault_async`.
    pub fn create_vault(&mut self, name: &str) -> Result<Hex> {
        block_on(self.create_vault_async(name))
    }

    /// See `create_agent_vault_async`.
    pub fn create_agent_vault(&mut self, name: &str, level: Option<Policy>) -> Result<Hex> {
        block_on(self.create_agent_vault_async(name, level))
    }

    pub fn rename_vault(&mut self, id: &Hex, meta: VaultMeta) -> Result<()> {
        block_on(self.rename_vault_async(id, meta))
    }

    /// See `rename_vault_to_async`.
    pub fn rename_vault_to(&mut self, id: &Hex, name: &str) -> Result<()> {
        block_on(self.rename_vault_to_async(id, name))
    }

    /// See `check_share_async`.
    pub fn ready_to_share(&mut self, id: &Hex, username: &str) -> Result<()> {
        block_on(self.check_share_async(id, username))
    }

    /// See `save_account_login_async`.
    pub fn save_account_login(&mut self, server: &str, password: &str, secret_key: &str, kit: Option<&[u8]>) -> Result<bool> {
        block_on(self.save_account_login_async(server, password, secret_key, kit))
    }

    /// See `move_account_login_async`.
    pub fn move_account_login(&mut self, eager: bool) -> Result<()> {
        block_on(self.move_account_login_async(eager))
    }

    /// Give `username` access to a vault. Pins them first if they're new to us.
    /// Never the Account vault, nor the vault made at signup before the account's login left it (`check_share`).
    pub fn share_vault(&mut self, id: &Hex, username: &str, role: Role, expires: Option<u64>) -> Result<()> {
        block_on(self.share_vault_async(id, username, role, expires))
    }

    /// `share_vault` that only adds: refused, changing nothing, when `username`
    /// has unexpired access already, so it never lowers a role (which would
    /// replace the vault key) or shortens access. For answering an agent's request.
    pub fn add_member(&mut self, id: &Hex, username: &str, role: Role) -> Result<()> {
        block_on(self.add_member_async(id, username, role))
    }

    #[cfg(test)]
    pub(crate) fn remove_members(&mut self, id: &Hex, who: Option<&str>) -> Result<()> {
        block_on(self.remove_members_async(id, who))
    }

    #[cfg(test)]
    pub(crate) fn post_roster(&self, id: &Hex, update: RosterUpdate) -> Result<()> {
        block_on(self.post_roster_async(id, update))
    }

    /// `share_vault`, which without `check` skips `check_share`: tests use that for
    /// a signup vault shared before the check existed.
    #[cfg(test)]
    pub(crate) fn grant_vault(&mut self, id: &Hex, username: &str, role: Role, expires: Option<u64>, check: bool) -> Result<()> {
        block_on(self.grant_vault_async(id, username, role, expires, None, check, false, None))
    }

    /// Remove someone and replace the vault key.
    pub fn revoke(&mut self, id: &Hex, username: &str) -> Result<()> {
        block_on(self.revoke_async(id, username))
    }

    /// See `leave_check_async`.
    pub fn leave_check(&self, id: &Hex) -> Result<LeaveCheck> {
        block_on(self.leave_check_async(id))
    }

    /// See `leave_vault_async`.
    pub fn leave_vault(&mut self, id: &Hex) -> Result<()> {
        block_on(self.leave_vault_async(id))
    }

    pub fn audit(&self, id: &Hex) -> Result<Vec<AuditEntry>> {
        block_on(self.audit_async(id))
    }

    /// See `report_use_async`.
    pub fn report_use(&self, vault: &Hex, tool: &str, items: &[Hex]) -> Result<()> {
        block_on(self.report_use_async(vault, tool, items))
    }

    /// See `agent_activity_async`.
    pub fn agent_activity(&self, name: &str, before: Option<u64>, limit: u32) -> Result<(Vec<AgentEvent>, bool)> {
        block_on(self.agent_activity_async(name, before, limit))
    }

    /// See `clear_agent_activity_async`.
    pub fn clear_agent_activity(&self, name: &str) -> Result<()> {
        block_on(self.clear_agent_activity_async(name))
    }

    /// Add or replace an item and push it.
    pub fn put_item(&mut self, vault: &Hex, id: Hex, item: Item) -> Result<()> {
        block_on(self.put_item_async(vault, id, item))
    }

    /// See `passkey_target_async`.
    pub fn passkey_target(&mut self, new: &NewPasskey, vault: &Hex, item: Option<&Hex>, others: &[String], picked: bool) -> Result<Option<Item>> {
        block_on(self.passkey_target_async(new, vault, item, others, picked))
    }

    /// `put_item`, also returning what it did to the vault: the pull it merged
    /// before the push (none if that failed), then the push's (`Step`).
    pub fn put_item_kept(&mut self, vault: &Hex, id: Hex, item: Item) -> (Result<()>, Vec<Step>) {
        block_on(self.change_kept_async(vault, |v| v.put(id, item), true))
    }

    /// Move an item to Recently Deleted (`trashed`), or back out of it, and push.
    pub fn set_trashed(&mut self, vault: &Hex, id: Hex, trashed: bool) -> Result<()> {
        block_on(self.set_trashed_async(vault, id, trashed))
    }

    /// See `set_trashed_many_async`.
    pub fn set_trashed_many(&mut self, vault: &Hex, ids: &[Hex], trashed: bool) -> Result<()> {
        block_on(self.set_trashed_many_async(vault, ids, trashed))
    }

    /// Delete an item in Recently Deleted for good and push. One that isn't there
    /// (restored on another device, and merged here since the caller looked) stays.
    pub fn purge_item(&mut self, vault: &Hex, id: Hex) -> Result<()> {
        block_on(self.purge_item_async(vault, id))
    }

    /// Delete an item for good and push. Its attachments stay on the server until a later
    /// sync collects them (`collect_files`), so another device that brings the item
    /// back with an edit it hadn't pushed doesn't find its files gone.
    pub fn delete_item(&mut self, vault: &Hex, id: Hex) -> Result<()> {
        block_on(self.delete_item_async(vault, id))
    }

    /// See `import_async`.
    pub fn import(&mut self, imported: Vec<import::Imported>, into: Option<Hex>) -> Result<ImportReport> {
        block_on(self.import_async(imported, into))
    }

    /// See `import_progress_async`.
    pub fn import_progress(&mut self, imported: Vec<import::Imported>, into: Option<Hex>, progress: impl FnMut(&ImportProgress) -> bool) -> Result<ImportReport> {
        block_on(self.import_progress_async(imported, into, progress))
    }

    // ---------- Files ----------

    pub fn upload_file(&self, vault: &Hex, name: &str, data: &[u8]) -> Result<FileRef> {
        block_on(self.upload_file_async(vault, name, data))
    }

    /// The files uploaded to a vault, with their sealed sizes, whether or not an item lists them (writers).
    pub fn files(&self, vault: &Hex) -> Result<FileList> {
        block_on(self.files_async(vault))
    }

    /// `collect_files_async`, for tests that move the clock.
    #[cfg(test)]
    pub(crate) fn collect_files(&mut self, vault: &Hex, skew: u64) -> Result<()> {
        block_on(self.collect_files_async(vault, skew))
    }

    /// Delete an uploaded file from the server (items that list it can no longer fetch it).
    pub fn delete_file(&self, vault: &Hex, id: &Hex) -> Result<()> {
        self.call("DELETE", &format!("/v1/vaults/{vault}/files/{id}"), NONE)
    }

    pub fn download_file(&self, vault: &Hex, f: &FileRef) -> Result<Vec<u8>> {
        block_on(self.download_file_async(vault, f))
    }

    // ---------- Sharing one item ----------

    /// Send an item (or an access request) to one user's inbox, sealed to their pinned key.
    pub fn send(&mut self, to: &str, content: &Content, expires: Option<u64>) -> Result<()> {
        block_on(self.send_async(to, content, expires))
    }

    /// See `send_item_async`.
    pub fn send_item(&mut self, vault: &Hex, id: &Hex, to: &str, expires: Option<u64>) -> Result<()> {
        block_on(self.send_item_async(vault, id, to, expires))
    }

    /// Messages for us. Ones that fail verification come back as errors rather than
    /// being dropped silently. Senders we haven't seen are pinned on first use.
    pub fn inbox(&mut self) -> Result<Vec<(String, Received)>> {
        block_on(self.inbox_async())
    }

    /// See `inbox_entries_async`.
    pub fn inbox_entries(&mut self) -> Result<Vec<InboxEntry>> {
        block_on(self.inbox_entries_async())
    }

    /// See `save_message_async`.
    pub fn save_message(&mut self, message: &Hex, into: Option<Hex>) -> Result<Hex> {
        block_on(self.save_message_async(message, into))
    }

    pub fn delete_message(&self, id: &Hex) -> Result<()> {
        block_on(self.delete_message_async(id))
    }

    /// A link anyone can open, and the full URL to send them. The key is only in
    /// the URL fragment, which browsers never send; `page` is usually `LINK_PAGE`.
    pub fn create_link(&self, page: &str, server: &str, item: &Item, expires: u64, max_views: Option<u32>) -> Result<String> {
        block_on(self.create_link_async(page, server, item, expires, max_views))
    }

    /// The links this account made that still open, newest first.
    pub fn links(&self) -> Result<Vec<SharedLink>> {
        block_on(self.links_async())
    }

    /// Stop one of this account's links from opening. Only an `Ok` means it did: offline, the link still works.
    pub fn delete_link(&self, id: &Hex) -> Result<()> {
        block_on(self.delete_link_async(id))
    }

    /// See `link_item_async`.
    #[allow(clippy::too_many_arguments)]
    pub fn link_item(&self, page: &str, server: &str, vault: &Hex, id: &Hex, parts: Option<&[String]>, expires_in: u64, one_view: bool) -> Result<String> {
        block_on(self.link_item_async(page, server, vault, id, parts, expires_in, one_view))
    }
}

fn zeroize_key(raw: &[u8]) -> Option<plaintext_core::crypto::Key> {
    Some(zeroize::Zeroizing::new(raw.try_into().ok()?))
}

/// Open a share link (anyone, no account): fetch the sealed blob and decrypt it.
pub fn open_link<T: Transport>(t: &T, id: &Hex, fragment: &str) -> Result<Item> {
    let blob: B64 = call(t, "GET", &format!("/v1/links/{id}"), None, NONE)?;
    Ok(plaintext_core::open_link(id, &blob.0, fragment)?)
}

#[cfg(test)]
mod tests;

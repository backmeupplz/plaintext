//! Everything a Plaintext app does over the network, on top of the sans-IO core:
//! signing in, syncing vaults (pull, verify, merge, push, retry on conflict),
//! keeping the keyring's pins in sync, sharing and agents. Every app (CLI, MCP,
//! the UniFFI bindings for iOS/Android/desktop) uses this, so sync rules exist once.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::Path;

use plaintext_core::api::*;
use plaintext_core::crypto::{Derived, SecretKey, derive};
use plaintext_core::identity::{Keyring, Me};
use plaintext_core::item::{FileRef, Item};
use plaintext_core::{Account, Content, Vault, VaultMeta};
use serde::Serialize;
use serde::de::DeserializeOwned;

pub use plaintext_core;

pub mod brands;
pub mod import;
#[cfg(not(target_arch = "wasm32"))]
pub mod pqtls;

#[derive(Debug)]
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
    pub items: usize,
    /// Attachments left out ("item title: file name") after `upload_error`.
    pub skipped: Vec<String>,
    pub upload_error: Option<Error>,
    /// The first push that failed; the items go out with the next sync.
    pub sync_error: Option<Error>,
    /// Items left out because their data nests deeper than Plaintext keeps (`plaintext_core::too_deep`).
    pub too_deep: usize,
}

impl ImportReport {
    /// What to tell the person after an import, if anything: a push or an upload
    /// that failed (`say` words the error as the app does), and the credentials it
    /// couldn't read (`unread`, from `import::unread`). `cxf`: the items came
    /// from another app (Credential Exchange), not a file.
    pub fn warning(self, unread: usize, cxf: bool, say: impl Fn(Error) -> String) -> Option<String> {
        let mut warning = Vec::new();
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
                (false, 1) => "1 passkey couldn't be read.".to_string(),
                (false, n) => format!("{n} passkeys couldn't be read."),
            };
            warning.push(format!("{what} What {} kept with {} item's data.", if unread == 1 { "it holds is" } else { "they hold is" }, if unread == 1 { "its" } else { "each" }));
        }
        match self.too_deep {
            0 => {}
            1 => warning.push("1 item was left out: its data nests deeper than Plaintext keeps.".into()),
            n => warning.push(format!("{n} items were left out: their data nests deeper than Plaintext keeps.")),
        }
        (!warning.is_empty()).then(|| warning.join("\n"))
    }
}

/// Past this many bytes of items (and manifest), a push or key rotation stages its
/// items in parts of about this size, well under the server's 32 MiB request limit.
/// Without a quota, a push carries at most four such parts of added and edited
/// items (64 MiB, what such a server lets a member stage beyond the vault's
/// items); more go in further pushes.
const STAGE_PAST: usize = 16 << 20;

/// Why `share_vault` refused the vault made at signup (`check_share`).
const PERSONAL_UNSHARED: &str =
    "Your Personal vault (the one made when you signed up) can't be shared: it holds the login for your Plaintext account. Make another vault to share.";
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
        // Only on the server's own host, never elsewhere on its site (the landing page, a blog).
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
    pub vaults: BTreeMap<Hex, Vault>,
    /// Vaults the server stopped listing. Their verified state is kept, so if
    /// they come back the server can't hand us an older copy as if new. Changes
    /// made here can't be sent: sync says so until `discard_changes` drops them,
    /// keeping only that guard (`Vault::forget`).
    pub hidden: BTreeMap<Hex, Vault>,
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
    /// The account as opening the session fetched it, for `sync_opened`; any
    /// other sync drops it.
    fetched: Option<Box<AccountResponse>>,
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

    async fn fetch_account(t: &T, account_id: &plaintext_core::crypto::Id, unlock_key: &plaintext_core::crypto::Key, token: &str) -> Result<(Account, Keyring, AccountResponse)> {
        let acct: AccountResponse = call_async(t, "GET", "/v1/account", Some(token), NONE).await?;
        let (account, keyring) = plaintext_core::unlock_with(account_id, unlock_key, &acct)?;
        Ok((account, keyring, acct))
    }

    fn opened(t: T, token: String, account: Account, keyring: Keyring, acct: &AccountResponse) -> Self {
        Session {
            t,
            token,
            account,
            keyring,
            keyring_counter: Some(acct.keyring_counter),
            keyring_dirty: false,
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
            vaults: BTreeMap::new(),
            hidden: BTreeMap::new(),
            gone: BTreeMap::new(), keep: BTreeMap::new(),
            problems: Vec::new(),
            unsendable: Vec::new(),
            stage_past: STAGE_PAST,
            quota: acct.quota.is_some(),
            limited: acct.limited(),
            files_listed: BTreeMap::new(), clock_offset: None,
            fetched: Some(Box::new(acct.clone())),
        }
    }

    /// Pick up a stored session (token + Account Key, e.g. from the OS keychain)
    /// without re-entering the password.
    pub async fn resume_async(t: T, token: String, account: Account) -> Result<Self> {
        let acct: AccountResponse = call_async(&t, "GET", "/v1/account", Some(&token), NONE).await?;
        let keyring = Keyring::open(&account, &acct.keyring.0)?;
        Ok(Session { t, token, account, keyring, keyring_counter: Some(acct.keyring_counter), keyring_dirty: false, admin: acct.admin, plan: acct.plan.clone(), checkout: acct.checkout.clone().filter(|u| plain_link(u)), billed: acct.billed.clone(), manage: acct.manage.clone().filter(|u| plaintext_core::api::manage_page(u)), play: acct.play.clone(), apple: acct.apple.clone(), lapsed: acct.lapsed, notice: safe_notice(acct.notice.as_ref()), vaults: BTreeMap::new(), hidden: BTreeMap::new(), gone: BTreeMap::new(), keep: BTreeMap::new(), problems: Vec::new(), unsendable: Vec::new(), stage_past: STAGE_PAST, quota: acct.quota.is_some(), limited: acct.limited(), files_listed: BTreeMap::new(), clock_offset: None, fetched: Some(Box::new(acct)) })
    }

    /// Pick up a stored session with no network: the token and Account Key plus
    /// this device's own keyring copy (`keyring_snapshot`). The next `sync`
    /// checks the token and folds in whatever the server's keyring gained.
    pub fn restore(t: T, token: String, account: Account, keyring_blob: &[u8]) -> Result<Self> {
        let keyring = Keyring::open(&account, keyring_blob)?;
        // No counter yet: the first sync or keyring save merges, so pins this copy never sent go up.
        Ok(Session { t, token, account, keyring, keyring_counter: None, keyring_dirty: false, admin: false, plan: None, checkout: None, billed: None, manage: None, play: vec![], apple: vec![], lapsed: false, notice: None, vaults: BTreeMap::new(), hidden: BTreeMap::new(), gone: BTreeMap::new(), keep: BTreeMap::new(), problems: Vec::new(), unsendable: Vec::new(), stage_past: STAGE_PAST, quota: true, limited: true, files_listed: BTreeMap::new(), clock_offset: None, fetched: None })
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
        // Another device (or this one, restored offline) changed the keyring: fold it in.
        if Some(acct.keyring_counter) != self.keyring_counter {
            self.merge_server_keyring(&acct)?;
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
                // Anyone can share a vault with you (or an agent); one that doesn't
                // check out mustn't stop the others. Network and session errors still do.
                Err(e @ (Error::Core(_) | Error::Server(403 | 404, _) | Error::NotFound(_) | Error::Refused(_))) => {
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
        for (id, v) in self.hidden.iter().filter(|(_, v)| v.has_changes()) {
            let name = if v.meta.name.is_empty() { id.to_string() } else { v.meta.name.clone() };
            self.problems.push(Problem {
                text: format!("vault {name} isn't listed for you any more, so this device's changes to it can't be sent unless it's shared with you again"),
                leave: None,
                vault: Some(*id),
                unsent: Some(*id),
            });
            self.unsendable.push(*id);
        }
        // Someone can make you an owner and leave, and the vault counts against you
        // from then on (DESIGN "Leaving"). Name every vault you pay for: one you aren't a
        // current member of always (your own without how to leave it), one you can open
        // but didn't create, or aren't an owner of any more, only while storage is limited
        // (or a vault you took over on purpose would be named on every sync for nothing).
        // One that failed is named above.
        for id in acct.paid.iter().filter(|id| !failed.contains(id)) {
            let text = match self.vaults.get(id).filter(|v| v.roster.is_some()) {
                Some(_) if self.is_own(id) || !acct.limited() => continue,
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
        // Users who joined with our invites get verified through their proof.
        if !self.keyring.invites.is_empty() {
            let users = self.users_async().await?;
            let (done, conflicts) = self.keyring.verify_invitees(&users);
            self.keyring_dirty |= !done.is_empty();
            for n in conflicts {
                self.problems.push(format!(
                    "someone signed up with your invite as {n}, but you already had different keys for {n}; compare fingerprints in person (plaintext user verify {n} --fingerprint …)"
                ).into());
            }
        }
        self.save_keyring_async().await?;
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
    fn clocks_ms(&self) -> (u64, u64) {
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
        Ok(pulled)
    }

    fn may_write(&self, id: &Hex) -> Result<()> {
        let v = self.vaults.get(id).ok_or(Error::NotFound("vault".into()))?;
        match v.role(self.username(), now()) {
            Some(r) if r >= Role::Writer => Ok(()),
            _ => Err(plaintext_core::Error::ReadOnly.into()),
        }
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
        let Some(v) = self.vaults.get_mut(id) else { return (Err(Error::NotFound("vault".into())), vec![]) };
        let before = v.snapshot(&self.account);
        f(v);
        let (pulled, resp) = match self.pull_kept_async(id).await {
            Ok(resp) => (Ok(()), Some(resp)),
            Err(e) => (Err(e), None),
        };
        let mut steps = vec![];
        let r = match self.checked(id, pulled) {
            Ok(Ok(())) => self.push_logged_async(id, log.then_some(&mut steps)).await,
            Ok(Err(e)) => Err(e),
            // Only the refusal is undone: after any other error the change waits
            // for the next sync, as it did before this check.
            Err(e @ Error::Core(plaintext_core::Error::ReadOnly)) => {
                // Only the change goes: the pull is merged again, without the network,
                // into the vault as it was before it, so what the pull verified (the
                // roster that refused us, and the rollback guard) stays. Should that
                // fail, the change stays too (each sync says it can't be sent) rather
                // than the guard going back. With no response nothing was merged (a
                // pull fails before `apply`, or after it with its error, never ReadOnly),
                // so the snapshot is still the vault's verified state.
                match Vault::restore(&self.account, *id, &before) {
                    Ok(mut v) => {
                        if resp.as_ref().is_none_or(|r| v.apply(r, &mut self.keyring, now()).is_ok()) {
                            self.vaults.insert(*id, v);
                        }
                        Err(e)
                    }
                    Err(r) => Err(r.into()),
                }
            }
            Err(e) => Err(e),
        };
        (r, resp.map(Step::Pulled).into_iter().chain(steps).collect())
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
        if v.role(self.username(), now()).is_none_or(|r| r < Role::Writer) {
            return Ok(());
        }
        let list = self.files_async(vault).await?;
        let listed_at = now_ms();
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
            let put = KeyringPut { expected_counter: counter, keyring: B64(self.keyring.seal(&self.account)) };
            match raw_async(&self.t, "PUT", "/v1/account/keyring", Some(&self.token), Some(serde_json::to_vec(&put).expect("serializable"))).await {
                Ok(_) => {
                    self.keyring_counter = Some(counter + 1);
                    self.keyring_dirty = false;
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

    /// Fold the server's keyring into ours and take its counter.
    fn merge_server_keyring(&mut self, acct: &AccountResponse) -> Result<()> {
        let server = Keyring::open(&self.account, &acct.keyring.0)?;
        self.keyring_dirty |= self.keyring.merge_from(&server);
        self.keyring_counter = Some(acct.keyring_counter);
        Ok(())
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
        let own = |v: &&Vault| v.creator == me && v.role(&me, now()).is_some_and(|r| r >= Role::Writer);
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
        self.vaults.values().find(|v| v.creator == me && v.meta.name.eq_ignore_ascii_case(name) && self.private_vault(&v.id)).map(|v| v.id)
    }

    /// Whether this account is the only member of vault `id`, so nobody else reads what goes in.
    pub fn private_vault(&self, id: &Hex) -> bool {
        let me = self.username();
        self.vaults.get(id).and_then(|v| v.roster.as_ref()).is_some_and(|r| r.members.iter().all(|m| m.username == me))
    }

    /// Every item (vault id, item id, item) outside Recently Deleted, or only the
    /// ones in it (`trashed`). `vault` narrows it to one vault.
    pub fn items(&self, vault: Option<&Hex>, trashed: bool) -> impl Iterator<Item = (Hex, Hex, &Item)> {
        let vault = vault.copied();
        self.vaults
            .iter()
            .filter(move |(id, _)| vault.is_none_or(|w| w == **id))
            .flat_map(move |(vid, v)| v.items().filter(move |(_, i)| i.is_trashed() == trashed).map(move |(iid, i)| (*vid, *iid, i)))
    }

    /// Items outside Recently Deleted matching `query` (title, username, URL,
    /// tags, non-secret fields), or an exact id / id prefix. `vault` narrows the search.
    pub fn find(&self, query: &str, vault: Option<&Hex>) -> Vec<(Hex, Hex, &Item)> {
        self.find_in(query, vault, false)
    }

    /// `find` in Recently Deleted (`trashed`) or outside it.
    pub fn find_in(&self, query: &str, vault: Option<&Hex>, trashed: bool) -> Vec<(Hex, Hex, &Item)> {
        let q = query.to_lowercase();
        let mut exact = Vec::new();
        let mut loose = Vec::new();
        for (vid, iid, item) in self.items(vault, trashed) {
            if iid.to_string().starts_with(&q) || item.title.to_lowercase() == q {
                exact.push((vid, iid, item));
            } else if item.matches(query) {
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
        match hits.as_slice() {
            [(v, i, item)] => Ok((*v, *i, (*item).clone())),
            [] => Err(Error::NotFound(format!("item {query}"))),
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

    /// Bring back an earlier version of an item (`index` into its `history`) and
    /// push; the current one goes into the history in turn. Attachments and
    /// passkeys aren't versioned, so today's stay (a site may hold only the newest
    /// passkey). Nor is Recently Deleted: an old version from while it was there
    /// mustn't send it back, and one from before mustn't take it out.
    pub async fn restore_version_async(&mut self, vault: &Hex, id: Hex, index: usize) -> Result<()> {
        let cur = self.vaults.get(vault).and_then(|v| v.get(&id)).cloned().ok_or(Error::NotFound("that item".into()))?;
        let old = cur.history.get(index).cloned().ok_or(Error::NotFound("that version".into()))?;
        let mut old: Item = serde_json::from_value(old).map_err(|_| Error::Refused("that version is unreadable".into()))?;
        old.files = cur.files.clone();
        old.passkeys = cur.passkeys.clone();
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
        if let Err(e) = self.pull_async(vault).await.and_then(|()| self.may_write(vault)) {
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

    /// Save imported items: each source vault goes to our own vault of that name
    /// (made if needed; "Personal" and unnamed ones to the default vault), or all
    /// to `into`. Every item goes into this device's copy
    /// before anything is pushed, so a failed push loses nothing: the report
    /// carries that error, and the items go out with the next sync. Once an upload
    /// fails, the remaining attachments are left out and listed. Refused before
    /// anything changes if we may only read an existing target (see `writable`).
    pub async fn import_async(&mut self, imported: Vec<import::Imported>, into: Option<Hex>) -> Result<ImportReport> {
        // Where each part goes: a vault we have, or (Err) one to make. Kept, so a
        // pull here that renames a vault can't send items to an unchecked one.
        let mut targets = Vec::new();
        let mut checked = Vec::new();
        let mut deep = 0;
        for v in imported {
            // As vaults are named (`create_vault_async` trims), so a second import finds the first's.
            let name = v.name.trim().to_string();
            let to = match into {
                Some(id) => Ok(id),
                None if name.is_empty() || name.eq_ignore_ascii_case("personal") => Ok(self.default_vault()?),
                None => self.own_vault(&name).ok_or(name),
            };
            if let Ok(id) = to
                && !checked.contains(&id)
            {
                self.check_async(&id).await.map(drop)?;
                checked.push(id);
            }
            let before = v.items.len();
            let items: Vec<_> = v.items.into_iter().filter(|(it, _)| !plaintext_core::too_deep(it)).collect();
            deep += before - items.len();
            targets.push((to, items));
        }
        // The vaults first: if one can't be made, nothing is imported yet.
        let mut made = Vec::new();
        for (to, items) in targets {
            let vid = match to {
                Ok(id) => id,
                Err(name) => match self.own_vault(&name) {
                    Some(id) => id,
                    None => self.create_vault_async(&name).await?,
                },
            };
            made.push((vid, items));
        }
        let mut r = ImportReport { too_deep: deep, ..Default::default() };
        let mut vids = Vec::new();
        for (vid, items) in made {
            for (mut it, files) in items {
                for (name, bytes) in files {
                    if r.upload_error.is_none() {
                        match self.upload_file_async(&vid, &name, &bytes).await {
                            Ok(f) => {
                                it.files.push(f);
                                continue;
                            }
                            Err(e) => r.upload_error = Some(e),
                        }
                    }
                    r.skipped.push(format!("{}: {name}", it.title));
                }
                self.vaults.get_mut(&vid).ok_or(Error::NotFound("vault".into()))?.put(plaintext_core::new_item_id(), it);
                r.items += 1;
            }
            if !vids.contains(&vid) {
                vids.push(vid);
            }
        }
        for vid in &vids {
            if let Err(e) = self.sync_vault_async(vid).await {
                r.sync_error.get_or_insert(e);
            }
        }
        Ok(r)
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

    /// Whether we're the only owner of vault `id` and others would keep using it
    /// without us, as the server counts them: current members other than us, our
    /// agents, and disabled or deleted accounts.
    pub async fn leaves_ownerless_async(&self, id: &Hex) -> Result<bool> {
        let me = self.username().to_string();
        let Some(v) = self.vaults.get(id) else { return Ok(false) };
        let Some(r) = &v.roster else { return Ok(false) };
        if v.role(&me, now()) != Some(Role::Owner) {
            return Ok(false);
        }
        let gone = self.gone.get(id).map(Vec::as_slice).unwrap_or_default();
        let mut keepers = Vec::new();
        for m in r.members.iter().filter(|m| m.username != me && m.expires.is_none_or(|e| e > now()) && !gone.contains(&m.username)) {
            match self.call_async::<UserInfo>("GET", &format!("/v1/users/{}", m.username), NONE).await {
                Err(Error::Server(404, _)) => {}
                Ok(u) if u.disabled || serde_json::from_slice::<Identity>(&u.identity.body.0).is_ok_and(|i| i.owner.as_deref() == Some(&me)) => {}
                Ok(_) => keepers.push(m.role),
                Err(e) => return Err(e),
            }
        }
        Ok(!keepers.is_empty() && !keepers.contains(&Role::Owner))
    }

    /// Whether leaving vault `id` deletes it for everyone when none of the others
    /// has room for it: it counts against us on a server that limits storage, and
    /// isn't our own, or is but this device can't open it (leaving our own is
    /// refused otherwise, see DESIGN "Leaving").
    pub async fn leave_may_delete_async(&self, id: &Hex) -> Result<bool> {
        let acct: AccountResponse = self.call_async("GET", "/v1/account", NONE).await?;
        if !acct.limited() || !acct.paid.contains(id) {
            return Ok(false);
        }
        Ok(!self.is_own(id) || !self.opens_async(id).await?)
    }

    /// Whether this device can open vault `id` as the server serves it now. A
    /// co-owner can leave us out of its key, or seal us or write something that
    /// doesn't open; then we can't make room in it or remove anyone, so leaving
    /// our own vault asks for it to be deleted rather than be refused.
    async fn opens_async(&self, id: &Hex) -> Result<bool> {
        // On a copy, since this only looks; with no copy here, as a new device would.
        let mut copy = match self.vaults.get(id) {
            Some(v) => serde_json::from_slice(&zeroize::Zeroizing::new(serde_json::to_vec(v).expect("serializable"))).expect("just serialized"),
            None => Vault::new(*id),
        };
        let resp = match self.pull_pages_async(&copy).await {
            Err(Error::Core(_) | Error::Server(403 | 404, _)) => return Ok(false),
            r => r?,
        };
        Ok(copy.apply(&resp, &mut self.keyring.clone(), now()).is_ok())
    }

    /// Stop using a vault, along with your agents. Its owners' devices replace the
    /// key. The vault is deleted if nobody else uses it; as its only owner, you
    /// leave the others a vault whose members and key can't change any more.
    pub async fn leave_vault_async(&mut self, id: &Hex) -> Result<()> {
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
        let (v, nv) = Vault::create(&self.me(), name.trim())?;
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

    /// Refused for the vault made at signup when `username` isn't in it already:
    /// it holds the account's own login (password and Secret Key), so sharing it
    /// would hand over the account. Members it has (shared before this check)
    /// can still have their role changed or be removed.
    pub fn check_share(&self, id: &Hex, username: &str) -> Result<()> {
        let member = self.vaults.get(id).is_some_and(|v| v.role(username, now()).is_some());
        if self.keyring.default_vault == Some(*id) && !member {
            return Err(Error::Refused(PERSONAL_UNSHARED.into()));
        }
        Ok(())
    }

    /// See `share_vault`.
    pub async fn share_vault_async(&mut self, id: &Hex, username: &str, role: Role, expires: Option<u64>) -> Result<()> {
        self.check_share(id, username)?;
        self.grant_vault_async(id, username, role, expires, true, false).await
    }

    /// See `add_member`.
    pub async fn add_member_async(&mut self, id: &Hex, username: &str, role: Role) -> Result<()> {
        self.check_share(id, username)?;
        self.grant_vault_async(id, username, role, None, true, true).await
    }

    /// See `grant_vault`. With `add_only`, refused when the synced roster gives
    /// `username` access already.
    pub(crate) async fn grant_vault_async(&mut self, id: &Hex, username: &str, role: Role, expires: Option<u64>, check: bool, add_only: bool) -> Result<()> {
        if !self.keyring.contacts.contains_key(username) {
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
        // Checked on the synced roster, not this device's snapshot: another device may have added them meanwhile.
        if add_only && v.role(username, now()).is_some() {
            return Err(Error::Refused(format!(
                "{username} already has access to {}. To change what it can do, share the vault with it again from the vault's Members.",
                v.meta.name
            )));
        }
        let update = v.grant(&self.me(), &self.keyring, username, role, expires, now())?;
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
                verified: m.username == me || self.is_verified(&m.username),
                fingerprint: self.fingerprint(&m.username).unwrap_or_default(),
                is_me: m.username == me,
            })
            .collect();
        out.sort_by_key(|m| (!m.is_me, std::cmp::Reverse(m.role), m.username.clone()));
        Ok(out)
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

    /// See `invite`.
    pub async fn invite_async(&mut self) -> Result<String> {
        self.invite_code_async(false).await
    }

    /// An invite code; with `team`, whoever signs up with it is also invited to the
    /// team this account owns (DESIGN "Teams").
    pub async fn invite_code_async(&mut self, team: bool) -> Result<String> {
        let (id, code) = self.keyring.new_invite();
        self.keyring_dirty = true;
        self.save_keyring_async().await?;
        self.call_async::<()>("POST", "/v1/invites", Some(&NewInvite { id, team })).await?;
        Ok(code)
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
        v.invites.retain(|i| user(&i.owner));
        v.invites.iter_mut().for_each(|i| i.name = name(&i.name));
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

    /// Take back an invite to the team this account owns.
    pub async fn team_uninvite_async(&self, username: &str) -> Result<()> {
        self.call_async("DELETE", &format!("/v1/team/invites/{}", in_path(username)?), NONE).await
    }

    /// Join a team that invited this account.
    pub async fn join_team_async(&self, team: &Hex) -> Result<()> {
        self.call_async("POST", "/v1/team/join", Some(&TeamChoice { team: *team })).await
    }

    /// Decline a team's invite.
    pub async fn decline_team_async(&self, team: &Hex) -> Result<()> {
        self.call_async("POST", "/v1/team/decline", Some(&TeamChoice { team: *team })).await
    }

    /// Remove a member from the team this account owns. It doesn't take them out of
    /// any vault: `team_vaults` names the ones to offer, and `revoke` does that.
    pub async fn remove_team_member_async(&self, username: &str) -> Result<()> {
        self.call_async("DELETE", &format!("/v1/team/members/{}", in_path(username)?), NONE).await
    }

    /// Leave this account's team (an owner hands it on or deletes it instead).
    pub async fn leave_team_async(&self) -> Result<()> {
        self.remove_team_member_async(self.username()).await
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

    /// See `create_agent`.
    pub async fn create_agent_async(&mut self, name: &str) -> Result<(plaintext_core::crypto::AgentKey, Result<()>)> {
        let mut keyring = self.keyring.clone();
        let (key, s) = plaintext_core::create_agent(&mut keyring, name)?;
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
    /// apps do. Gives its `ptk_…` key (show it once) and, when giving it the vault
    /// failed after the agent was made, a warning that says so, with `words` for
    /// the error: the agent exists then, so its key comes back all the same.
    /// Never the vault made at signup (`check_share`), checked before the agent exists:
    /// one left with no vault is just litter.
    pub async fn new_agent_async(&mut self, name: &str, vault: &Hex, role: Role, expires: Option<u64>, words: impl Fn(Error) -> String) -> Result<(String, Option<String>)> {
        let name = name.trim().to_lowercase();
        self.check_share(vault, &name)?;
        // Only an owner can share, so anyone else would make an agent with no vault.
        if self.vaults.get(vault).and_then(|v| v.role(self.username(), now())) != Some(Role::Owner) {
            return Err(Error::Refused("only the vault's owners can give it to an agent".into()));
        }
        // Someone we know (one of our agents, say), whose keys pinned here an agent can't take over.
        if name == self.username() || self.keyring.contacts.contains_key(&name) {
            return Err(Error::Refused(format!("{name} is taken: pick another name")));
        }
        // Sharing saves the keyring again, so its own failure is the one to tell.
        let key = self.create_agent_async(&name).await?.0.encode();
        let Err(e) = self.share_vault_async(vault, &name, role, expires).await else { return Ok((key, None)) };
        let e = words(e);
        // The roster may have gone out before the failure: read it again.
        let _ = self.pull_async(vault).await;
        let warning = if self.vaults.get(vault).and_then(|v| v.role(&name, now())).is_some() {
            format!("{name} was made and given the vault, but finishing the share failed ({e}). The rest goes out with the next sync.")
        } else {
            format!("{name} was made, but giving it the vault failed ({e}). Share the vault with {name} to try again.")
        };
        Ok((key, Some(warning)))
    }

    /// See `audit`.
    pub async fn audit_async(&self, id: &Hex) -> Result<Vec<AuditEntry>> {
        self.call_async("GET", &format!("/v1/vaults/{id}/audit"), NONE).await
    }

    /// See `disable_user`.
    pub async fn disable_user_async(&self, username: &str) -> Result<()> {
        self.call_async("POST", &format!("/v1/users/{username}/disable"), NONE).await
    }

    // ---------- Sharing one item ----------

    /// See `send`.
    pub async fn send_async(&mut self, to: &str, content: &Content, expires: Option<u64>) -> Result<()> {
        if !self.keyring.contacts.contains_key(to) {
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
        let (link, fragment) = plaintext_core::create_link(item, expires, max_views);
        self.call_async::<()>("POST", "/v1/links", Some(&link)).await?;
        Ok(format!("{}#{}/{}/{}", page.split('#').next().unwrap_or_default(), server.trim_end_matches('/'), link.id, fragment))
    }

    /// A link to an item that anyone can open until it expires (`expires_in`
    /// seconds, at most 30 days), for one view only if `one_view`. It carries no
    /// attachments, earlier versions or old passwords. `page`: the link page
    /// (empty: `LINK_PAGE`).
    pub async fn link_item_async(&self, page: &str, server: &str, vault: &Hex, id: &Hex, expires_in: u64, one_view: bool) -> Result<String> {
        let mut it = self.vaults.get(vault).and_then(|v| v.get(id)).cloned().ok_or(Error::NotFound("that item".into()))?;
        it.files.clear();
        it.history.clear();
        it.password_history.clear();
        let page = if page.trim().is_empty() { LINK_PAGE } else { page.trim() };
        self.create_link_async(page, server, &it, now() + expires_in.min(30 * 86400), one_view.then_some(1)).await
    }

    /// This account's agents, as the directory lists them: `(name, disabled)`.
    async fn my_agents_async(&self) -> Result<Vec<(String, bool)>> {
        let me = self.username();
        Ok(self
            .users_async()
            .await?
            .into_iter()
            // Signed by its own key and the keys pinned when it was made, so a server can't list anyone else as ours.
            .filter_map(|u| Some((plaintext_core::identity::check_identity(&u.identity).ok()?, u.disabled)))
            .filter(|(i, _)| i.kind == Kind::Agent && i.owner.as_deref() == Some(me))
            .filter(|(i, _)| self.keyring.contacts.get(&i.username).is_some_and(|c| c.sign_pk == i.sign_pk && c.enc_pk == i.enc_pk && c.kem_pk == i.kem_pk))
            .map(|(i, d)| (i.username, d))
            .collect())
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
    /// has and its last activity: the latest audit entry by it in a vault we own.
    /// That's best effort: a vault whose log the server won't give (we stopped
    /// owning it on another device, say) never hides the list and its off switches.
    pub async fn agents_async(&self) -> Result<Vec<AgentInfo>> {
        let me = self.username().to_string();
        let mine = self.my_agents_async().await?;
        let mut audits = Vec::new();
        for (id, v) in &self.vaults {
            if v.role(&me, now()) == Some(Role::Owner) && v.roster.iter().flat_map(|r| &r.members).any(|m| mine.iter().any(|(n, _)| *n == m.username)) {
                match self.audit_async(id).await {
                    Ok(log) => audits.extend(log),
                    // The session ended: said, as everywhere.
                    Err(e @ Error::Server(401, _)) => return Err(e),
                    Err(_) => {}
                }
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
                        Some(AgentAccess { vault: *id, vault_name: v.meta.name.clone(), role: m.role, expires: m.expires })
                    })
                    .collect(),
                last_active: audits.iter().filter(|e| e.username == name).map(|e| e.ts).max(),
                name,
                disabled,
            })
            .collect())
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
}

/// One of this account's agents (`Session::agents`).
#[derive(Serialize, Clone, Debug)]
pub struct AgentInfo {
    pub name: String,
    pub disabled: bool,
    pub access: Vec<AgentAccess>,
    /// The latest audit entry by the agent in a vault you own (Unix seconds).
    pub last_active: Option<u64>,
}

/// An audit entry's action in the apps' words ("saved 2 items"), to follow the username.
pub fn activity(action: &str) -> String {
    let n = |s: &str| s.trim().parse::<u64>().ok();
    let items = |k: u64| format!("{k} {}", if k == 1 { "item" } else { "items" });
    if let Some((w, d)) = action.strip_prefix("write ").and_then(|r| r.split_once(" items, delete "))
        && let (Some(w), Some(d)) = (n(w), n(d))
    {
        return match (w, d) {
            // A rename, say.
            (0, 0) => "updated the vault".into(),
            (0, d) => format!("deleted {}", items(d)),
            (w, 0) => format!("saved {}", items(w)),
            (w, d) => format!("saved {} and deleted {}", items(w), items(d)),
        };
    }
    if action.starts_with("roster v") {
        return "changed who has access".into();
    }
    match action {
        "read" => "read the vault".into(),
        "read file" => "downloaded an attachment".into(),
        "staging a big push" => "started saving a large change".into(),
        "left" => "left the vault".into(),
        "account deleted" => "deleted their account".into(),
        other => other.replace('_', " "),
    }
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
        let mut s = Session { t, token, account, keyring, keyring_counter: None, keyring_dirty: false, admin: false, plan: None, checkout: None, billed: None, manage: None, play: vec![], apple: vec![], lapsed: false, notice: None, vaults: BTreeMap::new(), hidden: BTreeMap::new(), gone: BTreeMap::new(), keep: BTreeMap::new(), problems: Vec::new(), unsendable: Vec::new(), stage_past: STAGE_PAST, quota: true, limited: true, files_listed: BTreeMap::new(), clock_offset: None, fetched: None };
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
            let Ok(id) = name.parse::<Hex>() else { continue };
            if let Ok(blob) = std::fs::read(f.path())
                && let Ok(v) = Vault::restore(&self.account, id, &blob)
            {
                if hidden { &mut self.hidden } else { &mut self.vaults }.insert(id, v);
            }
        }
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
        for (hidden, list) in [(false, &self.vaults), (true, &self.hidden)] {
            for (id, v) in list {
                let (name, other) = if hidden { (format!("{id}.hidden"), id.to_string()) } else { (id.to_string(), format!("{id}.hidden")) };
                write(name, v.snapshot(&self.account))?;
                let _ = std::fs::remove_file(dir.join(format!("{other}.bin")));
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
    pub fn invite_code(&mut self, team: bool) -> Result<String> {
        block_on(self.invite_code_async(team))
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

    pub fn team_uninvite(&self, username: &str) -> Result<()> {
        block_on(self.team_uninvite_async(username))
    }

    pub fn join_team(&self, team: &Hex) -> Result<()> {
        block_on(self.join_team_async(team))
    }

    pub fn decline_team(&self, team: &Hex) -> Result<()> {
        block_on(self.decline_team_async(team))
    }

    pub fn remove_team_member(&self, username: &str) -> Result<()> {
        block_on(self.remove_team_member_async(username))
    }

    pub fn leave_team(&self) -> Result<()> {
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

    /// See `people_async`.
    pub fn people(&self) -> Result<Vec<Person>> {
        block_on(self.people_async())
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
        block_on(self.create_agent_async(name))
    }

    /// See `new_agent_async`.
    pub fn new_agent(&mut self, name: &str, vault: &Hex, role: Role, expires: Option<u64>, words: impl Fn(Error) -> String) -> Result<(String, Option<String>)> {
        block_on(self.new_agent_async(name, vault, role, expires, words))
    }

    /// See `agents_async`.
    pub fn agents(&self) -> Result<Vec<AgentInfo>> {
        block_on(self.agents_async())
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

    pub fn rename_vault(&mut self, id: &Hex, meta: VaultMeta) -> Result<()> {
        block_on(self.rename_vault_async(id, meta))
    }

    /// See `rename_vault_to_async`.
    pub fn rename_vault_to(&mut self, id: &Hex, name: &str) -> Result<()> {
        block_on(self.rename_vault_to_async(id, name))
    }

    /// Give `username` access to a vault. Pins them first if they're new to us.
    /// Never the vault made at signup (`check_share`).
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
        block_on(self.grant_vault_async(id, username, role, expires, check, false))
    }

    /// Remove someone and replace the vault key.
    pub fn revoke(&mut self, id: &Hex, username: &str) -> Result<()> {
        block_on(self.revoke_async(id, username))
    }

    /// See `leaves_ownerless_async`.
    pub fn leaves_ownerless(&self, id: &Hex) -> Result<bool> {
        block_on(self.leaves_ownerless_async(id))
    }

    /// See `leave_may_delete_async`.
    pub fn leave_may_delete(&self, id: &Hex) -> Result<bool> {
        block_on(self.leave_may_delete_async(id))
    }

    /// See `leave_vault_async`.
    pub fn leave_vault(&mut self, id: &Hex) -> Result<()> {
        block_on(self.leave_vault_async(id))
    }

    pub fn audit(&self, id: &Hex) -> Result<Vec<AuditEntry>> {
        block_on(self.audit_async(id))
    }

    /// Add or replace an item and push it.
    pub fn put_item(&mut self, vault: &Hex, id: Hex, item: Item) -> Result<()> {
        block_on(self.put_item_async(vault, id, item))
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

    /// See `link_item_async`.
    pub fn link_item(&self, page: &str, server: &str, vault: &Hex, id: &Hex, expires_in: u64, one_view: bool) -> Result<String> {
        block_on(self.link_item_async(page, server, vault, id, expires_in, one_view))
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

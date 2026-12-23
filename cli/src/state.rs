//! Where the CLI keeps things. The Secret Key and the unlocked session live in the
//! OS keychain (macOS Keychain, Windows Credential Manager, Linux Secret Service);
//! vault snapshots on disk are sealed with the Account Key.

use std::path::PathBuf;
use std::sync::OnceLock;

use plaintext_client::plaintext_core::Account;
use plaintext_client::plaintext_core::crypto::{AgentKey, SecretKey, account_id, derive, derive_agent, server_host, sha256};
use plaintext_client::{Error, Http, Session, Transport, now};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub type S = Session<Http>;
pub type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// How long `plaintext` stays unlocked after you enter your password.
const UNLOCKED_FOR: u64 = 12 * 3600;

/// One account: a username on a server. You can hold several, on different servers.
#[derive(Serialize, Deserialize, Clone)]
pub struct Config {
    pub server: String,
    pub username: String,
}

impl Config {
    /// `alice@vault.example.com`
    pub fn name(&self) -> String {
        format!("{}@{}", self.username, server_host(&self.server))
    }
}

#[derive(Serialize, Deserialize, Default)]
pub struct Accounts {
    pub accounts: Vec<Config>,
    pub current: usize,
}

/// The account picked with `--account` or PLAINTEXT_ACCOUNT (else the current one).
pub static PICK: OnceLock<String> = OnceLock::new();

#[derive(Serialize, Deserialize)]
struct Stored {
    token: String,
    account_id: String,
    account_key: String,
    until: u64,
    /// The terminal it was unlocked in (see `terminal`).
    #[serde(default)]
    terminal: Option<String>,
    /// The token belongs to a security key's sealed copy (see `seckey`):
    /// locking forgets it here but doesn't end it, or the key would stop working.
    #[serde(default)]
    keyed: bool,
    /// The desktop app's own session, handed over by it (see `app`): never ended
    /// here, not even when signing out, or the app's Windows Hello unlock would stop working.
    #[serde(default)]
    app: bool,
}

/// The terminal this process runs in: the terminal device on stdin, stdout or
/// stderr, plus the login session. The unlocked session works only there (like
/// sudo's per-terminal tickets), so processes with no terminal, such as an MCP
/// server's commands, background jobs or anything an AI agent runs through
/// pipes, can't use it to reach this person's vaults; they need an agent key.
#[cfg(all(unix, not(test)))]
fn terminal() -> Option<String> {
    use std::os::fd::AsRawFd;
    let fds = [std::io::stdin().as_raw_fd(), std::io::stdout().as_raw_fd(), std::io::stderr().as_raw_fd()];
    let fd = fds.into_iter().find(|fd| unsafe { libc::isatty(*fd) } == 1)?;
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut st) } != 0 {
        return None;
    }
    Some(format!("{}:{}", st.st_rdev, unsafe { libc::getsid(0) }))
}

// ponytail: no per-terminal binding on Windows yet; the session is per user there.
#[cfg(all(not(unix), not(test)))]
fn terminal() -> Option<String> {
    Some("console".into())
}

// Tests run without a terminal, but as one.
#[cfg(test)]
fn terminal() -> Option<String> {
    Some("test".into())
}

pub fn home() -> PathBuf {
    std::env::var_os("PLAINTEXT_HOME").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config").join("plaintext")
    })
}

/// The OS keychain, or with `PLAINTEXT_KEYCHAIN=file` a 0600 file under
/// PLAINTEXT_HOME (for CI and headless machines without a keychain; weaker).
pub(crate) enum Store {
    /// Service and account: the item is opened at each use, as keyring 3 did (opening one connects to the Secret
    /// Service), so a caller that shrugs off a failed read still gets its store.
    Os(String, String),
    File(PathBuf),
}

impl Store {
    pub(crate) fn get(&self) -> Res<String> {
        Ok(match self {
            Store::Os(s, a) => os_entry(s, a)?.get_password()?,
            Store::File(p) => std::fs::read_to_string(p)?,
        })
    }
    /// None only when nothing is stored; any other failure is an error.
    pub(crate) fn find(&self) -> Res<Option<String>> {
        match self {
            Store::Os(s, a) => match os_entry(s, a).and_then(|e| e.get_password()) {
                Err(keyring_core::Error::NoEntry) => Ok(None),
                r => Ok(Some(r?)),
            },
            Store::File(p) => match std::fs::read_to_string(p) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                r => Ok(Some(r?)),
            },
        }
    }
    pub(crate) fn set(&self, v: &str) -> Res<()> {
        match self {
            Store::Os(s, a) => os_entry(s, a)?.set_password(v)?,
            Store::File(p) => {
                std::fs::create_dir_all(p.parent().unwrap_or(&home()))?;
                crate::write_private(p, v.as_bytes())?;
            }
        }
        Ok(())
    }
    /// Deleting what isn't there succeeds.
    pub(crate) fn delete(&self) -> Res<()> {
        match self {
            Store::Os(s, a) => match os_entry(s, a).and_then(|e| e.delete_credential()) {
                Err(keyring_core::Error::NoEntry) => Ok(()),
                r => Ok(r?),
            },
            Store::File(p) => match std::fs::remove_file(p) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                r => Ok(r?),
            },
        }
    }
}

/// An item in the OS keychain, named as keyring 3 named it (service and account on macOS, `account.service` on
/// Windows; the service, username and target=default attributes in the Secret Service), so what an older CLI kept is
/// found and an older CLI finds what this one keeps. A store per item, as keyring 3 connected per call: a Secret
/// Service that starts later is used once it's up.
pub(crate) fn os_entry(service: &str, account: &str) -> keyring_core::Result<keyring_core::Entry> {
    use keyring_core::api::CredentialStoreApi;
    #[cfg(target_os = "macos")]
    return apple_native_keyring_store::keychain::Store::new()?.build(service, account, None);
    #[cfg(windows)]
    return windows_native_keyring_store::Store::new()?.build(service, account, None);
    #[cfg(all(unix, not(target_os = "macos")))]
    return dbus_secret_service_keyring_store::Store::new()?.build(service, account, Some(&[("target", "default")].into()));
}

pub(crate) fn entry(cfg: &Config, what: &str) -> Res<Store> {
    if std::env::var("PLAINTEXT_KEYCHAIN").is_ok_and(|v| v == "file") {
        let name: String = cfg.name().chars().map(|c| if c.is_ascii_alphanumeric() || "@.-_".contains(c) { c } else { '_' }).collect();
        return Ok(Store::File(home().join("secrets").join(format!("{name} {what}"))));
    }
    Ok(Store::Os("plaintext".into(), format!("{}@{} {what}", cfg.username, cfg.server)))
}

pub fn load_accounts() -> Res<Accounts> {
    let Ok(raw) = std::fs::read(home().join("config.json")) else { return Ok(Accounts::default()) };
    // config.json from before several accounts held just one.
    Ok(serde_json::from_slice(&raw).or_else(|_| serde_json::from_slice(&raw).map(|c| Accounts { accounts: vec![c], current: 0 }))?)
}

fn save_accounts(a: &Accounts) -> Res<()> {
    std::fs::create_dir_all(home())?;
    std::fs::write(home().join("config.json"), serde_json::to_vec_pretty(a)?)?;
    Ok(())
}

/// Which account `sel` means: `user@host`, a username, or a server address.
pub fn pick(list: &[Config], sel: &str) -> Res<usize> {
    let hits: Vec<usize> = (0..list.len())
        .filter(|&i| list[i].name() == sel || list[i].username == sel || server_host(&list[i].server) == server_host(sel))
        .collect();
    match hits[..] {
        [i] => Ok(i),
        [] => Err(format!("no account {sel}; `plaintext account ls` lists them").into()),
        _ => Err(format!("{sel} matches several accounts; use username@server").into()),
    }
}

/// The account commands act on.
pub fn load_config() -> Res<Config> {
    let a = load_accounts()?;
    if a.accounts.is_empty() {
        return Err("not signed in; run `plaintext signin` or set PLAINTEXT_AGENT_KEY".into());
    }
    let i = match PICK.get() {
        Some(sel) => pick(&a.accounts, sel)?,
        None => a.current.min(a.accounts.len() - 1),
    };
    Ok(a.accounts[i].clone())
}

/// Add or update an account and make it the current one.
pub fn save_config(cfg: &Config) -> Res<()> {
    let mut a = load_accounts()?;
    a.current = a.accounts.iter().position(|c| c.name() == cfg.name()).unwrap_or_else(|| {
        a.accounts.push(cfg.clone());
        a.accounts.len() - 1
    });
    a.accounts[a.current] = cfg.clone();
    save_accounts(&a)
}

/// Sign this computer out of an account and forget its Secret Key here.
pub fn remove_account(cfg: &Config) -> Res<()> {
    let mut a = load_accounts()?;
    // The security keys' sessions end too, if this terminal has a session to do it with.
    // Its own (maybe one of them) is left for last, ended without keeping its trust.
    let st = stored(cfg);
    let own = st.as_ref().map(|st| session_id(&st.token));
    let keyed: Option<Vec<String>> = crate::seckey::load(cfg).ok().map(|k| k.keys.into_iter().map(|k| k.session).collect());
    let ids = keyed.map(|k| k.into_iter().filter(|id| Some(id) != own.as_ref()).collect::<Vec<_>>());
    if !ids.clone().map_or(Ok(false), |ids| end_sessions(cfg, ids))? {
        let ids = ids.map_or("their ids are unknown".into(), |ids| ids.join(", "));
        eprintln!("plaintext: the sessions of this computer's security keys ({ids}) couldn't be ended; they end on their own within 30 days, or end them from another device with `plaintext sessions --end ID`.");
    }
    crate::seckey::clear(cfg).map_err(|e| format!("couldn't delete this computer's security keys ({e})"))?;
    // This computer's trust token (sparing it the sign-in key) is revoked by value, so a copy of it
    // (deleted below) is no use: the session may not carry it (one from before the account's first key),
    // or be gone. The server needs no session for it; the token goes along for servers from before that.
    // Then the session ends, without keeping its trust as logging out would. Best effort, as `forget`'s.
    let h = http(&cfg.server);
    let token = st.as_ref().map(|st| st.token.as_str());
    let send = |method: &str, path: &str, body: Option<Vec<u8>>| {
        h.as_ref().ok().and_then(|h| h.send(method, path, token, body).ok()).map(|(code, _)| code)
    };
    if let Ok(t) = entry(cfg, "trust")?.get()
        && send("POST", "/v1/account/trust/revoke", Some(serde_json::to_vec(&serde_json::json!({ "trust": t }))?)).is_none_or(|code| code >= 300)
    {
        eprintln!("plaintext: this computer's trust (sparing it the sign-in key) couldn't be revoked on the server. It lapses after 90 days without a sign-in; a password change revokes it now.");
    }
    if let Some(id) = own.as_ref().filter(|_| !st.as_ref().is_some_and(|st| st.app))
        // A 401: it had ended already.
        && !send("DELETE", &format!("/v1/sessions/{id}"), None).is_some_and(|code| code < 300 || code == 401)
    {
        eprintln!("plaintext: this terminal's session ({id}) may not have been ended. It ends on its own within 30 days, or end it from another device with `plaintext sessions --end {id}`.");
    }
    forget(cfg, true)?;
    let id = entry(cfg, "secret-key")?.get().ok().and_then(|k| SecretKey::parse(&k).ok()).map(|k| account_id(&k));
    entry(cfg, "secret-key")?.delete()?;
    // Its history of generated values goes too (the sealed vault copies stay: they carry the rollback guard). Not the
    // reason to keep the account's keys when it can't.
    if let Some(Err(e)) = id.map(|id| plaintext_client::generated::clear(&home().join("vaults").join(hex::encode(&id[..8])))) {
        eprintln!("plaintext: warning: couldn't delete its history of generated values: {e}");
    }
    entry(cfg, "trust")?.delete()?;
    let cur = a.accounts.get(a.current).map(Config::name);
    a.accounts.retain(|c| c.name() != cfg.name());
    a.current = a.accounts.iter().position(|c| Some(c.name()) == cur).unwrap_or(0);
    save_accounts(&a)
}

pub fn save_secret_key(cfg: &Config, sk: &SecretKey) -> Res<()> {
    entry(cfg, "secret-key")?.set(&sk.encode())?;
    Ok(())
}

pub fn secret_key(cfg: &Config) -> Res<SecretKey> {
    let s = match entry(cfg, "secret-key")?.get() {
        Ok(s) => s,
        Err(_) => prompt("Secret Key (A1-…): ")?.to_string(),
    };
    let sk = SecretKey::parse(&s)?;
    save_secret_key(cfg, &sk)?;
    Ok(sk)
}

/// Keep the unlocked session for this terminal, ending the one it replaces
/// (unlocked in another terminal, say) so no older token stays live. `keyed`:
/// the token is a security key's (see `Stored::keyed`).
pub fn remember(cfg: &Config, s: &S, keyed: bool) -> Res<()> {
    keep(cfg, s, keyed, false)
}

fn keep(cfg: &Config, s: &S, keyed: bool, app: bool) -> Res<()> {
    let _ = forget(cfg, false); // the `set` below overwrites it, or says why it can't
    let stored = Stored {
        token: s.token.clone(),
        account_id: hex::encode(s.account.id),
        account_key: hex::encode(&s.account.account_key[..]),
        until: now() + UNLOCKED_FOR,
        terminal: terminal(),
        keyed,
        app,
    };
    entry(cfg, "session")?.set(&serde_json::to_string(&stored)?)?;
    // What's too old in the history of generated values goes from the disk.
    let _ = plaintext_client::generated::list(&account_dir(&s.account), &s.account);
    Ok(())
}

/// Forget the unlocked session on this computer and end it on the server, so the
/// token stops working even if a copy of it survives somewhere.
/// A security key's session is only forgotten here, since its key still holds
/// it, unless `end_keyed` (signing out, a password change). The desktop app's
/// session is only ever forgotten. An error only if the local copy (with its
/// Account Key) couldn't be deleted.
pub fn forget(cfg: &Config, end_keyed: bool) -> Res<()> {
    let e = entry(cfg, "session")?;
    if let Some(st) = stored(cfg).filter(|st| !st.app && (end_keyed || !st.keyed))
        && let Ok(h) = http(&cfg.server)
    {
        // Best effort: an unreachable server still gets the local copy removed.
        let _ = h.send("POST", "/v1/logout", Some(&st.token), None);
    }
    e.delete()
}

/// Let `lock` end this terminal's security key session after all (its key is gone).
pub fn unkey(cfg: &Config) {
    if let (Some(mut st), Ok(e)) = (stored(cfg).filter(|st| st.keyed), entry(cfg, "session")) {
        st.keyed = false;
        if let Ok(j) = serde_json::to_string(&st) {
            let _ = e.set(&j);
        }
    }
}

/// End these sessions (security keys') with this terminal's unlocked session,
/// ending that one last, and forget it here if it was one of them and ended.
/// False if any couldn't be ended (or there's no session here to do it with);
/// an error only if that ended session couldn't be deleted here.
pub fn end_sessions(cfg: &Config, mut ids: Vec<String>) -> Res<bool> {
    if ids.is_empty() {
        return Ok(true);
    }
    // Only what `resume` would use: unexpired, and unlocked in this terminal.
    let (Some(st), Ok(h)) = (stored(cfg).filter(|st| st.until > now() && here(st)), http(&cfg.server)) else { return Ok(false) };
    let own = session_id(&st.token);
    ids.sort_by_key(|id| *id == own);
    // Every one is tried, even after one fails.
    let ended: Vec<bool> = ids.iter().map(|id| h.send("DELETE", &format!("/v1/sessions/{id}?keep_trust=1"), Some(&st.token), None).is_ok_and(|(code, _)| code < 300)).collect();
    // Kept while its end isn't confirmed: `unkey` and `lock` still need its token.
    if ids.last() == Some(&own) && ended.last() == Some(&true) {
        entry(cfg, "session")?.delete()?;
    }
    Ok(ended.into_iter().all(|e| e))
}

/// A session's id in `plaintext sessions`: the start of its token's hash, as the server works it out.
fn session_id(token: &str) -> String {
    hex::encode(&sha256(token.as_bytes())[..8])
}

/// The id of the session stored for the account on this computer.
pub fn stored_session(cfg: &Config) -> Option<String> {
    stored(cfg).map(|st| session_id(&st.token))
}

/// Whether the account is still unlocked with this session: not locked since, nor its 12 hours over, nor unlocked with
/// the password again (`keep` ends the session that replaces).
#[cfg(unix)]
pub fn still_unlocked(cfg: &Config, token: &str) -> bool {
    stored(cfg).is_some_and(|st| st.token == token && st.until > now())
}

/// Unlocked in this terminal (not another one, and this process has one).
fn here(st: &Stored) -> bool {
    st.terminal.is_some() && st.terminal == terminal()
}

fn stored(cfg: &Config) -> Option<Stored> {
    let raw = Zeroizing::new(entry(cfg, "session").ok()?.get().ok()?);
    serde_json::from_str(&raw).ok()
}

/// A connection to an account's server, refusing plain http:// across the internet.
pub fn http(server: &str) -> Res<Http> {
    if plaintext_client::insecure_url(server) {
        return Err(format!("{server} isn't https://. Plain http:// is only allowed on this machine and private networks, because anyone on the way could take over the sign-in.").into());
    }
    Ok(Http::new(server))
}

fn resume(cfg: &Config) -> Option<S> {
    let (token, account) = unlocked(cfg)?;
    Session::resume(http(&cfg.server).ok()?, token, account).ok()
}

/// The session stored here and its account's keys, while unlocked in this terminal.
fn unlocked(cfg: &Config) -> Option<(String, Account)> {
    let st = stored(cfg)?;
    if st.until <= now() {
        // Expired: don't leave the Account Key and a live token lying around.
        let _ = forget(cfg, false);
        return None;
    }
    // Unlocked in another terminal (or this process has none): ask again here.
    if !here(&st) {
        return None;
    }
    let mut id = [0u8; 16];
    hex::decode_to_slice(&st.account_id, &mut id).ok()?;
    let key: [u8; 32] = hex::decode(&st.account_key).ok()?.try_into().ok()?;
    Some((st.token, Account { id, account_key: Zeroizing::new(key) }))
}

/// Where the person's history of generated values is, with the keys that open it, without asking the server or anyone:
/// None while locked, and never for an agent (DESIGN "Generated values").
pub fn generated() -> Option<(PathBuf, Account)> {
    if std::env::var("PLAINTEXT_AGENT_KEY").is_ok() {
        return None;
    }
    let (_, a) = unlocked(&load_config().ok()?)?;
    Some((account_dir(&a), a))
}

/// Ask at the terminal. Without one (a script, an AI tool's command) there's
/// nobody to ask, so say what to do instead.
/// A hidden prompt. rpassword writes its prompt to CONOUT$ as raw UTF-8, which Windows PowerShell 5.1's console
/// shows in its OEM codepage ("…" as "тАж"); std's stderr writes to a console as UTF-16, so print it there.
// ponytail: with stderr redirected on Windows the prompt goes to the file; WriteConsoleW to CONOUT$ if that matters.
pub fn prompt_password(msg: &str) -> std::io::Result<String> {
    if cfg!(windows) {
        eprint!("{msg}");
        return rpassword::read_password();
    }
    rpassword::prompt_password(msg)
}

pub fn prompt(msg: &str) -> Res<Zeroizing<String>> {
    prompt_password(msg).map(Zeroizing::new).map_err(|_| {
        "this needs your password and there's no terminal to ask in. Unlock in a terminal; scripts and AI tools use an agent key (plaintext agent create)".into()
    })
}

pub fn device() -> String {
    let host = std::process::Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    format!("CLI on {}", host.filter(|h| !h.is_empty()).unwrap_or_else(|| std::env::consts::OS.into()))
}

/// Sign in with the password (and the Secret Key from the keychain, or asked for).
pub fn sign_in(cfg: &Config) -> Res<S> {
    http(&cfg.server)?;
    let sk = secret_key(cfg)?;
    sign_in_with(cfg, &sk)
}

/// Sign in with this Secret Key, without saving it: a scanned code's answer is saved
/// only once the password proves it's this account's.
pub fn sign_in_with(cfg: &Config, sk: &SecretKey) -> Res<S> {
    let pw = prompt(&format!("Password for {}: ", cfg.username))?;
    let s = crate::seckey::sign_in(cfg, &derive(&pw, sk), &device(), &mut crate::seckey::Hid::default(), &mut |m: &str| prompt(m))?;
    remember(cfg, &s, false)?;
    Ok(s)
}

/// Unlock this terminal: through the desktop app when this CLI is paired with it,
/// else with a security key when one is added here, else (or if those fail) the
/// password. Never without a terminal: a prompt or touch asked for by a command
/// nobody is watching, an AI tool's say, must not open the vaults.
pub fn unlock(cfg: &Config) -> Res<S> {
    if terminal().is_some() {
        match crate::app::session(cfg) {
            Ok(Some(s)) => {
                keep(cfg, &s, false, true)?;
                return Ok(s);
            }
            Ok(None) => {}
            Err(e) => eprintln!("plaintext: {}; unlocking without the app instead", crate::clean(&e.to_string())),
        }
    }
    if terminal().is_some() && !crate::seckey::load(cfg).map(|k| k.keys).unwrap_or_default().is_empty() {
        match crate::seckey::unlock(cfg, &mut crate::seckey::Hid::default(), &mut |m: &str| prompt(m)) {
            Ok(s) => return Ok(s),
            Err(e) => eprintln!("plaintext: {}; unlocking with your password instead", crate::clean(&e.to_string())),
        }
    }
    sign_in(cfg)
}

/// Syncs, warning about a vault that couldn't push (out of storage, or another
/// device got there first) instead of failing every command over it.
fn sync(s: &mut S) -> Result<(), Error> {
    match s.sync() {
        Err(e) if e.held_back() => eprintln!("warning: {e}"),
        r => r?,
    }
    for p in &s.problems {
        eprintln!("plaintext: warning: {}", crate::clean(p));
    }
    // By id: anyone who may write can name a vault anything.
    for id in &s.unsendable {
        let name = s.vaults.get(id).or(s.hidden.get(id)).map_or("", |v| &v.meta.name);
        eprintln!("plaintext: warning: to see or drop the unsent changes to vault {}, run plaintext vault reset {id}", crate::clean(name));
    }
    // The server operator's notice, to a person at a terminal, until they say they've read it
    // (`plaintext account notice --ok`): printing it alone doesn't count, as it may scroll past.
    if s.notice.is_some() && std::io::IsTerminal::is_terminal(&std::io::stderr()) {
        eprintln!("plaintext: your server has a notice for you: run plaintext account notice to read it");
    }
    Ok(())
}

/// An unlocked, synced session: an agent from `PLAINTEXT_AGENT_KEY`, or the
/// signed-in human (asking for the password only once the keychain session lapses).
pub fn open() -> Res<S> {
    // An agent's policy is checked per vault, by each command and the client (DESIGN "Agents").
    open_blind()
}

/// `open` for an item link: the current account when it has `vault`, else whichever other account unlocked in this
/// terminal does (none is asked to unlock for it), unless one was named (`--account`).
pub fn open_with(vault: &plaintext_client::plaintext_core::api::Hex) -> Res<S> {
    let s = open()?;
    if s.vaults.contains_key(vault) || PICK.get().is_some() || std::env::var("PLAINTEXT_AGENT_KEY").is_ok() {
        return Ok(s);
    }
    let here = load_config()?.name();
    for cfg in load_accounts()?.accounts.iter().filter(|c| c.name() != here) {
        if unlocked(cfg).is_some() && let Ok(o) = open_for(cfg) && o.vaults.contains_key(vault) {
            return Ok(o);
        }
    }
    Ok(s)
}

/// `open` for an organizer agent too (DESIGN "Agents"): only for what never shows or uses contents.
pub fn open_blind() -> Res<S> {
    let mut s = open_now()?;
    wait_for_owner(&mut s)?;
    // Gone on without: what's still asked leaves the owner's Inbox, and what they allowed stays.
    done(&s);
    Ok(s)
}

/// An agent session that no longer waits (a one-shot command, a run gone on without, `plaintext mcp` ending) takes its
/// unanswered requests back, so its owner isn't asked about a vault nothing waits for.
pub fn done(s: &S) {
    if !s.waiting.is_empty() {
        let _ = s.withdraw_requests();
    }
}

/// A new session for `PLAINTEXT_AGENT_KEY`, not synced; None for a person.
fn agent_login() -> Res<Option<S>> {
    let Ok(key) = std::env::var("PLAINTEXT_AGENT_KEY") else { return Ok(None) };
    let server = std::env::var("PLAINTEXT_SERVER").map_err(|_| "set PLAINTEXT_SERVER along with PLAINTEXT_AGENT_KEY")?;
    let key = AgentKey::parse(&key)?;
    Ok(Some(Session::login(http(&server)?, &derive_agent(&key), "agent")?))
}

/// For what needs no vault (`whoami`, `request`): an agent signs in without opening its vaults, so none that asks
/// its owner first files a request in their Inbox.
pub fn open_account() -> Res<S> {
    match agent_login()? {
        Some(s) => Ok(s),
        None => open_now(),
    }
}

/// `open_blind`, without waiting for an agent's owner to let this session into the vaults that ask them first.
pub fn open_now() -> Res<S> {
    if let Some(mut s) = agent_login()? {
        if let Err(e) = sync(&mut s) {
            // Whatever it asked for before failing, nothing waits on now.
            let _ = s.withdraw_requests();
            return Err(e.into());
        }
        return Ok(s);
    }
    open_for(&load_config()?)
}

/// One of the person's accounts, unlocked and synced (`open_now` for `cfg`).
pub fn open_for(cfg: &Config) -> Res<S> {
    let mut s = match resume(cfg) {
        Some(s) => s,
        None => unlock(cfg)?,
    };
    load_snapshots(&mut s);
    match sync(&mut s) {
        Err(Error::Server(401, _)) => {
            let _ = forget(cfg, false); // unlocking replaces it
            s = unlock(cfg)?;
            load_snapshots(&mut s);
            sync(&mut s)?;
        }
        r => r?,
    }
    save(&s)?;
    Ok(s)
}

/// What an agent waits on while its owner hasn't let this session into a vault that asks them first (DESIGN
/// "Agents"), or None.
pub fn waiting(s: &S) -> Option<String> {
    let n = s.waiting.len();
    let owner = s.keyring.approver().unwrap_or("the agent's owner");
    (n > 0).then(|| {
        let vaults = if n == 1 { "1 vault stays".to_string() } else { format!("{n} vaults stay") };
        let code = plaintext_client::plaintext_core::api::session_code(&sha256(s.token.as_bytes()));
        format!("waiting for {owner} to approve this session ({code}) in their Plaintext Inbox: until then {vaults} closed to this agent")
    })
}

/// How long a command waits for its owner's approval (`wait_for_owner`), in seconds.
const OWNER_WAIT: u64 = 600;

/// Each run of an agent is a new session, so it waits here for its owner's approval rather than ask again by
/// running again. A vault turned down, or not let in in time, is left out; the rest goes on.
fn wait_for_owner(s: &mut S) -> Res<()> {
    let Some(text) = waiting(s) else { return Ok(()) };
    eprintln!("plaintext: {text} (for up to {} minutes)…", OWNER_WAIT / 60);
    let asked = s.waiting.clone();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(OWNER_WAIT);
    let owner = s.keyring.approver().unwrap_or("the agent's owner").to_string();
    while !s.waiting.is_empty() {
        if std::time::Instant::now() > until {
            eprintln!("plaintext: warning: {owner} didn't approve this session within {} minutes, so it goes on without {}; run it again to ask again", OWNER_WAIT / 60, if s.waiting.len() == 1 { "that vault" } else { "those vaults" });
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(3));
        match s.sync() {
            Err(e) if e.held_back() => {}
            Err(e) => {
                // Ending the session takes its requests off the owner's Inbox: nothing waits on them any more.
                let _ = s.logout();
                return Err(e.into());
            }
            Ok(()) => {}
        }
    }
    for p in s.problems.iter().filter(|p| p.vault.is_some_and(|v| asked.contains(&v))) {
        eprintln!("plaintext: warning: {}", crate::clean(p));
    }
    if asked.iter().any(|v| s.vaults.contains_key(v)) {
        eprintln!("plaintext: {owner} approved this session");
    }
    Ok(())
}

/// Forget every account's history of generated values on this computer, locked ones' too.
pub fn clear_generated() -> std::io::Result<()> {
    plaintext_client::generated::clear_all(&home().join("vaults"))
}

pub fn snapshot_dir(s: &S) -> PathBuf {
    account_dir(&s.account)
}

fn account_dir(a: &Account) -> PathBuf {
    home().join("vaults").join(hex::encode(&a.id[..8]))
}

fn load_snapshots(s: &mut S) {
    if let Err(e) = s.load_local(&snapshot_dir(s)) {
        eprintln!("plaintext: warning: {e}");
    }
}

/// Persist vault snapshots (agents keep none: they always pull fresh).
pub fn save(s: &S) -> Res<()> {
    if std::env::var("PLAINTEXT_AGENT_KEY").is_ok() {
        return Ok(());
    }
    Ok(s.save_local(&snapshot_dir(s))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_accounts_across_servers() {
        let c = |u: &str, s: &str| Config { server: s.into(), username: u.into() };
        let list = [c("alice", "https://vault.family.org"), c("alice", "https://vault.getplaintext.org"), c("bob", "http://10.0.0.2:8080")];
        assert_eq!(pick(&list, "alice@vault.getplaintext.org").unwrap(), 1);
        assert_eq!(pick(&list, "https://vault.family.org/").unwrap(), 0);
        assert_eq!(pick(&list, "bob").unwrap(), 2);
        assert!(pick(&list, "alice").is_err(), "ambiguous");
        assert!(pick(&list, "carol").is_err());
        // An old single-account config.json still loads.
        let old: Accounts = serde_json::from_slice::<Accounts>(br#"{"server":"https://x","username":"a"}"#)
            .or_else(|_| serde_json::from_slice(br#"{"server":"https://x","username":"a"}"#).map(|c| Accounts { accounts: vec![c], current: 0 }))
            .unwrap();
        assert_eq!(old.accounts[0].name(), "a@x");
    }
}

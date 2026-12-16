//! What this computer keeps (DESIGN "Linux desktop"):
//! - the known accounts and the settings, in the clear, in `~/.config/plaintext-desktop/settings.json` (0600);
//! - each account's Secret Key, in the Secret Service (GNOME Keyring, KWallet) so the password alone unlocks here,
//!   or, on a desktop without one, in a 0600 file next to the settings;
//! - with fingerprint or face unlock on, each account's session token and Account Key in the Secret Service, read to
//!   unlock only after fprintd matched a finger or the system's prompt (Howdy, through polkit) passed (and on sign-out,
//!   to end the session). Never in a file: without a Secret Service there's no fingerprint or face unlock.
//!
//! The password itself is never stored.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use plaintext_ffi::UnlockData;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use zeroize::Zeroizing;

/// An account this computer knows, signed in or not.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Known {
    pub id: String,
    pub server: String,
    pub username: String,
}

impl Known {
    /// `vault.example.com:8443` for `https://vault.example.com:8443`.
    pub fn host(&self) -> &str {
        self.server.split_once("://").map_or(&self.server, |(_, h)| h)
    }

    pub fn name(&self) -> String {
        format!("{}@{}", self.username, self.host())
    }
}

/// A program paired with the app (src/native.rs): the browser extension in one browser profile, which may only ask
/// questions, or the CLI (`cli`), which may only ask for a session. Only the secret's SHA-256 is kept.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Paired {
    pub id: String,
    pub name: String,
    pub hash: String,
    /// Unix seconds.
    pub added: u64,
    #[serde(default)]
    pub cli: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum GenKind {
    #[default]
    Random,
    Words,
    Pin,
}

/// The generator's settings, remembered separately for account and item passwords.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct GenOptions {
    pub kind: GenKind,
    pub length: u32,
    pub pin_length: u32,
    pub words: u32,
    pub digits: bool,
    pub symbols: bool,
    pub separator: String,
    pub capitalize: bool,
    pub number: bool,
}

impl Default for GenOptions {
    fn default() -> Self {
        GenOptions { kind: GenKind::Random, length: 20, pin_length: 6, words: 4, digits: true, symbols: true, separator: "-".into(), capitalize: false, number: false }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub accounts: Vec<Known>,
    /// 0: only a screen lock, sleep, Ctrl+L or the tray's Lock (and closing the window, with `lock_on_close`) locks.
    pub auto_lock_minutes: u32,
    pub clipboard_seconds: u32,
    pub biometrics: bool,
    /// Face unlock through Howdy and polkit: its own opt-in, off unless turned on.
    pub face_unlock: bool,
    pub recent_servers: Vec<String>,
    pub sort_recent: bool,
    /// Watchtower asks Have I Been Pwned about each password (opt-in).
    pub breach_check: bool,
    /// Items without a built-in logo show their website's own icon, asked from the site (on unless turned off).
    pub site_icons: bool,
    pub gen_account: GenOptions,
    pub gen_item: GenOptions,
    /// This computer's sessions of each account still to end, newest (the current one) last. Ids aren't secret.
    pub session_ids: HashMap<String, Vec<String>>,
    /// Where share links point; empty is getplaintext.org's page.
    pub link_page: String,
    /// The browsers and CLIs paired with the app.
    pub paired: Vec<Paired>,
    /// Closing the window leaves Plaintext running in the tray (when there's a tray to show it).
    pub keep_running: bool,
    /// With `keep_running`, closing the window also locks, as it always did before. Off by default: a lock there locked every
    /// paired browser too, though the app was still in the tray to answer them, so the browser stopped filling until
    /// the window was opened and unlocked again. The idle time, a screen lock and sleep still lock a hidden window.
    pub lock_on_close: bool,
    /// The item last opened (`ItemRef::key`), selected again when the window opens. Ids aren't secret.
    pub last_item: String,
    /// The item list's width beside the item, as last dragged (px; 0 until it's dragged).
    pub list_width: u32,
    /// Getting started (home.rs) on this computer: a file was imported or the import step dismissed, the browser step
    /// dismissed, and (in builds before the card showed a step at a time) the whole card dismissed.
    pub imported: bool,
    pub browser_dismissed: bool,
    pub setup_dismissed: bool,
    /// The file on disk couldn't be read nor moved aside: never overwrite it.
    #[serde(skip)]
    pub read_only: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            accounts: vec![],
            auto_lock_minutes: 10,
            clipboard_seconds: 90,
            biometrics: true,
            face_unlock: false,
            recent_servers: vec![],
            sort_recent: false,
            breach_check: false,
            site_icons: true,
            gen_account: GenOptions { kind: GenKind::Words, ..Default::default() },
            gen_item: GenOptions::default(),
            session_ids: HashMap::new(),
            link_page: String::new(),
            paired: vec![],
            keep_running: true,
            lock_on_close: false,
            last_item: String::new(),
            list_width: 0,
            imported: false,
            browser_dismissed: false,
            setup_dismissed: false,
            read_only: false,
        }
    }
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(fallback)
    })
}

/// `~/.config/plaintext-desktop`: settings, and Secret Keys when there's no Secret Service.
pub fn config_dir() -> PathBuf {
    std::env::var_os("PLAINTEXT_DESKTOP_HOME").map(|h| PathBuf::from(h).join("config")).unwrap_or_else(|| xdg("XDG_CONFIG_HOME", ".config").join("plaintext-desktop"))
}

/// `~/.local/share/plaintext-desktop`: the sealed vault copies.
pub fn data_dir() -> PathBuf {
    std::env::var_os("PLAINTEXT_DESKTOP_HOME").map(|h| PathBuf::from(h).join("data")).unwrap_or_else(|| xdg("XDG_DATA_HOME", ".local/share").join("plaintext-desktop"))
}

/// `$XDG_RUNTIME_DIR/plaintext-desktop` (memory-backed and this user's only), or the cache folder without one. An
/// error when it isn't a folder of this user's that only they can enter (someone else made it first in a shared
/// cache folder, say): the socket, opened attachments and icons never go into it then.
pub fn runtime_dir() -> std::io::Result<PathBuf> {
    let d = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("plaintext-desktop"))
        .unwrap_or_else(|| xdg("XDG_CACHE_HOME", ".cache").join("plaintext-desktop"));
    // Looked at without following a link: a link to a folder of this user's mustn't get that folder chmodded.
    if let Err(e) = std::fs::symlink_metadata(&d) {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(e);
        }
        std::os::unix::fs::DirBuilderExt::mode(std::fs::DirBuilder::new().recursive(true), 0o700).create(&d)?;
    }
    // SAFETY: geteuid has no preconditions and can't fail.
    let uid = unsafe { libc::geteuid() };
    let m = std::fs::symlink_metadata(&d)?;
    // Made by an older version, or with a umask that left it open: closed again, if it's ours.
    if m.is_dir() && std::os::unix::fs::MetadataExt::uid(&m) == uid {
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700))?;
    }
    owned_private(&std::fs::symlink_metadata(&d)?, uid)?;
    Ok(d)
}

/// A real folder (not a link to one), owned by `uid`, that nobody else can enter or write to.
fn owned_private(m: &std::fs::Metadata, uid: u32) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    if !m.is_dir() || m.uid() != uid || m.mode() & 0o077 != 0 {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "it isn't a folder of this user's that only they can open"));
    }
    Ok(())
}

fn private_dir(p: &PathBuf) -> std::io::Result<()> {
    std::fs::create_dir_all(p)?;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700))
}

/// Write `bytes` to a file the person picked, readable only by them: one that was there already keeps none of its
/// old mode (`mode` only applies to a new file), and gets it before the bytes go in. Someone else's file there (a
/// 0664 one in a shared group folder, say) can't be chmodded, so it's replaced with a new one of theirs, or nothing is
/// written (and it's left as it was) when that isn't allowed. A phone or a network share (gvfs) may refuse modes for
/// files that are theirs, and the save still goes through there.
pub fn write_owner_only(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let owner_only = || std::fs::Permissions::from_mode(0o600);
    // A new file is ours whatever owner the mount reports (vfat shows them all as someone's): only one that was
    // there already gets the owner check after the open.
    let mut fresh = std::fs::symlink_metadata(path).is_err();
    if let Ok(m) = std::fs::metadata(path)
        && std::fs::set_permissions(path, owner_only()).is_err()
        && m.mode() & 0o077 != 0
        && m.uid() != unsafe { libc::geteuid() }
        // One they could write to anyway: someone's read-only file stays theirs (the open below fails on it).
        && std::fs::OpenOptions::new().write(true).open(path).is_ok()
    {
        std::fs::remove_file(path)?;
        fresh = true;
    }
    // Truncated on open (an ftruncate later is something a phone's mount may not do): a file of someone else's
    // swapped in since the look above comes out empty, but none of the export goes into it.
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).create_new(fresh).mode(0o600).open(path)?;
    if f.set_permissions(owner_only()).is_err()
        && !fresh
        && let Ok(m) = f.metadata()
        && m.mode() & 0o077 != 0
        && m.uid() != unsafe { libc::geteuid() }
    {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    f.write_all(bytes)
}

/// Write `bytes` to `path` as 0600, through a temporary file so a crash never leaves half a file.
fn write_private(path: &PathBuf, bytes: &[u8]) -> std::io::Result<()> {
    private_dir(&path.parent().expect("a file in a folder").to_path_buf())?;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)
}

impl Settings {
    /// A file that doesn't parse (written by a newer version, say) is moved aside first, so the next save can't
    /// overwrite its account list.
    pub fn load() -> Settings {
        let path = config_dir().join("settings.json");
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Settings::default(),
            Err(e) => {
                eprintln!("plaintext: couldn't read {} ({e}); not saving settings this run", path.display());
                return Settings { read_only: true, ..Settings::default() };
            }
        };
        serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            // An earlier one is kept too.
            let mut bad = path.with_extension("json.bad");
            if bad.exists() {
                bad = path.with_extension(format!("json.bad.{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())));
            }
            match std::fs::rename(&path, &bad) {
                Ok(()) => {
                    eprintln!("plaintext: couldn't read {} ({e}); moved it to {}", path.display(), bad.display());
                    Settings::default()
                }
                Err(e2) => {
                    eprintln!("plaintext: couldn't read {} ({e}) nor move it aside ({e2}); not saving settings this run", path.display());
                    Settings { read_only: true, ..Settings::default() }
                }
            }
        })
    }

    pub fn save(&self) {
        if self.read_only {
            return;
        }
        let json = serde_json::to_vec_pretty(self).expect("settings serialize");
        if let Err(e) = write_private(&config_dir().join("settings.json"), &json) {
            eprintln!("plaintext: couldn't save the settings: {e}");
        }
    }
}

/// Whether this is the plaintext snap. Not just `SNAP`: classic snaps (an editor's terminal, say) pass that on to
/// whatever they start.
pub fn in_snap() -> bool {
    std::env::var_os("SNAP_NAME").is_some_and(|n| n == "plaintext")
}

/// An account id as a file name: ids are hex, and anything else can't name a file outside the folder.
pub fn safe_name(account: &str) -> String {
    account.chars().filter(char::is_ascii_alphanumeric).collect()
}

/// The Secret Service, or 0600 files where there's none (`PLAINTEXT_KEYCHAIN=file` forces them, as in the CLI).
pub struct Keychain {
    forced_file: bool,
    /// Seen working; until then it's asked again now and then, since it may start after Plaintext does.
    secret_service: std::cell::Cell<bool>,
    probed: std::cell::Cell<Option<std::time::Instant>>,
    /// Secret Keys that couldn't be stored (a keyring prompt dismissed, say): kept until Plaintext quits, so a lock
    /// before the Emergency Kit is saved doesn't lose the account.
    kept: std::cell::RefCell<HashMap<String, Zeroizing<String>>>,
}

const SERVICE: &str = "plaintext-desktop";

impl Keychain {
    pub fn new() -> Keychain {
        let forced_file = std::env::var("PLAINTEXT_KEYCHAIN").is_ok_and(|v| v == "file");
        Keychain { forced_file, secret_service: std::cell::Cell::new(false), probed: std::cell::Cell::new(None), kept: Default::default() }
    }

    /// Fingerprint and face unlock keep sessions only here.
    pub fn has_secret_service(&self) -> bool {
        self.probe(30)
    }

    /// Whether the service works, asked again at most every `wait` seconds until it has: 30 for checks that run
    /// often (a probe is a blocking D-Bus call, and starting a missing service can hang a while), 2 for reads and
    /// deletes (one action asks once), 0 before a write, so a secret never lands in a file needlessly.
    fn probe(&self, wait: u64) -> bool {
        let due = self.probed.get().is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(wait));
        if !self.secret_service.get() && !self.forced_file && due {
            // A read of an entry that isn't there answers NoEntry when the service works, an error when there is none.
            let up = matches!(keyring::Entry::new(SERVICE, "probe").and_then(|e| e.get_password()), Ok(_) | Err(keyring::Error::NoEntry));
            // From when it answered: a hung activation can take longer than the wait.
            self.probed.set(Some(std::time::Instant::now()));
            self.secret_service.set(up);
        }
        self.secret_service.get()
    }

    fn entry(account: &str, what: &str) -> keyring::Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, &format!("{account} {what}"))
    }

    fn file(account: &str) -> PathBuf {
        config_dir().join("secret-keys").join(safe_name(account))
    }

    pub fn save_secret_key(&self, account: &str, sk: &str) -> Result<(), String> {
        let r = if self.probe(0) {
            Self::entry(account, "secret-key").and_then(|e| e.set_password(sk)).map_err(|e| e.to_string())
        } else {
            write_private(&Self::file(account), sk.as_bytes()).map_err(|e| e.to_string())
        };
        let mut kept = self.kept.borrow_mut();
        match r {
            Ok(()) => kept.remove(account),
            Err(_) => kept.insert(account.to_string(), Zeroizing::new(sk.to_string())),
        };
        r
    }

    /// From the Secret Service, the file kept while there was none, or memory when neither could store it.
    pub fn secret_key(&self, account: &str) -> Option<Zeroizing<String>> {
        let stored = if self.probe(2) { Self::entry(account, "secret-key").and_then(|e| e.get_password()).ok() } else { None };
        stored.or_else(|| std::fs::read_to_string(Self::file(account)).ok()).map(Zeroizing::new).or_else(|| self.kept.borrow().get(account).cloned())
    }

    /// Only in memory: it's gone once Plaintext quits.
    pub fn secret_key_unstored(&self, account: &str) -> bool {
        self.kept.borrow().contains_key(account)
    }

    /// The in-memory copy of a Secret Key that couldn't be stored (no keyring call, unlike `secret_key`).
    pub fn unstored_secret_key(&self, account: &str) -> Option<Zeroizing<String>> {
        self.kept.borrow().get(account).cloned()
    }

    /// Keep a session for fingerprint or face unlock.
    pub fn save_session(&self, account: &str, u: &UnlockData) -> Result<(), String> {
        if !self.probe(0) {
            return Err("no Secret Service".into());
        }
        let body = Zeroizing::new(
            serde_json::json!({ "token": u.token, "accountId": B64.encode(&u.account_id), "accountKey": B64.encode(&u.account_key) }).to_string(),
        );
        Self::entry(account, "session").and_then(|e| e.set_password(&body)).map_err(|e| e.to_string())
    }

    /// To unlock, only after a fingerprint matched or the face check passed; sign-out also reads it, to end a locked account's session.
    pub fn session(&self, account: &str) -> Option<UnlockData> {
        if !self.probe(2) {
            return None;
        }
        let raw = Zeroizing::new(Self::entry(account, "session").and_then(|e| e.get_password()).ok()?);
        let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
        let b = |k: &str| v.get(k).and_then(|x| x.as_str()).and_then(|s| B64.decode(s).ok());
        Some(UnlockData { token: v.get("token")?.as_str()?.to_string(), account_id: b("accountId")?, account_key: b("accountKey")? })
    }

    pub fn has_session(&self, account: &str) -> bool {
        // Only whether it's there: no secret leaves the Secret Service for this.
        self.has_secret_service() && Self::entry(account, "session").and_then(|e| e.get_attributes()).is_ok()
    }

    pub fn forget_session(&self, account: &str) {
        if self.probe(2) {
            let _ = Self::entry(account, "session").and_then(|e| e.delete_credential());
        }
    }

    /// Sign-out: the Secret Key and the session go.
    pub fn forget(&self, account: &str) {
        self.kept.borrow_mut().remove(account);
        self.forget_session(account);
        if self.probe(2) {
            let _ = Self::entry(account, "secret-key").and_then(|e| e.delete_credential());
        }
        let _ = std::fs::remove_file(Self::file(account));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_private_folder_of_ours_holds_the_socket() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("plaintext-private-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let uid = unsafe { libc::geteuid() };
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(super::owned_private(&std::fs::symlink_metadata(&d).unwrap(), uid).is_ok());
        // Someone else's, or one others can enter, or a link to one: refused.
        assert!(super::owned_private(&std::fs::symlink_metadata(&d).unwrap(), uid + 1).is_err());
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o750)).unwrap();
        assert!(super::owned_private(&std::fs::symlink_metadata(&d).unwrap(), uid).is_err());
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = d.with_extension("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&d, &link).unwrap();
        assert!(super::owned_private(&std::fs::symlink_metadata(&link).unwrap(), uid).is_err());
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_dir_all(&d);
    }

    use super::*;

    #[test]
    fn settings_round_trip_and_defaults() {
        let s: Settings = serde_json::from_str(r#"{"auto_lock_minutes": 5}"#).unwrap();
        assert_eq!(s.auto_lock_minutes, 5);
        assert_eq!(s.clipboard_seconds, 90);
        assert_eq!(s.gen_account.kind, GenKind::Words);
        assert!(s.biometrics);
        let k = Known { id: "ab".into(), server: "https://vault.example.com:8443".into(), username: "alex".into() };
        assert_eq!(k.name(), "alex@vault.example.com:8443");
    }

    #[test]
    fn unreadable_settings_are_moved_aside() {
        let home = std::env::temp_dir().join(format!("plaintext-desktop-test-{}", std::process::id()));
        // SAFETY: the only test that sets this variable; std's env lock covers the other test that reads it.
        unsafe { std::env::set_var("PLAINTEXT_DESKTOP_HOME", &home) };
        let path = config_dir().join("settings.json");
        std::fs::create_dir_all(config_dir()).unwrap();
        std::fs::write(&path, r#"{"accounts": [], "gen_item": {"kind": "Emoji"}}"#).unwrap();
        let s = Settings::load();
        assert!(!s.read_only);
        assert!(!path.exists());
        assert!(config_dir().join("settings.json.bad").exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn picked_files_end_up_owner_only() {
        let path = std::env::temp_dir().join(format!("plaintext-owner-only-{}", std::process::id()));
        std::fs::write(&path, "an older, longer file").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_owner_only(&path, b"kit").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read(&path).unwrap(), b"kit");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn file_names_stay_in_their_folder() {
        assert!(Keychain::file("../../etc/passwd").ends_with("secret-keys/etcpasswd"));
    }

    #[test]
    fn an_unstored_secret_key_stays_in_memory_until_forgotten() {
        let k = Keychain { forced_file: true, ..Keychain::new() };
        let id = format!("unstored-test-{}", std::process::id());
        k.kept.borrow_mut().insert(id.clone(), Zeroizing::new("A3-KEY".into()));
        assert_eq!(k.secret_key(&id).as_deref().map(String::as_str), Some("A3-KEY"));
        assert!(k.secret_key_unstored(&id));
        k.forget(&id);
        assert!(k.secret_key(&id).is_none());
    }
}

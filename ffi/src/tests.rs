//! The app API end to end over real HTTP, the way the iPhone and Mac apps use it.

#[path = "../../server/src/testdir.rs"]
mod testdir;

use super::*;
use plaintext_client::Problem;

type MidMove = Option<Box<dyn FnOnce(&PlaintextApp)>>;
type Cut = Box<dyn FnOnce(&mut S)>;

thread_local! {
    /// Run between a move's new copy and the delete of its original.
    pub(super) static MID_MOVE: std::cell::Cell<MidMove> = const { std::cell::Cell::new(None) };
    /// Run right before a move's original is deleted (`delete_original`).
    pub(super) static BEFORE_DELETE: std::cell::Cell<Option<Cut>> = const { std::cell::Cell::new(None) };
    /// Run between `passkey_register`'s pull and its put.
    pub(super) static BEFORE_PUT: std::cell::Cell<Option<Cut>> = const { std::cell::Cell::new(None) };
    /// How many times `persist` ran on this thread.
    pub(super) static PERSISTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

const OFFLINE: &str = "http://127.0.0.1:9";

/// A proxy to `upstream` that answers 503 to the requests starting with `fail`
/// ("" fails all of them, "PUT " only pushes).
fn failing(upstream: &str, fail: &'static str) -> String {
    proxy(upstream, fail, false, None)
}

/// `failing`, but the failed requests still reach `upstream`: their answer is lost.
fn unanswered(upstream: &str, fail: &'static str) -> String {
    proxy(upstream, fail, true, None)
}

/// `failing` for pushes, but the first one goes through, right after `first` ran.
fn conflicting(upstream: &str, first: impl FnOnce() + Send + 'static) -> String {
    proxy(upstream, "PUT ", false, Some(Box::new(first)))
}

fn proxy(upstream: &str, fail: &'static str, forward: bool, first: Option<Box<dyn FnOnce() + Send>>) -> String {
    proxy_counted(upstream, fail, forward, first, Default::default(), Default::default())
}

type Counter = Arc<std::sync::atomic::AtomicU64>;

/// A proxy to `upstream` that counts the requests it sees and holds each one for
/// `delay` ms, like a server far away (`action_budget`). Returns the count, and
/// the delay to change.
fn counting(upstream: &str, delay: u64) -> (String, Counter, Counter) {
    let (seen, wait) = (Counter::default(), Arc::new(std::sync::atomic::AtomicU64::new(delay)));
    (proxy_counted(upstream, "never", false, None, seen.clone(), wait.clone()), seen, wait)
}

fn proxy_counted(upstream: &str, fail: &'static str, forward: bool, mut first: Option<Box<dyn FnOnce() + Send>>, seen: Counter, delay: Counter) -> String {
    use std::io::{BufRead, Read, Write};
    let up = upstream.trim_start_matches("http://").to_string();
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let mut r = std::io::BufReader::new(c);
            let (mut head, mut len) = (String::new(), 0);
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
                if !lower.starts_with("connection:") {
                    head.push_str(&line);
                }
            }
            let mut body = vec![0; len];
            let _ = r.read_exact(&mut body);
            seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(delay.load(std::sync::atomic::Ordering::SeqCst)));
            let mut failed = head.starts_with(fail);
            if let Some(f) = first.take_if(|_| failed) {
                f();
                failed = false;
            }
            let mut reply = Vec::new();
            if !failed || forward {
                // One request per connection, so every request is looked at.
                let mut u = std::net::TcpStream::connect(&up).unwrap();
                let _ = u.write_all(format!("{head}connection: close\r\n\r\n").as_bytes());
                let _ = u.write_all(&body);
                let _ = u.read_to_end(&mut reply);
            }
            if failed {
                reply = b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_vec();
            }
            let _ = r.into_inner().write_all(&reply);
        }
    });
    url
}

fn lock_mid_move() {
    MID_MOVE.set(Some(Box::new(|app| app.lock(false))));
}

fn server() -> String {
    server_with(plaintext_server::Config { setup_code: Some("setup-code".into()), ..Default::default() })
}

fn server_with(cfg: plaintext_server::Config) -> String {
    server_at(cfg).0
}

/// `server_with`, and where its database is.
fn server_at(cfg: plaintext_server::Config) -> (String, PathBuf) {
    let path = testdir::dir().join(format!("plaintext-ffi-{}.db", hex::encode(core::crypto::random::<8>())));
    let at = path.clone();
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async move {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(l.local_addr().unwrap()).unwrap();
            plaintext_server::serve(l, db, cfg).await.unwrap();
        });
    });
    (format!("http://{}", rx.recv().unwrap()), at)
}

/// The 1PUX fixture zipped the way 1Password exports it.
fn onepux_fixture() -> Vec<u8> {
    use std::io::Write;
    let mut buf = std::io::Cursor::new(Vec::new());
    let mut z = zip::ZipWriter::new(&mut buf);
    let o = zip::write::SimpleFileOptions::default();
    z.start_file("export.attributes", o).unwrap();
    z.write_all(br#"{"version":3,"description":"1Password Unencrypted Export","createdAt":1700000000}"#).unwrap();
    z.start_file("files/oakiw7lqbp53fgqrxrk63su2gu__keepassxc.png", o).unwrap();
    z.write_all(b"\x89PNG logo").unwrap();
    z.start_file("export.data", o).unwrap();
    z.write_all(include_bytes!("../../client/tests/fixtures/export.data")).unwrap();
    z.finish().unwrap();
    buf.into_inner()
}

fn app() -> (PlaintextApp, PathBuf) {
    let dir = testdir::dir().join(format!("plaintext-app-{}", hex::encode(core::crypto::random::<8>())));
    (PlaintextApp::new(dir.to_string_lossy().into(), "test".into()), dir)
}

/// A new passkey saved as a prompt does when nobody picks another place; with an `account`, in a new login there.
fn register(app: &PlaintextApp, account: Option<String>, rp_id: String, rp_name: String, user_name: String, user_handle: Vec<u8>, prf_salts: Vec<Vec<u8>>) -> Res<PasskeyRegistration> {
    let places = app.passkey_places(rp_id.clone(), rp_name.clone(), user_name.clone(), user_handle.clone(), String::new());
    let place = places.into_iter().find(|p| account.as_ref().map_or(p.picked, |a| p.account == *a && p.item.is_empty())).ok_or(PlaintextError::Locked)?;
    app.passkey_register(place, rp_id, rp_name, user_name, user_handle, prf_salts)
}

#[test]
fn formats_round_trip() {
    let sk = SecretKey::generate().encode();
    let code = device_code("https://vault.example.com:8443".into(), "alice.b".into(), sk.to_lowercase());
    assert_eq!(parse_device_code(code), Some(DeviceCode { server: "https://vault.example.com:8443".into(), username: "alice.b".into(), secret_key: sk.clone() }));
    assert_eq!(parse_device_code("plaintext:device:alice:A1-nope:https://x".into()), None);
    assert_eq!(parse_device_code(device_code("http://evil.example".into(), "alice".into(), sk.clone())), None, "no plain http to public hosts");
    assert!(parse_device_code(device_code("http://192.168.1.5:8080".into(), "alice".into(), sk.clone())).is_some());
    let link = invite_link("http://10.0.0.2:8080".into(), "ab.cd.alice.123456".into());
    assert_eq!(parse_invite_link(link), Some(InviteLink { server: Some("http://10.0.0.2:8080".into()), code: "ab.cd.alice.123456".into() }));
    assert_eq!(parse_invite_link(" setup-code ".into()).unwrap().code, "setup-code");
    let t = item_template("card".into());
    assert!(t.sections[0].fields.iter().any(|f| f.label == "Number" && f.kind == "card_number"));
    assert_eq!(item_kinds()[0].id, "login");
    let totp = totp_code("otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&period=60".into()).unwrap();
    assert_eq!((totp.code.len(), totp.period), (6, 60));
    assert!(password_strength("hunter2".into()).level == 0 && password_strength(generate_password(Recipe::Random { length: 20, digits: true, symbols: true })).level == 3);
}

#[test]
fn server_addresses() {
    let ok = |a: &str, url: &str, insecure: bool| assert_eq!(server_address(a.into()).unwrap(), ServerAddress { url: url.into(), insecure }, "{a}");
    ok("vault.example.com", "https://vault.example.com", false);
    ok(" HTTPS://Vault.Example.com:8443/ ", "https://vault.example.com:8443", false);
    ok("http://localhost:7878", "http://localhost:7878", true);
    ok("http://192.168.1.20", "http://192.168.1.20", true);
    ok("http://100.101.102.103:8080", "http://100.101.102.103:8080", true);
    ok("http://nas.local", "http://nas.local", true);
    ok("http://vault.tail1234.ts.net", "http://vault.tail1234.ts.net", true);
    ok("http://[::1]:7878", "http://[::1]:7878", true);
    ok("203.0.113.5:8443", "https://203.0.113.5:8443", false);
    for bad in ["http://vault.example.com", "http://8.8.8.8", "ftp://x", "", "user@host", "two words"] {
        assert!(server_address(bad.into()).is_err(), "{bad}");
    }
}

/// A self-hosted server with no setup code: the first account needs no code or
/// invite and is the admin; everyone after it needs an invite.
#[test]
fn first_account_on_a_fresh_server() {
    let url = server_with(plaintext_server::Config::default());
    let info = server_info(url.clone()).unwrap();
    assert!(info.first && !info.setup && !info.open);
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "alice pw".into(), None).unwrap();
    assert!(r.account.admin && r.warning.is_none());
    // The app tells an account it already has from its Secret Key alone, before signing in.
    assert_eq!(secret_key_account(r.secret_key.to_lowercase()).unwrap(), r.account.id);
    assert!(secret_key_account("nope".into()).is_err());
    assert!(!server_info(url.clone()).unwrap().first);
    let (bob, bdir) = app();
    assert!(bob.signup(url, "bob".into(), "bob pw".into(), None).is_err(), "the second account needs an invite");
    let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(bdir));
}

/// Right after signup the app saves a login for the account in its Account vault,
/// with the Emergency Kit attached; a refused save leaves nothing behind.
#[test]
fn account_login_after_signup() {
    let url = server_with(plaintext_server::Config::default());
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "alice pw".into(), None).unwrap();
    let a = r.account.id.clone();
    let set = |base: String| alice.acct(&a).unwrap().session.lock().unwrap().t.base = base;
    // Pushes refused: an error, and no copy waits to go out with the next sync.
    set(failing(&url, "PUT "));
    assert!(alice.save_account_login(a.clone(), "alice pw".into(), r.secret_key.clone(), Some(b"%PDF kit".to_vec())).is_err());
    set(url.clone());
    alice.sync(a.clone()).unwrap();
    assert!(alice.items(None, None, "".into(), false).is_empty());

    assert!(alice.save_account_login(a.clone(), "alice pw".into(), r.secret_key.clone(), Some(b"%PDF kit".to_vec())).unwrap());
    let rows = alice.items(None, None, "".into(), false);
    let host = url.trim_start_matches("http://");
    assert!(rows.len() == 1 && rows[0].title == format!("Plaintext ({host})"), "{:?}", rows.iter().map(|r| &r.title).collect::<Vec<_>>());
    let vaults = alice.vaults();
    let account = vaults.iter().find(|v| v.is_account).unwrap().id.clone();
    // Never shared or left; Personal is where new items still go.
    assert!(vaults.len() == 2 && vaults.iter().all(|v| v.is_default != v.is_account), "{:?}", vaults.iter().map(|v| (&v.name, v.is_default, v.is_account)).collect::<Vec<_>>());
    assert_eq!(rows[0].vault_id, account);
    let it = alice.item(a.clone(), account.clone(), rows[0].id.clone()).unwrap();
    assert_eq!((it.kind.as_str(), it.username.as_str(), it.password.as_str()), ("login", "alice", "alice pw"));
    assert_eq!(it.urls, vec![url.clone()]);
    // Offered on the server's own host only, not elsewhere on its site.
    let (vid, iid) = (hex_id(&account).unwrap(), hex_id(&rows[0].id).unwrap());
    assert!(alice.acct(&a).unwrap().session.lock().unwrap().vaults[&vid].get(&iid).unwrap().exact_host);
    let f = &it.sections[0].fields[0];
    assert_eq!((f.label.as_str(), f.kind.as_str(), f.value.as_str()), ("Secret Key", "concealed", r.secret_key.as_str()));
    assert_eq!(it.files[0].name, "Plaintext Emergency Kit - alice.pdf");
    assert_eq!(alice.download_file(a.clone(), account.clone(), rows[0].id.clone(), it.files[0].id.clone()).unwrap(), b"%PDF kit");
    // No kit (it didn't render): the login alone.
    assert!(!alice.save_account_login(a.clone(), "alice pw".into(), r.secret_key, None).unwrap());
    // The breach check never asks about the account password: not for its login, nor an item that shares it, even
    // with the login in Recently Deleted.
    let personal = vaults.iter().find(|v| v.is_default).unwrap().id.clone();
    let ids: Vec<String> = [("Same", "alice pw"), ("Other", "other pw")]
        .map(|(title, pw)| {
            let mut it = item_template("login".into());
            (it.title, it.password) = (title.into(), pw.into());
            alice.put_item(a.clone(), personal.clone(), None, it).unwrap()
        })
        .into();
    let breach = || alice.breach_items().into_iter().map(|s| s.title).collect::<Vec<_>>();
    assert_eq!(breach(), ["Other"]);
    alice.trash_item(a.clone(), account.clone(), rows[0].id.clone()).unwrap();
    assert_eq!(breach(), ["Other"]);
    // Read again as it's asked about: one given the account password since the list was made is skipped too.
    let password = |id: &String| alice.breach_password(a.clone(), personal.clone(), id.clone());
    assert_eq!((password(&ids[0]), password(&ids[1]).as_deref()), (None, Some("other pw")));
    let mut other = alice.item(a.clone(), personal.clone(), ids[1].clone()).unwrap();
    other.password = "alice pw".into();
    alice.put_item(a.clone(), personal.clone(), Some(ids[1].clone()), other).unwrap();
    assert_eq!(password(&ids[1]), None);
    // Another open account's login kept in this one's vaults (moved, or saved by hand): skipped too, with what shares it.
    alice.signup(url.clone(), "bob".into(), "bob pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap();
    let bobs: Vec<String> = [("Bob", "bob", "bob pw"), ("Shares Bob's", "", "bob pw"), ("Kept", "", "kept pw")]
        .map(|(title, user, pw)| {
            let mut it = item_template("login".into());
            (it.title, it.username, it.password, it.urls) = (title.into(), user.into(), pw.into(), vec![url.clone()]);
            alice.put_item(a.clone(), personal.clone(), None, it).unwrap()
        })
        .into();
    assert_eq!(breach(), ["Kept"]);
    assert_eq!(bobs.iter().map(password).collect::<Vec<_>>(), [None, None, Some("kept pw".into())]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn app_end_to_end() {
    let url = server();
    assert_eq!(server_info(format!("{url}/")).unwrap(), ServerInfo { version: server_info(url.clone()).unwrap().version, open: false, setup: true, first: true });
    assert!(matches!(server_info("http://127.0.0.1:9".into()), Err(PlaintextError::Network { .. })));

    // Signup with the setup code; the account and its default vault are ready.
    let (alice, adir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id.clone();
    assert!(r.account.admin && !r.account.pending && r.account.username == "alice");
    assert!(!server_info(url.clone()).unwrap().setup);
    let personal = alice.vaults().into_iter().find(|v| v.is_default).unwrap().id;

    // A login with a field carrying properties from a newer app: edits keep them.
    let mut login = item_template("login".into());
    login.title = "GitHub".into();
    login.username = "alice".into();
    login.password = "first-password-123".into();
    login.sections = vec![SectionData {
        title: "Extra".into(),
        fields: vec![FieldData { label: "Recovery".into(), kind: "concealed".into(), value: "r-code".into(), extra_json: r#"{"future":1}"#.into() }],
    }];
    let id = alice.put_item(a.clone(), personal.clone(), None, login).unwrap();
    let mut edit = alice.item(a.clone(), personal.clone(), id.clone()).unwrap();
    assert_eq!(edit.sections[0].fields[0].extra_json, r#"{"future":1}"#);
    edit.password = "second-password-456".into();
    alice.put_item(a.clone(), personal.clone(), Some(id.clone()), edit).unwrap();
    let got = alice.item(a.clone(), personal.clone(), id.clone()).unwrap();
    assert_eq!((got.password_history.len(), got.history.len()), (1, 1));
    assert_eq!(got.sections[0].fields[0].extra_json, r#"{"future":1}"#);
    alice.set_flags(a.clone(), personal.clone(), id.clone(), true, false).unwrap();
    assert_eq!(alice.item(a.clone(), personal.clone(), id.clone()).unwrap().history.len(), 1, "favoriting makes no version");
    alice.keep_password(a.clone(), personal.clone(), id.clone(), "generated-789".into()).unwrap();
    let kept = alice.item(a.clone(), personal.clone(), id.clone()).unwrap();
    assert_eq!((kept.password.as_str(), kept.password_history[0].password.as_str()), ("second-password-456", "generated-789"));
    assert_eq!(kept.history.len(), 1, "keeping a password makes no version");
    let h = alice.item_history(a.clone(), personal.clone(), id.clone()).unwrap();
    assert_eq!(h.iter().map(|e| (e.changes.clone(), e.version)).collect::<Vec<_>>(), [(vec!["Password changed".to_string(), "Added to Favorites".into()], None), (vec!["Created".to_string()], Some(0))]);
    let v = alice.item_version(a.clone(), personal.clone(), id.clone(), 0).unwrap();
    assert_eq!((v.password.as_str(), v.sections[0].fields[0].value.as_str()), ("first-password-123", "r-code"));
    assert!(alice.item_version(a.clone(), personal.clone(), id.clone(), 1).is_err());
    assert_eq!(alice.item_version_at(a.clone(), personal.clone(), id.clone(), got.history[0].updated).unwrap(), v);
    assert!(alice.item_version_at(a.clone(), personal.clone(), id.clone(), 1).is_err(), "no version saved then");
    assert!(alice.restore_version_at(a.clone(), personal.clone(), id.clone(), 1).is_err(), "no version saved then");
    alice.restore_version_at(a.clone(), personal.clone(), id.clone(), got.history[0].updated).unwrap();
    assert_eq!(alice.item(a.clone(), personal.clone(), id.clone()).unwrap().password, "first-password-123");
    assert_eq!(alice.items(None, None, "git".into(), false).len(), 1);
    // Recently Deleted: out of the lists, tags and export; edits and old versions
    // leave it there; restoring puts it back in Archive, where it was.
    alice.set_flags(a.clone(), personal.clone(), id.clone(), false, true).unwrap();
    alice.trash_item(a.clone(), personal.clone(), id.clone()).unwrap();
    assert!(alice.items(None, None, "git".into(), false).is_empty() && alice.items(None, None, "git".into(), true).is_empty());
    assert!(!String::from_utf8(alice.export_items(None, None).unwrap()).unwrap().contains("GitHub"));
    let t = alice.trashed_items("git".into());
    assert!(t.len() == 1 && t[0].trashed > 0 && t[0].archived);
    let mut edit = alice.item(a.clone(), personal.clone(), id.clone()).unwrap();
    edit.notes = "edited while deleted".into();
    alice.put_item(a.clone(), personal.clone(), Some(id.clone()), edit).unwrap();
    alice.restore_version(a.clone(), personal.clone(), id.clone(), 0).unwrap();
    assert_eq!(alice.trashed_items("".into())[0].trashed, t[0].trashed, "still in Recently Deleted, from the same day");
    alice.restore_item(a.clone(), personal.clone(), id.clone()).unwrap();
    assert!(alice.trashed_items("".into()).is_empty());
    let back = alice.items(None, None, "git".into(), true);
    assert!(back.len() == 1 && back[0].trashed == 0);
    alice.set_flags(a.clone(), personal.clone(), id.clone(), false, false).unwrap();
    assert!(alice.items(None, None, "first-password".into(), false).is_empty(), "search never matches secrets");

    // Attachments, and moving an item re-encrypts them for the new vault.
    let stale = alice.item(a.clone(), personal.clone(), id.clone()).unwrap();
    alice.attach_file(a.clone(), personal.clone(), id.clone(), "codes.txt".into(), b"recovery codes".to_vec()).unwrap();
    alice.attach_file(a.clone(), personal.clone(), id.clone(), "../../evil.plist".into(), b"x".to_vec()).unwrap();
    // An editor opened before the attach saves: the files stay.
    alice.put_item(a.clone(), personal.clone(), Some(id.clone()), stale).unwrap();
    let files = alice.item(a.clone(), personal.clone(), id.clone()).unwrap().files;
    assert_eq!(files.len(), 2, "an edit keeps files attached meanwhile");
    assert!(!files[1].name.contains('/'), "{}", files[1].name);
    alice.remove_file(a.clone(), personal.clone(), id.clone(), files[1].id.clone()).unwrap();
    assert_eq!(alice.item(a.clone(), personal.clone(), id.clone()).unwrap().files.len(), 1);
    let work = alice.create_vault(a.clone(), "Work".into()).unwrap();
    let moved = alice.move_item(a.clone(), personal.clone(), id.clone(), a.clone(), work.clone()).unwrap();
    let f = alice.item(a.clone(), work.clone(), moved.clone()).unwrap().files[0].id.clone();
    assert_eq!(alice.download_file(a.clone(), work.clone(), moved.clone(), f).unwrap(), b"recovery codes");

    // 1PUX import: what it would do first, then with progress.
    let parts = alice.import_preview(a.clone(), ImportFormat::OnePux, onepux_fixture()).unwrap();
    let to: Vec<_> = parts.iter().map(|p| (p.name.as_str(), p.attachments, p.vault.clone())).collect();
    assert_eq!(to, [("Personal", 1, Some(personal.clone())), ("Shared", 0, None)]);
    assert_eq!(parts.iter().map(|p| p.items).sum::<u32>(), 8);
    struct Steps(std::sync::Mutex<Vec<ImportStep>>);
    impl ImportListener for std::sync::Arc<Steps> {
        fn progress(&self, step: ImportStep) -> bool {
            self.0.lock().unwrap().push(step);
            true
        }
    }
    let steps = std::sync::Arc::new(Steps(Default::default()));
    let done = alice.import_items_with_progress(a.clone(), ImportFormat::OnePux, onepux_fixture(), None, Box::new(steps.clone())).unwrap();
    assert_eq!((done.items, done.stopped), (8, false));
    let steps = steps.0.lock().unwrap();
    assert_eq!(steps.first().unwrap().stage, ImportStage::Vaults);
    let last = steps.last().unwrap();
    assert_eq!((last.stage, last.done, last.total), (ImportStage::Sync, 2, 2));
    assert!(steps.iter().any(|s| s.stage == ImportStage::Attachments && s.done == 1 && s.total == 1 && s.bytes == s.bytes_total));
    assert!(alice.vaults().iter().any(|v| v.name == "Shared"));

    // Export: one vault, or everything, as Bitwarden JSON the importer reads back.
    let one: serde_json::Value = serde_json::from_slice(&alice.export_items(Some(a.clone()), Some(work.clone())).unwrap()).unwrap();
    assert_eq!(one["items"].as_array().unwrap().len(), 1);
    assert_eq!(one["items"][0]["login"]["password"], "first-password-123");
    let all = alice.export_items(None, None).unwrap();
    assert_eq!(import::bitwarden(&all).unwrap().iter().map(|v| v.items.len()).sum::<usize>(), alice.rows.read().unwrap().len());
    assert!(matches!(alice.export_items(Some(a.clone()), Some("00".repeat(16))), Err(PlaintextError::NotFound { .. })));
    assert!(matches!(app().0.export_items(None, None), Err(PlaintextError::Locked)), "locked: no empty file");

    // Credential Exchange, as Apple's import hands it over: passkeys come along.
    let cxf = include_bytes!("../../client/tests/fixtures/cxf-apple.json").to_vec();
    let ir = alice.import_items(a.clone(), ImportFormat::Cxf, cxf, None).unwrap();
    assert_eq!((ir.items, ir.warning), (6, None));
    let odd = br#"{"items":[{"id":"aQ","title":"Scan","credentials":[{"type":"file","id":"Zg","name":"a.pdf","decryptedSize":1,"integrityHash":"AA"}]}]}"#;
    assert!(alice.import_items(a.clone(), ImportFormat::Cxf, odd.to_vec(), None).unwrap().warning.unwrap().starts_with("1 credential couldn't"));
    assert!(alice.rows.read().unwrap().iter().any(|r| r.item.passkeys.iter().any(|p| p.rp_id == "example.com")));

    // Invite bob with a link: both sides end up verified.
    let link = alice.add_by_link(a.clone(), false, None, vec![]).unwrap();
    let (bob, _) = app();
    let b = bob.signup(url.clone(), "bob".into(), "bob pw".into(), Some(link)).unwrap().account.id;
    alice.sync(a.clone()).unwrap();
    assert!(alice.is_verified(a.clone(), "bob".into()) && bob.is_verified(b.clone(), "alice".into()));
    alice.share_vault(a.clone(), work.clone(), "Bob".into(), Role::Writer, None).unwrap();
    bob.sync(b.clone()).unwrap();
    assert_eq!(bob.items(None, Some(work.clone()), "".into(), false)[0].title, "GitHub");
    // A vault bob can only view: his edits are refused instead of queueing forever.
    let view = alice.create_vault(a.clone(), "View".into()).unwrap();
    alice.share_vault(a.clone(), view.clone(), "bob".into(), Role::Reader, None).unwrap();
    bob.sync(b.clone()).unwrap();
    assert!(matches!(bob.put_item(b.clone(), view.clone(), None, item_template("login".into())), Err(PlaintextError::ReadOnly)));
    let members = alice.members(a.clone(), work.clone()).unwrap();
    assert!(members[0].is_me && members.iter().any(|m| m.username == "bob" && m.verified && m.role == Role::Writer));

    // A third user verifies alice by scanning her QR.
    let carol_invite = alice.add_by_link(a.clone(), false, None, vec![]).unwrap();
    let code = parse_invite_link(carol_invite).unwrap().code;
    let (carol, _) = app();
    let c = carol.signup(url.clone(), "carol".into(), "carol pw".into(), Some(code.split('.').take(2).collect::<Vec<_>>().join("."))).unwrap().account.id;
    assert!(!carol.is_verified(c.clone(), "alice".into()));
    assert_eq!(carol.verify_scanned(c.clone(), alice.my_verify_code(a.clone()).unwrap()).unwrap(), "alice");
    assert!(carol.is_verified(c.clone(), "alice".into()));
    assert!(matches!(carol.verify_scanned(c.clone(), "plaintext:verify:bob:000000000000000000000000".to_string()), Err(PlaintextError::KeyChanged { .. })));
    assert!(!carol.acct(&c).unwrap().session.lock().unwrap().keyring.contacts.contains_key("bob"), "a mismatched scan pins nothing");

    // Inbox and links.
    alice.send_item(a.clone(), work.clone(), moved.clone(), "bob".into(), None).unwrap();
    let inbox = bob.inbox(b.clone()).unwrap();
    assert!(matches!(&inbox[0].content, InboxContent::Item { item } if item.title == "GitHub"));
    assert!(matches!(bob.save_from_inbox(b.clone(), inbox[0].id.clone(), Some(view.clone())), Err(PlaintextError::ReadOnly)));
    assert!(!bob.acct(&b).unwrap().session.lock().unwrap().vaults[&hex_id(&view).unwrap()].has_changes(), "a refused save queues nothing");
    bob.save_from_inbox(b.clone(), inbox[0].id.clone(), None).unwrap();
    assert!(bob.inbox(b.clone()).unwrap().is_empty());
    // Who has access, for the Inbox to skip vaults an agent is in already: access that ran out doesn't count.
    let has = |v: &str| alice.vaults().into_iter().find(|x| x.id == v).unwrap().with_access.contains(&"bob".to_string());
    assert!(has(&work) && has(&view));
    alice.share_vault(a.clone(), view.clone(), "bob".into(), Role::Reader, Some(now() + 3600)).unwrap();
    assert!(has(&view), "access that hasn't run out yet counts");
    // Already past, so no sleep races a slow runner's clock.
    alice.share_vault(a.clone(), view.clone(), "bob".into(), Role::Reader, Some(now() - 1)).unwrap();
    assert!(has(&work) && !has(&view) && alice.vaults().iter().any(|v| v.id == view && v.members.contains(&"bob".to_string())));
    // The Inbox's grant only adds: a writer stays one, and access that ran out is given again.
    let role = |v: &str| alice.members(a.clone(), v.into()).unwrap().into_iter().find(|m| m.username == "bob").map(|m| m.role);
    assert!(matches!(alice.add_member(a.clone(), work.clone(), "bob".into(), Role::Reader), Err(PlaintextError::Invalid { message }) if message.contains("already has access to Work")));
    assert_eq!(role(&work), Some(Role::Writer));
    alice.add_member(a.clone(), view.clone(), " Bob ".into(), Role::Reader).unwrap();
    assert!(has(&view) && role(&view) == Some(Role::Reader));
    let parts: Vec<String> = alice.share_parts(a.clone(), work.clone(), moved.clone()).into_iter().map(|p| p.id).collect();
    assert!(parts.contains(&"password".to_string()), "{parts:?}");
    let link = alice.create_link(a.clone(), work.clone(), moved.clone(), parts.clone(), "https://vault.family.org/s/".into(), 3600, true).unwrap();
    assert!(link.starts_with(&format!("https://vault.family.org/s/#{url}/")), "{link}");
    assert!(alice.create_link(a.clone(), work.clone(), moved.clone(), parts, "".into(), 3600, true).unwrap().starts_with("https://getplaintext.org/s/#"));
    assert!(alice.create_link(a.clone(), work.clone(), moved.clone(), vec!["field/9/9/gone".into()], "".into(), 3600, true).is_err(), "a field that's gone");
    // Both are in the account's list, until it deletes one.
    let mine = alice.links(a.clone()).unwrap();
    let l = mine.iter().find(|l| l.url.as_ref() == Some(&link)).unwrap();
    assert!(mine.len() == 2 && l.title.is_some() && l.shows.contains(&"Password".into()) && l.views_left == Some(1));
    alice.delete_link(a.clone(), l.id.clone()).unwrap();
    assert_eq!(alice.links(a.clone()).unwrap().len(), 1);

    // An agent made from the app, and its request in the owner's inbox.
    let made = alice.create_agent(a.clone(), "Deploy-Bot".into(), work.clone(), Role::Reader, Some(now() + 3600)).unwrap();
    assert!(made.key.starts_with("ptk_") && made.warning.is_none());
    // An organizer is always a writer, and says so.
    assert!(alice.create_organizer(a.clone(), "tidy".into(), work.clone(), None).unwrap().warning.is_none());
    let agents = alice.agents(a.clone()).unwrap();
    assert_eq!((agents[0].name.as_str(), agents[0].access[0].role, agents[0].organizer), ("deploy-bot", Role::Reader, false));
    assert_eq!((agents[1].name.as_str(), agents[1].access[0].role, agents[1].organizer), ("tidy", Role::Writer, true));

    // Restart: unlock from the keychain data, also with the server unreachable.
    alice.lock(false);
    assert!(!alice.is_unlocked() && alice.vaults().is_empty() && matches!(alice.sync(a.clone()), Err(PlaintextError::Locked)));
    alice.resume(url.clone(), r.unlock.clone().unwrap()).unwrap();
    assert!(alice.items(None, None, "github".into(), false).len() == 1);
    alice.lock(false);
    alice.resume("http://127.0.0.1:9".into(), r.unlock.clone().unwrap()).unwrap();
    assert_eq!(alice.items(None, Some(work.clone()), "".into(), false).len(), 1, "offline from the device's copies");
    // A move that can't reach the server leaves no copy in the target to go out later.
    let plain = alice.items(Some(a.clone()), Some(personal.clone()), "".into(), false).into_iter().find(|i| alice.item(a.clone(), personal.clone(), i.id.clone()).unwrap().files.is_empty()).unwrap();
    assert!(matches!(alice.move_item(a.clone(), personal.clone(), plain.id.clone(), a.clone(), work.clone()), Err(PlaintextError::Network { .. })));
    // Share links have no copy here to sync later, so offline doesn't say so.
    let make = alice.create_link(a.clone(), work.clone(), moved.clone(), vec!["password".into()], "".into(), 3600, true);
    for e in [alice.delete_link(a.clone(), l.id.clone()).unwrap_err(), alice.links(a.clone()).err().unwrap(), make.unwrap_err()] {
        assert!(e.to_string().starts_with("Couldn't reach your Plaintext server. Check"), "{e}");
    }
    assert_eq!(alice.items(None, Some(work.clone()), "".into(), false).len(), 1);
    assert!(alice.item(a.clone(), personal.clone(), plain.id).is_ok());
    alice.set_flags(a.clone(), work.clone(), moved.clone(), false, true).unwrap();
    assert!(alice.accounts()[0].pending);
    alice.lock(false);
    alice.resume(url.clone(), r.unlock.clone().unwrap()).unwrap();
    assert!(!alice.accounts()[0].pending, "the offline edit went out");
    bob.sync(b.clone()).unwrap();
    assert!(bob.items(None, Some(work.clone()), "".into(), true)[0].archived);

    // A new device signs in with the Secret Key; the wrong password says so.
    let (phone, _) = app();
    assert!(matches!(phone.login(url.clone(), r.secret_key.clone(), "nope".into()), Err(PlaintextError::WrongPassword)));
    let p = phone.login(url.clone(), r.secret_key.clone(), "alice pw".into()).unwrap().account.id;
    assert_eq!(p, a, "the same account");
    assert!(phone.is_verified(p.clone(), "bob".into()));
    assert_eq!(phone.sessions(p.clone()).unwrap().len(), 2, "the first device and this one");
    // Signed out by the server: forget keeps the device's copies; resume says so and stays locked.
    let unlock = phone.unlock_data(p.clone()).unwrap();
    phone.forget(p.clone());
    assert!(!phone.is_unlocked());
    phone.resume(url.clone(), unlock.clone()).unwrap();
    phone.lock(true);
    for _ in 0..50 {
        if alice.sessions(a.clone()).unwrap().len() == 1 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(alice.sessions(a.clone()).unwrap().len(), 1, "locking with nothing to resume from ends the session");
    assert!(matches!(phone.resume(url.clone(), unlock), Err(PlaintextError::SignedOut)));
    assert!(!phone.is_unlocked());
    let p = phone.login(url.clone(), r.secret_key.clone(), "alice pw".into()).unwrap().account.id;
    phone.sign_out(p, url.clone(), None, vec![]);
    assert!(!phone.is_unlocked());
    let _ = std::fs::remove_dir_all(adir);
}

/// A lock between a move's new copy and the delete of its original: the next
/// unlock that reaches the server deletes it, unless the original changed or the
/// copy is gone meanwhile. An offline unlock leaves both as they are.
#[test]
fn move_across_a_lock() {
    let url = server();
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id.clone();
    let personal = alice.vaults()[0].id.clone();
    let work = alice.create_vault(a.clone(), "Work".into()).unwrap();
    let moves = dir.join("vaults").join(&a[..16]).join("moves");
    let mut it = item_template("login".into());
    it.title = "Router".into();
    let id = alice.put_item(a.clone(), personal.clone(), None, it.clone()).unwrap();
    it.title = "Mail".into();
    let mail = alice.put_item(a.clone(), personal.clone(), None, it).unwrap();
    alice.move_item(a.clone(), personal.clone(), mail, a.clone(), work.clone()).unwrap();
    assert_eq!(std::fs::read_dir(&moves).unwrap().count(), 0, "a whole move leaves no record");

    let cut = |item: &str| {
        lock_mid_move();
        assert!(matches!(alice.move_item(a.clone(), personal.clone(), item.into(), a.clone(), work.clone()), Err(PlaintextError::Locked)));
        assert!(MID_MOVE.take().is_none(), "the lock landed mid-move");
    };
    cut(&id);
    assert_eq!(std::fs::read_dir(&moves).unwrap().count(), 1);
    // Only the app finishes it: an extension's sync can't keep a delete it failed to send.
    let ext = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    ext.open_local(url.clone(), r.unlock.clone().unwrap()).unwrap();
    ext.sync(a.clone()).unwrap();
    assert!(ext.item(a.clone(), personal.clone(), id.clone()).is_ok());
    assert_eq!(std::fs::read_dir(&moves).unwrap().count(), 1, "the extension left the record");
    let titles = |app: &PlaintextApp, v: &str| app.items(None, Some(v.into()), "".into(), false).into_iter().map(|i| i.title).collect::<Vec<_>>();
    let offline = "http://127.0.0.1:9".to_string();
    alice.resume(offline.clone(), r.unlock.clone().unwrap()).unwrap();
    assert!(alice.item(a.clone(), personal.clone(), id.clone()).is_ok(), "offline, nothing is deleted");
    assert!(!alice.accounts()[0].pending);
    assert_eq!(std::fs::read_dir(&moves).unwrap().count(), 1, "the record waits");
    alice.lock(false);
    alice.resume(url.clone(), r.unlock.clone().unwrap()).unwrap();
    assert!(alice.item(a.clone(), personal.clone(), id.clone()).is_err());
    assert!(!alice.accounts()[0].pending, "the delete went out");
    assert_eq!(std::fs::read_dir(&moves).unwrap().count(), 0);
    let (phone, _) = app();
    phone.login(url.clone(), r.secret_key.clone(), "pw".into()).unwrap();
    assert!(titles(&phone, &personal).is_empty());
    assert_eq!(titles(&phone, &work), ["Mail", "Router"]);

    // The original edited on another device meanwhile: it stays, edit and all.
    let mut it = item_template("login".into());
    it.title = "Wifi".into();
    let wifi = alice.put_item(a.clone(), personal.clone(), None, it.clone()).unwrap();
    it.title = "Bank".into();
    let bank = alice.put_item(a.clone(), personal.clone(), None, it).unwrap();
    cut(&wifi);
    phone.sync(a.clone()).unwrap();
    let mut edit = phone.item(a.clone(), personal.clone(), wifi.clone()).unwrap();
    edit.notes = "new router".into();
    phone.put_item(a.clone(), personal.clone(), Some(wifi.clone()), edit).unwrap();
    alice.resume(url.clone(), r.unlock.clone().unwrap()).unwrap();
    assert_eq!(alice.item(a.clone(), personal.clone(), wifi).unwrap().notes, "new router");
    assert!(titles(&alice, &work).contains(&"Wifi".to_string()));

    // The new copy deleted on another device meanwhile: the original stays, also
    // when this device unlocks offline first, still seeing both as they were.
    let delete_copy = |title: &str| {
        phone.sync(a.clone()).unwrap();
        let copy = phone.items(None, Some(work.clone()), "".into(), false).into_iter().find(|i| i.title == title).unwrap();
        phone.delete_item(a.clone(), work.clone(), copy.id).unwrap();
    };
    cut(&bank);
    delete_copy("Bank");
    alice.resume(url.clone(), r.unlock.clone().unwrap()).unwrap();
    assert!(alice.item(a.clone(), personal.clone(), bank).is_ok());
    assert!(!titles(&alice, &work).contains(&"Bank".to_string()));
    let mut it = item_template("login".into());
    it.title = "Shop".into();
    let shop = alice.put_item(a.clone(), personal.clone(), None, it).unwrap();
    cut(&shop);
    delete_copy("Shop");
    alice.resume(offline, r.unlock.clone().unwrap()).unwrap();
    assert!(alice.item(a.clone(), personal.clone(), shop.clone()).is_ok());
    assert!(titles(&alice, &work).contains(&"Shop".to_string()), "a stale copy");
    alice.lock(false);
    alice.resume(url.clone(), r.unlock.clone().unwrap()).unwrap();
    alice.sync(a.clone()).unwrap();
    phone.sync(a.clone()).unwrap();
    assert!(phone.item(a.clone(), personal.clone(), shop).is_ok(), "the original survives");
    assert!(!titles(&phone, &work).contains(&"Shop".to_string()));
    assert_eq!(std::fs::read_dir(&moves).unwrap().count(), 0, "no record is kept");

    // The original edited on another device while it's being moved (no lock):
    // both stay, edit and all.
    let mut it = item_template("login".into());
    it.title = "Notes".into();
    let notes = alice.put_item(a.clone(), personal.clone(), None, it).unwrap();
    let (acct, vault, item) = (a.clone(), personal.clone(), notes.clone());
    MID_MOVE.set(Some(Box::new(move |_| {
        phone.sync(acct.clone()).unwrap();
        let mut edit = phone.item(acct.clone(), vault.clone(), item.clone()).unwrap();
        edit.notes = "edited".into();
        phone.put_item(acct, vault, Some(item), edit).unwrap();
    })));
    alice.move_item(a.clone(), personal.clone(), notes.clone(), a.clone(), work.clone()).unwrap();
    assert!(MID_MOVE.take().is_none());
    assert_eq!(alice.item(a.clone(), personal.clone(), notes).unwrap().notes, "edited");
    assert!(titles(&alice, &work).contains(&"Notes".to_string()));
    assert_eq!(std::fs::read_dir(&moves).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(dir);
}

/// A move whose last step doesn't reach the server keeps its record and both
/// copies, and the next sync finishes it with fresh checks. A delete of the
/// original that didn't land is taken back, so that sync doesn't send it unchecked.
#[test]
fn move_cut_short_by_the_server() {
    let url = server();
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let (a, secret_key) = (r.account.id.clone(), r.secret_key.clone());
    let personal = alice.vaults()[0].id.clone();
    let work = alice.create_vault(a.clone(), "Work".into()).unwrap();
    let (phone, _) = app();
    phone.login(url.clone(), r.secret_key.clone(), "pw".into()).unwrap();
    let records = || std::fs::read_dir(dir.join("vaults").join(&a[..16]).join("moves")).unwrap().count();
    let titles = |app: &PlaintextApp, v: &str| app.items(None, Some(v.into()), "".into(), false).into_iter().map(|i| i.title).collect::<Vec<_>>();
    let add = |title: &str| {
        let mut it = item_template("login".into());
        it.title = title.into();
        alice.put_item(a.clone(), personal.clone(), None, it).unwrap()
    };
    let set = |f: Cut| f(&mut alice.acct(&a).unwrap().session.lock().unwrap());
    let reconnect = || {
        let u = url.clone();
        set(Box::new(move |s| s.t.base = u));
    };

    // The delete's push fails after the last check: the delete is taken back.
    let (down, pushes) = (failing(&url, ""), failing(&url, "PUT "));
    let router = add("Router");
    let p = pushes.clone();
    BEFORE_DELETE.set(Some(Box::new(move |s| s.t.base = p)));
    let r = alice.move_item(a.clone(), personal.clone(), router.clone(), a.clone(), work.clone());
    assert!(BEFORE_DELETE.take().is_none(), "the cut landed before the delete");
    assert!(matches!(r, Err(PlaintextError::Server { code: 503, .. })), "{r:?}");
    assert_eq!(records(), 1);
    assert!(alice.item(a.clone(), personal.clone(), router.clone()).is_ok(), "the delete is taken back");
    assert!(!alice.accounts()[0].pending);
    reconnect();
    // The copy deleted on another device meanwhile: the next sync keeps the original.
    phone.sync(a.clone()).unwrap();
    let copy = phone.items(None, Some(work.clone()), "".into(), false).into_iter().find(|i| i.title == "Router").unwrap();
    phone.delete_item(a.clone(), work.clone(), copy.id).unwrap();
    alice.sync(a.clone()).unwrap();
    assert!(alice.item(a.clone(), personal.clone(), router.clone()).is_ok());
    assert_eq!(records(), 0);
    phone.sync(a.clone()).unwrap();
    assert!(phone.item(a.clone(), personal.clone(), router).is_ok(), "the original survives");

    // Also when the delete's own pull drops another queued delete (another device
    // made it too): every delete still queued means none landed.
    let (gone, kept) = (add("Old"), add("Kept"));
    set(Box::new(|s| s.t.base = OFFLINE.into()));
    alice.delete_item(a.clone(), personal.clone(), gone.clone()).unwrap();
    reconnect();
    assert!(alice.accounts()[0].pending, "the delete of Old waits");
    let (tablet, _) = app();
    tablet.login(url.clone(), secret_key.clone(), "pw".into()).unwrap();
    fn counter(app: &PlaintextApp, acct: &str, vault: &str) -> u64 {
        app.acct(acct).unwrap().session.lock().unwrap().vaults[&vault.parse::<Hex>().unwrap()].counter
    }
    let seen = std::rc::Rc::new(std::cell::Cell::new(0));
    let (acct, vault, p, t) = (a.clone(), personal.clone(), pushes.clone(), seen.clone());
    BEFORE_DELETE.set(Some(Box::new(move |s| {
        tablet.delete_item(acct.clone(), vault.clone(), gone).unwrap();
        t.set(counter(&tablet, &acct, &vault));
        s.t.base = p;
    })));
    let res = alice.move_item(a.clone(), personal.clone(), kept.clone(), a.clone(), work.clone());
    assert!(BEFORE_DELETE.take().is_none() && res.is_err(), "{res:?}");
    assert!(alice.item(a.clone(), personal.clone(), kept.clone()).is_ok(), "the delete is taken back");
    // Only that delete: the rollback guard keeps what the delete's pull verified.
    assert!(seen.get() > 0 && counter(&alice, &a, &personal) >= seen.get(), "{} < {}", counter(&alice, &a, &personal), seen.get());
    assert_eq!(records(), 1);
    reconnect();
    alice.sync(a.clone()).unwrap();
    assert!(alice.item(a.clone(), personal.clone(), kept).is_err() && !alice.accounts()[0].pending);
    assert_eq!(records(), 0);

    // Offline, a server error or a session the server ended after the new copy:
    // the record waits with both copies, and a sync that reaches the server finishes it.
    let token = alice.acct(&a).unwrap().session.lock().unwrap().token.clone();
    let cut = |kind: &str| -> Cut {
        let (down, pushes, wrong) = (down.clone(), pushes.clone(), "0".repeat(token.len()));
        match kind {
            "offline" => Box::new(|s| s.t.base = OFFLINE.into()),
            "down" => Box::new(move |s| s.t.base = down),
            "pushes fail" => Box::new(move |s| s.t.base = pushes),
            _ => Box::new(move |s| s.token = wrong),
        }
    };
    let error = |kind: &str, e: &PlaintextError| match kind {
        "offline" => matches!(e, PlaintextError::Network { .. }),
        "signed out" => matches!(e, PlaintextError::SignedOut),
        _ => matches!(e, PlaintextError::Server { code: 503, .. }),
    };
    let restore = || {
        reconnect();
        let t = token.clone();
        set(Box::new(move |s| s.token = t));
    };
    let mut moved = vec!["Kept".to_string()];
    // Each failure where it's new: the keep list after the new copy, and a delete
    // that is taken back in the move and in a sync (a 503 push, a 401 pull).
    let cases = [
        ("offline", "mid-move"),
        ("down", "mid-move"),
        ("signed out", "mid-move"),
        ("pushes fail", "before the delete"),
        ("signed out", "before the delete"),
        ("pushes fail", "in a sync"),
        ("signed out", "in a sync"),
    ];
    for (kind, stage) in cases {
        {
            let title = format!("{kind} {stage}");
            let item = add(&title);
            let c = cut(kind);
            if stage == "mid-move" {
                let acct = a.clone();
                MID_MOVE.set(Some(Box::new(move |app| c(&mut app.acct(&acct).unwrap().session.lock().unwrap()))));
            } else {
                BEFORE_DELETE.set(Some(if stage == "in a sync" { cut("offline") } else { c }));
            }
            let r = alice.move_item(a.clone(), personal.clone(), item.clone(), a.clone(), work.clone());
            assert!(MID_MOVE.take().is_none() && BEFORE_DELETE.take().is_none(), "{title}: the cut landed");
            if stage == "in a sync" {
                restore();
                BEFORE_DELETE.set(Some(cut(kind)));
                alice.sync(a.clone()).unwrap();
                assert!(BEFORE_DELETE.take().is_none(), "{title}: the sync tried the delete");
            } else {
                assert!(r.as_ref().is_err_and(|e| error(kind, e)), "{title}: {r:?}");
            }
            assert_eq!(records(), 1, "{title}: the record waits");
            assert!(alice.item(a.clone(), personal.clone(), item.clone()).is_ok(), "{title}: the delete is taken back");
            assert!(!alice.accounts()[0].pending, "{title}");
            assert!(titles(&alice, &work).contains(&title), "{title}");
            restore();
            alice.sync(a.clone()).unwrap();
            assert!(alice.item(a.clone(), personal.clone(), item).is_err(), "{title}: the sync finishes it");
            assert!(!alice.accounts()[0].pending, "{title}");
            assert_eq!(records(), 0, "{title}");
            moved.push(title);
        }
    }

    phone.sync(a.clone()).unwrap();
    assert_eq!(titles(&phone, &personal), ["Router"]);
    moved.sort_by_key(|t| t.to_lowercase());
    assert_eq!(titles(&phone, &work), moved);
    let _ = std::fs::remove_dir_all(dir);
}

/// A move into an account that is then signed out of: its record goes, and both copies stay.
#[test]
fn move_into_a_signed_out_account() {
    let url = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (app, dir) = app();
    let x = app.signup(url.clone(), "alice".into(), "pw".into(), None).unwrap();
    let y = app.signup(url.clone(), "bob".into(), "pw".into(), None).unwrap();
    let (a, b) = (x.account.id.clone(), y.account.id.clone());
    let default = |id: &str| app.vaults().into_iter().find(|v| v.account_id == id && v.is_default).unwrap().id;
    let (from, to) = (default(&a), default(&b));
    let mut it = item_template("login".into());
    it.title = "Router".into();
    let item = app.put_item(a.clone(), from.clone(), None, it).unwrap();
    lock_mid_move();
    assert!(matches!(app.move_item(a.clone(), from.clone(), item.clone(), b.clone(), to), Err(PlaintextError::Locked)));
    assert!(MID_MOVE.take().is_none(), "the lock landed mid-move");
    let records = || std::fs::read_dir(dir.join("vaults").join(&a[..16]).join("moves")).unwrap().count();
    app.resume(url.clone(), x.unlock.clone().unwrap()).unwrap();
    assert_eq!(records(), 1, "kept while the other account is locked");
    app.sign_out(b, url.clone(), y.unlock, vec![]);
    app.sync(a.clone()).unwrap();
    assert_eq!(records(), 0);
    assert!(app.item(a, from, item).is_ok(), "the original stays");
    let _ = std::fs::remove_dir_all(dir);
}

/// One app with accounts on two servers: a family server and a hosted one.
#[test]
fn several_accounts() {
    let family = server();
    let hosted = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    assert!(server_info(hosted.clone()).unwrap().open);
    let (operator, _) = app();
    operator.signup(hosted.clone(), "operator".into(), "op pw".into(), None).unwrap();
    let (app, dir) = app();
    let home = app.signup(family.clone(), "alice".into(), "family pw".into(), Some("setup-code".into())).unwrap();
    let cloud = app.signup(hosted.clone(), "alice".into(), "cloud pw".into(), None).unwrap();
    let (h, c) = (home.account.id.clone(), cloud.account.id.clone());
    assert_ne!(h, c);
    assert_eq!(app.accounts().iter().map(|a| a.server.clone()).collect::<Vec<_>>(), [family.clone(), hosted.clone()]);

    // Both accounts' vaults together, each account's default first.
    let vaults = app.vaults();
    assert_eq!(vaults.iter().map(|v| (v.account_id.clone(), v.is_default)).collect::<Vec<_>>(), [(h.clone(), true), (c.clone(), true)]);
    let mut it = item_template("login".into());
    it.title = "Router".into();
    app.put_item(h.clone(), vaults[0].id.clone(), None, it.clone()).unwrap();
    it.title = "Work mail".into();
    let mail = app.put_item(c.clone(), vaults[1].id.clone(), None, it).unwrap();
    assert_eq!(app.items(None, None, "".into(), false).len(), 2);
    assert_eq!(app.items(Some(c.clone()), None, "".into(), false)[0].title, "Work mail");

    // Moving an item to the other account re-encrypts it there.
    let moved = app.move_item(c.clone(), vaults[1].id.clone(), mail, h.clone(), vaults[0].id.clone()).unwrap();
    assert_eq!(app.item(h.clone(), vaults[0].id.clone(), moved).unwrap().title, "Work mail");
    assert!(app.items(Some(c.clone()), None, "".into(), false).is_empty());

    // A lock in the middle of such a move: the original goes once both accounts
    // are unlocked again, whichever comes first.
    // A copy deleted on another device after this one last saw it: the original stays.
    let (other, _) = super::tests::app();
    other.login(family.clone(), home.secret_key.clone(), "family pw".into()).unwrap();
    for (title, source_first, copy_deleted) in [("Wifi", true, false), ("Bank", false, false), ("Shop", false, true)] {
        let mut it = item_template("login".into());
        it.title = title.into();
        let item = app.put_item(c.clone(), vaults[1].id.clone(), None, it).unwrap();
        lock_mid_move();
        assert!(matches!(app.move_item(c.clone(), vaults[1].id.clone(), item.clone(), h.clone(), vaults[0].id.clone()), Err(PlaintextError::Locked)));
        assert!(MID_MOVE.take().is_none(), "the lock landed mid-move");
        let (first, second) = if source_first { ((&hosted, &cloud), (&family, &home)) } else { ((&family, &home), (&hosted, &cloud)) };
        app.resume(first.0.clone(), first.1.unlock.clone().unwrap()).unwrap();
        if source_first {
            assert!(app.item(c.clone(), vaults[1].id.clone(), item.clone()).is_ok(), "kept while the other account is locked");
        }
        if copy_deleted {
            other.sync(h.clone()).unwrap();
            let copy = other.items(None, Some(vaults[0].id.clone()), "".into(), false).into_iter().find(|i| i.title == title).unwrap();
            other.delete_item(h.clone(), vaults[0].id.clone(), copy.id).unwrap();
        }
        app.resume(second.0.clone(), second.1.unlock.clone().unwrap()).unwrap();
        assert_eq!(app.item(c.clone(), vaults[1].id.clone(), item).is_ok(), copy_deleted);
        assert_eq!(app.items(Some(h.clone()), None, "".into(), false).iter().any(|i| i.title == title), !copy_deleted);
        assert_eq!(std::fs::read_dir(dir.join("vaults").join(&c[..16]).join("moves")).unwrap().count(), 0);
    }

    // On the hosted server nobody browses the customers, but your agents show up.
    assert!(app.people_page(c.clone()).unwrap().people.is_empty());
    let ci = app.create_vault(c.clone(), "CI".into()).unwrap();
    app.create_agent(c.clone(), "ci".into(), ci, Role::Reader, None).unwrap();
    assert_eq!(app.agents(c.clone()).unwrap()[0].name, "ci");
    // People are found by exact username, within one server.
    assert!(matches!(app.fingerprint(c.clone(), "nobody".into()), Err(PlaintextError::NotFound { .. })));

    // Locking forgets both; each unlocks from its own keychain entry. Signing
    // out of one leaves the other.
    app.lock(false);
    app.resume(family.clone(), home.unlock.unwrap()).unwrap();
    app.resume(hosted.clone(), cloud.unlock.unwrap()).unwrap();
    assert_eq!(app.items(None, None, "".into(), false).len(), 5);
    app.sign_out(c.clone(), String::new(), None, vec![]);
    assert_eq!(app.accounts().len(), 1);
    assert!(app.vaults().iter().all(|v| v.account_id == h));
    let _ = std::fs::remove_dir_all(dir);
}

/// Changes made offline to vaults bob was then made a reader of: each sync
/// says so, and the app can show and drop them.
#[test]
fn unsendable_changes() {
    let url = server();
    let (alice, _) = app();
    let a = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let (bob, dir) = app();
    let r = bob.signup(url.clone(), "bob".into(), "bob pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap();
    let b = r.account.id.clone();
    alice.sync(a.clone()).unwrap();
    let mut it = item_template("login".into());
    it.title = "Router".into();
    let (fam, work) = (alice.create_vault(a.clone(), "Family".into()).unwrap(), alice.create_vault(a.clone(), "Work".into()).unwrap());
    let router = alice.put_item(a.clone(), fam.clone(), None, it.clone()).unwrap();
    for v in [&fam, &work] {
        alice.share_vault(a.clone(), v.clone(), "bob".into(), Role::Writer, None).unwrap();
    }
    bob.sync(b.clone()).unwrap();

    // Offline: an item added to each, and the router deleted.
    bob.lock(false);
    bob.resume("http://127.0.0.1:9".into(), r.unlock.clone().unwrap()).unwrap();
    for (v, title) in [(&fam, "Bank"), (&work, "Mail")] {
        it.title = title.into();
        bob.put_item(b.clone(), v.clone(), None, it.clone()).unwrap();
    }
    bob.delete_item(b.clone(), fam.clone(), router).unwrap();
    // A writer's changes go out with the next sync: nothing to offer to drop.
    assert!(matches!(bob.unsent_changes(b.clone(), fam.clone()), Err(PlaintextError::Invalid { .. })));
    for v in [&fam, &work] {
        alice.share_vault(a.clone(), v.clone(), "bob".into(), Role::Reader, None).unwrap();
    }
    bob.lock(false);
    bob.resume(url.clone(), r.unlock.clone().unwrap()).unwrap();
    let unsent = |app: &PlaintextApp| {
        let info = &app.accounts()[0];
        info.problems.iter().zip(&info.problem_unsent).filter_map(|(p, v)| Some((p.clone(), v.clone()?))).collect::<Vec<_>>()
    };
    let found = unsent(&bob);
    let mut ids: Vec<String> = found.iter().map(|(_, v)| v.clone()).collect();
    ids.sort();
    let mut want = vec![fam.clone(), work.clone()];
    want.sort();
    assert_eq!(ids, want);
    assert!(found.iter().all(|(p, _)| p.ends_with("can't be sent")), "{found:?}");
    assert_eq!(bob.unsent_changes(b.clone(), fam.clone()).unwrap(), UnsentChanges { name: "Family".into(), unlisted: false, changed: vec!["Bank".into()], deleted: 1, renamed: false });

    // Made a writer again after the preview: the drop asks the server and keeps them.
    alice.share_vault(a.clone(), fam.clone(), "bob".into(), Role::Writer, None).unwrap();
    assert!(matches!(bob.discard_changes(b.clone(), fam.clone()), Err(PlaintextError::Invalid { .. })));
    assert!(bob.items(None, Some(fam.clone()), "".into(), false).iter().any(|i| i.title == "Bank"));
    alice.share_vault(a.clone(), fam.clone(), "bob".into(), Role::Reader, None).unwrap();

    // Dropping the first warning's changes leaves the other warning on its own vault.
    let (first, second) = (found[0].1.clone(), found[1].1.clone());
    assert_eq!(bob.discard_changes(b.clone(), first.clone()).unwrap(), if first == fam { 2 } else { 1 });
    assert_eq!(unsent(&bob).into_iter().map(|(_, v)| v).collect::<Vec<_>>(), std::slice::from_ref(&second));
    assert_eq!(bob.unsent_changes(b.clone(), first.clone()).unwrap().changed, Vec::<String>::new());
    assert!(bob.accounts()[0].pending, "the other vault's change is still here");
    bob.discard_changes(b.clone(), second).unwrap();
    assert!(!bob.accounts()[0].pending && bob.accounts()[0].problems.is_empty());
    assert_eq!(bob.items(None, Some(fam.clone()), "".into(), false).iter().map(|i| i.title.clone()).collect::<Vec<_>>(), ["Router"]);
    // Kept that way after a restart.
    bob.lock(false);
    bob.resume(url.clone(), r.unlock.unwrap()).unwrap();
    assert!(bob.accounts()[0].problems.is_empty() && bob.items(None, Some(work.clone()), "".into(), false).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// The sidebar's Rename tag and Remove tag: every vault bob may edit, the view-only ones named; offline, each vault's
/// change waits here.
#[test]
fn retag_every_vault() {
    let url = server();
    let (alice, _) = app();
    let a = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let (bob, dir) = app();
    let r = bob.signup(url.clone(), "bob".into(), "bob pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap();
    let b = r.account.id.clone();
    alice.sync(a.clone()).unwrap();
    let fam = alice.create_vault(a.clone(), "Family".into()).unwrap();
    let mut it = item_template("login".into());
    it.title = "Router".into();
    it.tags = vec!["work".into(), "home".into()];
    alice.put_item(a.clone(), fam.clone(), None, it.clone()).unwrap();
    alice.share_vault(a.clone(), fam.clone(), "bob".into(), Role::Reader, None).unwrap();
    let mine = bob.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let side = bob.create_vault(b.clone(), "Side".into()).unwrap();
    for (v, title) in [(&mine, "Mail"), (&mine, "Chat"), (&side, "Bank")] {
        it.title = title.into();
        bob.put_item(b.clone(), v.clone(), None, it.clone()).unwrap();
    }
    bob.sync(b.clone()).unwrap();
    assert!(matches!(bob.retag("work".into(), Some(" ".into())), Err(PlaintextError::Invalid { .. })));
    assert!(matches!(bob.retag("work".into(), Some("work".into())), Err(PlaintextError::Invalid { .. })));

    // Onto a tag they have already: the two become one. Family, which bob can only view, keeps it.
    assert_eq!(bob.retag("work".into(), Some("home".into())).unwrap(), Retagged { items: 3, skipped: vec!["Family".into()], failed: vec![] });
    assert_eq!(bob.tags(), ["home", "work"]);
    let tags = |app: &PlaintextApp, v: &str| app.items(None, Some(v.into()), "".into(), false).into_iter().map(|i| app.item(b.clone(), v.into(), i.id).unwrap().tags).collect::<Vec<_>>();
    assert_eq!(tags(&bob, &mine), [vec!["home".to_string()], vec!["home".to_string()]]);

    // Offline: every vault's items change here, and go out with the next sync.
    bob.lock(false);
    bob.resume(OFFLINE.into(), r.unlock.clone().unwrap()).unwrap();
    assert_eq!(bob.retag("home".into(), Some("Home".into())).unwrap(), Retagged { items: 3, skipped: vec!["Family".into()], failed: vec![] });
    assert!(bob.accounts()[0].pending);
    assert_eq!(tags(&bob, &side), [vec!["Home".to_string()]]);
    bob.lock(false);
    bob.resume(url.clone(), r.unlock.clone().unwrap()).unwrap();
    bob.sync(b.clone()).unwrap();
    assert!(!bob.accounts()[0].pending);
    assert_eq!(bob.retag("Home".into(), None).unwrap(), Retagged { items: 3, skipped: vec![], failed: vec![] });
    assert_eq!(bob.tags(), ["home", "work"]);

    // A second account in bob's app that may edit Family: it changes there once, through that account.
    let c = bob.signup(url.clone(), "carol".into(), "carol pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap().account.id;
    alice.share_vault(a.clone(), fam.clone(), "carol".into(), Role::Writer, None).unwrap();
    bob.sync(c.clone()).unwrap();
    assert_eq!(bob.retag("work".into(), Some("job".into())).unwrap(), Retagged { items: 1, skipped: vec![], failed: vec![] });
    assert_eq!(bob.tags(), ["home", "job"], "bob's own copy of Family follows");
    alice.sync(a.clone()).unwrap();
    let router = alice.items(Some(a.clone()), Some(fam.clone()), "".into(), false).pop().unwrap();
    assert_eq!(alice.item(a.clone(), fam.clone(), router.id.clone()).unwrap().tags, ["job", "home"]);
    assert_eq!(alice.item_history(a.clone(), fam.clone(), router.id).unwrap().len(), 2, "now and the one before: one new version, not one per account");
    let _ = std::fs::remove_dir_all(dir);
}

/// An item added offline to a vault bob was then removed from: the app says
/// this device has the only copy, and drops it only once the server confirms.
#[test]
fn unlisted_changes() {
    let url = server();
    let (alice, _) = app();
    let a = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let (bob, dir) = app();
    let r = bob.signup(url.clone(), "bob".into(), "bob pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap();
    let b = r.account.id.clone();
    alice.sync(a.clone()).unwrap();
    let fam = alice.create_vault(a.clone(), "Family".into()).unwrap();
    alice.share_vault(a.clone(), fam.clone(), "bob".into(), Role::Writer, None).unwrap();
    bob.sync(b.clone()).unwrap();

    bob.lock(false);
    bob.resume("http://127.0.0.1:9".into(), r.unlock.clone().unwrap()).unwrap();
    let mut it = item_template("login".into());
    it.title = "".into();
    bob.put_item(b.clone(), fam.clone(), None, it).unwrap();
    alice.revoke(a.clone(), fam.clone(), "bob".into()).unwrap();
    bob.lock(false);
    bob.resume(url.clone(), r.unlock.clone().unwrap()).unwrap();
    let info = &bob.accounts()[0];
    assert_eq!(info.problem_unsent, [Some(fam.clone())], "{:?}", info.problems);
    let want = UnsentChanges { name: "Family".into(), unlisted: true, changed: vec!["(untitled)".into()], deleted: 0, renamed: false };
    assert_eq!(bob.unsent_changes(b.clone(), fam.clone()).unwrap(), want);

    // Shared again after the preview: the drop asks the server and keeps it.
    alice.share_vault(a.clone(), fam.clone(), "bob".into(), Role::Reader, None).unwrap();
    assert!(matches!(bob.discard_changes(b.clone(), fam.clone()), Err(PlaintextError::Invalid { .. })));
    assert_eq!(bob.unsent_changes(b.clone(), fam.clone()).unwrap(), want);
    alice.revoke(a.clone(), fam.clone(), "bob".into()).unwrap();
    assert_eq!(bob.discard_changes(b.clone(), fam.clone()).unwrap(), 1);
    assert!(bob.accounts()[0].problems.is_empty());
    // Kept that way after a restart.
    bob.lock(false);
    bob.resume(url.clone(), r.unlock.unwrap()).unwrap();
    assert!(bob.accounts()[0].problems.is_empty(), "{:?}", bob.accounts()[0].problems);
    let _ = std::fs::remove_dir_all(dir);
}

/// Leaving a vault, also one only a sync problem names: an owner who left
/// hands bob a vault that counts against his storage.
#[test]
fn leaving_a_vault() {
    let url = server_with(plaintext_server::Config { setup_code: Some("setup-code".into()), quota: Some(64 << 20), ..Default::default() });
    let (alice, _) = app();
    let a = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let (bob, _) = app();
    let br = bob.signup(url.clone(), "bob".into(), "bob pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap();
    let (b, unlock) = (br.account.id, br.unlock.unwrap());
    alice.sync(a.clone()).unwrap();

    // Alice is the only owner of a vault bob writes to: she's warned.
    let team = alice.create_vault(a.clone(), "Team".into()).unwrap();
    alice.share_vault(a.clone(), team.clone(), "bob".into(), Role::Writer, None).unwrap();
    // Its activity comes newest first, in the apps' words, naming the items it saved.
    alice.put_item(a.clone(), team.clone(), None, item_template("login".into())).unwrap();
    let log = alice.audit(a.clone(), team.clone()).unwrap();
    assert_eq!(log.iter().map(|e| e.action.as_str()).position(|x| x == "saved an untitled item"), Some(0), "{:?}", log.iter().map(|e| &e.action).collect::<Vec<_>>());
    assert!(log[1..].iter().any(|e| e.action == "changed who has access"));
    // The whole line in the app's language (no other test reads `text`, so the global language is safe to set here).
    set_language("de".into());
    let de = alice.audit(a.clone(), team.clone());
    set_language(String::new());
    let de = de.unwrap();
    assert_eq!(de[0].text, "\u{2068}alice\u{2069} hat gespeichert: ein Eintrag ohne Titel", "{:?}", de.iter().map(|e| &e.text).collect::<Vec<_>>());
    assert_eq!(de[0].action, "saved an untitled item");
    let c = alice.leave_check(a.clone(), team.clone()).unwrap();
    assert!(c.only_owner && !c.unsent && c.name.as_deref() == Some("Team") && c.others == Some(vec!["bob".into()]));

    // She makes bob an owner and leaves; the vault now counts against him.
    alice.share_vault(a.clone(), team.clone(), "bob".into(), Role::Owner, None).unwrap();
    assert!(!alice.leave_check(a.clone(), team.clone()).unwrap().only_owner);
    alice.leave_vault(a.clone(), team.clone()).unwrap();
    assert!(alice.vaults().iter().all(|v| v.id != team));
    bob.sync(b.clone()).unwrap();
    let problems = bob.accounts()[0].problems.clone();
    assert!(problems.iter().any(|p| p.contains("counts against your storage, though alice created it")), "{problems:?}");
    assert_eq!(bob.accounts()[0].problem_vaults.iter().flatten().collect::<Vec<_>>(), [&team]);

    // He has a change to it that wasn't sent, and a problem about it that offers
    // no leave (as when the server stops listing it): he's warned of the change.
    let tid = hex_id(&team).unwrap();
    {
        let acct = bob.acct(&b).unwrap();
        let mut s = acct.session.lock().unwrap();
        s.vaults.get_mut(&tid).unwrap().put(core::new_item_id(), Item { title: "Unsent".into(), ..Default::default() });
        s.problems.push(Problem { text: "vault Team isn't listed for you any more".into(), leave: None, vault: Some(tid), unsent: None });
        bob.persist(&acct, &s).unwrap();
    }
    let c = bob.leave_check(b.clone(), team.clone()).unwrap();
    assert!(!c.only_owner && c.unsent && c.name.as_deref() == Some("Team") && c.others == Some(vec![]));

    // Bob leaves it from the problem; nobody else uses it, so it's gone, with
    // the change and everything the last sync said about it.
    bob.leave_vault(b.clone(), team.clone()).unwrap();
    assert!(bob.accounts()[0].problems.is_empty() && bob.vaults().iter().all(|v| v.id != team));
    assert!(!bob.leave_check(b.clone(), team.clone()).unwrap().unsent);
    bob.sync(b.clone()).unwrap();
    assert!(bob.accounts()[0].problems.is_empty());

    // A vault only bob's agent is in: his device can't open it, so the problem
    // names it by id, and he leaves it by that id.
    // Never into the Account vault, which holds the account's own login: refused before the agent is made.
    bob.save_account_login(b.clone(), "bob pw".into(), br.secret_key.clone(), None).unwrap();
    let bob_account = bob.vaults().into_iter().find(|v| v.is_account).unwrap().id;
    let refused = bob.create_agent(b.clone(), "bob-bot".into(), bob_account.clone(), Role::Reader, None);
    assert!(matches!(refused, Err(PlaintextError::Invalid { .. })), "{:?}", refused.err());
    assert!(bob.agents(b.clone()).unwrap().is_empty());
    assert!(matches!(bob.share_vault(b.clone(), bob_account, "alice".into(), Role::Reader, None), Err(PlaintextError::Invalid { .. })));
    let work = bob.create_vault(b.clone(), "Work".into()).unwrap();
    bob.create_agent(b.clone(), "bob-bot".into(), work, Role::Reader, None).unwrap();
    let gift = alice.create_vault(a.clone(), "Gift".into()).unwrap();
    alice.share_vault(a.clone(), gift.clone(), "bob-bot".into(), Role::Owner, None).unwrap();
    alice.leave_vault(a.clone(), gift.clone()).unwrap();
    bob.sync(b.clone()).unwrap();
    let problems = bob.accounts()[0].problems.clone();
    assert!(problems.len() == 1 && problems[0].contains("only an agent of yours is in it"), "{problems:?}");
    assert_eq!(bob.accounts()[0].problem_vaults, [Some(gift.clone())]);
    let c = bob.leave_check(b.clone(), gift.clone()).unwrap();
    assert!(c.name.is_none() && c.others.is_none() && !c.only_owner && !c.unsent);

    // A server's error text can carry a hint of its own: only sync's choice of
    // vault counts, and never one of your own. Leaving the vault it names leaves
    // the problem alone.
    {
        let acct = bob.acct(&b).unwrap();
        let mut s = acct.session.lock().unwrap();
        s.problems.push(Problem { text: format!("vault Personal wasn't updated: server said 404: x (plaintext vault leave {gift} if you don't want it)"), leave: None, vault: None, unsent: None });
        bob.persist(&acct, &s).unwrap();
    }
    assert_eq!(bob.accounts()[0].problem_vaults, [Some(gift.clone()), None]);
    bob.leave_vault(b.clone(), gift.clone()).unwrap();
    assert_eq!(bob.accounts()[0].problem_vaults, [None]);
    assert!(bob.accounts()[0].problems[0].starts_with("vault Personal wasn't updated"));
    bob.sync(b.clone()).unwrap();
    assert!(bob.accounts()[0].problems.is_empty(), "{:?}", bob.accounts()[0].problems);
    // Still gone after a restart, from the device's copy.
    bob.lock(false);
    bob.resume(url.clone(), unlock).unwrap();
    assert!(bob.vaults().iter().all(|v| v.id != gift && v.id != team));
}

/// DESIGN "Signing in with a security key": the app opens the approval page,
/// then finishes; only a recovery code spares the device the key next time.
#[test]
fn security_key_sign_in() {
    use plaintext_client::plaintext_core::api::{B64, SigninKeyAction};
    let url = server();
    let (laptop, _dir) = app();
    let r = laptop.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let sk = SecretKey::parse(&r.secret_key).unwrap();
    let d = derive("pw", &sk);
    let cli = Session::login(Http::new(&url), &d, "cli").unwrap();
    let rp = core::crypto::rp_id(&Http::new(&url).host());
    let mut key = plaintext_server::SoftKey::new();
    let ts = now_ms();
    let proof = key.assert(&rp, &core::crypto::signin_key_add_challenge(&d.account_id, ts), &url);
    let codes = cli.change_signin_keys(&d, ts, &SigninKeyAction::Add { name: "blue".into(), rp_id: rp.clone(), registration: B64(key.register(&rp)), proof, trust: None }).unwrap().codes;

    let (phone, _pdir) = app();
    assert!(matches!(phone.login(url.clone(), r.secret_key.clone(), "pw".into()), Err(PlaintextError::KeyNeeded)));
    let page = phone.pending_key_page().unwrap();
    let c = page.rsplit_once('#').unwrap().1.to_string();
    assert!(page.starts_with(&format!("{url}/v1/login/key#")));
    assert!(matches!(phone.finish_login(None), Err(PlaintextError::Invalid { .. })), "not approved yet");
    assert!(matches!(phone.finish_login(Some("nope".into())), Err(PlaintextError::Invalid { .. })));
    let challenge = hex::decode(&c).unwrap();
    let a = serde_json::to_vec(&key.assert(&rp, &challenge, &url)).unwrap();
    assert_eq!(Http::new(&url).send("POST", &format!("/v1/login/approve/{c}"), None, Some(a)).unwrap().0, 204);
    let approved = phone.finish_login(None).unwrap().account;
    assert_eq!(approved.username, "alice");
    assert!(phone.pending_key_page().is_none());
    // Nor can that session change the password, and the app says why rather than "wrong password".
    let refused = phone.change_password(approved.id.clone(), r.secret_key.clone(), "pw".into(), "stolen".into());
    assert!(matches!(refused, Err(PlaintextError::Server { code: 403, .. })), "{refused:?}");
    // Not remembered: the page can be phished, so the next sign-in here needs the key again.
    assert!(matches!(phone.login(url.clone(), r.secret_key.clone(), "pw".into()), Err(PlaintextError::KeyNeeded)));
    // Another device uses a recovery code, and is remembered.
    let (tablet, _tdir) = app();
    assert!(matches!(tablet.login(url.clone(), r.secret_key.clone(), "pw".into()), Err(PlaintextError::KeyNeeded)));
    let id = tablet.finish_login(Some(codes[0].clone())).unwrap().account.id;
    tablet.login(url.clone(), r.secret_key.clone(), "pw".into()).unwrap();
    // A recovery code lets it in, so it may change the password.
    tablet.change_password(id.clone(), r.secret_key.clone(), "pw".into(), "pw2".into()).unwrap();

    // Signing out revokes the device's trust on the server, so a copy of it needs the key again:
    // unlocked (the desk, let in by another recovery code), and locked with what the keychain kept (the tablet).
    let d = derive("pw2", &sk);
    let (desk, _ddir) = app();
    assert!(matches!(desk.login(url.clone(), r.secret_key.clone(), "pw2".into()), Err(PlaintextError::KeyNeeded)));
    desk.finish_login(Some(codes[1].clone())).unwrap();
    let tablet_unlock = tablet.unlock_data(id.clone()).unwrap();
    let server = normalize_server(&url).unwrap();
    let trusted = |app: &PlaintextApp| std::fs::read_to_string(app.trust_file(&server, &d.account_id)).unwrap();
    let key_needed = |trust: &str| matches!(Session::sign_in(Http::new(&url), &d, "copy", Some(trust)).unwrap(), SignIn::Key(_));
    let (desk_trust, tablet_trust) = (trusted(&desk), trusted(&tablet));
    assert!(!key_needed(&desk_trust) && !key_needed(&tablet_trust));
    desk.sign_out(id.clone(), server.clone(), None, vec![]);
    assert!(key_needed(&desk_trust));
    assert!(!key_needed(&tablet_trust), "another device's trust stays");
    tablet.lock(false);
    let tablet_session = tablet_unlock.token.clone();
    tablet.sign_out(id.clone(), server.clone(), Some(tablet_unlock), vec![]);
    assert!(key_needed(&tablet_trust));
    assert_eq!(Http::new(&url).send("GET", "/v1/sessions", Some(&tablet_session), None).unwrap().0, 401, "its kept session ended");
    assert!(!desk.trust_file(&server, &d.account_id).exists() && !tablet.trust_file(&server, &d.account_id).exists());

    // And with no session left to end (locked with its sessions ended, nothing kept): revoked by value.
    assert!(matches!(desk.login(url.clone(), r.secret_key.clone(), "pw2".into()), Err(PlaintextError::KeyNeeded)));
    desk.finish_login(Some(codes[2].clone())).unwrap();
    let desk_trust = trusted(&desk);
    assert!(!key_needed(&desk_trust));
    desk.lock(true);
    desk.sign_out(id.clone(), server.clone(), None, vec![]);
    assert!(key_needed(&desk_trust));
    assert!(!desk.trust_file(&server, &d.account_id).exists());

    // Signed out of while its sign-in waits for the key: it opens nothing and keeps no trust. A new sign-in does.
    assert!(matches!(desk.login(url.clone(), r.secret_key.clone(), "pw2".into()), Err(PlaintextError::KeyNeeded)));
    desk.sign_out(id, server.clone(), None, vec![]);
    assert_eq!(desk.finish_login(Some(codes[3].clone())).err().unwrap().to_string(), "This account was signed out meanwhile.");
    assert!(desk.accounts().is_empty() && !desk.trust_file(&server, &d.account_id).exists());
    assert!(matches!(desk.login(url.clone(), r.secret_key.clone(), "pw2".into()), Err(PlaintextError::KeyNeeded)));
    desk.finish_login(Some(codes[4].clone())).unwrap();
    assert!(desk.trust_file(&server, &d.account_id).exists());
}

/// Signup whose sign-in right after fails: the account exists, so the Secret Key
/// comes back in a result (for the app to keep), not in an error's text.
#[test]
fn signup_without_sign_in() {
    use std::io::{Read, Write};
    let url = server();
    let upstream = url.trim_start_matches("http://").to_string();
    // Passes the signup through and refuses everything after it, one request per connection.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let mut req = Vec::new();
            while !req.ends_with(b"\r\n\r\n") {
                let mut b = [0u8];
                if c.read_exact(&mut b).is_err() {
                    break;
                }
                req.push(b[0]);
            }
            let head = String::from_utf8_lossy(&req).to_ascii_lowercase();
            if !head.starts_with("post /v1/signup ") {
                let _ = c.write_all(b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                continue;
            }
            let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length: ")).unwrap().trim().parse().unwrap();
            let mut body = vec![0u8; len];
            c.read_exact(&mut body).unwrap();
            let mut s = std::net::TcpStream::connect(&upstream).unwrap();
            s.write_all(&String::from_utf8(req).unwrap().replace("\r\n\r\n", "\r\nconnection: close\r\n\r\n").into_bytes()).unwrap();
            s.write_all(&body).unwrap();
            let mut resp = Vec::new();
            s.read_to_end(&mut resp).unwrap();
            let _ = c.write_all(&resp);
        }
    });
    let (app, _) = app();
    let r = app.signup(proxy.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    assert!(r.unlock.is_none() && !app.is_unlocked());
    let w = r.warning.unwrap();
    assert!(w.contains("signing in failed") && !w.contains("invited you"), "a setup code has no inviter to confirm");
    assert_eq!((r.account.server.as_str(), r.account.username.as_str()), (proxy.as_str(), "alice"));
    let signed_in = app.login(url, r.secret_key, "alice pw".into()).unwrap();
    assert_eq!(signed_in.account.id, r.account.id, "the account the result named");
}

/// A save the server refused leaves the new item on this device: saving again
/// under the id the editor made edits it instead of making a second one.
#[test]
fn new_item_saved_again() {
    let url = server_with(plaintext_server::Config { setup_code: Some("setup-code".into()), quota: Some(192 << 10), ..Default::default() });
    let (app, _) = app();
    let r = app.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id;
    let personal = app.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let mut it = item_template("login".into());
    (it.title, it.username, it.urls) = ("Example".into(), "alice".into(), vec!["https://example.com".into()]);
    let login = app.put_item(a.clone(), personal.clone(), None, it).unwrap();
    let id = new_item_id();
    let mut it = item_template("login".into());
    it.title = "Huge".into();
    it.notes = "n".repeat(400_000);
    assert!(matches!(app.add_item(a.clone(), personal.clone(), id.clone(), it.clone()), Err(PlaintextError::Server { code: 507, .. })));
    it.notes = "n".repeat(300_000);
    assert!(matches!(app.add_item(a.clone(), personal.clone(), id.clone(), it), Err(PlaintextError::Server { code: 507, .. })));
    let huge: Vec<_> = app.items(None, None, "huge".into(), false);
    assert_eq!(huge.len(), 1, "one item, edited");
    assert_eq!(huge[0].id, id);
    assert_eq!(app.item(a.clone(), personal.clone(), id.clone()).unwrap().history.len(), 1);
    // A passkey for a login that was sent is refused too: the login stays as it
    // was, so trying again adds one passkey, not two.
    assert!(matches!(register(&app, None, "example.com".into(), String::new(), "alice".into(), b"uh".to_vec(), vec![]), Err(PlaintextError::Server { code: 507, .. })));
    assert!(app.passkeys_for("example.com".into()).is_empty());
    assert!(app.item(a.clone(), personal.clone(), login.clone()).unwrap().history.is_empty());
    // Only the login goes back: what that put's pull verified stays (another
    // device's item, and the rollback guard). Then, after another device saved a
    // passkey into the login, that one is kept and this one still goes.
    let (phone, _) = super::tests::app();
    phone.login(url.clone(), r.secret_key, "alice pw".into()).unwrap();
    let note = phone.put_item(a.clone(), personal.clone(), None, item_template("note".into())).unwrap();
    let head = |app: &PlaintextApp| app.peek(&a, |s| Ok(s.vaults.get(&personal.parse::<Hex>().unwrap()).map(|v| (v.counter, v.changes())))).unwrap().unwrap();
    assert!(matches!(register(&app, None, "example.com".into(), String::new(), "alice".into(), b"uh".to_vec(), vec![]), Err(PlaintextError::Server { code: 507, .. })));
    assert_eq!(head(&app), (head(&phone).0, 1), "at the phone's head, with only the huge item waiting");
    assert!(app.passkeys_for("example.com".into()).is_empty());
    let mut edited = phone.item(a.clone(), personal.clone(), login.clone()).unwrap();
    edited.password = "phone pw".into();
    phone.put_item(a.clone(), personal.clone(), Some(login.clone()), edited).unwrap();
    let theirs = register(&phone, None, "example.com".into(), String::new(), "alice".into(), b"uh-phone".to_vec(), vec![]).unwrap();
    let n = app.items(None, None, "".into(), false).len();
    assert!(matches!(register(&app, None, "example.com".into(), String::new(), "alice".into(), b"uh".to_vec(), vec![]), Err(PlaintextError::Server { code: 507, .. })));
    let keys: Vec<_> = app.passkeys_for("example.com".into()).into_iter().map(|k| k.credential_id).collect();
    // For a page: its site's, on the domain or under it, and never another site's or a page without WebAuthn.
    let on = |page: &str| app.passkeys_on(page.into()).into_iter().map(|k| k.credential_id).collect::<Vec<_>>();
    assert_eq!((on("https://login.example.com/x"), on("https://example.com")), (keys.clone(), keys.clone()));
    assert!(on("https://example.org").is_empty() && on("http://example.com").is_empty());
    assert_eq!((keys, head(&app)), (vec![theirs.credential_id.clone()], (head(&phone).0, 1)));
    assert_eq!(app.item(a.clone(), personal.clone(), login.clone()).unwrap().password, "phone pw");
    assert_eq!(app.items(None, None, "".into(), false).len(), n, "no conflict copy");
    // Another device saves a passkey after the register's pull, so the put's pull
    // merges it: that one stays, and only this one goes.
    let phone = std::rc::Rc::new(phone);
    let (ph, mine) = (phone.clone(), std::rc::Rc::new(std::cell::RefCell::new(Vec::new())));
    let m = mine.clone();
    BEFORE_PUT.set(Some(Box::new(move |_| m.borrow_mut().push(register(&ph, None, "example.com".into(), String::new(), "alice".into(), b"uh-late".to_vec(), vec![]).unwrap().credential_id))));
    assert!(matches!(register(&app, None, "example.com".into(), String::new(), "alice".into(), b"uh".to_vec(), vec![]), Err(PlaintextError::Server { code: 507, .. })));
    assert!(BEFORE_PUT.take().is_none(), "the other device saved after the register's pull");
    let mut keys: Vec<_> = app.passkeys_for("example.com".into()).into_iter().map(|k| k.credential_id).collect();
    let mut want = vec![theirs.credential_id, mine.borrow()[0].clone()];
    keys.sort();
    want.sort();
    assert_eq!((keys, head(&app)), (want, (head(&phone).0, 1)), "no put left queued");
    assert_eq!(app.items(None, None, "".into(), false).len(), n, "no conflict copy");
    // The same for an edit there: it stays, with no stale one queued over it.
    let (ph, pa, pv, pl) = (phone.clone(), a.clone(), personal.clone(), login.clone());
    BEFORE_PUT.set(Some(Box::new(move |_| {
        let mut it = ph.item(pa.clone(), pv.clone(), pl.clone()).unwrap();
        it.password = "later pw".into();
        ph.put_item(pa, pv, Some(pl), it).unwrap();
    })));
    assert!(matches!(register(&app, None, "example.com".into(), String::new(), "alice".into(), b"uh".to_vec(), vec![]), Err(PlaintextError::Server { code: 507, .. })));
    assert!(BEFORE_PUT.take().is_none());
    assert_eq!(app.item(a.clone(), personal.clone(), login.clone()).unwrap().password, "later pw");
    assert_eq!((app.passkeys_for("example.com".into()).len(), head(&app)), (2, (head(&phone).0, 1)));
    assert_eq!(app.items(None, None, "".into(), false).len(), n, "no conflict copy");
    // And a delete there: the login stays deleted.
    let (ph, pa, pv, pl) = (phone.clone(), a.clone(), personal.clone(), login.clone());
    BEFORE_PUT.set(Some(Box::new(move |_| ph.delete_item(pa, pv, pl).unwrap())));
    assert!(matches!(register(&app, None, "example.com".into(), String::new(), "alice".into(), b"uh".to_vec(), vec![]), Err(PlaintextError::Server { code: 507, .. })));
    assert!(BEFORE_PUT.take().is_none());
    assert!(app.item(a.clone(), personal.clone(), login).is_err());
    assert_eq!(head(&app), (head(&phone).0, 1), "only the huge item waiting");
    assert_eq!(app.items(None, None, "".into(), false).len(), n - 1);
    // A push that fails on the network: the same, with the put's pull merged again
    // without it.
    let site = |title: &str, url: &str| {
        let mut it = item_template("login".into());
        (it.title, it.username, it.urls) = (title.into(), "alice".into(), vec![url.into()]);
        phone.put_item(a.clone(), personal.clone(), None, it).unwrap()
    };
    let other = site("Other", "https://example.org");
    let _ = app.sync(a.clone()); // the prompt lists what this device has (the huge item still doesn't go)
    let (ph, pa, pv, po, cut) = (phone.clone(), a.clone(), personal.clone(), other.clone(), failing(&url, "PUT "));
    BEFORE_PUT.set(Some(Box::new(move |s| {
        let mut it = ph.item(pa.clone(), pv.clone(), po.clone()).unwrap();
        it.password = "offline pw".into();
        ph.put_item(pa, pv, Some(po), it).unwrap();
        s.t.base = cut;
    })));
    let r = register(&app, None, "example.org".into(), String::new(), "alice".into(), b"uh".to_vec(), vec![]).err();
    assert!(matches!(r, Some(PlaintextError::Server { code: 503, .. })), "{r:?}");
    assert!(BEFORE_PUT.take().is_none());
    app.acct(&a).unwrap().session.lock().unwrap().t.base = url.clone();
    assert!(app.passkeys_for("example.org".into()).is_empty());
    assert_eq!(app.item(a.clone(), personal.clone(), other.clone()).unwrap().password, "offline pw");
    assert_eq!(head(&app), (head(&phone).0, 1), "only the huge item waiting");
    assert_eq!(app.items(None, None, "".into(), false).len(), n, "no conflict copy");
    // A delete queued meanwhile goes out on its own after the 507, which moves the
    // head past that pull. A delete there still holds.
    let pid = personal.parse::<Hex>().unwrap();
    let (third, spare) = (site("Third", "https://example.net"), phone.put_item(a.clone(), personal.clone(), None, item_template("note".into())).unwrap());
    let _ = app.sync(a.clone());
    let (ph, pa, pv, pt, sp) = (phone.clone(), a.clone(), personal.clone(), third.clone(), spare.parse::<Hex>().unwrap());
    BEFORE_PUT.set(Some(Box::new(move |s| {
        ph.delete_item(pa, pv, pt).unwrap();
        s.vaults.get_mut(&pid).unwrap().delete(sp);
    })));
    assert!(matches!(register(&app, None, "example.net".into(), String::new(), "alice".into(), b"uh".to_vec(), vec![]), Err(PlaintextError::Server { code: 507, .. })));
    assert!(BEFORE_PUT.take().is_none());
    assert!(app.item(a.clone(), personal.clone(), third).is_err() && app.item(a.clone(), personal.clone(), spare).is_err());
    assert_eq!(head(&app), (head(&phone).0 + 1, 1), "past the phone's head, only the huge item waiting");
    // An edit there holds too: that push is done again on the vault as it was.
    let n = app.items(None, None, "".into(), false).len();
    let (ph, pa, pv, po, nt) = (phone.clone(), a.clone(), personal.clone(), other.clone(), note.parse::<Hex>().unwrap());
    BEFORE_PUT.set(Some(Box::new(move |s| {
        let mut it = ph.item(pa.clone(), pv.clone(), po.clone()).unwrap();
        it.password = "landed pw".into();
        ph.put_item(pa, pv, Some(po), it).unwrap();
        s.vaults.get_mut(&pid).unwrap().delete(nt);
    })));
    assert!(matches!(register(&app, None, "example.org".into(), String::new(), "alice".into(), b"uh".to_vec(), vec![]), Err(PlaintextError::Server { code: 507, .. })));
    assert!(BEFORE_PUT.take().is_none());
    assert!(app.passkeys_for("example.org".into()).is_empty());
    assert_eq!(app.item(a.clone(), personal.clone(), other).unwrap().password, "landed pw");
    assert_eq!(head(&app), (head(&phone).0 + 1, 1), "past the phone's head, only the huge item waiting");
    assert_eq!(app.items(None, None, "".into(), false).len(), n - 1, "the note gone, no conflict copy");
    // An editor of an item that isn't there (deleted meanwhile) doesn't make it.
    assert!(matches!(app.put_item(a, personal, Some(new_item_id()), item_template("login".into())), Err(PlaintextError::NotFound { .. })));
}

/// A password sign-in that replaces a session this device can't log out any
/// more (biometrics kept its token; the app quit) ends the old one by id.
#[test]
fn replaced_session_ended() {
    let url = server();
    let (app, _) = app();
    let r = app.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let (a, old) = (r.account.id.clone(), r.unlock.unwrap());
    app.lock(false);
    let new = app.login(url.clone(), r.secret_key.clone(), "alice pw".into()).unwrap().unlock;
    assert_eq!(app.sessions(a.clone()).unwrap().len(), 2);
    app.end_own_session(a.clone(), session_id(new.token.clone())).unwrap();
    assert_eq!(app.sessions(a.clone()).unwrap().len(), 2, "never the current one");
    app.end_own_session(a.clone(), session_id(old.token.clone())).unwrap();
    let left = app.sessions(a.clone()).unwrap();
    assert_eq!((left.len(), left[0].id.clone(), left[0].current), (1, session_id(new.token.clone()), true));
    app.end_own_session(a.clone(), session_id(old.token.clone())).unwrap();
    app.lock(false);
    // A biometric unlock opens from this device's copies without asking the server; the sync after it finds the session ended.
    app.resume_local(url.clone(), old.clone()).unwrap();
    assert!(app.is_unlocked());
    assert!(matches!(app.sync(a.clone()), Err(PlaintextError::SignedOut)));
    app.lock(false);
    // With no copies on the device, it asks the server, as `resume` does.
    let (fresh, _) = self::app();
    assert!(matches!(fresh.resume_local(url.clone(), old.clone()), Err(PlaintextError::SignedOut)));
    fresh.resume_local(url.clone(), new.clone()).unwrap();
    assert!(fresh.is_unlocked());
    assert!(matches!(app.resume(url.clone(), old), Err(PlaintextError::SignedOut)));
    app.resume(url.clone(), new.clone()).unwrap();
    // Signing out a locked account ends, with its stored token, the replaced sessions it's given.
    // The current id comes first: ending it would kill the token before `third`. (A bad id is skipped
    // too, but its 404 wouldn't stop the loop anyway.)
    let (other, _) = self::app();
    let third = other.login(url.clone(), r.secret_key.clone(), "alice pw".into()).unwrap().unlock;
    app.lock(false);
    app.sign_out(a.clone(), url.clone(), Some(new.clone()), vec!["bad/id".into(), session_id(new.token.clone()), session_id(third.token.clone())]);
    assert!(matches!(app.resume(url.clone(), new), Err(PlaintextError::SignedOut)));
    other.lock(false);
    assert!(matches!(other.resume(url, third), Err(PlaintextError::SignedOut)));
}

/// An agent the server has made keeps its key, whatever fails after: the
/// keyring upload or the save on this device is a warning, not an error.
#[test]
fn agent_made_before_a_failed_save() {
    let url = server();
    let (app, _) = app();
    let r = app.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id;
    let work = app.create_vault(a.clone(), "Work".into()).unwrap();
    let set_base = |base: String| app.acct(&a).unwrap().session.lock().unwrap().t.base = base;

    // The keyring upload fails, in `create_agent` and again at the end of sharing.
    set_base(failing(&url, "PUT /v1/account/keyring"));
    let made = app.create_agent(a.clone(), "ci".into(), work.clone(), Role::Reader, None).unwrap();
    let w = made.warning.unwrap();
    assert!(made.key.starts_with("ptk_") && w.contains("given Work") && w.contains("next sync"), "{w}");
    set_base(url.clone());
    assert_eq!(app.agents(a.clone()).unwrap()[0].access[0].vault_id, work);
    app.sync(a.clone()).unwrap();
    let (phone, _) = self::app();
    let p = phone.login(url.clone(), r.secret_key.clone(), "alice pw".into()).unwrap().account.id;
    assert!(phone.is_verified(p, "ci".into()), "the keyring went out with the sync");

    // Saving on this device fails: a file where the account's folder goes.
    let dir = { let acct = app.acct(&a).unwrap(); let s = acct.session.lock().unwrap(); app.dir_for(&s.account) };
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::write(&dir, b"").unwrap();
    let made = app.create_agent(a.clone(), "deploy".into(), work.clone(), Role::Reader, None).unwrap();
    let w = made.warning.unwrap();
    assert!(made.key.starts_with("ptk_") && w.starts_with("deploy was made. Saving it on this device failed"), "{w}");
    std::fs::remove_file(&dir).unwrap();
    assert_eq!(app.agents(a.clone()).unwrap().len(), 2);
}

/// The AutoFill and Safari extensions open the app's folder with `open_local`:
/// no network to read, nothing written over the app's copies, and passkeys they
/// make reach the server, where the app picks them up.
#[test]
fn extensions_share_the_apps_folder() {
    let url = server();
    let (app, dir) = app();
    let a = app.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let personal = app.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let mut login = item_template("login".into());
    (login.title, login.username, login.password, login.urls) = ("Example".into(), "alice".into(), "pw-123".into(), vec!["https://www.example.com/login".into()]);
    // New logins fill only on their own host; this one is unticked, for the whole site.
    assert!(login.exact_host);
    login.exact_host = false;
    let id = app.put_item(a.clone(), personal.clone(), None, login).unwrap();
    assert!(!app.item(a.clone(), personal.clone(), id.clone()).unwrap().exact_host);
    let unlock = app.unlock_data(a.clone()).unwrap();

    // The extension opens from local copies, even with the server unreachable.
    let ext = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    let snapshot = |d: &std::path::Path| {
        let mut v: Vec<_> = walk(d).into_iter().map(|p| (p.clone(), std::fs::read(&p).unwrap())).collect();
        v.sort();
        v
    };
    let before = snapshot(&dir);
    let info = ext.open_local(url.clone(), unlock.clone()).unwrap();
    assert_eq!(info.id, a);
    assert_eq!(ext.logins_for("accounts.example.com".into()).len(), 1, "same site");
    assert!(ext.logins_for("example.org".into()).is_empty());
    assert!(ext.logins_for("http://example.com".into()).is_empty(), "an https login isn't offered to http");
    let ids = ext.autofill_identities();
    assert_eq!(ids.len(), 1);
    assert_eq!((ids[0].host.as_str(), ids[0].user.as_str(), ids[0].item_id.as_str()), ("example.com", "alice", id.as_str()));
    let fill = ext.fill_login(a.clone(), personal.clone(), id.clone(), "https://example.com/".into()).unwrap();
    assert_eq!((fill.username.as_str(), fill.password.as_str(), fill.code), ("alice", "pw-123", None));
    assert!(ext.fill_login(a.clone(), personal.clone(), id.clone(), "https://evil.example.net/".into()).is_err());

    // A passkey for the saved login goes into it; one for a new site makes a login.
    let salts = vec![vec![1; 32], vec![2; 32]];
    let reg = register(&ext, None, "example.com".into(), "Example".into(), "alice".into(), b"uh-1".to_vec(), salts.clone()).unwrap();
    assert!(reg.prf.len() == 2 && reg.prf[0].len() == 32 && reg.prf[0] != reg.prf[1]);
    assert_eq!((reg.credential_id.len(), &reg.attestation_object[..2]), (16, &[0xa3, 0x63][..]));
    register(&ext, Some(a.clone()), "webauthn.io".into(), String::new(), "bob".into(), b"uh-2".to_vec(), vec![]).unwrap();
    // Registering again for the same user adds one next to it: the site may never take the new one.
    let again = register(&ext, None, "example.com".into(), "Example".into(), "alice".into(), b"uh-1".to_vec(), vec![]).unwrap();
    let pk = ext.passkeys_for("example.com".into());
    assert_eq!(pk.iter().map(|k| (k.item_id.as_str(), k.credential_id.clone(), k.user_name.as_str())).collect::<Vec<_>>(), [(id.as_str(), reg.credential_id.clone(), "alice"), (id.as_str(), again.credential_id.clone(), "alice")]);
    assert_eq!(snapshot(&dir), before, "the extension wrote nothing to the app's folder");

    // Another extension run opens from the copies, without them, then catches up
    // with the server in memory before the app syncs.
    let next = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    next.open_local(url.clone(), unlock.clone()).unwrap();
    assert!(next.passkeys_for("webauthn.io".into()).is_empty());
    next.sync(a.clone()).unwrap();
    assert!(next.passkeys_for("example.com".into()).iter().any(|k| k.credential_id == again.credential_id));
    assert_eq!(next.passkeys_for("webauthn.io".into()).len(), 1);
    assert_eq!(snapshot(&dir), before, "nor did that one");
    assert!(next.item(a.clone(), personal.clone(), id.clone()).unwrap().history.is_empty(), "a passkey adds no version");

    let cdh = core::crypto::sha256(b"client data");
    let s = ext.passkey_assert(a.clone(), personal.clone(), id.clone(), "example.com".into(), again.credential_id.clone(), cdh.to_vec(), vec![]).unwrap();
    assert_eq!((&s.authenticator_data[..32], s.authenticator_data[32], &s.user_handle[..]), (&core::crypto::sha256(b"example.com")[..], 0x1d, &b"uh-1"[..]));
    assert!(ext.passkey_assert(a.clone(), personal.clone(), id.clone(), "evil.com".into(), again.credential_id.clone(), cdh.to_vec(), vec![]).is_err(), "only for its own site");
    assert!(ext.passkey_assert(a.clone(), personal.clone(), id.clone(), "example.com".into(), reg.credential_id.clone(), cdh.to_vec(), vec![]).is_ok(), "the first one still works");
    assert!(s.prf.is_empty(), "no PRF output nobody asked for");

    // The app picks both up from the server.
    app.sync(a.clone()).unwrap();
    // What a site encrypted with the PRF output it got from one device opens with another's (and, below, once the
    // item was edited there). A salt that isn't 32 bytes gets nothing.
    let prf = |on: &PlaintextApp, salts: &[Vec<u8>]| on.passkey_assert(a.clone(), personal.clone(), id.clone(), "example.com".into(), reg.credential_id.clone(), cdh.to_vec(), salts.to_vec()).unwrap().prf;
    assert_eq!(prf(&app, &salts), reg.prf);
    assert_eq!(prf(&app, &salts[1..]), reg.prf[1..]);
    assert_eq!(prf(&app, &[vec![1; 32], vec![2; 31]]), Vec::<Vec<u8>>::new());
    assert_eq!(app.passkeys_for("example.com".into()).len(), 2);
    let new = app.passkeys_for("webauthn.io".into());
    assert_eq!((new.len(), app.item(a.clone(), new[0].vault_id.clone(), new[0].item_id.clone()).unwrap().urls), (1, vec!["https://webauthn.io".to_string()]));
    assert_eq!(app.autofill_identities().len(), 4, "the login and three passkeys");

    // With the server down, the extension still opens, but a passkey isn't saved anywhere.
    let down = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    down.open_local("http://127.0.0.1:9".into(), unlock.clone()).unwrap();
    assert!(matches!(down.sync(a.clone()), Err(PlaintextError::Network { .. })));
    assert!(matches!(register(&down, None, "down.example".into(), String::new(), "x".into(), b"x".to_vec(), vec![]), Err(PlaintextError::Network { .. })));
    // Nor into a login it has: the login stays as it was, so trying again adds one passkey, not two.
    assert!(matches!(register(&down, None, "example.com".into(), "Example".into(), "alice".into(), b"uh-1".to_vec(), vec![]), Err(PlaintextError::Network { .. })));
    assert_eq!(down.passkeys_for("example.com".into()).len(), 2);
    // A login AutoFill or Safari saves fails too, instead of being lost with the extension's copies.
    assert!(matches!(down.save_login(a.clone(), "https://down.example/login".into(), "x".into(), "pw".into()), Err(PlaintextError::Network { .. })));
    // Nor kept in its memory, to go out with a later push or twice once it's tried again.
    assert!(down.logins_for("https://down.example/".into()).is_empty());
    app.sync(a.clone()).unwrap();
    assert!(app.passkeys_for("down.example".into()).is_empty());
    assert!(app.logins_for("https://down.example/".into()).is_empty());
    assert_eq!(app.passkeys_for("example.com".into()).len(), 2);
    // Online, it reaches the server, where the app picks it up.
    ext.save_login(a.clone(), "https://saved.example/login".into(), "x".into(), "pw".into()).unwrap();
    app.sync(a.clone()).unwrap();
    assert_eq!(app.logins_for("https://saved.example/".into()).len(), 1);

    // An edit the app couldn't send yet: an extension's sync sends it, the app
    // sends it again, and the item stays one item, as edited.
    app.lock(false);
    app.resume("http://127.0.0.1:9".into(), unlock.clone()).unwrap();
    let mut edited = app.item(a.clone(), personal.clone(), id.clone()).unwrap();
    edited.password = "pw-456".into();
    app.put_item(a.clone(), personal.clone(), Some(id.clone()), edited).unwrap();
    assert_eq!(prf(&app, &salts), reg.prf);
    assert!(app.accounts()[0].pending);
    let count = app.items(None, None, "".into(), false).len();
    let ext = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    ext.open_local(url.clone(), unlock.clone()).unwrap();
    assert!(ext.accounts()[0].pending);
    ext.sync(a.clone()).unwrap();
    assert!(!ext.accounts()[0].pending, "the extension sent the app's edit");
    app.lock(false);
    app.resume(url.clone(), unlock).unwrap();
    app.sync(a.clone()).unwrap();
    let info = &app.accounts()[0];
    assert!(!info.pending && info.problems.is_empty(), "{:?}", info.problems);
    assert_eq!(app.items(None, None, "".into(), false).len(), count, "no conflict copy");
    assert_eq!(app.item(a, personal, id).unwrap().password, "pw-456");
}

/// An extension keeps nothing: a save that fails is taken back, and only it. What its pull brought stays, the app's
/// unsent edit in the same vault still goes out, and trying again after an answer got lost doesn't add a second login.
#[test]
fn extension_takes_back_a_failed_save() {
    let url = server();
    let (app, dir) = app();
    let a = app.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let personal = app.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let login = |title: &str, user: &str, pw: &str, url: &str| {
        let mut it = item_template("login".into());
        (it.title, it.username, it.password, it.urls) = (title.into(), user.into(), pw.into(), vec![url.into()]);
        it
    };
    let bob = app.put_item(a.clone(), personal.clone(), None, login("Bob", "bob", "bob-old", "https://bob.example/login")).unwrap();
    let alice = app.put_item(a.clone(), personal.clone(), None, login("Alice", "alice", "alice-old", "https://alice.example/login")).unwrap();
    let unlock = app.unlock_data(a.clone()).unwrap();
    // The app's edit it couldn't send yet.
    app.lock(false);
    app.resume("http://127.0.0.1:9".into(), unlock.clone()).unwrap();
    let mut edited = app.item(a.clone(), personal.clone(), alice.clone()).unwrap();
    edited.password = "alice-new".into();
    app.put_item(a.clone(), personal.clone(), Some(alice.clone()), edited).unwrap();
    // A login another extension saved, which isn't in the app's copies.
    let other = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    other.open_local(url.clone(), unlock.clone()).unwrap();
    other.save_login(a.clone(), "https://fresh.example/login".into(), "x".into(), "pw".into()).unwrap();

    // The pull goes through, the push doesn't.
    let ext = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    ext.open_local(failing(&url, "PUT "), unlock.clone()).unwrap();
    assert!(ext.accounts()[0].pending);
    // Safari's New login: only the new login goes, what the pull brought stays.
    let new = ext.put_item(a.clone(), personal.clone(), None, login("New", "n", "pw", "https://new.example/login"));
    assert!(matches!(new, Err(PlaintextError::Server { code: 503, .. })), "{new:?}");
    assert!(ext.logins_for("https://new.example/".into()).is_empty());
    assert_eq!(ext.logins_for("https://fresh.example/".into()).len(), 1);
    // An update goes back to the old password.
    let upd = ext.save_login(a.clone(), "https://bob.example/login".into(), "bob".into(), "bob-new".into());
    assert!(matches!(upd, Err(PlaintextError::Server { code: 503, .. })), "{upd:?}");
    assert_eq!(ext.item(a.clone(), personal.clone(), bob.clone()).unwrap().password, "bob-old");
    // The app's edit is still there, still to send.
    assert!(ext.accounts()[0].pending);
    assert_eq!(ext.item(a.clone(), personal.clone(), alice.clone()).unwrap().password, "alice-new");

    // The push reaches the server but its answer is lost: taken back here, and trying again finds it saved.
    let lost = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    lost.open_local(unanswered(&url, "PUT "), unlock.clone()).unwrap();
    assert!(lost.save_login(a.clone(), "https://retry.example/login".into(), "carol".into(), "pw".into()).is_err());
    assert!(lost.logins_for("https://retry.example/".into()).is_empty());
    lost.save_login(a.clone(), "https://retry.example/login".into(), "carol".into(), "pw".into()).unwrap();
    assert_eq!(lost.logins_for("https://retry.example/".into()).len(), 1);
    // Safari's New login too: the editor keeps its id, so Save again finds the login there and, unchanged, is done
    // without a push (here every push loses its answer); changed, it edits that login rather than conflict with it.
    let dave = new_item_id();
    let try_dave = |pw: &str| lost.add_item(a.clone(), personal.clone(), dave.clone(), login("Dave", "dave", pw, "https://dave.example/login"));
    assert!(try_dave("pw").is_err());
    assert!(lost.logins_for("https://dave.example/".into()).is_empty());
    try_dave("pw").unwrap();
    assert_eq!(lost.logins_for("https://dave.example/".into()).len(), 1);
    assert!(try_dave("pw-2").is_err());

    // A push that meets another device's save (409) pulls again before it fails: that pull stays too.
    let (oa, pid) = (a.clone(), personal.parse::<Hex>().unwrap());
    let cut = conflicting(&url, move || other.save_login(oa, "https://raced.example/login".into(), "y".into(), "pw".into()).unwrap());
    let race = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    race.open_local(cut, unlock.clone()).unwrap();
    let late = race.save_login(a.clone(), "https://late.example/login".into(), "z".into(), "pw".into());
    assert!(matches!(late, Err(PlaintextError::Server { code: 503, .. })), "{late:?}");
    assert!(race.logins_for("https://late.example/".into()).is_empty());
    assert_eq!(race.logins_for("https://raced.example/".into()).len(), 1);
    assert_eq!(race.peek(&a, |s| Ok(s.vaults[&pid].changes())).unwrap(), 1, "only the app's edit is queued");

    // The app sends its edit; nothing that failed reached the server, and the lost answer's login is there once.
    app.lock(false);
    app.resume(url, unlock).unwrap();
    app.sync(a.clone()).unwrap();
    let info = &app.accounts()[0];
    assert!(!info.pending && info.problems.is_empty(), "{:?}", info.problems);
    assert_eq!(app.item(a.clone(), personal.clone(), alice).unwrap().password, "alice-new");
    assert_eq!(app.item(a.clone(), personal.clone(), bob).unwrap().password, "bob-old");
    assert!(app.logins_for("https://new.example/".into()).is_empty());
    assert_eq!(app.logins_for("https://fresh.example/".into()).len(), 1);
    assert_eq!(app.logins_for("https://retry.example/".into()).len(), 1);
    assert_eq!(app.logins_for("https://dave.example/".into()).len(), 1);
    assert_eq!(app.item(a, personal, dave).unwrap().password, "pw-2");
    assert_eq!(app.logins_for("https://raced.example/".into()).len(), 1);
    assert!(app.logins_for("https://late.example/".into()).is_empty());
}

/// An extension's save the server refuses because we were made a reader just before it (403): taken back, and the
/// next pull shows the vault as one we may only view.
#[test]
fn extension_demoted_mid_save() {
    let url = server();
    let (alice, _) = app();
    let a = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let (bob, dir) = app();
    let b = bob.signup(url.clone(), "bob".into(), "bob pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap().account.id;
    alice.sync(a.clone()).unwrap();
    let work = alice.create_vault(a.clone(), "Work".into()).unwrap();
    alice.share_vault(a.clone(), work.clone(), "bob".into(), Role::Writer, None).unwrap();
    bob.sync(b.clone()).unwrap();
    let unlock = bob.unlock_data(b.clone()).unwrap();
    let (aa, w) = (a.clone(), work.clone());
    let cut = conflicting(&url, move || alice.share_vault(aa, w, "bob".into(), Role::Reader, None).unwrap());
    let ext = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    ext.open_local(cut, unlock).unwrap();
    let mut it = item_template("login".into());
    (it.title, it.urls) = ("Late".into(), vec!["https://late.example".into()]);
    let r = ext.put_item(b.clone(), work.clone(), None, it);
    assert!(matches!(r, Err(PlaintextError::Server { code: 403, .. })), "{r:?}");
    let wid: Hex = work.parse().unwrap();
    let state = |ext: &PlaintextApp| ext.peek(&b, |s| Ok((s.vaults[&wid].changes(), s.vaults[&wid].role("bob", now()) == Some(CoreRole::Reader)))).unwrap();
    assert_eq!(state(&ext), (0, false));
    assert!(ext.items(None, Some(work.clone()), "".into(), false).is_empty());
    // Nothing waits to go out: the next pull just shows the vault as one we may only view.
    ext.acct(&b).unwrap().session.lock().unwrap().pull(&wid).unwrap();
    assert_eq!(state(&ext), (0, true));
    assert!(ext.items(None, Some(work), "".into(), false).is_empty());
}

/// An extension's save whose 409 pull brings a newer roster (someone was added) and then fails: the undo replays both
/// pulls against the keyring from before them, so the vault stays open with the new roster and nothing queued.
#[test]
fn extension_undo_keeps_a_roster_the_409_pull_brought() {
    let url = server();
    let (alice, _) = app();
    let a = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let (bob, dir) = app();
    let b = bob.signup(url.clone(), "bob".into(), "bob pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap().account.id;
    let (carol, _cdir) = app();
    carol.signup(url.clone(), "carol".into(), "carol pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap();
    alice.sync(a.clone()).unwrap();
    let work = alice.create_vault(a.clone(), "Work".into()).unwrap();
    alice.share_vault(a.clone(), work.clone(), "bob".into(), Role::Writer, None).unwrap();
    bob.sync(b.clone()).unwrap();
    let unlock = bob.unlock_data(b.clone()).unwrap();
    let (aa, w) = (a.clone(), work.clone());
    let cut = conflicting(&url, move || {
        alice.share_vault(aa.clone(), w.clone(), "carol".into(), Role::Writer, None).unwrap();
        // And a save under it, so bob's push meets a 409.
        let mut it = item_template("login".into());
        (it.title, it.urls) = ("Raced".into(), vec!["https://raced.example".into()]);
        alice.put_item(aa, w, None, it).unwrap();
    });
    let ext = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    ext.open_local(cut, unlock).unwrap();
    let mut it = item_template("login".into());
    (it.title, it.urls) = ("Late".into(), vec!["https://late.example".into()]);
    let r = ext.put_item(b.clone(), work.clone(), None, it);
    assert!(matches!(r, Err(PlaintextError::Server { code: 503, .. })), "{r:?}");
    let wid: Hex = work.parse().unwrap();
    let state = ext.peek(&b, |s| Ok(s.vaults.get(&wid).map(|v| (v.changes(), v.role("carol", now()))))).unwrap();
    assert_eq!(state, Some((0, Some(CoreRole::Writer))), "the vault stays, with the roster the 409 pull brought");
    assert_eq!(ext.logins_for("https://raced.example/".into()).len(), 1);
    assert!(ext.logins_for("https://late.example/".into()).is_empty());
}

/// A one-time code is suggested for each of its item's sites, with or without a
/// password, labeled by the username or else the title; a broken one isn't.
#[test]
fn autofill_one_time_codes() {
    let url = server();
    let (app, _dir) = app();
    let a = app.signup(url, "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let personal = app.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let secret = "otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
    for (title, user, password, totp, urls) in [
        ("Example", "alice", "pw", secret, vec!["https://example.com/login", "https://www.example.com"]),
        ("Codes only", "", "", secret, vec!["https://codes.example.net"]),
        ("Broken", "bob", "", "otpauth://totp/x?secret=0189", vec!["https://broken.example"]),
        ("No site", "carol", "", secret, vec![]),
    ] {
        let mut i = item_template("login".into());
        (i.title, i.username, i.password, i.totp, i.urls) = (title.into(), user.into(), password.into(), totp.into(), urls.into_iter().map(String::from).collect());
        app.put_item(a.clone(), personal.clone(), None, i).unwrap();
    }
    let mut ids: Vec<_> = app.autofill_identities().into_iter().map(|i| (i.host, i.user, i.one_time_code)).collect();
    ids.sort();
    let s = |h: &str, u: &str, c| (h.to_string(), u.to_string(), c);
    assert_eq!(ids, [s("codes.example.net", "Codes only", true), s("example.com", "alice", false), s("example.com", "alice", true)]);
}

/// A sign count across extension runs and in a vault we may only view, and
/// where a new passkey goes when several accounts are open.
#[test]
fn passkey_edges() {
    let url = server();
    let (alice, adir) = app();
    let a = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let (bob, _) = app();
    let b = bob.signup(url.clone(), "bob".into(), "bob pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap().account.id;
    alice.sync(a.clone()).unwrap();
    let view = alice.create_vault(a.clone(), "View".into()).unwrap();
    let mut p = core::passkey::new("counted.example", b"uh", "bob", now_ms());
    p.counter = 7;
    let item = Item { kind: "login".into(), title: "Counted".into(), urls: vec!["https://counted.example".into(), "https://other.example".into(), "https://counted.example/x".into()], password: "pw".into(), passkeys: vec![p], ..Item::default() };
    let vid = hex_id(&view).unwrap();
    alice.with(&a, |s| Ok(s.put_item(&vid, core::new_item_id(), item)?)).unwrap();
    assert_eq!(alice.autofill_identities().iter().filter(|i| i.credential_id.is_empty()).count(), 2, "one suggestion per site");
    // Each extension run opens from the app's copies (still at 7) but counts on
    // from what the last run saved on the server.
    let unlock = alice.unlock_data(a.clone()).unwrap();
    let mine = alice.passkeys_for("counted.example".into())[0].clone();
    let cdh = core::crypto::sha256(b"client data").to_vec();
    for want in [8u32, 9] {
        let ext = PlaintextApp::new(adir.to_str().unwrap().into(), "test".into());
        ext.open_local(url.clone(), unlock.clone()).unwrap();
        let s = ext.passkey_assert(a.clone(), mine.vault_id.clone(), mine.item_id.clone(), mine.rp_id.clone(), mine.credential_id.clone(), cdh.clone(), vec![]).unwrap();
        assert_eq!(&s.authenticator_data[33..37], &want.to_be_bytes(), "counts on from the server's count");
    }
    alice.sync(a.clone()).unwrap();
    let iid = hex_id(&mine.item_id).unwrap();
    assert_eq!(alice.peek(&a, |s| get_item(s, &vid, &iid)).unwrap().passkeys[0].counter, 9, "the app gets the count");
    assert_eq!(alice.items(None, None, "".into(), false).len(), 1, "no conflict copy");
    alice.share_vault(a.clone(), view.clone(), "bob".into(), Role::Reader, None).unwrap();
    bob.sync(b.clone()).unwrap();
    let k = &bob.passkeys_for("counted.example".into())[0];
    for _ in 0..2 {
        let s = bob.passkey_assert(b.clone(), k.vault_id.clone(), k.item_id.clone(), k.rp_id.clone(), k.credential_id.clone(), cdh.clone(), vec![]).unwrap();
        assert_eq!(&s.authenticator_data[33..37], &10u32.to_be_bytes(), "signs with the next count, unsaved");
    }
    assert!(!bob.accounts()[0].pending, "nothing waits to be sent");
    // An edit the app couldn't send wins the extension's merge but takes the
    // server's higher count, and the app's own sync does the same: no conflict copy.
    alice.lock(false);
    alice.resume("http://127.0.0.1:9".into(), unlock.clone()).unwrap();
    let mut edited = alice.item(a.clone(), view.clone(), mine.item_id.clone()).unwrap();
    edited.title = "Counted, edited".into();
    alice.put_item(a.clone(), view.clone(), Some(mine.item_id.clone()), edited).unwrap();
    for want in [10u32, 11] {
        let ext = PlaintextApp::new(adir.to_str().unwrap().into(), "test".into());
        ext.open_local(url.clone(), unlock.clone()).unwrap();
        let s = ext.passkey_assert(a.clone(), mine.vault_id.clone(), mine.item_id.clone(), mine.rp_id.clone(), mine.credential_id.clone(), cdh.clone(), vec![]).unwrap();
        assert_eq!(&s.authenticator_data[33..37], &want.to_be_bytes(), "counts on past the app's unsent edit");
    }
    alice.lock(false);
    alice.resume(url.clone(), unlock).unwrap();
    alice.sync(a.clone()).unwrap();
    let it = alice.peek(&a, |s| get_item(s, &vid, &iid)).unwrap();
    assert_eq!((it.title.as_str(), it.passkeys[0].counter), ("Counted, edited", 11));
    assert_eq!(alice.items(Some(a.clone()), Some(view.clone()), "".into(), false).len(), 1, "no conflict copy");

    // Two accounts in one app: the new passkey joins the account that already holds one
    // for this user, ahead of a login with that username in the first account.
    let hosted = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (operator, _) = app();
    operator.signup(hosted.clone(), "operator".into(), "op pw".into(), None).unwrap();
    let c = alice.signup(hosted, "carol".into(), "carol pw".into(), None).unwrap().account.id;
    let mut login = item_template("login".into());
    (login.title, login.username, login.urls) = ("Site".into(), "dave".into(), vec!["https://site.example".into()]);
    let personal = alice.vaults().into_iter().find(|v| v.account_id == a && v.is_default).unwrap().id;
    alice.put_item(a.clone(), personal, None, login.clone()).unwrap();
    register(&alice, Some(c.clone()), "site.example".into(), String::new(), "dave".into(), b"uh-d".to_vec(), vec![]).unwrap();
    register(&alice, None, "site.example".into(), String::new(), "dave".into(), b"uh-d".to_vec(), vec![]).unwrap();
    let keys = alice.passkeys_for("site.example".into());
    assert_eq!((keys.len(), keys.iter().all(|k| k.account_id == c)), (2, true));
    // A login in the second account with this username takes it too.
    (login.username, login.urls) = ("erin".into(), vec!["https://erin.example".into()]);
    let carols = alice.vaults().into_iter().find(|v| v.account_id == c && v.is_default).unwrap().id;
    alice.put_item(c.clone(), carols.clone(), None, login).unwrap();
    register(&alice, None, "erin.example".into(), String::new(), "erin".into(), b"uh-e".to_vec(), vec![]).unwrap();
    assert_eq!(alice.passkeys_for("erin.example".into())[0].account_id, c);
    // Google's sign-up asks for the name alone, its passkeys say the whole address: the login takes it, and Watchtower
    // stops suggesting one.
    let mut login = item_template("login".into());
    (login.title, login.username, login.urls) = ("Google".into(), "erin".into(), vec!["https://accounts.google.com".into()]);
    let suggested = || alice.watchtower().items.iter().any(|f| f.title == "Google" && f.findings.contains(&Finding::PasskeyAvailable));
    alice.put_item(c.clone(), carols, None, login).unwrap();
    assert!(suggested());
    register(&alice, None, "google.com".into(), "Google".into(), "Erin@gmail.com".into(), b"uh-g".to_vec(), vec![]).unwrap();
    let k = &alice.passkeys_for("google.com".into())[0];
    assert_eq!((k.account_id.as_str(), alice.item(c.clone(), k.vault_id.clone(), k.item_id.clone()).unwrap().username.as_str()), (c.as_str(), "erin"));
    assert!(!suggested());
    // Not one that fills only on another subdomain than the passkey's.
    register(&alice, None, "mail.google.com".into(), "Mail".into(), "erin".into(), b"uh-m".to_vec(), vec![]).unwrap();
    assert_ne!(alice.passkeys_for("mail.google.com".into())[0].item_id, k.item_id);
    // Nothing for this user anywhere: a new login in the first account.
    register(&alice, None, "new.example".into(), String::new(), "x".into(), b"uh-x".to_vec(), vec![]).unwrap();
    assert_eq!(alice.passkeys_for("new.example".into())[0].account_id, a);
}

/// A passkey an extension saves into a login the app hasn't sent yet: the app's
/// next sync keeps it instead of sending its own copy over it.
#[test]
fn passkey_into_an_unsent_login() {
    let url = server();
    let (desk, dir) = app();
    let r = desk.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let (a, unlock) = (r.account.id.clone(), r.unlock.clone().unwrap());
    let personal = desk.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    desk.lock(false);
    desk.resume("http://127.0.0.1:9".into(), unlock.clone()).unwrap();
    let mut login = item_template("login".into());
    (login.title, login.username, login.urls) = ("Site".into(), "me".into(), vec!["https://site.example".into()]);
    desk.put_item(a.clone(), personal, None, login).unwrap();
    assert!(desk.accounts()[0].pending);
    let ext = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    ext.open_local(url.clone(), unlock.clone()).unwrap();
    register(&ext, None, "site.example".into(), String::new(), "me".into(), b"uh".to_vec(), vec![]).unwrap();
    assert_eq!(ext.passkeys_for("site.example".into()).len(), 1);
    desk.lock(false);
    desk.resume(url.clone(), unlock.clone()).unwrap();
    desk.sync(a.clone()).unwrap();
    assert_eq!((desk.passkeys_for("site.example".into()).len(), desk.items(None, None, "".into(), false).len()), (1, 1), "kept, with no conflict copy");
    let (phone, _) = app();
    phone.login(url.clone(), r.secret_key, "alice pw".into()).unwrap();
    assert_eq!(phone.passkeys_for("site.example".into()).len(), 1, "and on the server");

    // An edit the app hasn't sent of a login the server has: the passkey joins the edit.
    let k = &desk.passkeys_for("site.example".into())[0];
    let (vault, id) = (k.vault_id.clone(), k.item_id.clone());
    desk.lock(false);
    desk.resume("http://127.0.0.1:9".into(), unlock.clone()).unwrap();
    let mut edited = desk.item(a.clone(), vault.clone(), id.clone()).unwrap();
    edited.title = "Edited".into();
    desk.put_item(a.clone(), vault.clone(), Some(id.clone()), edited).unwrap();
    let ext = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    ext.open_local(url.clone(), unlock.clone()).unwrap();
    register(&ext, None, "site.example".into(), String::new(), "me".into(), b"uh-2".to_vec(), vec![]).unwrap();
    desk.lock(false);
    desk.resume(url, unlock).unwrap();
    desk.sync(a.clone()).unwrap();
    let all = desk.items(None, None, "".into(), false);
    assert_eq!((all.len(), all[0].title.as_str(), desk.passkeys_for("site.example".into()).len()), (1, "Edited", 2), "one item, as edited, with both passkeys");
}

fn walk(d: &std::path::Path) -> Vec<PathBuf> {
    std::fs::read_dir(d).map(|r| r.flatten().flat_map(|e| if e.path().is_dir() { walk(&e.path()) } else { vec![e.path()] }).collect()).unwrap_or_default()
}

#[test]
fn passkey_register_edits_the_latest_copy() {
    let url = server();
    let (desk, dir) = app();
    let r = desk.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let (a, unlock) = (r.account.id.clone(), r.unlock.clone().unwrap());
    let personal = desk.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let mut login = item_template("login".into());
    (login.title, login.username, login.password, login.urls) = ("Site".into(), "me".into(), "pw".into(), vec!["https://site.example".into()]);
    let id = desk.put_item(a.clone(), personal.clone(), None, login).unwrap();
    // Another device changes the password; this device's folder doesn't hear of it.
    let (phone, _) = app();
    phone.login(url.clone(), r.secret_key, "alice pw".into()).unwrap();
    let mut rotated = phone.item(a.clone(), personal.clone(), id.clone()).unwrap();
    rotated.password = "rotated".into();
    phone.put_item(a.clone(), personal.clone(), Some(id.clone()), rotated).unwrap();
    let ext = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    ext.open_local(url, unlock).unwrap();
    register(&ext, None, "site.example".into(), String::new(), "me".into(), b"uh".to_vec(), vec![]).unwrap();
    phone.sync(a.clone()).unwrap();
    let all = phone.items(None, None, "".into(), false);
    let got = phone.item(a.clone(), personal.clone(), id.clone()).unwrap();
    assert_eq!((all.len(), got.password.as_str(), phone.passkeys_for("site.example".into()).len()), (1, "rotated", 1), "the new password and the passkey, no conflict copy");

    // Restoring an earlier version keeps the passkey the site now holds.
    phone.restore_version(a.clone(), personal.clone(), id.clone(), 0).unwrap();
    let got = phone.item(a, personal, id).unwrap();
    assert_eq!((got.password.as_str(), phone.passkeys_for("site.example".into()).len()), ("pw", 1));
}

/// A push that lands unanswered after its pull made a conflict copy of an edit
/// waiting here: undoing the put keeps that copy's id, so the next sync shows it once.
#[test]
fn passkey_register_unanswered_push() {
    let url = server();
    let (app, _) = app();
    let r = app.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id.clone();
    let personal = app.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let mut it = item_template("login".into());
    (it.title, it.username, it.urls) = ("Site".into(), "me".into(), vec!["https://site.example".into()]);
    let login = app.put_item(a.clone(), personal.clone(), None, it).unwrap();
    let mut it = item_template("note".into());
    it.title = "Note".into();
    let note = app.put_item(a.clone(), personal.clone(), None, it).unwrap();
    let (phone, _) = super::tests::app();
    phone.login(url.clone(), r.secret_key, "alice pw".into()).unwrap();
    // An edit of the note here that doesn't go out.
    let base = |b: &str| app.acct(&a).unwrap().session.lock().unwrap().t.base = b.into();
    base(OFFLINE);
    let mut it = app.item(a.clone(), personal.clone(), note.clone()).unwrap();
    it.notes = "mine".into();
    app.put_item(a.clone(), personal.clone(), Some(note.clone()), it).unwrap();
    base(&url);
    // The phone edits both after the register's pull; the push lands, but its answer is lost.
    let (pa, pv, pl, pn, cut) = (a.clone(), personal.clone(), login.clone(), note.clone(), unanswered(&url, "PUT "));
    BEFORE_PUT.set(Some(Box::new(move |s| {
        let mut it = phone.item(pa.clone(), pv.clone(), pl.clone()).unwrap();
        it.password = "phone pw".into();
        phone.put_item(pa.clone(), pv.clone(), Some(pl), it).unwrap();
        let mut it = phone.item(pa.clone(), pv.clone(), pn.clone()).unwrap();
        it.notes = "theirs".into();
        phone.put_item(pa, pv, Some(pn), it).unwrap();
        s.t.base = cut;
    })));
    let r = register(&app, None, "site.example".into(), String::new(), "me".into(), b"uh".to_vec(), vec![]).err();
    assert!(matches!(r, Some(PlaintextError::Server { code: 503, .. })), "{r:?}");
    assert!(BEFORE_PUT.take().is_none());
    base(&url);
    app.sync(a.clone()).unwrap();
    let titles: Vec<_> = app.items(None, None, "".into(), false).into_iter().map(|i| i.title).filter(|t| t.starts_with("Note")).collect();
    assert_eq!(titles.len(), 2, "the note and one conflict copy: {titles:?}");
    assert_eq!(app.passkeys_for("site.example".into()).len(), 1, "the push landed");
}

/// A push that failed after a 409: the retry's pull is merged again too, so an
/// edit it brought holds, with nothing queued over it.
#[test]
fn passkey_register_after_a_conflict() {
    let url = server();
    let (app, _) = app();
    let r = app.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id.clone();
    let personal = app.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let mut it = item_template("login".into());
    (it.title, it.username, it.urls) = ("Site".into(), "me".into(), vec!["https://site.example".into()]);
    let login = app.put_item(a.clone(), personal.clone(), None, it).unwrap();
    let (phone, _) = super::tests::app();
    phone.login(url.clone(), r.secret_key, "alice pw".into()).unwrap();
    let (pa, pv, pl) = (a.clone(), personal.clone(), login.clone());
    let cut = conflicting(&url, move || {
        let mut it = phone.item(pa.clone(), pv.clone(), pl.clone()).unwrap();
        it.password = "phone pw".into();
        phone.put_item(pa, pv, Some(pl), it).unwrap();
    });
    app.acct(&a).unwrap().session.lock().unwrap().t.base = cut;
    let r = register(&app, None, "site.example".into(), String::new(), "me".into(), b"uh".to_vec(), vec![]).err();
    assert!(matches!(r, Some(PlaintextError::Server { code: 503, .. })), "{r:?}");
    let pid: Hex = personal.parse().unwrap();
    let queued = app.peek(&a, |s| Ok(s.vaults[&pid].changes())).unwrap();
    assert_eq!((app.item(a, personal, login).unwrap().password.as_str(), queued), ("phone pw", 0));
    assert!(app.passkeys_for("site.example".into()).is_empty());
    assert_eq!(app.items(None, None, "".into(), false).len(), 1, "no conflict copy");
}

/// A shared vault this device can no longer pull doesn't stop a passkey save elsewhere.
#[test]
fn passkey_register_past_a_revoked_vault() {
    let url = server();
    let (alice, _) = app();
    let a = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let (bob, dir) = app();
    let r = bob.signup(url.clone(), "bob".into(), "bob pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap();
    alice.sync(a.clone()).unwrap();
    let fam = alice.create_vault(a.clone(), "Family".into()).unwrap();
    alice.share_vault(a.clone(), fam.clone(), "bob".into(), Role::Writer, None).unwrap();
    // Bob's login for the site is in Family, which he then loses.
    let mut login = item_template("login".into());
    (login.title, login.username, login.urls) = ("Site".into(), "bob".into(), vec!["https://site.example".into()]);
    bob.sync(r.account.id.clone()).unwrap();
    bob.put_item(r.account.id.clone(), fam.clone(), None, login).unwrap();
    alice.revoke(a, fam.clone(), "bob".into()).unwrap();
    let ext = PlaintextApp::new(dir.to_str().unwrap().into(), "test".into());
    ext.open_local(url, r.unlock.unwrap()).unwrap();
    register(&ext, None, "site.example".into(), String::new(), "bob".into(), b"uh".to_vec(), vec![]).unwrap();
    let got = ext.passkeys_for("site.example".into());
    assert!(got.len() == 1 && got[0].vault_id != fam, "saved into a new login in his own vault");
}

/// A member of a shared vault can't plant a login there for someone's next passkey,
/// private key and all, to land in: it goes into a vault only its owner is in.
#[test]
fn passkey_register_skips_shared_vaults() {
    let url = server();
    let (alice, _) = app();
    let a = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let (bob, _) = app();
    let b = bob.signup(url, "bob".into(), "bob pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap().account.id;
    alice.sync(a.clone()).unwrap();
    let fam = alice.create_vault(a.clone(), "Family".into()).unwrap();
    alice.share_vault(a.clone(), fam.clone(), "bob".into(), Role::Writer, None).unwrap();
    bob.sync(b.clone()).unwrap();
    let mut login = item_template("login".into());
    (login.title, login.username, login.urls) = ("Bank".into(), "alice".into(), vec!["https://bank.example".into()]);
    bob.put_item(b, fam.clone(), None, login).unwrap();
    alice.sync(a.clone()).unwrap();
    register(&alice, None, "bank.example".into(), String::new(), "alice".into(), b"uh".to_vec(), vec![]).unwrap();
    let got = alice.passkeys_for("bank.example".into());
    assert!(got.len() == 1 && got[0].vault_id != fam, "saved into a new login in her own vault");
}

/// The person picks the login a new passkey goes into (#1921): one in a shared vault is listed with who else is there,
/// never picked for them, and takes the passkey next to everything it has once they pick it.
#[test]
fn passkey_places_and_the_one_picked() {
    let url = server();
    let (alice, _) = app();
    let r = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id.clone();
    let (bob, _) = app();
    let b = bob.signup(url.clone(), "bob".into(), "bob pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap().account.id;
    alice.sync(a.clone()).unwrap();
    let personal = alice.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let fam = alice.create_vault(a.clone(), "Family".into()).unwrap();
    alice.share_vault(a.clone(), fam.clone(), "bob".into(), Role::Writer, None).unwrap();
    let login = |title: &str, user: &str, url: &str| {
        let mut it = item_template("login".into());
        (it.title, it.username, it.password, it.urls) = (title.into(), user.into(), "pw".into(), if url.is_empty() { vec![] } else { vec![url.into()] });
        it
    };
    let shared = alice.put_item(a.clone(), fam.clone(), None, login("Google", "alice", "https://accounts.google.com")).unwrap();
    alice.put_item(a.clone(), personal.clone(), None, login("Work Google", "alice@work.example", "https://google.com")).unwrap();
    let bare = alice.put_item(a.clone(), personal.clone(), None, login("Old mail", "alice@gmail.com", "")).unwrap();
    let mut note = item_template("note".into());
    note.title = "Old mail notes".into();
    alice.put_item(a.clone(), personal.clone(), None, note).unwrap();
    // A second account, of another server: a login of its own, and its own place for a new one.
    let c = alice.signup(server_with(plaintext_server::Config { open_signup: true, ..Default::default() }), "carol".into(), "carol pw".into(), None).unwrap().account.id;
    let carols = alice.vaults().into_iter().find(|v| v.account_id == c && v.is_default).unwrap().id;
    alice.put_item(c.clone(), carols, None, login("Carol", "carol", "https://google.com")).unwrap();

    let places = |app: &PlaintextApp, query: &str| app.passkey_places("google.com".into(), "Google".into(), "alice@gmail.com".into(), b"uh".to_vec(), query.into());
    let register = |app: &PlaintextApp, p: &PasskeyPlace| app.passkey_register(p.clone(), "google.com".into(), "Google".into(), "alice@gmail.com".into(), b"uh".to_vec(), vec![]);
    let said = |l: &[PasskeyPlace]| l.iter().map(|p| format!("{} {}/{} {:?}{}{}", if p.account == a { "a" } else { "c" }, p.vault_name, p.title, p.others, if p.item.is_empty() { " new" } else { "" }, if p.picked { " picked" } else { "" })).collect::<Vec<_>>();
    let all = places(&alice, "");
    // Their login is in a shared vault, so it's listed first after the new login that's picked, and says who's there.
    assert_eq!(said(&all), ["a Personal/Google [] new picked", "a Family/Google [\"bob\"]", "c Personal/Carol []", "a Personal/Work Google []", "c Personal/Google [] new"]);
    // A search finds a login saved without a website, and no notes.
    let found = places(&alice, " old MAIL ");
    assert_eq!(said(&found), ["a Personal/Google [] new picked", "a Personal/Old mail []", "c Personal/Google [] new"]);
    assert_eq!(found[1].item, bare);

    // A login saved on a port, filling only there: the passkey is for the host.
    let mut nas = login("NAS", "alice", "http://nas.example:5001");
    nas.exact_host = true;
    let nas = alice.put_item(a.clone(), personal.clone(), None, nas).unwrap();
    let there = alice.passkey_places("nas.example".into(), "NAS".into(), "alice".into(), b"uh".to_vec(), String::new());
    assert_eq!((&there[0].item, there[0].picked), (&nas, true));

    // Picked, the shared login takes it beside what it has, twice.
    let n = alice.items(None, None, "".into(), false).len();
    let id = |k: PasskeyRegistration| k.credential_id;
    let (first, second) = (id(register(&alice, &all[1]).unwrap()), id(register(&alice, &all[1]).unwrap()));
    bob.sync(b.clone()).unwrap();
    let it = bob.item(b.clone(), fam.clone(), shared.clone()).unwrap();
    assert_eq!((it.title.as_str(), it.username.as_str(), it.password.as_str(), it.urls.len()), ("Google", "alice", "pw", 1));
    assert_eq!(bob.passkeys_for("google.com".into()).into_iter().map(|k| k.credential_id).collect::<Vec<_>>(), [first, second]);
    assert_eq!(alice.items(None, None, "".into(), false).len(), n, "no new login");
    // It still isn't picked by itself the next time.
    assert!(places(&alice, "")[0].item.is_empty() && !places(&alice, "")[1].picked);
    // The other account's new login, picked.
    register(&alice, all.last().unwrap()).unwrap();
    assert_eq!(alice.items(Some(c), None, "".into(), false).len(), 2);
}

/// *New login* picked for them from copies that are behind: the login another device added since is found before
/// anything is saved, and picked the next time (#1921). Into a default vault they share, it names who's there too.
#[test]
fn passkey_new_login_when_theirs_just_synced() {
    let url = server();
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id.clone();
    let personal = alice.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let work = alice.create_vault(a.clone(), "Work".into()).unwrap();
    let (phone, _) = app();
    phone.login(url.clone(), r.secret_key, "alice pw".into()).unwrap();
    let places = |site: &str| alice.passkey_places(site.into(), String::new(), "me".into(), b"uh".to_vec(), String::new());
    let save = |p: &PasskeyPlace, site: &str| alice.passkey_register(p.clone(), site.into(), String::new(), "me".into(), b"uh".to_vec(), vec![]).map(|r| r.credential_id).map_err(|e| e.to_string());
    let login = |vault: &str, site: &str| {
        let mut it = item_template("login".into());
        (it.title, it.username, it.urls) = ("Site".into(), "me".into(), vec![format!("https://{site}")]);
        phone.put_item(a.clone(), vault.into(), None, it).unwrap()
    };
    for (vault, site) in [(&personal, "one.example"), (&work, "two.example")] {
        let new = places(site).remove(0);
        assert!(new.picked && new.item.is_empty());
        let id = login(vault, site);
        assert_eq!(save(&new, site).unwrap_err(), "This device just got your login for this site, so the passkey wasn't saved. Try again to add it there.");
        assert!(alice.passkeys_for(site.into()).is_empty());
        let now = places(site);
        assert_eq!((&now[0].item, now[0].picked), (&id, true));
        // *New login* all the same, since that's what they pick now, found by a search or not.
        let searched = alice.passkey_places(site.into(), String::new(), "me".into(), b"uh".to_vec(), "nothing like it".into());
        assert_eq!(searched.iter().map(|p| (p.item.as_str(), p.picked)).collect::<Vec<_>>(), [("", false)]);
        save(now.iter().find(|p| p.item.is_empty()).unwrap(), site).unwrap();
        assert_ne!(alice.passkeys_for(site.into())[0].item_id, id);
    }

    // This device can't keep its copy (its folder is a file now): the server has the passkey, so the site hears of it.
    let before = places("three.example").remove(0);
    let at = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).find(|p| p.is_dir()).unwrap();
    let aside = dir.join("aside");
    std::fs::rename(&at, &aside).unwrap();
    std::fs::write(&at, b"").unwrap();
    assert!(alice.sync(a.clone()).is_err(), "nothing can be kept");
    let made = save(&before, "three.example").unwrap();
    phone.sync(a.clone()).unwrap();
    assert_eq!(phone.passkeys_for("three.example".into())[0].credential_id, made);
    std::fs::remove_file(&at).unwrap();
    std::fs::rename(&aside, &at).unwrap();

    // The default vault shared since, then named, then with somebody more.
    let (_bob, _dan) = ["bob", "dan"].map(|name| {
        let (app, _) = app();
        app.signup(url.clone(), name.into(), "their pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap();
        app
    }).into();
    phone.sync(a.clone()).unwrap();
    let joined = "Someone else can open that vault now, so the passkey wasn't saved. Try again.";
    let new = places("four.example").remove(0);
    phone.share_vault(a.clone(), personal.clone(), "bob".into(), Role::Writer, None).unwrap();
    assert_eq!(save(&new, "four.example").unwrap_err(), joined);
    let new = places("four.example").remove(0);
    assert_eq!((new.item.as_str(), &new.others), ("", &vec!["bob".to_string()]));
    phone.share_vault(a.clone(), personal, "dan".into(), Role::Reader, None).unwrap();
    assert_eq!(save(&new, "four.example").unwrap_err(), joined);
    assert!(alice.passkeys_for("four.example".into()).is_empty());
    save(&places("four.example").remove(0), "four.example").unwrap();
}

/// What the prompt said no longer holds: nothing is saved, there or anywhere else (#1921).
#[test]
fn passkey_place_changed_since_the_prompt() {
    let url = server();
    let (alice, _) = app();
    let r = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id.clone();
    let join = |name: &str| {
        let (app, _) = app();
        let id = app.signup(url.clone(), name.into(), "their pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap().account.id;
        alice.sync(a.clone()).unwrap();
        (app, id)
    };
    let ((bob, b), _dan) = (join("bob"), join("dan"));
    // Another device of alice's, where everything happens behind this one's back.
    let (phone, _) = app();
    phone.login(url.clone(), r.secret_key, "alice pw".into()).unwrap();
    let place = |app: &PlaintextApp, item: &str| app.passkey_places("site.example".into(), String::new(), "me".into(), b"uh".to_vec(), String::new()).into_iter().find(|p| p.item == item).unwrap();
    let register = |app: &PlaintextApp, p: PasskeyPlace| app.passkey_register(p, "site.example".into(), String::new(), "me".into(), b"uh".to_vec(), vec![]).map(|_| ()).unwrap_err().to_string();
    let login = |app: &PlaintextApp, account: &str, vault: &str| {
        let mut it = item_template("login".into());
        (it.title, it.username, it.urls) = ("Site".into(), "me".into(), vec!["https://site.example".into()]);
        app.put_item(account.into(), vault.into(), None, it).unwrap()
    };
    let nothing = |app: &PlaintextApp| {
        assert!(app.passkeys_for("site.example".into()).is_empty());
        assert!(app.accounts().iter().all(|a| !a.pending));
    };
    let gone = "That login was deleted, moved or changed, so the passkey wasn't saved. Try again.";

    let work = alice.create_vault(a.clone(), "Work".into()).unwrap();
    for how in ["trash", "archive", "move", "delete"] {
        let id = login(&alice, &a, &work);
        let p = place(&alice, &id);
        assert!(p.picked);
        phone.sync(a.clone()).unwrap();
        match how {
            "trash" => phone.trash_item(a.clone(), work.clone(), id.clone()).unwrap(),
            "archive" => phone.set_flags(a.clone(), work.clone(), id.clone(), false, true).unwrap(),
            "move" => drop(phone.move_item(a.clone(), work.clone(), id.clone(), a.clone(), phone.vaults().into_iter().find(|v| v.is_default).unwrap().id).unwrap()),
            _ => phone.delete_item(a.clone(), work.clone(), id.clone()).unwrap(),
        }
        let n = |app: &PlaintextApp| app.items(None, None, "".into(), false).len();
        let had = n(&phone);
        assert_eq!(register(&alice, p), gone, "{how}");
        alice.sync(a.clone()).unwrap();
        phone.sync(a.clone()).unwrap();
        nothing(&alice);
        assert_eq!((n(&alice), n(&phone)), (had, had), "{how}: no new login");
        if how == "move" {
            // Out of the way of the rest.
            let left = phone.items(None, None, "Site".into(), false).remove(0);
            phone.delete_item(left.account_id, left.vault_id, left.id).unwrap();
            alice.sync(a.clone()).unwrap();
        }
    }

    // A vault that was hers alone has someone in it now, whom the prompt didn't name.
    let id = login(&alice, &a, &work);
    let p = place(&alice, &id);
    phone.sync(a.clone()).unwrap();
    phone.share_vault(a.clone(), work.clone(), "bob".into(), Role::Writer, None).unwrap();
    let joined = "Someone else can open that vault now, so the passkey wasn't saved. Try again.";
    assert_eq!(register(&alice, p), joined);
    nothing(&alice);
    // That was the passkey's: an edit there goes as ever.
    let it = alice.item(a.clone(), work.clone(), id.clone()).unwrap();
    alice.put_item(a.clone(), work.clone(), Some(id.clone()), it).unwrap();
    // Named, it's fine, until the next one joins.
    let p = place(&alice, &id);
    assert_eq!((p.others.clone(), p.picked), (vec!["bob".to_string()], false));
    phone.share_vault(a.clone(), work.clone(), "dan".into(), Role::Reader, None).unwrap();
    assert_eq!(register(&alice, p), joined);
    nothing(&alice);

    // Someone who joins while it's being saved, between its first pull and the put, or with a change that turns the push
    // down: not named either.
    let phone = std::sync::Arc::new(phone);
    for (i, late) in [false, true].into_iter().enumerate() {
        let own = alice.create_vault(a.clone(), format!("Own {i}")).unwrap();
        let id = login(&alice, &a, &own);
        phone.sync(a.clone()).unwrap();
        let (ph, pa, pv, u) = (phone.clone(), a.clone(), own.clone(), url.clone());
        BEFORE_PUT.set(Some(Box::new(move |s| {
            let share = move || {
                ph.share_vault(pa.clone(), pv.clone(), "dan".into(), Role::Writer, None).unwrap();
                ph.put_item(pa, pv, None, item_template("note".into())).unwrap();
            };
            if late { s.t.base = conflicting(&u, share) } else { share() }
        })));
        assert_eq!(register(&alice, place(&alice, &id)), joined, "late: {late}");
        alice.acct(&a).unwrap().session.lock().unwrap().t.base = url.clone();
        assert!(BEFORE_PUT.take().is_none());
        nothing(&alice);
        phone.sync(a.clone()).unwrap();
        nothing(&phone);
        // Named now, and other changes there go as ever.
        let mut it = alice.item(a.clone(), own.clone(), id.clone()).unwrap();
        it.password = "after".into();
        alice.put_item(a.clone(), own.clone(), Some(id.clone()), it).unwrap();
    }

    // Bob may only view it since his prompt, then not open it at all.
    bob.sync(b.clone()).unwrap();
    let p = place(&bob, &id);
    phone.share_vault(a.clone(), work.clone(), "bob".into(), Role::Reader, None).unwrap();
    assert_eq!(register(&bob, p.clone()), "You can only view that vault now, so the passkey wasn't saved. Try again.");
    nothing(&bob);
    phone.revoke(a.clone(), work.clone(), "bob".into()).unwrap();
    assert_eq!(register(&bob, p), gone);
    nothing(&bob);
    assert_eq!(bob.items(Some(b), None, "Site".into(), false).iter().filter(|i| i.vault_id != work).count(), 0, "no new login");
}

/// What the apps' save prompts go by (#1599): a vault a stranger shared isn't one to update a login in, while the
/// account's own vaults and those of people it verified are.
#[test]
fn a_strangers_vault_is_not_trusted() {
    let url = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (mal, _) = app();
    let m = mal.signup(url.clone(), "mal".into(), "mal pw".into(), None).unwrap().account.id;
    let (vic, _) = app();
    let v = vic.signup(url, "vic".into(), "vic pw".into(), None).unwrap().account.id;
    let trap = mal.create_vault(m.clone(), "Handy logins".into()).unwrap();
    let mut bait = item_template("login".into());
    (bait.title, bait.urls) = ("Bait".into(), vec!["https://vic.beacon-site.com".into()]);
    mal.put_item(m.clone(), trap.clone(), None, bait.clone()).unwrap();
    mal.share_vault(m, trap.clone(), "vic".into(), Role::Writer, None).unwrap();
    vic.sync(v.clone()).unwrap();
    // His item's website is never asked for its icon; the same one saved by her is.
    let host = |vault: &str| vic.items(None, Some(vault.into()), "bait".into(), false)[0].icon_host.clone();
    assert_eq!(host(&trap), "");
    let trusted = |id: &str| vic.vaults().into_iter().find(|x| x.id == id).unwrap().trusted;
    let personal = vic.vaults().into_iter().find(|x| x.is_default).unwrap().id;
    assert!(trusted(&personal) && !trusted(&trap));
    vic.put_item(v.clone(), personal.clone(), None, bait).unwrap();
    assert_eq!(host(&personal), "vic.beacon-site.com");
    // Shared with someone herself, her own vault stays one.
    let fam = vic.create_vault(v.clone(), "Family".into()).unwrap();
    vic.share_vault(v, fam.clone(), "mal".into(), Role::Writer, None).unwrap();
    assert!(trusted(&fam) && !trusted(&trap));
}

/// A stale QuickType entry can name an item trashed since: it isn't filled.
#[test]
fn fill_login_refuses_a_trashed_item() {
    let url = server();
    let (app, _dir) = app();
    let a = app.signup(url, "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let personal = app.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let mut login = item_template("login".into());
    (login.title, login.password, login.urls) = ("Example".into(), "pw-123".into(), vec!["https://example.com/".into()]);
    login.totp = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".into();
    let id = app.put_item(a.clone(), personal.clone(), None, login).unwrap();
    // With the login's current one-time code.
    let code = app.fill_login(a.clone(), personal.clone(), id.clone(), "https://example.com/".into()).unwrap().code.unwrap();
    assert!(code.len() == 6 && code.chars().all(|c| c.is_ascii_digit()));
    app.trash_item(a.clone(), personal.clone(), id.clone()).unwrap();
    assert!(app.fill_login(a, personal, id, "https://example.com/".into()).is_err());
}

/// A paired browser's sign-up is offered and saved by the app (#1574), and a new password updates that login.
#[test]
fn paired_browser_saves_a_new_login() {
    let url = server();
    let (app, _dir) = app();
    let a = app.signup(url, "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let page = "https://opencode.example/signup?next=/";
    let o = app.save_offer(page.into(), "a@b.c".into(), "pw1".into()).unwrap();
    assert_eq!((o.account.as_str(), o.offer.as_str(), o.username.as_str()), (a.as_str(), "new", "a@b.c"));
    // No username and nothing saved for the site: nothing to offer.
    assert!(app.save_offer(page.into(), String::new(), "pw1".into()).is_none());
    app.save_login(a.clone(), page.into(), "a@b.c".into(), "pw1".into()).unwrap();
    assert!(app.save_offer("https://opencode.example/login".into(), "a@b.c".into(), "pw1".into()).is_none(), "saved already");
    let rows = app.logins_for("https://opencode.example/".into());
    assert_eq!(rows.len(), 1);
    // A password-only change form updates the site's only login.
    let o = app.save_offer(page.into(), String::new(), "pw2".into()).unwrap();
    assert_eq!((o.offer.as_str(), o.username.as_str()), ("update", "a@b.c"));
    app.save_login(a.clone(), page.into(), String::new(), "pw2".into()).unwrap();
    let r = &app.logins_for("https://opencode.example/".into())[0];
    assert_eq!(app.item(a, r.vault_id.clone(), r.id.clone()).unwrap().password, "pw2");
}

/// DESIGN "Deleting an account", as the apps' Settings → Account → Delete account does it.
#[test]
fn deleting_an_account() {
    let url = server_with(plaintext_server::Config { setup_code: Some("setup-code".into()), quota: Some(64 << 20), ..Default::default() });
    let (alice, _) = app();
    let ar = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let a = ar.account.id;
    let (bob, bob_dir) = app();
    let br = bob.signup(url.clone(), "bob".into(), "bob pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap();
    let b = br.account.id;
    assert!(bob.storage_limited(b.clone()).unwrap());

    // Bob is the only owner of a vault alice uses: refused before anything is sent, naming it.
    let team = bob.create_vault(b.clone(), "Team".into()).unwrap();
    bob.share_vault(b.clone(), team.clone(), "alice".into(), Role::Writer, None).unwrap();
    let refused = bob.delete_account(b.clone(), br.secret_key.clone(), "bob pw".into());
    assert!(matches!(&refused, Err(PlaintextError::Invalid { message }) if message.contains("only owner of Team")), "{refused:?}");

    // A wrong password is just that: the account stays open.
    bob.share_vault(b.clone(), team.clone(), "alice".into(), Role::Owner, None).unwrap();
    let wrong = bob.delete_account(b.clone(), br.secret_key.clone(), "guess".into());
    assert!(matches!(wrong, Err(PlaintextError::WrongPassword)), "{wrong:?}");
    assert_eq!(bob.accounts().len(), 1);

    // The admin can't go while bob uses the server: the server's words, without wrapping.
    let admin = alice.delete_account(a.clone(), ar.secret_key.clone(), "alice pw".into());
    assert!(matches!(&admin, Err(PlaintextError::Invalid { message }) if message == "you're this server's admin, and others still use it"), "{admin:?}");
    assert_eq!(admin.unwrap_err().to_string(), "You're this server's admin, and others still use it.");

    // Bob goes, and this device forgets him; alice keeps Team.
    bob.delete_account(b.clone(), br.secret_key.clone(), "bob pw".into()).unwrap();
    assert!(bob.accounts().is_empty() && bob.vaults().is_empty());
    assert!(!bob_dir.join("vaults").join(&b[..16]).exists());
    assert!(matches!(bob.login(url.clone(), br.secret_key.clone(), "bob pw".into()), Err(PlaintextError::WrongPassword)));
    alice.sync(a.clone()).unwrap();
    assert!(alice.vaults().iter().any(|v| v.id == team));

    // Now the last account may go.
    alice.delete_account(a.clone(), ar.secret_key.clone(), "alice pw".into()).unwrap();
    assert!(alice.accounts().is_empty());
}

/// Removing a passkey reaches the other devices, and a sync doesn't bring it back,
/// whether it was sent at once or waited offline.
#[test]
fn passkey_removed() {
    let url = server();
    let (desk, _) = app();
    let r = desk.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let (a, unlock) = (r.account.id.clone(), r.unlock.clone().unwrap());
    let (phone, _) = app();
    phone.login(url.clone(), r.secret_key, "alice pw".into()).unwrap();
    let first = register(&desk, None, "site.example".into(), String::new(), "dave".into(), b"uh".to_vec(), vec![]).unwrap().credential_id;
    let second = register(&desk, None, "site.example".into(), String::new(), "dave".into(), b"uh".to_vec(), vec![]).unwrap().credential_id;
    let k = desk.passkeys_for("site.example".into()).remove(0);
    let (v, i) = (k.vault_id, k.item_id);
    let listed = desk.item_passkeys(a.clone(), v.clone(), i.clone()).unwrap();
    assert_eq!(listed.passkeys.iter().map(|p| p.credential_id.clone()).collect::<Vec<_>>(), vec![first.clone(), second.clone()], "both in one login");
    assert!(listed.passkeys.iter().all(|p| p.rp_id == "site.example" && p.user_name == "dave" && p.created > 0));
    assert_eq!(listed.unreadable, 0);
    let ids = |app: &PlaintextApp| app.passkeys_for("site.example".into()).into_iter().map(|p| p.credential_id).collect::<Vec<_>>();
    phone.sync(a.clone()).unwrap();
    assert_eq!(ids(&phone).len(), 2);

    // The phone renames the item, and the desk removes one from its older copy.
    let mut renamed = phone.item(a.clone(), v.clone(), i.clone()).unwrap();
    renamed.title = "Site, renamed".into();
    phone.put_item(a.clone(), v.clone(), Some(i.clone()), renamed).unwrap();
    desk.remove_passkey(a.clone(), v.clone(), i.clone(), first).unwrap();
    assert_eq!(ids(&desk), vec![second.clone()]);
    assert_eq!(desk.item(a.clone(), v.clone(), i.clone()).unwrap().title, "Site, renamed");
    assert_eq!(desk.item(a.clone(), v.clone(), i.clone()).unwrap().history.len(), 1, "only the rename's version");
    let kept = desk.with(&a, |s| get_item(s, &hex_id(&v)?, &hex_id(&i)?)).unwrap().history[0]["passkeys"].as_array().unwrap().len();
    assert_eq!(kept, 1, "the rename's version keeps no copy of the deleted key");
    desk.sync(a.clone()).unwrap();
    phone.sync(a.clone()).unwrap();
    assert_eq!((ids(&desk), ids(&phone)), (vec![second.clone()], vec![second.clone()]));

    // Offline: the removal waits, and the server's copy (the one it started from) doesn't bring it back.
    desk.lock(false);
    desk.resume("http://127.0.0.1:9".into(), unlock.clone()).unwrap();
    desk.remove_passkey(a.clone(), v.clone(), i.clone(), second).unwrap();
    assert!(desk.accounts()[0].pending);
    desk.lock(false);
    desk.resume(url, unlock).unwrap();
    desk.sync(a.clone()).unwrap();
    phone.sync(a.clone()).unwrap();
    assert!(ids(&desk).is_empty() && ids(&phone).is_empty());
    assert_eq!(desk.items(None, None, "".into(), false).len(), 1, "no conflict copy");

    // Passkeys an import couldn't read are counted.
    let mut it = Item { kind: "login".into(), title: "Imported".into(), ..Item::default() };
    it.extra.insert("bitwarden_passkeys".into(), serde_json::json!([{ "rpId": "a.example" }, { "rpId": "b.example" }]));
    it.extra.insert("cxf_credentials".into(), serde_json::json!([{ "type": "passkey" }, { "type": "file" }]));
    let (vid, iid) = (hex_id(&v).unwrap(), core::new_item_id());
    desk.with(&a, |s| Ok(s.put_item(&vid, iid, it)?)).unwrap();
    let got = desk.item_passkeys(a.clone(), v.clone(), iid.to_string()).unwrap();
    assert_eq!((got.passkeys.len(), got.unreadable), (0, 3), "Bitwarden's two and Credential Exchange's passkey, not its file");
}

/// The app adds a security key itself (CTAP over NFC or USB, DESIGN "Signing in
/// with a security key"): the first from any session, with recovery codes. This
/// device is trusted afterwards and another isn't; removing the last key ends it.
#[test]
fn app_adds_a_security_key() {
    let url = server();
    let (phone, dir) = app();
    let r = phone.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id.clone();
    let mut key = plaintext_server::SoftKey::new();
    let req = phone.signin_key_request(a.clone()).unwrap();
    assert_eq!(req.rp_id, core::crypto::rp_id(&Http::new(&url).host()));
    assert_eq!(req.user_name, "alice");
    let reg = key.register(&req.rp_id);
    let proof = phone.signin_key_proof(a.clone(), reg.clone()).unwrap();
    assert_eq!(proof.credential_id, key.id);
    assert_eq!(proof.client_data_hash, core::crypto::sha256(&proof.client_data));
    let ans = key.sign(&req.rp_id, proof.client_data.clone());
    let add = |pw: &str| phone.add_signin_key(a.clone(), r.secret_key.clone(), pw.into(), "YubiKey".into(), proof.clone(), SigninKeyAnswer { auth_data: ans.auth_data.0.clone(), signature: ans.signature.0.clone() });
    assert!(matches!(add("nope"), Err(PlaintextError::WrongPassword)));
    let none = phone.signin_keys(a.clone()).unwrap();
    assert!(none.keys.is_empty() && none.let_in, "anyone signed in adds the first key");
    assert_eq!(add("pw").unwrap().len(), 10);
    let keys = phone.signin_keys(a.clone()).unwrap();
    assert_eq!((keys.keys.len(), keys.keys[0].name.as_str(), keys.codes_left), (1, "YubiKey", 10));

    // This phone proved the key, so signing in again here skips it; a new device needs it.
    phone.lock(false);
    phone.login(url.clone(), r.secret_key.clone(), "pw".into()).unwrap();
    let (tablet, tdir) = app();
    assert!(matches!(tablet.login(url.clone(), r.secret_key.clone(), "pw".into()), Err(PlaintextError::KeyNeeded)));
    tablet.cancel_login();

    // A spare, from the same phone after signing in again: no new codes, either key signs in. It's added
    // as the Apple app does: the system's API takes the challenge, answers the registration with an
    // attestation object, and signs a clientDataJSON of its own, which the app hands back in the proof.
    let mut spare = plaintext_server::SoftKey::new();
    let reg = spare.register(&req.rp_id);
    let mut att = Vec::new();
    let stmt = ciborium::Value::Map(vec![("alg".into(), (-7).into()), ("sig".into(), ciborium::Value::Bytes(vec![1; 70]))]);
    ciborium::into_writer(&ciborium::Value::Map(vec![("fmt".into(), "packed".into()), ("attStmt".into(), stmt), ("authData".into(), ciborium::Value::Bytes(reg.clone()))]), &mut att).unwrap();
    assert_eq!(attestation_auth_data(att).unwrap(), reg);
    assert!(matches!(attestation_auth_data(reg.clone()), Err(PlaintextError::Invalid { .. })));
    let mut proof = phone.signin_key_proof(a.clone(), reg).unwrap();
    let ours: serde_json::Value = serde_json::from_slice(&proof.client_data).unwrap();
    proof.client_data = format!(r#"{{"challenge":{},"origin":{},"type":"webauthn.get"}}"#, ours["challenge"], ours["origin"]).into_bytes();
    let ans = spare.sign(&req.rp_id, proof.client_data.clone());
    let codes = phone.add_signin_key(a.clone(), r.secret_key.clone(), "pw".into(), "YubiKey 2".into(), proof, SigninKeyAnswer { auth_data: ans.auth_data.0, signature: ans.signature.0 }).unwrap();
    assert!(codes.is_empty());
    let keys = phone.signin_keys(a.clone()).unwrap();
    assert_eq!((keys.keys.len(), keys.codes_left), (2, 10));
    for k in &keys.keys {
        phone.remove_signin_key(a.clone(), r.secret_key.clone(), "pw".into(), k.id.clone()).unwrap();
    }

    assert!(phone.signin_keys(a).unwrap().keys.is_empty());
    tablet.login(url, r.secret_key, "pw".into()).unwrap();
    let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(tdir));
}

/// The app asks the key itself (DESIGN "Signing in with a security key"): its answer
/// finishes the sign-in and trusts the device, also for a direct-only account. A
/// refused answer leaves the sign-in waiting; an address no key was added for says so.
#[test]
fn app_signs_in_with_the_key_itself() {
    let url = server();
    let (phone, dir) = app();
    let r = phone.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let (a, sk) = (r.account.id.clone(), r.secret_key.clone());
    let mut key = plaintext_server::SoftKey::new();
    let req = phone.signin_key_request(a.clone()).unwrap();
    let proof = phone.signin_key_proof(a.clone(), key.register(&req.rp_id)).unwrap();
    let ans = key.sign(&req.rp_id, proof.client_data.clone());
    let codes = phone.add_signin_key(a.clone(), sk.clone(), "pw".into(), "YubiKey".into(), proof, SigninKeyAnswer { auth_data: ans.auth_data.0, signature: ans.signature.0 }).unwrap();

    let (tablet, tdir) = app();
    assert!(tablet.pending_key_request().is_err(), "nothing waits yet");
    assert!(matches!(tablet.login(url.clone(), sk.clone(), "pw".into()), Err(PlaintextError::KeyNeeded)));
    let ask = tablet.pending_key_request().unwrap();
    assert_eq!((ask.rp_id.as_str(), ask.credential_ids.clone(), ask.direct_only), (req.rp_id.as_str(), vec![key.id.clone()], false));
    assert_eq!(ask.client_data_hash, core::crypto::sha256(&ask.client_data));
    let cd: serde_json::Value = serde_json::from_slice(&ask.client_data).unwrap();
    assert_eq!((cd["type"].as_str(), cd["origin"].as_str()), (Some("webauthn.get"), Some(url.as_str())));
    let answer = |k: &mut plaintext_server::SoftKey| {
        let x = k.sign(&ask.rp_id, ask.client_data.clone());
        (x.id.0, x.auth_data.0, x.signature.0)
    };
    // A key the account doesn't have: refused in the server's words, and the sign-in still waits.
    let (id, ad, sig) = answer(&mut plaintext_server::SoftKey::new());
    let refused = tablet.finish_login_with_key(id, ad, sig, None);
    assert!(matches!(&refused, Err(PlaintextError::Invalid { message }) if message.contains("isn't set up for this account")), "{:?}", refused.err());
    // A counter that went back (a copy of the key), likewise.
    key.count = 0;
    let (id, ad, sig) = answer(&mut key);
    let refused = tablet.finish_login_with_key(id, ad, sig, None);
    assert!(matches!(&refused, Err(PlaintextError::Invalid { message }) if message.contains("counter went backwards")), "{:?}", refused.err());
    // The account's own key, but answering for another RP ID (a look-alike address), likewise.
    key.count = 5;
    let x = key.sign("localhost", ask.client_data.clone());
    let refused = tablet.finish_login_with_key(x.id.0, x.auth_data.0, x.signature.0, None);
    assert!(matches!(&refused, Err(PlaintextError::Invalid { message }) if message.contains("another server")), "{:?}", refused.err());
    key.count = 10;
    let (id, ad, sig) = answer(&mut key);
    let signed_in = tablet.finish_login_with_key(id, ad, sig, None).unwrap();
    assert_eq!(signed_in.account.username, "alice");
    assert!(tablet.pending_key_request().is_err() && tablet.pending_key_page().is_none());
    // Trusted: the next sign-in here skips the key, and the session may change what the page's may not.
    tablet.lock(false);
    tablet.login(url.clone(), sk.clone(), "pw".into()).unwrap();
    tablet.set_signin_direct_only(a.clone(), sk.clone(), "pw".into(), true).unwrap();

    // Direct-only: the page won't do, but the key asked here does.
    let (desk, ddir) = app();
    assert!(matches!(desk.login(url.clone(), sk.clone(), "pw".into()), Err(PlaintextError::KeyNeeded)));
    let ask = desk.pending_key_request().unwrap();
    assert!(ask.direct_only && desk.pending_direct_only());
    // As the Apple app asks it, through the system's API: that signs a clientDataJSON of its own (other key order,
    // no crossOrigin), which the app passes on.
    let ours: serde_json::Value = serde_json::from_slice(&ask.client_data).unwrap();
    let apple = format!(r#"{{"challenge":{},"origin":{},"type":"webauthn.get"}}"#, ours["challenge"], ours["origin"]).into_bytes();
    let x = key.sign(&ask.rp_id, apple.clone());
    desk.finish_login_with_key(x.id.0, x.auth_data.0, x.signature.0, Some(apple)).unwrap();
    desk.lock(false);
    desk.login(url.clone(), sk.clone(), "pw".into()).unwrap();

    // At an address none of the keys was added for, the key can't answer: it says so, and a recovery code still works.
    let there = url.replace("127.0.0.1", "localhost");
    let (laptop, ldir) = app();
    assert!(matches!(laptop.login(there.clone(), sk.clone(), "pw".into()), Err(PlaintextError::KeyNeeded)));
    let none = laptop.pending_key_request();
    assert!(matches!(&none, Err(PlaintextError::Invalid { message }) if message.contains("added for localhost")), "{:?}", none.err());
    laptop.finish_login(Some(codes[0].clone())).unwrap();
    let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(tdir), std::fs::remove_dir_all(ddir), std::fs::remove_dir_all(ldir));
}

/// The app's new recovery codes and direct-only setting (DESIGN "Approving someone
/// else's sign-in"): signed with the password, refused to a page-approved session
/// with the server's reason, and a direct-only sign-in tells the app so.
#[test]
fn app_direct_only_and_new_codes() {
    let url = server();
    let (phone, dir) = app();
    let r = phone.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let (a, sk) = (r.account.id.clone(), r.secret_key.clone());
    assert!(matches!(phone.set_signin_direct_only(a.clone(), sk.clone(), "pw".into(), true), Err(PlaintextError::Server { code: 409, .. })), "no key yet");
    let mut key = plaintext_server::SoftKey::new();
    let req = phone.signin_key_request(a.clone()).unwrap();
    let proof = phone.signin_key_proof(a.clone(), key.register(&req.rp_id)).unwrap();
    let ans = key.sign(&req.rp_id, proof.client_data.clone());
    let first = phone.add_signin_key(a.clone(), sk.clone(), "pw".into(), "YubiKey".into(), proof, SigninKeyAnswer { auth_data: ans.auth_data.0, signature: ans.signature.0 }).unwrap();

    assert!(matches!(phone.new_recovery_codes(a.clone(), sk.clone(), "nope".into()), Err(PlaintextError::WrongPassword)));
    let codes = phone.new_recovery_codes(a.clone(), sk.clone(), "pw".into()).unwrap();
    assert_eq!(codes.len(), 10);
    assert!(codes.iter().all(|c| !first.contains(c)));

    // A page-approved session may not change it, and says why rather than "wrong password".
    let (desk, ddir) = app();
    assert!(matches!(desk.login(url.clone(), sk.clone(), "pw".into()), Err(PlaintextError::KeyNeeded)));
    assert!(!desk.pending_direct_only());
    let c = desk.pending_key_page().unwrap().rsplit_once('#').unwrap().1.to_string();
    let answer = serde_json::to_vec(&key.assert(&req.rp_id, &hex::decode(&c).unwrap(), &url)).unwrap();
    assert_eq!(Http::new(&url).send("POST", &format!("/v1/login/approve/{c}"), None, Some(answer)).unwrap().0, 204);
    let d = desk.finish_login(None).unwrap().account.id;
    // The apps hide what it may not do: the phone the key let in may change the keys, the desk may not.
    assert!(!desk.signin_keys(d.clone()).unwrap().let_in);
    assert!(phone.signin_keys(a.clone()).unwrap().let_in);
    let refused = desk.set_signin_direct_only(d, sk.clone(), "pw".into(), true);
    assert!(matches!(&refused, Err(PlaintextError::Server { code: 403, message }) if message.contains("security key")), "{refused:?}");

    phone.set_signin_direct_only(a.clone(), sk.clone(), "pw".into(), true).unwrap();
    assert!(phone.signin_keys(a.clone()).unwrap().direct_only);
    // A new sign-in knows the page is refused, and only a (new) recovery code finishes it.
    let (tablet, tdir) = app();
    assert!(matches!(tablet.login(url.clone(), sk.clone(), "pw".into()), Err(PlaintextError::KeyNeeded)));
    assert!(tablet.pending_direct_only());
    assert!(tablet.finish_login(None).is_err());
    assert!(matches!(tablet.login(url.clone(), sk.clone(), "pw".into()), Err(PlaintextError::KeyNeeded)));
    assert!(tablet.finish_login(Some(first[0].clone())).is_err(), "the old codes are gone");
    assert!(matches!(tablet.login(url.clone(), sk.clone(), "pw".into()), Err(PlaintextError::KeyNeeded)));
    tablet.finish_login(Some(codes[0].clone())).unwrap();

    phone.set_signin_direct_only(a.clone(), sk, "pw".into(), false).unwrap();
    assert!(!phone.signin_keys(a).unwrap().direct_only);
    let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(ddir), std::fs::remove_dir_all(tdir));
}

/// A wait on a shown code while an earlier one still holds it (its connection
/// dropped without the server noticing) waits on, rather than failing the step.
#[test]
fn pairing_wait_while_an_old_wait_holds_the_code() {
    let url = server();
    let (app, dir) = app();
    let p = app.start_pairing(url).unwrap();
    let old = p.clone();
    // ponytail: left running (it ends within the server's 20 seconds), standing in for the dropped connection.
    std::thread::spawn(move || old.wait());
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(matches!(p.wait(), Ok(None)));
    let _ = std::fs::remove_dir_all(dir);
}

/// Hidden notes go through the apps' save and back, an edit keeps the setting, and the list row never shows them.
#[test]
fn hidden_notes_round_trip() {
    let url = server();
    let (app, _) = app();
    let a = app.signup(url, "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let personal = app.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let mut it = item_template("note".into());
    assert!(!it.conceal_notes, "off for a new secure note");
    (it.title, it.notes, it.conceal_notes) = ("Safe".into(), "combination 12-34-56".into(), true);
    let id = app.put_item(a.clone(), personal.clone(), None, it).unwrap();
    let mut got = app.item(a.clone(), personal.clone(), id.clone()).unwrap();
    assert!(got.conceal_notes);
    let row = |app: &PlaintextApp| app.items(None, None, "safe".into(), false).into_iter().find(|s| s.id == id).unwrap().subtitle;
    assert_eq!(row(&app), "");
    assert_eq!(app.items(None, None, "12-34".into(), false).len(), 1, "search still finds it");
    got.title = "Home safe".into();
    app.put_item(a.clone(), personal.clone(), Some(id.clone()), got).unwrap();
    let mut got = app.item(a.clone(), personal.clone(), id.clone()).unwrap();
    assert!(got.conceal_notes, "an edit keeps it");
    got.conceal_notes = false;
    app.put_item(a.clone(), personal.clone(), Some(id.clone()), got).unwrap();
    assert!(!app.item(a.clone(), personal.clone(), id.clone()).unwrap().conceal_notes);
    assert_eq!(row(&app), "combination 12-34-56");
}

/// Teams as the apps show them (UI.md "Team"): none on a server without them; the
/// owner sees members and seats, a member only the name and owner, an invitee *Join*.
#[test]
fn teams() {
    let off = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (app, dir) = app();
    let x = app.signup(off, "alice".into(), "pw".into(), None).unwrap();
    assert_eq!(app.people_page(x.account.id).unwrap().teams, None, "no teams");

    let (url, db) = server_at(plaintext_server::Config { open_signup: true, teams: true, trial: Some(14 * 86400), ..Default::default() });
    let new = |name: &str| app.signup(url.clone(), name.into(), "pw".into(), None).unwrap().account.id;
    let (_admin, bob, carol, dave) = (new("root"), new("bob"), new("carol"), new("dave"));
    assert_eq!(app.people_page(bob.clone()).unwrap().teams, Some(TeamState { team: None, invites: vec![] }));
    app.create_team(bob.clone(), " Fam ".into(), 3).unwrap();
    let t = app.people_page(bob.clone()).unwrap().teams.unwrap().team.unwrap();
    assert_eq!((t.name.as_str(), t.is_owner, t.seats, t.asked, t.paid, t.until), ("Fam", true, 0, 3, false, None));
    assert!(matches!(app.add_person(bob.clone(), "carol".into(), true, None, vec![]), Err(PlaintextError::Server { code: 402, .. })), "nobody is invited before it pays");

    // Paid for 3 seats (written straight into the server's database, where Stripe's webhook would).
    let until = now() + 30 * 86400;
    let sql = plaintext_server::open_db(db.to_str().unwrap()).unwrap();
    sql.execute(&format!("UPDATE teams SET until = {until}, seats = 3"), []).unwrap();
    sql.execute(&format!("UPDATE team_members SET covered_since = {}", now()), []).unwrap();
    app.add_person(bob.clone(), " Carol ".into(), true, None, vec![]).unwrap();
    let work = app.vaults().into_iter().find(|v| v.account_id == bob && v.is_default).unwrap();
    let link = app.add_by_link(bob.clone(), true, None, vec![VaultPick { vault: work.id.clone(), role: Role::Reader }]).unwrap();
    assert!(link.starts_with("plaintext:invite:"));
    // Nobody has used it yet: it's listed to send again, and holds the last seat until it's taken back.
    let page = app.people_page(bob.clone()).unwrap();
    let [open] = page.links.as_slice() else { panic!("{:?}", page.links) };
    assert_eq!((open.link.as_ref(), open.team, &open.vaults, page.seat), (Some(&link), true, &vec![work.name.clone()], Seat::Full));
    assert!(open.expires > now() + 6 * 86400);
    app.take_back_invite(bob.clone(), open.id.clone()).unwrap();
    let page = app.people_page(bob.clone()).unwrap();
    assert_eq!((page.links, page.seat), (vec![], Seat::Free));
    app.add_person(bob.clone(), "dave".into(), true, None, vec![]).unwrap();
    // The Inbox shows each invite from the next sync on, until it's answered.
    let inbox = |who: &String| {
        app.sync(who.clone()).unwrap();
        app.inbox(who.clone()).unwrap().into_iter().map(|e| (e.id, e.from, matches!(e.content, InboxContent::TeamInvite { name } if name == "Fam"))).collect::<Vec<_>>()
    };
    assert_eq!((inbox(&carol), inbox(&dave)), (vec![(t.id.clone(), "bob".into(), true)], vec![(t.id.clone(), "bob".into(), true)]));
    let inv = app.people_page(carol.clone()).unwrap().teams.unwrap();
    assert_eq!(inv.team, None);
    assert_eq!(inv.invites.iter().map(|i| (i.name.as_str(), i.owner.as_str(), i.team.as_str())).collect::<Vec<_>>(), [("Fam", "bob", t.id.as_str())]);
    app.join_team(carol.clone(), t.id.clone()).unwrap();
    assert_eq!(app.accounts().into_iter().find(|a| a.id == carol).unwrap().plan.unwrap().name, "team", "joining shows the team's plan");
    app.decline_team(dave.clone(), t.id.clone()).unwrap();
    assert!(app.inbox(carol.clone()).unwrap().is_empty() && app.inbox(dave.clone()).unwrap().is_empty());

    // A member sees the name, owner and how long it pays; nothing more.
    let seen = app.people_page(carol.clone()).unwrap().teams.unwrap().team.unwrap();
    assert!(!seen.is_owner && seen.paid && seen.members.is_empty() && seen.invited.is_empty() && seen.checkout.is_none());
    assert_eq!((seen.name.as_str(), seen.owner.as_str()), ("Fam", "bob"));

    // The owner sees everyone, who's verified on this device, and seconds throughout.
    let t = app.people_page(bob.clone()).unwrap().teams.unwrap().team.unwrap();
    assert_eq!(t.members.iter().map(|m| (m.username.as_str(), m.is_me, m.verified, m.covered)).collect::<Vec<_>>(), [("bob", true, true, true), ("carol", false, false, true)]);
    assert!(t.members.iter().all(|m| m.joined <= now() && m.last_active.is_some_and(|l| l <= now() && l + 600 > now())));
    assert!(t.invited.is_empty(), "dave declined");

    // A vault with carol in it is a team vault for her; removing her from the team leaves her in it.
    let v = app.create_vault(bob.clone(), "Family".into()).unwrap();
    app.share_vault(bob.clone(), v.clone(), "carol".into(), Role::Writer, None).unwrap();
    app.remove_team_member(bob.clone(), "carol".into()).unwrap();
    assert_eq!(app.team_vaults(bob.clone(), "carol".into()).unwrap(), [v.as_str()]);
    app.revoke(bob.clone(), v.clone(), "carol".into()).unwrap();
    assert!(app.team_vaults(bob.clone(), "carol".into()).unwrap().is_empty());
    assert!(matches!(app.remove_team_member(bob.clone(), "../account".into()), Err(PlaintextError::Invalid { .. })), "only a username goes into the path");

    assert!(matches!(app.leave_team(bob.clone()), Err(PlaintextError::Server { code: 409, .. })), "the owner hands it on or deletes it");
    app.delete_team(bob.clone()).unwrap();
    assert_eq!(app.people_page(bob).unwrap().teams, Some(TeamState { team: None, invites: vec![] }));
    let _ = std::fs::remove_dir_all(dir);
}

/// The period the apps count down is the one the code uses, however the URI repeats it.
#[test]
fn totp_period_matches_the_code() {
    let c = totp_code("otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&period=0&PERIOD=60".into()).unwrap();
    assert_eq!(c.period, 60);
    assert!(totp_code("otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&period=0".into()).is_none());
}

/// What each action costs over a link with 300 ms per request (#1504): the
/// requests, `persist`s and time. `cargo test -p plaintext-ffi action_budget -- --ignored --nocapture`.
#[test]
#[ignore]
fn action_budget() {
    use std::sync::atomic::Ordering::SeqCst;
    let url = server();
    let (far, seen, delay) = counting(&url, 0);
    let (alice, dir) = app();
    let r = alice.signup(far.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id.clone();
    let personal = alice.vaults()[0].id.clone();
    let work = alice.create_vault(a.clone(), "Work".into()).unwrap();
    let add = |title: &str| {
        let mut it = item_template("login".into());
        it.title = title.into();
        alice.put_item(a.clone(), personal.clone(), None, it).unwrap()
    };
    let refs = |ids: &[String]| ids.iter().map(|i| (a.clone(), personal.clone(), i.clone())).collect::<Vec<_>>();
    let ten: Vec<String> = (0..10).map(|i| add(&format!("Ten {i}"))).collect();
    let hundreds: Vec<String> = (0..200).map(|i| add(&format!("Item {i}"))).collect();
    delay.store(300, SeqCst);
    let mut rows = vec![];
    let mut measure = |name: &str, f: &mut dyn FnMut()| {
        let (n, p, t) = (seen.load(SeqCst), PERSISTS.get(), std::time::Instant::now());
        f();
        rows.push(format!("| {name} | {} | {} | {:.1} s |", seen.load(SeqCst) - n, PERSISTS.get() - p, t.elapsed().as_secs_f64()));
    };
    measure("Unlock", &mut || {
        alice.lock(false);
        alice.resume(far.clone(), r.unlock.clone().unwrap()).unwrap();
    });
    measure("Sync", &mut || alice.sync(a.clone()).unwrap());
    let mut id = String::new();
    measure("New item", &mut || id = add("Router"));
    measure("Edit", &mut || {
        let mut it = alice.item(a.clone(), personal.clone(), id.clone()).unwrap();
        it.notes = "edited".into();
        alice.put_item(a.clone(), personal.clone(), Some(id.clone()), it).unwrap();
    });
    measure("Edit, saved here (the Linux app)", &mut || {
        let mut it = alice.item(a.clone(), personal.clone(), id.clone()).unwrap();
        it.notes = "edited here".into();
        alice.save_here(a.clone(), personal.clone(), id.clone(), false, it).unwrap();
    });
    measure("Its push", &mut || alice.push_vault(a.clone(), personal.clone()).unwrap());
    measure("Favorite", &mut || alice.set_flags(a.clone(), personal.clone(), id.clone(), true, false).unwrap());
    measure("Archive", &mut || alice.set_flags(a.clone(), personal.clone(), id.clone(), true, true).unwrap());
    measure("Trash", &mut || alice.trash_item(a.clone(), personal.clone(), id.clone()).unwrap());
    measure("Restore", &mut || alice.restore_item(a.clone(), personal.clone(), id.clone()).unwrap());
    measure("Attach", &mut || alice.attach_file(a.clone(), personal.clone(), id.clone(), "codes.txt".into(), b"codes".to_vec()).unwrap());
    let file = alice.item(a.clone(), personal.clone(), id.clone()).unwrap().files[0].id.clone();
    measure("Open attachment", &mut || drop(alice.download_file(a.clone(), personal.clone(), id.clone(), file.clone()).unwrap()));
    let mut moved = String::new();
    measure("Move (with an attachment)", &mut || moved = alice.move_item(a.clone(), personal.clone(), id.clone(), a.clone(), work.clone()).unwrap());
    alice.trash_item(a.clone(), work.clone(), moved.clone()).unwrap();
    measure("Delete for good", &mut || alice.purge_item(a.clone(), work.clone(), moved.clone()).unwrap());
    let (half, rest) = ten.split_at(5);
    measure("Move 5 items", &mut || assert!(alice.move_items(refs(half), &a, &work, &|_| {}).iter().all(Result::is_ok)));
    measure("Delete 5 items", &mut || assert!(alice.trash_items(refs(rest), true).iter().all(Result::is_ok)));
    let (half, rest) = hundreds.split_at(100);
    measure("Move 100 items", &mut || assert!(alice.move_items(refs(half), &a, &work, &|_| {}).iter().all(Result::is_ok)));
    measure("Delete 100 items", &mut || assert!(alice.trash_items(refs(rest), true).iter().all(Result::is_ok)));
    measure("Undo deleting 100 items", &mut || assert!(alice.trash_items(refs(rest), false).iter().all(Result::is_ok)));
    println!("| Action | Requests | Persists | Time |\n|---|---|---|---|\n{}", rows.join("\n"));
    let _ = std::fs::remove_dir_all(dir);
}

/// `save_here` makes no request and shows the item at once, waiting to be sent; `push_vault` sends it with a pull and a
/// push, and no version of its own (the Linux app's Save).
#[test]
fn save_here_then_push() {
    use std::sync::atomic::Ordering::SeqCst;
    let url = server();
    let (far, seen, _) = counting(&url, 0);
    let (alice, dir) = app();
    let a = alice.signup(far, "alice".into(), "pw".into(), Some("setup-code".into())).unwrap().account.id;
    let personal = alice.vaults()[0].id.clone();
    let id = new_item_id();
    let mut it = item_template("login".into());
    it.title = "Router".into();
    let n = seen.load(SeqCst);
    alice.save_here(a.clone(), personal.clone(), id.clone(), true, it.clone()).unwrap();
    it.title = "Router (edited)".into();
    alice.save_here(a.clone(), personal.clone(), id.clone(), false, it).unwrap();
    assert_eq!(seen.load(SeqCst), n, "no request");
    assert_eq!(alice.item(a.clone(), personal.clone(), id.clone()).unwrap().title, "Router (edited)");
    assert!(alice.accounts()[0].pending, "waiting to be sent");
    let versions = alice.item_history(a.clone(), personal.clone(), id.clone()).unwrap().len();
    alice.push_vault(a.clone(), personal.clone()).unwrap();
    assert_eq!(seen.load(SeqCst), n + 2, "a pull and a push");
    assert!(!alice.accounts()[0].pending, "sent");
    assert_eq!(alice.item_history(a.clone(), personal.clone(), id.clone()).unwrap().len(), versions, "sending adds no version");
    let _ = std::fs::remove_dir_all(dir);
}

/// A Save waiting behind a sync's request when Plaintext locks (#1814): `after` happens while it waits (none of it waits
/// for the save), then the sync lets go. Gives the save's result, with the app, its account, vault, the item and the unlock data.
fn save_across_lock(after: impl FnOnce(&PlaintextApp, &str, &UnlockData) + Send) -> (Res<()>, PlaintextApp, PathBuf, String, String, String, UnlockData, String) {
    let url = server();
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let (a, unlock) = (r.account.id, r.unlock.unwrap());
    let personal = alice.vaults()[0].id.clone();
    let id = new_item_id();
    let mut it = item_template("login".into());
    it.title = "Router".into();
    let acct = alice.acct(&a).unwrap();
    let sync = acct.session.lock().unwrap();
    let saved = std::thread::scope(|t| {
        let save = t.spawn(|| alice.save_here(a.clone(), personal.clone(), id.clone(), true, it));
        while !acct.busy() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        after(&alice, &a, &unlock);
        drop(sync);
        save.join().unwrap()
    });
    drop(acct);
    (saved, alice, dir, a, personal, id, unlock, url)
}

/// Locking while it waits doesn't lose it: it's kept here and shows (waiting to be sent) after the next unlock.
#[test]
fn save_waiting_survives_lock() {
    let (saved, alice, dir, a, personal, id, unlock, url) = save_across_lock(|app, _, _| app.lock(false));
    saved.unwrap();
    assert!(alice.accounts().is_empty(), "still locked");
    alice.resume(url, unlock).unwrap();
    assert_eq!(alice.item(a.clone(), personal, id).unwrap().title, "Router");
    let _ = std::fs::remove_dir_all(dir);
}

/// *Unlock with a PIN*: the PIN opens what was open at the lock, five wrong ones or a lock that ends the sessions leave
/// only the password, and what the app keeps arms it again after that.
#[test]
fn pin_unlock() {
    let url = server();
    let (app, dir) = app();
    let r = app.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id.clone();
    assert!(!app.pin_armed() && app.set_pin("123456".into()).is_err());
    let kept = app.set_pin("902134".into()).unwrap();
    assert!(app.pin_armed() && kept.len() == 1 && kept.contains_key(&a));

    app.lock(false);
    assert!(!app.is_unlocked() && app.pin_armed());
    let wrong = app.open_with_pin("902135".into());
    assert!(wrong.sessions.is_none());
    assert_eq!(wrong.left, 4);
    let open = |app: &PlaintextApp| app.resume_local(url.clone(), app.open_with_pin("902134".into()).sessions.unwrap().remove(0)).unwrap();
    open(&app);
    assert!(app.is_unlocked());

    // Five in a row, counted from the last one that opened it, and then the right one opens nothing either.
    app.lock(false);
    for left in [4, 3, 2, 1, 0] {
        assert_eq!(app.open_with_pin("902135".into()).left, left);
    }
    assert!(!app.pin_armed() && app.open_with_pin("902134".into()).sessions.is_none());

    // The password, and what the app kept, make it work again; another account's says nothing.
    app.login(url.clone(), r.secret_key.clone(), "pw".into()).unwrap();
    assert!(app.arm_pin(HashMap::from([("00".repeat(16), kept[&a].clone())])).is_none() && !app.pin_armed());
    assert!(app.arm_pin(kept.clone()).unwrap().contains_key(&a) && app.pin_armed());
    app.lock(false);
    open(&app);
    app.disarm_pin();
    assert!(!app.pin_armed());
    app.arm_pin(kept).unwrap();
    app.lock(true);
    assert!(!app.pin_armed(), "sessions that ended open nothing");
    let _ = std::fs::remove_dir_all(dir);
}

/// The password asked again while open: the server's word isn't taken for it, and a changed one counts at once.
#[test]
fn password_check() {
    let url = server();
    let (app, dir) = app();
    let r = app.signup(url, "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let (a, sk) = (r.account.id.clone(), r.secret_key.clone());
    let check = |pw: &str| app.check_password(a.clone(), sk.clone(), pw.into());
    assert!(check("pw").is_ok() && app.is_unlocked());
    assert!(matches!(check("pw2"), Err(PlaintextError::WrongPassword)) && matches!(check(""), Err(PlaintextError::WrongPassword)));
    app.change_password(a.clone(), sk.clone(), "pw".into(), "pw2".into()).unwrap();
    assert!(matches!(check("pw"), Err(PlaintextError::WrongPassword)) && check("pw2").is_ok());
    app.lock(false);
    assert!(matches!(check("pw2"), Err(PlaintextError::Locked)));
    let _ = std::fs::remove_dir_all(dir);
}

/// Unlocked again while it still waits: the unlock doesn't wait for it, and it's saved on the account as unlocked now,
/// not over what that account saved meanwhile.
#[test]
fn save_waiting_survives_lock_and_unlock() {
    let other = new_item_id();
    let (saved, alice, dir, a, personal, id, unlock, url) = save_across_lock(|app, a, unlock| {
        let (server, vault) = (app.accounts()[0].server.clone(), app.vaults()[0].id.clone());
        app.lock(false);
        app.resume_local(server, unlock.clone()).unwrap();
        let mut it = item_template("login".into());
        it.title = "Mail".into();
        app.save_here(a.to_string(), vault.clone(), other.clone(), true, it).unwrap();
    });
    saved.unwrap();
    // On this device too, not only in memory.
    alice.lock(false);
    alice.resume_local(url, unlock).unwrap();
    assert_eq!(alice.item(a.clone(), personal.clone(), id).unwrap().title, "Router");
    assert_eq!(alice.item(a, personal, other).unwrap().title, "Mail");
    let _ = std::fs::remove_dir_all(dir);
}

/// Unlocked again over a slow server while it waits, and let go once that unlock has read this device's copies (it's
/// syncing): it waits for the account to open, then is saved there, not into the copies the unlock already read.
#[test]
fn save_waiting_survives_slow_unlock() {
    use std::sync::atomic::Ordering::SeqCst;
    let url = server();
    let (far, seen, delay) = counting(&url, 0);
    let (alice, dir) = app();
    let r = alice.signup(far.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let (a, unlock) = (r.account.id, r.unlock.unwrap());
    let personal = alice.vaults()[0].id.clone();
    // The requests an unlock makes before it reads the copies.
    let before = seen.load(SeqCst);
    Session::resume(Http::new(&far), unlock.token.clone(), account_of(&unlock).unwrap()).unwrap();
    let resumed = seen.load(SeqCst) - before;
    let id = new_item_id();
    let mut it = item_template("login".into());
    it.title = "Router".into();
    let acct = alice.acct(&a).unwrap();
    let sync = acct.session.lock().unwrap();
    std::thread::scope(|t| {
        let save = t.spawn(|| alice.save_here(a.clone(), personal.clone(), id.clone(), true, it));
        while !acct.busy() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        alice.lock(false);
        delay.store(300, SeqCst);
        let base = seen.load(SeqCst);
        let opened = t.spawn(|| alice.resume(far.clone(), unlock.clone()));
        while seen.load(SeqCst) <= base + resumed {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(sync);
        save.join().unwrap().unwrap();
        opened.join().unwrap().unwrap();
    });
    drop(acct);
    delay.store(0, SeqCst);
    assert_eq!(alice.item(a.clone(), personal.clone(), id.clone()).unwrap().title, "Router");
    alice.lock(false);
    alice.resume_local(far, unlock).unwrap();
    assert_eq!(alice.item(a, personal, id).unwrap().title, "Router");
    let _ = std::fs::remove_dir_all(dir);
}

/// Let go while an unlock reads this device's copies, which then fails (a session the server ended): it waits for that,
/// then is kept here.
#[test]
fn save_waiting_waits_for_failing_unlock() {
    use std::sync::atomic::Ordering::SeqCst;
    let url = server();
    let (far, _, delay) = counting(&url, 0);
    let (alice, dir) = app();
    let r = alice.signup(far.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let (a, unlock) = (r.account.id, r.unlock.unwrap());
    let personal = alice.vaults()[0].id.clone();
    let id = new_item_id();
    let mut it = item_template("login".into());
    it.title = "Router".into();
    let acct = alice.acct(&a).unwrap();
    let sync = acct.session.lock().unwrap();
    std::thread::scope(|t| {
        let save = t.spawn(|| alice.save_here(a.clone(), personal.clone(), id.clone(), true, it));
        while !acct.busy() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        alice.lock(false);
        delay.store(1000, SeqCst);
        let opened = t.spawn(|| alice.resume(far.clone(), UnlockData { token: "ended".into(), ..unlock.clone() }));
        while !alice.locked.lock().unwrap().opening.contains_key(&a) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(sync);
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert!(!save.is_finished(), "it waits for the unlock");
        assert!(opened.join().unwrap().is_err());
        save.join().unwrap().unwrap();
    });
    drop(acct);
    delay.store(0, SeqCst);
    alice.resume_local(far, unlock).unwrap();
    assert_eq!(alice.item(a, personal, id).unwrap().title, "Router");
    let _ = std::fs::remove_dir_all(dir);
}

/// An unlock that fails while it waits (a session the server ended) read nothing over it: it's kept here at once.
#[test]
fn save_waiting_survives_failed_unlock() {
    let started = std::time::Instant::now();
    let (saved, alice, dir, a, personal, id, unlock, url) = save_across_lock(|app, _, unlock| {
        let server = app.accounts()[0].server.clone();
        app.lock(false);
        assert!(app.resume(server, UnlockData { token: "ended".into(), ..unlock.clone() }).is_err());
    });
    saved.unwrap();
    // Left open, that unlock is waited for with no end. A loaded CI runner takes over 5 s for the rest of this.
    assert!(started.elapsed() < std::time::Duration::from_secs(60), "it didn't wait for that unlock");
    alice.resume_local(url, unlock).unwrap();
    assert_eq!(alice.item(a, personal, id).unwrap().title, "Router");
    let _ = std::fs::remove_dir_all(dir);
}

/// Signed out while it waits: it isn't kept, and doesn't bring back the copies signing out removed.
#[test]
fn save_waiting_after_sign_out_keeps_nothing() {
    let (saved, _alice, dir, a, ..) = save_across_lock(|app, a, unlock| {
        let server = app.accounts()[0].server.clone();
        app.lock(false);
        app.sign_out(a.into(), server, Some(unlock.clone()), vec![]);
    });
    assert!(matches!(saved, Err(PlaintextError::Locked)));
    assert!(!dir.join("vaults").join(&a[..16]).exists(), "no copies");
    let _ = std::fs::remove_dir_all(dir);
}

/// Signed out of a locked account while its password unlock, or one from the keychain, waits for the server: it stays
/// closed, leaves no copies, and the session the unlock made ends. Signing in again opens it.
#[test]
fn unlock_running_as_the_account_is_signed_out() {
    let url = server();
    let (alice, dir) = app();
    let alice = Arc::new(alice);
    let r = alice.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let (a, sk, unlock) = (r.account.id, r.secret_key, r.unlock.unwrap());
    let (other, other_dir) = app();
    other.login(url.clone(), sk.clone(), "pw".into()).unwrap();
    // As the server gets `request`, the account is signed out of here.
    let far = |request: &'static str| {
        let (alice, a, url2) = (alice.clone(), a.clone(), url.clone());
        proxy_counted(&url, request, true, Some(Box::new(move || alice.sign_out(a, url2, None, vec![]))), Counter::default(), Counter::default())
    };
    let closed = |r: Res<()>| {
        assert_eq!(r.unwrap_err().to_string(), "This account was signed out meanwhile.");
        assert!(alice.accounts().is_empty() && alice.vaults().is_empty() && alice.items(None, None, String::new(), false).is_empty());
        assert!(!dir.join("vaults").join(&a[..16]).exists(), "no copies");
        // Ended in the background.
        let started = std::time::Instant::now();
        while other.sessions(a.clone()).unwrap().len() > 1 {
            assert!(started.elapsed() < std::time::Duration::from_secs(10), "its session is still there");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    alice.lock(false);
    // The keychain's session, which signing out wasn't given: ended by the unlock that had it.
    closed(alice.resume(far("GET /v1/account"), unlock).map(drop));
    closed(alice.login(far("POST /v1/login"), sk.clone(), "pw".into()).map(drop));
    alice.login(url, sk, "pw".into()).unwrap();
    assert_eq!(alice.accounts().len(), 1);
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(other_dir);
}

/// A save made here into a vault bob was made a reader of since his last sync: kept here like an offline edit made
/// before a demotion, and its push says why (`put_item` took it back instead).
#[test]
fn save_here_after_demotion() {
    let url = server();
    let (alice, _) = app();
    let a = alice.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let (bob, dir) = app();
    let b = bob.signup(url, "bob".into(), "bob pw".into(), Some(alice.add_by_link(a.clone(), false, None, vec![]).unwrap())).unwrap().account.id;
    alice.sync(a.clone()).unwrap();
    let fam = alice.create_vault(a.clone(), "Family".into()).unwrap();
    alice.share_vault(a.clone(), fam.clone(), "bob".into(), Role::Writer, None).unwrap();
    bob.sync(b.clone()).unwrap();
    alice.share_vault(a.clone(), fam.clone(), "bob".into(), Role::Reader, None).unwrap();
    let id = new_item_id();
    let mut it = item_template("login".into());
    it.title = "Bank".into();
    bob.save_here(b.clone(), fam.clone(), id.clone(), true, it).unwrap();
    assert!(matches!(bob.push_vault(b.clone(), fam.clone()), Err(PlaintextError::ReadOnly)));
    assert!(bob.item(b.clone(), fam.clone(), id).is_ok() && bob.accounts()[0].pending, "kept here, unsent");
    // Now that this device knows, it refuses the next one itself.
    assert!(matches!(bob.save_here(b.clone(), fam.clone(), new_item_id(), true, item_template("login".into())), Err(PlaintextError::ReadOnly)));
    let _ = std::fs::remove_dir_all(dir);
}

/// Moving or deleting many items makes as many requests for 2 items as for 10
/// (#1504), and each item gets its own result: across accounts, with attachments,
/// with an id that's gone and with an original edited elsewhere mid-move.
#[test]
fn move_and_trash_many() {
    let url = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (far, seen, _) = counting(&url, 0);
    let (app, dir) = app();
    let x = app.signup(far.clone(), "alice".into(), "pw".into(), None).unwrap();
    let y = app.signup(far.clone(), "bob".into(), "pw".into(), None).unwrap();
    let (a, b) = (x.account.id.clone(), y.account.id.clone());
    let default = |id: &str| app.vaults().into_iter().find(|v| v.account_id == id && v.is_default).unwrap().id;
    let (personal, bobs) = (default(&a), default(&b));
    let work = app.create_vault(a.clone(), "Work".into()).unwrap();
    let shelf = app.create_vault(a.clone(), "Shelf".into()).unwrap();
    let add = |vault: &str, title: &str| {
        let mut it = item_template("login".into());
        it.title = title.into();
        (a.clone(), vault.to_string(), app.put_item(a.clone(), vault.into(), None, it).unwrap())
    };
    let titles = |acct: &str, v: &str| {
        let mut t = app.items(Some(acct.into()), Some(v.into()), "".into(), false).into_iter().map(|i| i.title).collect::<Vec<_>>();
        t.sort();
        t
    };
    let requests = |f: &mut dyn FnMut()| {
        let n = seen.load(std::sync::atomic::Ordering::SeqCst);
        f();
        seen.load(std::sync::atomic::Ordering::SeqCst) - n
    };
    let (mut moves, mut trashes, mut restores) = (vec![], vec![], vec![]);
    for n in [2, 10] {
        // From two vaults at once.
        let items: Vec<_> = (0..n).map(|i| add(if i % 2 == 0 { &personal } else { &work }, &format!("{n}-{i}"))).collect();
        trashes.push(requests(&mut || assert!(app.trash_items(items.clone(), true).iter().all(Result::is_ok))));
        assert!(titles(&a, &personal).iter().chain(&titles(&a, &work)).all(|t| !t.starts_with(&format!("{n}-"))));
        assert_eq!(app.trashed_items("".into()).len(), n);
        restores.push(requests(&mut || assert!(app.trash_items(items.clone(), false).iter().all(Result::is_ok))));
        assert!(app.trashed_items("".into()).is_empty());
        let mut moved = vec![];
        moves.push(requests(&mut || moved = app.move_items(items.clone(), &a, &shelf, &|_| {})));
        assert!(moved.iter().all(Result::is_ok), "{moved:?}");
        assert_eq!(titles(&a, &shelf).iter().filter(|t| t.starts_with(&format!("{n}-"))).count(), n);
        assert!(titles(&a, &personal).iter().chain(&titles(&a, &work)).all(|t| !t.starts_with(&format!("{n}-"))));
    }
    assert_eq!(trashes[0], trashes[1], "trash");
    assert_eq!(restores[0], restores[1], "restore");
    assert_eq!(moves[0], moves[1], "move");
    assert!(!app.accounts().iter().any(|i| i.pending));

    // To another account: one with an attachment, one gone, one edited on another
    // device mid-move (it stays, and so does its copy).
    let (router, mail, notes) = (add(&personal, "Router"), add(&personal, "Mail"), add(&personal, "Notes"));
    app.attach_file(a.clone(), personal.clone(), router.2.clone(), "codes.txt".into(), b"recovery codes".to_vec()).unwrap();
    let gone = (a.clone(), personal.clone(), "00".repeat(16));
    let phone = PlaintextApp::new(dir.join("phone").to_string_lossy().into(), "phone".into());
    phone.login(url.clone(), x.secret_key.clone(), "pw".into()).unwrap();
    let (acct, vault, item) = notes.clone();
    MID_MOVE.set(Some(Box::new(move |_| {
        phone.sync(acct.clone()).unwrap();
        let mut edit = phone.item(acct.clone(), vault.clone(), item.clone()).unwrap();
        edit.notes = "edited".into();
        phone.put_item(acct, vault, Some(item), edit).unwrap();
    })));
    let steps = std::cell::RefCell::new(vec![]);
    let r = app.move_items(vec![router.clone(), gone, mail.clone(), notes.clone()], &b, &bobs, &|s| steps.borrow_mut().push(s));
    assert!(MID_MOVE.take().is_none());
    assert!(r[0].is_ok() && matches!(r[1], Err(PlaintextError::NotFound { .. })) && r[2].is_ok() && r[3].is_ok(), "{r:?}");
    assert_eq!(*steps.borrow(), [MoveStep::Checking, MoveStep::Files { done: 0, total: 1 }, MoveStep::Copying, MoveStep::Removing]);
    assert_eq!(titles(&b, &bobs).iter().filter(|t| ["Router", "Mail", "Notes"].contains(&t.as_str())).count(), 3);
    assert_eq!(titles(&a, &personal).iter().filter(|t| ["Router", "Mail", "Notes"].contains(&t.as_str())).collect::<Vec<_>>(), ["Notes"]);
    assert_eq!(app.item(a.clone(), personal.clone(), notes.2).unwrap().notes, "edited");
    let copy = r[0].as_ref().unwrap().clone();
    let f = app.item(b.clone(), bobs.clone(), copy.clone()).unwrap().files[0].id.clone();
    assert_eq!(app.download_file(b.clone(), bobs.clone(), copy, f).unwrap(), b"recovery codes");
    assert_eq!(std::fs::read_dir(dir.join("vaults").join(&a[..16]).join("moves")).unwrap().count(), 0, "no record is left");
    let _ = std::fs::remove_dir_all(dir);
}

/// Related items and item links through the apps' calls (DESIGN "Related items and item links"): items moved together
/// keep their links, and a link only ever leads to its item, in whichever unlocked account has it.
#[test]
fn related_items_and_item_links() {
    let url = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (app, dir) = app();
    let x = app.signup(url.clone(), "alice".into(), "pw".into(), None).unwrap();
    let y = app.signup(url.clone(), "bob".into(), "pw".into(), None).unwrap();
    let (a, b) = (x.account.id.clone(), y.account.id.clone());
    let default = |id: &str| app.vaults().into_iter().find(|v| v.account_id == id && v.is_default).unwrap().id;
    let (home, bobs) = (default(&a), default(&b));
    let add = |title: &str| {
        let mut it = item_template("server".into());
        it.title = title.into();
        app.put_item(a.clone(), home.clone(), None, it).unwrap()
    };
    let (host, key, card) = (add("Host"), add("Key"), add("Card"));
    let names = |acct: &str, vault: &str, id: &str| app.related_items(acct.into(), vault.into(), id.into()).into_iter().map(|i| i.title).collect::<Vec<_>>();
    app.set_related(a.clone(), home.clone(), host.clone(), vec![key.clone(), card.clone()], true).unwrap();
    assert_eq!((names(&a, &home, &host), names(&a, &home, &key)), (vec!["Card".to_string(), "Key".into()], vec!["Host".to_string()]));
    // An editor's save keeps them.
    let mut it = app.item(a.clone(), home.clone(), host.clone()).unwrap();
    it.notes = "rack 4".into();
    app.put_item(a.clone(), home.clone(), Some(host.clone()), it).unwrap();
    assert_eq!(names(&a, &home, &host).len(), 2);

    let link = item_link(home.clone(), key.clone()).unwrap();
    let title = |l: &str| match app.open_item_link(l.into()) {
        ItemLink::Found { item } => format!("{} {}", item.title, item.trashed > 0),
        ItemLink::Unknown => "unknown".into(),
        ItemLink::Invalid => "invalid".into(),
    };
    assert_eq!(title(&link), "Key false");
    assert_eq!(app.items(None, None, link.clone(), false).into_iter().map(|i| i.id).collect::<Vec<_>>(), [key.as_str()]);
    app.trash_item(a.clone(), home.clone(), key.clone()).unwrap();
    assert_eq!((title(&link).as_str(), names(&a, &home, &host)), ("Key true", vec!["Card".to_string()]));
    app.restore_item(a.clone(), home.clone(), key.clone()).unwrap();
    assert_eq!(title(&item_link(bobs.clone(), key.clone()).unwrap()), "unknown");
    for bad in ["", "plaintext://item/x/y", "plaintext://fill/", &format!("{link}?reveal"), &link[..40]] {
        assert_eq!(title(bad), "invalid", "{bad}");
    }

    // Two moved together to another account stay linked there; the one left behind isn't, from either end.
    let all = [&host, &key].map(|i| (a.clone(), home.clone(), i.clone()));
    let new: Vec<String> = app.move_items(all.to_vec(), &b, &bobs, &|_| {}).into_iter().map(Result::unwrap).collect();
    assert_eq!((names(&b, &bobs, &new[0]), names(&b, &bobs, &new[1])), (vec!["Key".to_string()], vec!["Host".to_string()]));
    assert!(names(&a, &home, &card).is_empty());
    assert_eq!((title(&link).as_str(), title(&item_link(bobs, new[1].clone()).unwrap()).as_str()), ("unknown", "Key false"));
    app.lock(false);
    assert_eq!(title(&link), "unknown", "locked, a link says nothing of what's here");
    let _ = std::fs::remove_dir_all(dir);
}

/// A one-time code link offers the logins it may go in, the site's first.
#[test]
fn code_link_logins() {
    let url = server();
    let (app, dir) = app();
    let a = app.signup(url, "alice".into(), "pw".into(), Some("setup-code".into())).unwrap().account.id;
    let home = app.vaults()[0].id.clone();
    let add = |kind: &str, title: &str, username: &str, site: &str| {
        let mut it = item_template(kind.into());
        (it.title, it.username, it.urls) = (title.into(), username.into(), vec![site.into()]);
        app.put_item(a.clone(), home.clone(), None, it).unwrap()
    };
    add("login", "Bank", "bob", "https://bank.example");
    add("login", "Mail", "ann@example.com", "https://mail.example");
    add("login", "Credit", "ann@example.com", "https://www.clearscore.com");
    add("login", "ClearScore old", "bob", "");
    add("note", "ClearScore note", "", "");
    let gone = add("login", "ClearScore gone", "ann@example.com", "");
    app.trash_item(a.clone(), home.clone(), gone).unwrap();
    let link = "otpauth://totp/ClearScore:ann%40example.com?secret=JBSWY3DPEHPK3PXP&issuer=ClearScore";
    assert_eq!(code_setup(link.into()), Some(CodeSetup { issuer: "ClearScore".into(), account: "ann@example.com".into() }));
    let titles = |l: &str, q: &str| app.code_logins(l.into(), q.into()).into_iter().map(|i| i.title).collect::<Vec<_>>();
    assert_eq!(titles(link, ""), ["Credit", "ClearScore old", "Mail", "Bank"]);
    assert_eq!(titles(link, "ban"), ["Bank"]);
    assert!(titles("otpauth://hotp/x?secret=JBSWY3DPEHPK3PXP", "").is_empty());
    app.lock(false);
    assert!(titles(link, "").is_empty(), "locked, it says nothing of what's here");
    let _ = std::fs::remove_dir_all(dir);
}

/// A sync doesn't hold up what the person does: an edit made while it runs
/// goes first, and the sync finishes after it (#1504).
#[test]
fn sync_lets_an_edit_go_first() {
    let url = server();
    let (far, _, _) = counting(&url, 100);
    let (app, dir) = app();
    let r = app.signup(far, "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id.clone();
    let personal = app.vaults()[0].id.clone();
    for i in 0..8 {
        app.create_vault(a.clone(), format!("Vault {i}")).unwrap();
    }
    let id = app.put_item(a.clone(), personal.clone(), None, item_template("login".into())).unwrap();
    let app = Arc::new(app);
    let (app2, acct) = (app.clone(), a.clone());
    let sync = std::thread::spawn(move || {
        app2.sync(acct).unwrap();
        std::time::Instant::now()
    });
    // Mid-sync: it pulls 10 vaults, 100 ms each.
    std::thread::sleep(std::time::Duration::from_millis(300));
    app.set_flags(a.clone(), personal.clone(), id.clone(), true, false).unwrap();
    let edited = std::time::Instant::now();
    assert!(edited < sync.join().unwrap(), "the edit waited for the whole sync");
    assert!(app.item(a, personal, id).unwrap().favorite);
    assert!(!app.accounts()[0].pending);
    let _ = std::fs::remove_dir_all(dir);
}

/// A batch cut short between its copies and its deletes: a lock keeps every
/// record, and the unlock finishes them in one go, an original edited meanwhile
/// staying. A delete push that fails is the error only of the items it would
/// have deleted, not of one edited elsewhere; and an item listed twice moves once.
#[test]
fn move_many_cut_short() {
    let url = server();
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id.clone();
    let personal = alice.vaults()[0].id.clone();
    let work = alice.create_vault(a.clone(), "Work".into()).unwrap();
    let records = || std::fs::read_dir(dir.join("vaults").join(&a[..16]).join("moves")).unwrap().count();
    let add = |title: &str| {
        let mut it = item_template("login".into());
        it.title = title.into();
        (a.clone(), personal.clone(), alice.put_item(a.clone(), personal.clone(), None, it).unwrap())
    };
    let here = |i: &(String, String, String)| alice.item(a.clone(), personal.clone(), i.2.clone()).is_ok();
    let phone = Arc::new(PlaintextApp::new(dir.join("phone").to_string_lossy().into(), "phone".into()));
    phone.login(url.clone(), r.secret_key.clone(), "pw".into()).unwrap();
    let edit = |p: &PlaintextApp, i: &(String, String, String)| {
        p.sync(i.0.clone()).unwrap();
        let mut it = p.item(i.0.clone(), i.1.clone(), i.2.clone()).unwrap();
        it.notes = "edited".into();
        p.put_item(i.0.clone(), i.1.clone(), Some(i.2.clone()), it).unwrap();
    };

    let (x, y, z) = (add("X"), add("Y"), add("Z"));
    lock_mid_move();
    let res = alice.move_items(vec![x.clone(), y.clone(), z.clone()], &a, &work, &|_| {});
    assert!(MID_MOVE.take().is_none());
    assert!(res.iter().all(|r| matches!(r, Err(PlaintextError::Locked))), "{res:?}");
    assert_eq!(records(), 3);
    edit(&phone, &z);
    alice.resume(url.clone(), r.unlock.clone().unwrap()).unwrap();
    assert!(!here(&x) && !here(&y) && here(&z), "the unlock finished X and Y; Z was edited");
    assert_eq!(records(), 0);
    assert_eq!(alice.items(None, Some(work.clone()), "".into(), false).len(), 3);

    let (d, e) = (add("D"), add("E"));
    let (p2, e2) = (phone.clone(), e.clone());
    MID_MOVE.set(Some(Box::new(move |_| edit(&p2, &e2))));
    let pushes = failing(&url, "PUT ");
    BEFORE_DELETE.set(Some(Box::new(move |s| s.t.base = pushes)));
    let res = alice.move_items(vec![d.clone(), e.clone()], &a, &work, &|_| {});
    assert!(MID_MOVE.take().is_none() && BEFORE_DELETE.take().is_none());
    assert!(matches!(res[0], Err(PlaintextError::Server { code: 503, .. })) && res[1].is_ok(), "{res:?}");
    assert!(here(&d) && here(&e));
    assert_eq!(records(), 1, "D's waits");
    let u = url.clone();
    alice.acct(&a).unwrap().session.lock().unwrap().t.base = u;
    alice.sync(a.clone()).unwrap();
    assert!(!here(&d) && here(&e) && records() == 0);

    let f = add("F");
    let res = alice.move_items(vec![f.clone(), f.clone()], &a, &work, &|_| {});
    assert!(res[0].is_ok() && matches!(res[1], Err(PlaintextError::NotFound { .. })), "{res:?}");
    assert_eq!(alice.items(None, Some(work.clone()), "".into(), false).into_iter().filter(|i| i.title == "F").count(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

/// Every logo's paths come out plain (absolute M, L, Q, C and Z with plain numbers), which XAML's path parser on
/// Windows takes, and none came out empty.
#[cfg(feature = "brands")]
#[test]
fn brand_paths_plain() {
    let all: Vec<serde_json::Value> = serde_json::from_str(include_str!("../../client/brands/brands.json")).unwrap();
    assert!(all.len() > 200);
    let mut total = 0;
    for b in all {
        let t = brand_tile(b["slug"].as_str().unwrap().into(), false).unwrap();
        for p in std::iter::once(&t.path).chain(t.layers.iter().map(|l| &l.path)) {
            assert!(p.starts_with('M') && p.chars().all(|c| "MLQCZ0123456789.,- ".contains(c)), "{}: {p}", t.slug);
            total += p.len();
        }
    }
    assert!(total < 500_000, "{total} bytes");
}

/// Website icons: nothing is asked while the setting is off, an icon kept is sealed with the Account Key (no site
/// name or image in the file), read back after a lock, and turning the setting off deletes it.
#[test]
fn site_icons_sealed_and_off() {
    use std::sync::atomic::Ordering::SeqCst;
    let url = server();
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id.clone();
    let personal = alice.vaults()[0].id.clone();
    let mut it = item_template("login".into());
    it.title = "Borodutch Labs".into();
    it.urls = vec!["https://accounts.google.com/signin".into()];
    alice.put_item(a.clone(), personal.clone(), None, it).unwrap();
    let row = &alice.items(None, None, "".into(), false)[0];
    assert_eq!(row.icon_host, "accounts.google.com");
    if cfg!(feature = "brands") {
        assert_eq!(row.brand, "google");
        assert!(brand_tile("google".into(), true).is_some_and(|t| t.path.starts_with('M') && t.w == 24.0));
    } else {
        assert!(row.brand.is_empty() && brand_tile("google".into(), true).is_none(), "no logos in the build");
    }

    // Off, as the app starts: no request at all.
    let host = "icons.example.com".to_string();
    let gets = || site_icons::GETS.load(SeqCst);
    let before = gets();
    assert!(alice.fetch_site_icon(a.clone(), host.clone()).is_none());
    assert_eq!(gets(), before, "off: nothing went out");
    // On, the site is asked. Tests never reach the network (every request fails as if offline), and an unreachable
    // site isn't remembered as one without an icon: it's asked again.
    alice.set_site_icons(true);
    assert!(alice.fetch_site_icon(a.clone(), host.clone()).is_none());
    assert!(alice.fetch_site_icon(a.clone(), host.clone()).is_none());
    assert_eq!(gets(), before + 2);
    // A local name or an IP address is never asked.
    assert!(alice.fetch_site_icon(a.clone(), "nas.local".into()).is_none());
    assert!(alice.fetch_site_icon(a.clone(), "192.168.1.1".into()).is_none());
    assert_eq!(gets(), before + 2);

    let mut img = vec![];
    image::RgbaImage::from_pixel(32, 32, image::Rgba([10, 120, 220, 255])).write_to(&mut std::io::Cursor::new(&mut img), image::ImageFormat::Png).unwrap();
    let png = site_icons::decode(&img).unwrap();
    alice.acct(&a).unwrap().icons.lock().unwrap().put(host.clone(), Some(png.clone()));
    alice.save_site_icons();
    let file = dir.join("vaults").join(&a[..16]).join(site_icons::FILE);
    let sealed = std::fs::read(&file).unwrap();
    let has = |n: &[u8]| sealed.windows(n.len()).any(|w| w == n);
    assert!(!has(host.as_bytes()) && !has(b"example") && !has(b"\x89PNG") && !has(b"iVBOR"), "the file shows neither the site nor the image");
    // Fresh: given without asking again.
    assert_eq!(alice.fetch_site_icon(a.clone(), host.clone()), Some(png.clone()));
    assert_eq!(gets(), before + 2);
    // Read back after a lock; another account's key can't open it.
    alice.lock(false);
    assert!(alice.site_icon(a.clone(), host.clone()).is_none() && alice.fetch_site_icon(a.clone(), host.clone()).is_none(), "locked: nothing");
    alice.resume(url.clone(), r.unlock.clone().unwrap()).unwrap();
    assert_eq!(alice.site_icon(a.clone(), host.clone()), Some(png.clone()));
    let other = core::Account { id: core::crypto::random(), account_key: Zeroizing::new(core::crypto::random()) };
    assert!(site_icons::Icons::new(&other, file.parent().unwrap().into()).get(&host).is_none());

    // Off: forgotten here, and the file deleted.
    alice.set_site_icons(false);
    assert!(!file.exists());
    assert!(alice.site_icon(a.clone(), host.clone()).is_none());
    alice.set_site_icons(true);
    assert!(alice.site_icon(a.clone(), host.clone()).is_none(), "nothing came back");
    let _ = std::fs::remove_dir_all(dir);
}

/// Dismissing the two-factor finding on one device leaves it out of Watchtower there and on the account's other
/// devices, lists it under the dismissed ones, makes no new version, and an edit keeps it.
#[test]
fn dismissed_finding_syncs() {
    let url = server();
    let ((app, _d1), (laptop, _d2)) = (app(), app());
    let r = app.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id;
    let personal = app.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let mut it = item_template("login".into());
    (it.title, it.password, it.urls) = ("Router".into(), "correct-horse-battery-staple-9".into(), vec!["https://192.168.1.1".into()]);
    let id = app.put_item(a.clone(), personal.clone(), None, it).unwrap();
    let found = |app: &PlaintextApp| app.watchtower().items.into_iter().find(|w| w.id == id).map(|w| w.findings);
    let dismissed = |app: &PlaintextApp| app.watchtower().dismissed.into_iter().find(|w| w.id == id).map(|w| w.findings);
    assert_eq!(found(&app), Some(vec![Finding::NoTwoFactor]));
    assert_eq!(dismissed(&app), None);
    let versions = app.item(a.clone(), personal.clone(), id.clone()).unwrap().history.len();
    app.set_dismissed(a.clone(), personal.clone(), vec![id.clone()], Finding::NoTwoFactor, true).unwrap();
    assert_eq!(found(&app), None);
    assert_eq!(dismissed(&app), Some(vec![Finding::NoTwoFactor]));
    assert_eq!(app.item(a.clone(), personal.clone(), id.clone()).unwrap().history.len(), versions, "no new version");
    // Another device of the account.
    let b = laptop.login(url.clone(), r.secret_key.clone(), "alice pw".into()).unwrap().account.id;
    laptop.sync(b.clone()).unwrap();
    assert_eq!(found(&laptop), None);
    assert_eq!(dismissed(&laptop), Some(vec![Finding::NoTwoFactor]));
    // An edit keeps it; showing it again brings it back everywhere.
    let mut got = app.item(a.clone(), personal.clone(), id.clone()).unwrap();
    got.title = "Home router".into();
    app.put_item(a.clone(), personal.clone(), Some(id.clone()), got).unwrap();
    assert_eq!(found(&app), None);
    app.set_dismissed(a.clone(), personal.clone(), vec![id.clone()], Finding::NoTwoFactor, false).unwrap();
    // Restoring the version from before the edit, saved while it was dismissed, keeps what's dismissed now.
    app.restore_version(a.clone(), personal.clone(), id.clone(), 0).unwrap();
    assert_eq!(app.item(a.clone(), personal.clone(), id.clone()).unwrap().title, "Router");
    assert_eq!(found(&app), Some(vec![Finding::NoTwoFactor]));
    laptop.sync(b).unwrap();
    assert_eq!(found(&laptop), Some(vec![Finding::NoTwoFactor]));
    assert_eq!(dismissed(&laptop), None);
}

/// Two copies of a login in one vault: Watchtower groups them, the one changed last first; dismissed as a group, they
/// wait in the dismissed ones; merged, one is left with what the other had, and the other is in Recently Deleted.
#[test]
fn duplicates_merge_and_dismiss() {
    let url = server();
    let (app, _d) = app();
    let a = app.signup(url, "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap().account.id;
    let personal = app.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let put = |title: &str, password: &str, notes: &str| {
        let mut it = item_template("login".into());
        (it.title, it.username, it.password, it.notes, it.urls) = (title.into(), "me".into(), password.into(), notes.into(), vec!["https://shop.example/login".into()]);
        app.put_item(a.clone(), personal.clone(), None, it).unwrap()
    };
    let old = put("Shop", "correct-horse-battery-staple-1", "a note");
    std::thread::sleep(std::time::Duration::from_millis(5));
    let new = put("The shop", "correct-horse-battery-staple-2", "");
    let mut card = item_template("card".into());
    card.title = "Visa".into();
    card.sections[0].fields.iter_mut().find(|f| f.label == "Expiry date").unwrap().value = "2020-01".into();
    let card = app.put_item(a.clone(), personal.clone(), None, card).unwrap();

    let w = app.watchtower();
    let of = |w: &Watch, id: &str| w.items.iter().find(|i| i.id == id).cloned();
    assert_eq!(w.duplicates.iter().map(|g| (g.items.iter().map(|i| i.id.clone()).collect::<Vec<_>>(), g.passwords_differ)).collect::<Vec<_>>(), [(vec![new.clone(), old.clone()], true)]);
    assert!(of(&w, &old).unwrap().findings.contains(&Finding::Duplicate) && of(&w, &old).unwrap().copies == 1);
    let c = of(&w, &card).unwrap();
    assert_eq!((c.findings, c.expires, c.expired), (vec![Finding::Expiring], 1_580_464_800, true), "10:00 on 2020-01-31");

    let both = vec![new.clone(), old.clone()];
    app.set_dismissed(a.clone(), personal.clone(), both.clone(), Finding::Duplicate, true).unwrap();
    let w = app.watchtower();
    assert!(w.duplicates.is_empty() && w.dismissed.iter().filter(|i| i.findings == [Finding::Duplicate]).count() == 2);
    app.set_dismissed(a.clone(), personal.clone(), both, Finding::Duplicate, false).unwrap();
    assert_eq!(app.watchtower().duplicates.len(), 1);

    let key = |id: &str| ItemKey { account: a.clone(), vault: personal.clone(), id: id.into() };
    assert!(app.merge_batch(key(&new), vec![key(&old)]).unwrap()[0].error.is_none());
    let kept = app.item(a.clone(), personal.clone(), new.clone()).unwrap();
    assert!(kept.password.ends_with("-2") && kept.notes.contains("a note") && kept.password_history.iter().any(|p| p.password.ends_with("-1")));
    assert!(app.watchtower().duplicates.is_empty());
    assert!(app.item(a.clone(), personal.clone(), old).unwrap().trashed > 0);
    // Nothing of breached sites until their list is asked for.
    assert!(app.watchtower().items.iter().all(|i| i.breach.is_empty()));
    app.forget_breached_sites();
    assert_eq!(app.sites.lock().unwrap().run, 1);
}

/// A vault two of the accounts here share counts once in Watchtower, as the one's that may change it, whichever was
/// added first: its rows are where Change, Merge and Dismiss are.
#[test]
fn watchtower_goes_by_the_account_that_may_edit() {
    let url = server();
    let (app, _d) = app();
    let alice = app.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let a = alice.account.id;
    let link = app.add_by_link(a.clone(), false, None, vec![]).unwrap();
    let b = app.signup(url.clone(), "bob".into(), "bob pw".into(), Some(link)).unwrap().account.id;
    app.sync(a.clone()).unwrap();
    let mut it = item_template("login".into());
    (it.title, it.password) = ("Router".into(), "hunter2".into());
    for (owner, other, other_name) in [(&a, &b, "bob"), (&b, &a, "alice")] {
        let v = app.create_vault(owner.clone(), "View".into()).unwrap();
        app.share_vault(owner.clone(), v.clone(), other_name.into(), Role::Reader, None).unwrap();
        app.put_item(owner.clone(), v.clone(), None, it.clone()).unwrap();
        app.sync(other.clone()).unwrap();
        assert_eq!(app.items(None, Some(v.clone()), "".into(), false).len(), 2);
        assert_eq!(app.watchtower().items.iter().filter(|w| w.vault_id == v).map(|w| w.account_id.clone()).collect::<Vec<_>>(), std::slice::from_ref(owner));
    }
}

/// What the Linux app's window thread and a save cost with a vault the size of a real one (1,400 items), without
/// the network. `cargo test -p plaintext-ffi big_vault_costs --release -- --ignored --nocapture`.
#[test]
#[ignore]
fn big_vault_costs() {
    let url = server();
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id.clone();
    let personal = alice.vaults()[0].id.clone();
    let mut csv = String::from("name,url,username,password,note\n");
    for i in 0..1400 {
        csv += &format!("Site {i},https://s{i}.example{}.com/login,user{i}@mail.com,pw-{i}-{}-Xy9!,note {i} with some words\n", i % 50, i * 7919 % 1000);
    }
    let t = std::time::Instant::now();
    alice.import_items(a.clone(), ImportFormat::Csv, csv.into_bytes(), Some(personal.clone())).unwrap();
    println!("import 1400: {:.2} s", t.elapsed().as_secs_f64());
    let time = |name: &str, f: &mut dyn FnMut()| {
        let t = std::time::Instant::now();
        for _ in 0..5 {
            f();
        }
        println!("{name}: {:.1} ms", t.elapsed().as_secs_f64() * 1000.0 / 5.0);
    };
    time("accounts+vaults", &mut || drop((alice.accounts(), alice.vaults())));
    time("items(all)", &mut || drop(alice.items(None, None, String::new(), false)));
    time("items(query 'site 1')", &mut || drop(alice.items(None, None, "site 1".into(), false)));
    time("watchtower", &mut || drop(alice.watchtower()));
    time("trashed_items", &mut || drop(alice.trashed_items(String::new())));
    let id = alice.items(None, None, "Site 7".into(), false)[0].id.clone();
    time("item", &mut || drop(alice.item(a.clone(), personal.clone(), id.clone()).unwrap()));
    let mut n = 0;
    time("edit (put_item, local server)", &mut || {
        let mut it = alice.item(a.clone(), personal.clone(), id.clone()).unwrap();
        n += 1;
        it.notes = format!("edited {n}");
        alice.put_item(a.clone(), personal.clone(), Some(id.clone()), it).unwrap();
    });
    time("new item", &mut || {
        let mut it = item_template("login".into());
        it.title = "New".into();
        alice.put_item(a.clone(), personal.clone(), None, it).unwrap();
    });
    time("sync", &mut || alice.sync(a.clone()).unwrap());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn history_change_reads_the_template() {
    let c = |l: &str| history_change(l.into()).map(|c| (c.template, c.name, c.value));
    assert_eq!(c("Archived"), Some(("Archived".into(), None, None)));
    assert_eq!(c("3 websites added"), Some(("{n} websites added".into(), Some("n".into()), Some("3".into()))));
    assert_eq!(c("Password changed"), Some(("{what} changed".into(), Some("what".into()), Some("Password".into()))));
    assert_eq!(c("Something new"), None);
}

/// Locked, unlocked and locked again while it waits: still kept, shows after the next unlock.
#[test]
fn save_waiting_survives_lock_unlock_lock() {
    let (saved, alice, dir, a, personal, id, unlock, url) = save_across_lock(|app, _, unlock| {
        let server = app.accounts()[0].server.clone();
        app.lock(false);
        app.resume_local(server, unlock.clone()).unwrap();
        app.lock(false);
    });
    let ok = saved.is_ok();
    alice.resume_local(url, unlock).unwrap();
    let kept = alice.item(a, personal, id).map(|i| i.title);
    let _ = std::fs::remove_dir_all(dir);
    assert!(ok && kept.as_ref().is_ok_and(|t| t == "Router"), "saved: {ok}, kept: {kept:?}");
}

/// The same item saved again on the reopened account while it waits: the newer Save wins.
#[test]
fn save_waiting_doesnt_undo_newer_save() {
    let (saved, alice, dir, a, personal, id, ..) = save_across_lock_existing(|app, a, unlock, vault, id| {
        let server = app.accounts()[0].server.clone();
        app.lock(false);
        app.resume_local(server, unlock.clone()).unwrap();
        let mut it = app.item(a.into(), vault.into(), id.into()).unwrap();
        it.title = "Newer".into();
        app.save_here(a.into(), vault.into(), id.into(), false, it).unwrap();
    });
    saved.unwrap();
    let title = alice.item(a, personal, id).unwrap().title;
    let _ = std::fs::remove_dir_all(dir);
    assert_eq!(title, "Newer");
}

/// The same with the account locked again before it's let go: the newer Save, kept here, isn't undone either.
#[test]
fn save_waiting_doesnt_undo_newer_save_locked() {
    let (saved, alice, dir, a, personal, id, unlock, url) = save_across_lock_existing(|app, a, unlock, vault, id| {
        let server = app.accounts()[0].server.clone();
        app.lock(false);
        app.resume_local(server, unlock.clone()).unwrap();
        let mut it = app.item(a.into(), vault.into(), id.into()).unwrap();
        it.title = "Newer".into();
        app.save_here(a.into(), vault.into(), id.into(), false, it).unwrap();
        app.lock(false);
    });
    saved.unwrap();
    alice.resume_local(url, unlock).unwrap();
    let title = alice.item(a, personal, id).unwrap().title;
    let _ = std::fs::remove_dir_all(dir);
    assert_eq!(title, "Newer");
}

/// A Save of the same item refused just after the lock (locked): it doesn't count as newer, so this one is still kept.
#[test]
fn save_waiting_survives_refused_later_save() {
    let (saved, alice, dir, a, personal, id, unlock, url) = save_across_lock_existing(|app, a, _, vault, id| {
        app.lock(false);
        let mut it = item_template("login".into());
        it.title = "Refused".into();
        assert!(matches!(app.save_here(a.into(), vault.into(), id.into(), false, it), Err(PlaintextError::Locked)));
    });
    saved.unwrap();
    alice.resume_local(url, unlock).unwrap();
    let title = alice.item(a, personal, id).unwrap().title;
    let _ = std::fs::remove_dir_all(dir);
    assert_eq!(title, "Older");
}

/// How the item was before the Save (`sent_across_lock`): sent; made here and not sent yet; or sent, then edited here
/// ("Unsent") and not sent yet.
#[derive(Clone, Copy, PartialEq)]
enum Before {
    Sent,
    New,
    Edited,
}

/// Whether it's unlocked again (from this device's copies) before the Save is let go, and whether that account's own
/// sync then runs first (`Synced`), sending this device's older change of the item, or another change of the item is
/// made there first (`Dismissed`: a Watchtower finding dismissed, which a Save's form doesn't carry).
#[derive(Clone, Copy, PartialEq)]
enum Reopen {
    No,
    Yes,
    Synced,
    Dismissed,
}

/// A Save that sends at once (`put_item`, Android's), pushed before the lock refused keeping it: it isn't made again,
/// which would come back as a conflict copy after the next sync, and an older change of the item still unsent here
/// doesn't win over it. Gives the vault's titles after unlocking and syncing, those with a finding dismissed marked.
fn sent_across_lock(before: Before, reopen: Reopen) -> Vec<String> {
    let url = server();
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let (a, unlock) = (r.account.id, r.unlock.unwrap());
    let personal = alice.vaults()[0].id.clone();
    let mut it = item_template("login".into());
    it.title = "Router".into();
    let id = if before == Before::New {
        let id = new_item_id();
        alice.save_here(a.clone(), personal.clone(), id.clone(), true, it).unwrap();
        id
    } else {
        alice.put_item(a.clone(), personal.clone(), None, it).unwrap()
    };
    if before == Before::Edited {
        let mut it = alice.item(a.clone(), personal.clone(), id.clone()).unwrap();
        it.title = "Unsent".into();
        alice.save_here(a.clone(), personal.clone(), id.clone(), false, it).unwrap();
    }
    let mut it = alice.item(a.clone(), personal.clone(), id.clone()).unwrap();
    it.title = "Older".into();
    let acct = alice.acct(&a).unwrap();
    let sync = acct.session.lock().unwrap();
    let saved = std::thread::scope(|t| {
        let save = t.spawn(|| alice.put_item(a.clone(), personal.clone(), Some(id.clone()), it));
        while !acct.busy() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        alice.lock(false);
        if reopen == Reopen::No {
            drop(sync);
            return save.join().unwrap();
        }
        alice.resume_local(url.clone(), unlock.clone()).unwrap();
        let again = alice.acct(&a).unwrap();
        let mut s = again.session.lock().unwrap();
        drop(sync);
        while !again.busy() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if reopen == Reopen::Synced {
            let _ = s.sync();
            alice.persist(&again, &s).unwrap();
        }
        if reopen == Reopen::Dismissed {
            let (vid, iid) = (hex_id(&personal).unwrap(), hex_id(&id).unwrap());
            let mut it = s.vaults[&vid].get(&iid).unwrap().clone();
            it.watchtower_exclusions.push("weak".into());
            s.put_item_here(&vid, iid, it).unwrap();
            alice.persist(&again, &s).unwrap();
        }
        drop(s);
        save.join().unwrap()
    });
    drop(acct);
    saved.unwrap();
    if reopen == Reopen::No {
        alice.resume(url, unlock).unwrap();
    }
    alice.sync(a.clone()).unwrap();
    let mut titles: Vec<_> = alice.acct(&a).unwrap().lock().vaults[&hex_id(&personal).unwrap()]
        .items()
        .map(|(_, i)| if i.watchtower_exclusions.is_empty() { i.title.clone() } else { format!("{} *", i.title) })
        .collect();
    titles.sort();
    let _ = std::fs::remove_dir_all(dir);
    titles
}

#[test]
fn save_waiting_sent_makes_no_conflict_copy() {
    for reopen in [Reopen::No, Reopen::Yes, Reopen::Synced] {
        assert_eq!(sent_across_lock(Before::Sent, reopen), ["Older"]);
    }
}

#[test]
fn save_waiting_sent_beats_older_unsent_change() {
    for (before, reopen) in [(Before::New, Reopen::No), (Before::New, Reopen::Yes), (Before::New, Reopen::Synced), (Before::Edited, Reopen::No), (Before::Edited, Reopen::Yes)] {
        assert_eq!(sent_across_lock(before, reopen), ["Older"], "{}", before as u8 * 4 + reopen as u8);
    }
}

/// A new item sent (`add_item`) as Plaintext locked: not on this device's copies, it's left for the next sync to
/// bring, so a change another device makes to it meanwhile isn't sent over.
#[test]
fn save_waiting_sent_new_item() {
    let url = server();
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let (a, unlock, sk) = (r.account.id, r.unlock.unwrap(), r.secret_key);
    let personal = alice.vaults()[0].id.clone();
    let mut it = item_template("login".into());
    it.title = "New".into();
    let id = new_item_id();
    let acct = alice.acct(&a).unwrap();
    let sync = acct.session.lock().unwrap();
    let saved = std::thread::scope(|t| {
        let save = t.spawn(|| alice.add_item(a.clone(), personal.clone(), id.clone(), it));
        while !acct.busy() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        alice.lock(false);
        drop(sync);
        save.join().unwrap()
    });
    drop(acct);
    saved.unwrap();
    let (laptop, dir2) = app();
    laptop.login(url.clone(), sk, "pw".into()).unwrap();
    let mut it = laptop.item(a.clone(), personal.clone(), id.clone()).unwrap();
    it.title = "Renamed".into();
    laptop.put_item(a.clone(), personal.clone(), Some(id), it).unwrap();
    alice.resume(url, unlock).unwrap();
    alice.sync(a.clone()).unwrap();
    let titles: Vec<_> = alice.items(Some(a), Some(personal), "".into(), false).into_iter().map(|i| i.title).collect();
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(dir2);
    assert_eq!(titles, ["Renamed"]);
}

/// Another change of the item made on the account open again before it's let go (a finding dismissed) isn't undone:
/// the Save is made again on it, as an unsent one is (here with a conflict copy of the one sent).
#[test]
fn save_waiting_sent_keeps_later_change() {
    for before in [Before::Sent, Before::New] {
        let titles = sent_across_lock(before, Reopen::Dismissed);
        assert!(titles.contains(&"Older *".to_string()), "{titles:?}");
    }
}

/// Let go while the account, unlocked again, is busy (its own sync): `newer` happens while it waits there (with the
/// account and the item, which was "Router" and this Save renames "Older"), then that account lets go. Gives the save's result.
fn save_waiting_on_reopened(newer: impl FnOnce(&PlaintextApp, &str, &str)) -> (Res<()>, PlaintextApp, PathBuf, String, String, String, UnlockData, String) {
    let url = server();
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let (a, unlock) = (r.account.id, r.unlock.unwrap());
    let personal = alice.vaults()[0].id.clone();
    let id = new_item_id();
    let mut it = item_template("login".into());
    it.title = "Router".into();
    alice.save_here(a.clone(), personal.clone(), id.clone(), true, it).unwrap();
    let mut it = alice.item(a.clone(), personal.clone(), id.clone()).unwrap();
    it.title = "Older".into();
    let acct = alice.acct(&a).unwrap();
    let sync = acct.session.lock().unwrap();
    let saved = std::thread::scope(|t| {
        let save = t.spawn(|| alice.save_here(a.clone(), personal.clone(), id.clone(), false, it));
        while !acct.busy() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        alice.lock(false);
        alice.resume_local(url.clone(), unlock.clone()).unwrap();
        let reopened = alice.acct(&a).unwrap();
        let sync2 = reopened.session.lock().unwrap();
        drop(sync);
        while !reopened.busy() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        newer(&alice, &a, &id);
        drop(sync2);
        drop(reopened);
        save.join().unwrap()
    });
    drop(acct);
    (saved, alice, dir, a, personal, id, unlock, url)
}

/// Locked again while it waits on the account unlocked again: still kept here.
#[test]
fn save_waiting_survives_lock_while_reopened() {
    let (saved, alice, dir, a, personal, id, unlock, url) = save_waiting_on_reopened(|app, _, _| app.lock(false));
    saved.unwrap();
    alice.resume_local(url, unlock).unwrap();
    let title = alice.item(a, personal, id).unwrap().title;
    let _ = std::fs::remove_dir_all(dir);
    assert_eq!(title, "Older");
}

/// A newer Save of the item asked for while it waits on the account unlocked again: it doesn't undo that one, even if
/// it gets the session first.
#[test]
fn save_waiting_on_reopened_doesnt_undo_newer() {
    let (saved, alice, dir, a, personal, id, ..) = save_waiting_on_reopened(|app, _, id| {
        app.asked(hex_id(id).unwrap());
    });
    saved.unwrap();
    let title = alice.item(a, personal, id).unwrap().title;
    let _ = std::fs::remove_dir_all(dir);
    assert_eq!(title, "Router");
}

/// Signed out and in again while it waits: it isn't saved on the new session.
#[test]
fn save_waiting_dropped_by_sign_out_and_in() {
    let url = server();
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let (a, unlock, sk) = (r.account.id, r.unlock.unwrap(), r.secret_key);
    let personal = alice.vaults()[0].id.clone();
    let id = new_item_id();
    let mut it = item_template("login".into());
    it.title = "Router".into();
    let acct = alice.acct(&a).unwrap();
    let sync = acct.session.lock().unwrap();
    let saved = std::thread::scope(|t| {
        let save = t.spawn(|| alice.save_here(a.clone(), personal.clone(), id.clone(), true, it));
        while !acct.busy() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        alice.lock(false);
        alice.sign_out(a.clone(), url.clone(), Some(unlock.clone()), vec![]);
        alice.login(url.clone(), sk.clone(), "pw".into()).unwrap();
        drop(sync);
        save.join().unwrap()
    });
    drop(acct);
    assert!(matches!(saved, Err(PlaintextError::Locked)), "{:?}", saved.err());
    assert!(alice.item(a, personal, id).is_err(), "not on the new session");
    let _ = std::fs::remove_dir_all(dir);
}

/// `save_across_lock` for an edit of an item that's already there ("Router" renamed "Older").
fn save_across_lock_existing(after: impl FnOnce(&PlaintextApp, &str, &UnlockData, &str, &str) + Send) -> (Res<()>, PlaintextApp, PathBuf, String, String, String, UnlockData, String) {
    let url = server();
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let (a, unlock) = (r.account.id, r.unlock.unwrap());
    let personal = alice.vaults()[0].id.clone();
    let id = new_item_id();
    let mut it = item_template("login".into());
    it.title = "Router".into();
    alice.save_here(a.clone(), personal.clone(), id.clone(), true, it).unwrap();
    let mut it = alice.item(a.clone(), personal.clone(), id.clone()).unwrap();
    it.title = "Older".into();
    let acct = alice.acct(&a).unwrap();
    let sync = acct.session.lock().unwrap();
    let saved = std::thread::scope(|t| {
        let save = t.spawn(|| alice.save_here(a.clone(), personal.clone(), id.clone(), false, it));
        while !acct.busy() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        after(&alice, &a, &unlock, &personal, &id);
        drop(sync);
        save.join().unwrap()
    });
    drop(acct);
    (saved, alice, dir, a, personal, id, unlock, url)
}

/// The history of generated values: kept while unlocked only, latest first, still there after a lock (a sync running or
/// not), and gone from the disk with Clear history or a sign-out. Identity items give their own names.
#[test]
fn generated_history() {
    let url = server();
    let (app, dir) = app();
    let r = app.signup(url.clone(), "alice".into(), "alice pw".into(), Some("setup-code".into())).unwrap();
    let unlock = r.unlock.unwrap();
    let file = dir.join("vaults").join(&r.account.id[..16]).join("generated.bin");

    app.record_generated("Tr0ub4dor".into(), false, "https://www.shop.example/join?x=1".into());
    app.record_generated("calmotter42".into(), true, String::new());
    // The account's session is busy (a sync): this never waits for it.
    {
        let a = app.acct(&r.account.id).unwrap();
        let _sync = a.session.lock().unwrap();
        app.record_generated("while-syncing".into(), false, String::new());
    }
    let shown = |app: &PlaintextApp| app.generated_history().iter().map(|g| (g.value.clone(), g.username, g.site.clone())).collect::<Vec<_>>();
    let all = [("while-syncing".to_string(), false, String::new()), ("calmotter42".into(), true, String::new()), ("Tr0ub4dor".into(), false, "shop.example".into())];
    assert_eq!(shown(&app), all);
    assert!(!String::from_utf8_lossy(&std::fs::read(&file).unwrap()).contains("Tr0ub4dor"));
    // Never in the item list or its search, nor in Watchtower.
    assert!(app.items(None, None, "Tr0ub4dor".into(), false).is_empty());

    app.lock(false);
    assert!(app.generated_history().is_empty());
    app.record_generated("while-locked".into(), false, String::new());
    app.resume(url.clone(), unlock.clone()).unwrap();
    assert_eq!(shown(&app), all);

    // Clear history works for a locked account too: nothing is back at the unlock.
    app.lock(false);
    app.clear_generated_history().unwrap();
    assert!(!file.exists());
    app.resume(url.clone(), unlock.clone()).unwrap();
    assert!(app.generated_history().is_empty());

    let mut me = item_template("identity".into());
    me.title = "Me".into();
    me.sections.iter_mut().flat_map(|s| &mut s.fields).find(|f| f.kind == "email").unwrap().value = "alex@example.com".into();
    app.put_item(r.account.id.clone(), app.vaults().iter().find(|v| v.is_default).unwrap().id.clone(), None, me).unwrap();
    assert_eq!(app.own_names(), [OwnName { value: "alex@example.com".into(), title: "Me".into() }]);

    app.record_generated("last".into(), false, String::new());
    assert!(file.exists());
    app.sign_out(r.account.id.clone(), url, None, vec![]);
    assert!(!file.exists() && app.generated_history().is_empty());
}

/// The SSH agent over its socket: which keys it offers, when it asks, and what a lock ends.
#[cfg(all(feature = "ssh", unix))]
#[test]
fn ssh_agent_asks() {
    use crate::ssh_agent::*;
    use std::io::{Read, Write};
    use std::os::unix::{fs::PermissionsExt, net::UnixStream};
    /// Answers as the test says, and keeps what it was asked.
    #[derive(Default)]
    struct Person {
        app: Mutex<Option<std::sync::Weak<PlaintextApp>>>,
        no: std::sync::atomic::AtomicBool,
        lock_meanwhile: std::sync::atomic::AtomicBool,
        asked: Mutex<Vec<SshAsk>>,
    }
    struct Prompts(Arc<Person>);
    impl SshPrompts for Prompts {
        fn unlock(&self) -> bool {
            self.0.app.lock().unwrap().as_ref().unwrap().upgrade().unwrap().is_unlocked()
        }
        fn allow(&self, ask: SshAsk) -> bool {
            self.0.asked.lock().unwrap().push(ask);
            if self.0.lock_meanwhile.load(std::sync::atomic::Ordering::SeqCst) {
                self.0.app.lock().unwrap().as_ref().unwrap().upgrade().unwrap().lock(false);
            }
            !self.0.no.load(std::sync::atomic::Ordering::SeqCst)
        }
    }
    let send = |s: &mut UnixStream, msg: &[u8]| -> Vec<u8> {
        s.write_all(&[&(msg.len() as u32).to_be_bytes(), msg].concat()).unwrap();
        let mut len = [0; 4];
        s.read_exact(&mut len).unwrap();
        let mut out = vec![0; u32::from_be_bytes(len) as usize];
        s.read_exact(&mut out).unwrap();
        out
    };
    let blob = |key: &SshKeyInfo| {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.decode(key.public_key.split(' ').nth(1).unwrap()).unwrap()
    };
    let sign = |s: &mut UnixStream, key: &SshKeyInfo| {
        let b = blob(key);
        send(s, &[&[13], &(b.len() as u32).to_be_bytes()[..], &b, &[0, 0, 0, 1, b'x'], &[0, 0, 0, 0]].concat())[0] == 14
    };

    let url = server();
    let (alice, dir) = app();
    let alice = Arc::new(alice);
    let r = alice.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let (a, unlock) = (r.account.id, r.unlock.unwrap());
    let vault = alice.vaults()[0].id.clone();
    let add = |title: &str, private: &str, favorite: bool| {
        let mut it = item_template("ssh_key".into());
        it.title = title.into();
        it.sections[0].fields[0].value = private.into();
        let id = alice.put_item(a.clone(), vault.clone(), None, it).unwrap();
        alice.set_flags(a.clone(), vault.clone(), id.clone(), favorite, false).unwrap();
        id
    };
    let pem = |seed: u8| {
        use base64::Engine;
        let der = [&hex::decode("302e020100300506032b657004220420").unwrap()[..], &[seed; 32]].concat();
        format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----", base64::engine::general_purpose::STANDARD.encode(der))
    };
    let work = add("Work", &pem(1), false);
    add("Home", &pem(2), true);
    add("Locked", "-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n-----END ENCRYPTED PRIVATE KEY-----", false);

    // Favorites first; what it can't use says why.
    let keys = alice.ssh_keys();
    assert_eq!(keys.iter().map(|k| k.title.as_str()).collect::<Vec<_>>(), ["Home", "Locked", "Work"]);
    assert!(keys[0].problem.is_none() && keys[0].algorithm == "Ed25519" && keys[1].problem.as_ref().unwrap().contains("passphrase"));
    let (home, work_key) = (keys[0].clone(), keys[2].clone());

    let sock = std::env::temp_dir().join(format!("pt-{}", hex::encode(core::crypto::random::<4>())));
    std::fs::create_dir(&sock).unwrap();
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = sock.join("ssh.sock");
    let person = Arc::new(Person { app: Mutex::new(Some(Arc::downgrade(&alice))), ..Default::default() });
    let agent = SshAgent::new(alice.clone(), SshSettings::default(), Box::new(Prompts(person.clone())));
    agent.clone().listen(path.to_str().unwrap().into()).unwrap();
    let mut c = UnixStream::connect(&path).unwrap();
    let asked = || person.asked.lock().unwrap().drain(..).count();
    let listed = |c: &mut UnixStream| send(c, &[11])[1..5].to_vec();

    assert_eq!(listed(&mut c), [0, 0, 0, 2]);
    assert!(sign(&mut c, &home) && sign(&mut c, &home));
    assert_eq!(asked(), 2, "asks every time");

    // Once: per key, until a lock. A no isn't remembered.
    agent.set_settings(alice.ssh_settings(SshApproval::Once, vec![]).unwrap());
    person.no.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(!sign(&mut c, &home));
    person.no.store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(sign(&mut c, &home) && sign(&mut c, &home) && sign(&mut c, &work_key));
    assert_eq!(asked(), 3);
    alice.lock(false);
    assert_eq!(listed(&mut c), [0, 0, 0, 0], "locked");
    assert!(!sign(&mut c, &home));
    alice.resume(url.clone(), unlock.clone()).unwrap();
    assert!(sign(&mut c, &home));
    assert_eq!(asked(), 1);

    alice.forget(a.clone());
    alice.resume(url.clone(), unlock.clone()).unwrap();
    assert!(sign(&mut c, &home));
    assert_eq!(asked(), 1, "and signing out ends it too");

    // Never, but for what a server asks through a forwarded connection.
    let never = alice.ssh_settings(SshApproval::Never, vec![work_key.fingerprint.clone()]).unwrap();
    agent.set_settings(never.clone());
    assert!(sign(&mut c, &home));
    assert_eq!((asked(), listed(&mut c)), (0, vec![0, 0, 0, 1]), "and Work is off");
    assert!(!sign(&mut c, &work_key));
    // Moved, which makes a new item of it, it stays off.
    let other = alice.create_vault(a.clone(), "Other".into()).unwrap();
    alice.move_item(a.clone(), vault.clone(), work, a.clone(), other).unwrap();
    assert_eq!((alice.ssh_keys().len(), listed(&mut c), sign(&mut c, &work_key)), (3, vec![0, 0, 0, 1], false));
    let mut f = UnixStream::connect(&path).unwrap();
    assert_eq!(send(&mut f, &[&[27u8, 0, 0, 0, 24][..], b"session-bind@openssh.com", &[0; 12], &[1]].concat()), [6]);
    assert!(sign(&mut f, &home));
    assert!(person.asked.lock().unwrap().drain(..).all(|a| a.forwarded && a.key == "Home"));

    // A server that's turned down doesn't get to ask again at once; what's asked here does.
    person.no.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(!sign(&mut f, &home));
    person.no.store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(!sign(&mut f, &home));
    assert_eq!((asked(), sign(&mut c, &home)), (1, true));

    // One whose program quit isn't asked about.
    let gone = agent.clone().client("ssh".into());
    let b = blob(&home);
    let message = [&[13], &(b.len() as u32).to_be_bytes()[..], &b, &[0, 0, 0, 1, b'x'], &[0; 4]].concat();
    assert_eq!(gone.answer(message.clone())[0], 14);
    gone.left();
    assert_eq!((gone.answer(message), asked()), (vec![5], 0));

    // Settings another program wrote: it's asked about, as if they said always.
    agent.set_settings(SshSettings { off: vec![], ..never });
    assert!(sign(&mut c, &work_key));
    assert_eq!(asked(), 1);
    // Nor does the signature of two keys turned off fit one that is neither.
    let both = alice.ssh_settings(SshApproval::Never, vec![home.fingerprint.clone(), work_key.fingerprint.clone()]).unwrap();
    agent.set_settings(SshSettings { off: vec![both.off.join("\0")], ..both });
    assert!(sign(&mut c, &work_key));
    assert_eq!(asked(), 1);

    // Locked while the person was asked: no signature, whatever they answered.
    person.lock_meanwhile.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(!sign(&mut c, &home));
    alice.resume(url, unlock).unwrap();

    agent.stop();
    assert_eq!(listed(&mut c), [0, 0, 0, 0]);
    assert!(!path.exists());
    let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(sock));
}

#[test]
fn ssh_keys_made_imported_and_shown() {
    let key = ssh_generate(SshKeyKind::Ed25519);
    let mut item = item_template("ssh_key".into());
    item.sections[0].fields[0].extra_json = r#"{"kept":1}"#.into();
    item.sections.push(SectionData { title: String::new(), fields: vec![] });
    let filled = ssh_fill(item.clone(), 0, 0, String::new(), key);
    let f = &filled.sections[0].fields;
    assert!(f[0].value.starts_with("-----BEGIN OPENSSH") && f[1].value.starts_with("ssh-ed25519 ") && f[2].value.starts_with("SHA256:"));
    assert_eq!((f[0].extra_json.as_str(), filled.sections.len(), filled.title.as_str()), (r#"{"kept":1}"#, 2, item.title.as_str()), "the rest of the draft stays");
    assert_eq!(ssh_fill(item.clone(), 0, 0, String::new(), "nonsense".into()), item);
    let mut only = filled.clone();
    only.sections[0].fields.truncate(1);
    assert_eq!(ssh_shown(only.clone()), Some(SshShown { public_key: Some(f[1].value.clone()), fingerprint: Some(f[2].value.clone()), file_name: "id_ed25519".into() }));
    assert_eq!(ssh_shown(filled.clone()).unwrap().public_key, None);
    // The file saved reads back as the same key.
    let SshImport::Key { private_key } = ssh_import(ssh_file(only).unwrap(), String::new()) else { panic!() };
    assert_eq!(ssh_fill(item.clone(), 0, 0, String::new(), private_key).sections[0].fields[2], f[2]);
    assert_eq!((ssh_shown(item.clone()), ssh_file(item)), (None, None));
    assert_eq!(ssh_import("hunter2".into(), String::new()), SshImport::Refused { why: "Plaintext can't read this private key.".into() });
}

/// Item templates (DESIGN "Item templates") as the apps make them: from an item without its values, saved on the device,
/// sent by `push_vault`, listed with their vault on every device, and gone without touching the items made from them.
#[test]
fn own_templates() {
    let url = server();
    let (alice, dir) = app();
    let r = alice.signup(url.clone(), "alice".into(), "pw".into(), Some("setup-code".into())).unwrap();
    let a = r.account.id;
    let personal = alice.vaults()[0].id.clone();
    let mut wifi = item_template("wifi".into());
    wifi.title = "Home".into();
    wifi.sections[0].fields[1].value = "s3cret".into();
    let mut t = template_from_item(wifi);
    assert_eq!((t.name.as_str(), t.kind.as_str()), ("Home", "wifi"));
    assert!(!format!("{t:?}").contains("s3cret"));
    (t.name, t.kind) = ("Router ünd".into(), String::new());
    t.icon = "home".into();
    alice.save_template(a.clone(), personal.clone(), t.clone()).unwrap();
    assert_eq!(alice.vaults()[0].templates, [t.clone()]);
    alice.push_vault(a.clone(), personal.clone()).unwrap();

    let (phone, dir2) = app();
    let on_phone = phone.login(url, r.secret_key.clone(), "pw".into()).unwrap().account.id;
    let on = phone.vaults().into_iter().find(|v| v.id == personal).unwrap();
    assert_eq!(on.templates, [t.clone()]);
    let mut it = item_from_template(on.templates[0].clone());
    assert_eq!((it.kind.as_str(), it.icon.as_str(), it.sections[0].fields.len()), ("Router ünd", "home", 3));
    it.title = "Attic".into();
    let id = phone.put_item(on_phone, personal.clone(), None, it).unwrap();

    t.name = " ".into();
    assert!(alice.save_template(a.clone(), personal.clone(), t.clone()).unwrap_err().to_string().contains("needs a name"));
    alice.delete_template(a.clone(), personal.clone(), t.id).unwrap();
    alice.push_vault(a.clone(), personal.clone()).unwrap();
    assert!(alice.vaults()[0].templates.is_empty());
    let left = alice.item(a, personal, id).unwrap();
    assert_eq!((left.kind.as_str(), left.icon.as_str()), ("Router ünd", "home"));
    assert_eq!(alice.items(None, None, "attic".into(), false)[0].icon, "home");
    assert!(own_kind("wifi".into()).is_none() && own_kind(left.kind).unwrap() == "Router ünd");
    for d in [dir, dir2] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// A card's page hides its number until it's revealed, like its verification number, and nothing else on the card (UI.md
/// "Item detail").
#[test]
fn card_number_is_hidden() {
    let hidden: Vec<_> = item_template("card".into()).sections.into_iter().flat_map(|s| s.fields).filter(|f| hidden_kind(f.kind.clone())).map(|f| f.label).collect();
    assert_eq!(hidden, ["Number", "Verification number", "PIN"]);
}

/// *Nearby* (DESIGN "Locations and Nearby"): what's saved at a place shows there and not elsewhere.
#[test]
fn nearby_shows_what_is_there() {
    let url = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (app, dir) = app();
    let a = app.signup(url, "alice".into(), "pw".into(), None).unwrap().account.id;
    let home = app.vaults().into_iter().find(|v| v.is_default).unwrap().id;
    let add = |title: &str, location: &str| {
        let mut it = item_template("note".into());
        it.title = title.into();
        it.sections = vec![SectionData { title: String::new(), fields: vec![FieldData { label: "Location".into(), kind: "location".into(), value: location.into(), extra_json: String::new() }] }];
        app.put_item(a.clone(), home.clone(), None, it).unwrap()
    };
    let locker = add("Locker", &location_moved("Gym".into(), 52.5219, 13.4132));
    let office = add("Office", "geo:52.5265,13.4132");
    let shop = add("Shop", "Main St 5, Berlin");
    let near = |lat, lon, off, q: &str| app.nearby(lat, lon, off, q.into()).into_iter().map(|n| (n.item.title, n.meters.round() as u32)).collect::<Vec<_>>();
    assert_eq!(near(52.5219, 13.4132, 5.0, ""), [("Locker".to_string(), 0), ("Office".into(), 511)]);
    assert_eq!(near(52.5219, 13.4132, 5.0, "off"), [("Office".to_string(), 511)]);
    assert!(near(48.1, 11.5, 5.0, "").is_empty() && near(48.1, 11.5, 1e9, "").is_empty());
    // An editor's save made the map's address coordinates; an address alone can't be found.
    let value = |id: &str| app.item(a.clone(), home.clone(), id.into()).unwrap().sections[0].fields[0].value.clone();
    assert_eq!((value(&locker).as_str(), value(&office).as_str(), value(&shop).as_str()), ("Gym (52.52190, 13.41320)", "52.52650, 13.41320", "Main St 5, Berlin"));
    let placed = |id: &str| app.items(None, None, String::new(), false).into_iter().find(|i| i.id == id).unwrap().placed;
    assert!(placed(&locker) && placed(&office) && !placed(&shop));
    // Neither from Archive nor from Recently Deleted.
    app.set_flags(a.clone(), home.clone(), locker, false, true).unwrap();
    app.trash_item(a.clone(), home.clone(), office).unwrap();
    assert!(near(52.5219, 13.4132, 5.0, "").is_empty());
    assert_eq!(location_parts("Gym (52.5219, 13.4132)".into()), LocationParts { address: "Gym".into(), lat: Some(52.5219), lon: Some(13.4132) });
    assert_eq!(location_link("Gym".into(), "osm".into()).unwrap(), "https://www.openstreetmap.org/search?query=Gym");
    let _ = std::fs::remove_dir_all(dir);
}

/// *Merge…* for items picked by hand (DESIGN "Merging"), from two vaults and two accounts: what to say before (who
/// would see the merged item, the passwords), and each one's result.
#[test]
fn merge_picked_items() {
    let url = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (app, dir) = app();
    let x = app.signup(url.clone(), "alice".into(), "pw".into(), None).unwrap();
    let y = app.signup(url.clone(), "work-alice".into(), "pw".into(), None).unwrap();
    let (other, dir2) = self::app();
    let z = other.signup(url.clone(), "bob".into(), "pw".into(), None).unwrap().account.id;
    let (a, b) = (x.account.id.clone(), y.account.id.clone());
    let default = |id: &str| app.vaults().into_iter().find(|v| v.account_id == id && v.is_default).unwrap().id;
    let (home, work) = (default(&a), default(&b));
    let fam = app.create_vault(a.clone(), "Family".into()).unwrap();
    app.share_vault(a.clone(), fam.clone(), "bob".into(), Role::Writer, None).unwrap();
    app.share_vault(a.clone(), fam.clone(), "work-alice".into(), Role::Reader, None).unwrap();
    let add = |acct: &str, vault: &str, title: &str, password: &str| {
        let mut it = item_template("login".into());
        (it.title, it.password) = (title.into(), password.into());
        std::thread::sleep(std::time::Duration::from_millis(3));
        ItemKey { account: acct.into(), vault: vault.into(), id: app.put_item(acct.into(), vault.into(), None, it).unwrap() }
    };
    let (shared, mine, theirs) = (add(&a, &fam, "Google", "pw-1"), add(&a, &home, "Google passkey", ""), add(&b, &work, "Google work", "pw-2"));
    app.attach_file(b.clone(), work.clone(), theirs.id.clone(), "codes.txt".into(), b"codes".to_vec()).unwrap();

    // Newest first; bob would see what goes into the family's vault, and this device's own accounts aren't named.
    let gone = ItemKey { id: "00".repeat(16), ..mine.clone() };
    let p = app.merge_preview(vec![shared.clone(), gone, mine.clone(), theirs.clone()]);
    assert_eq!(p.rows.iter().map(|r| (r.item.title.as_str(), r.readers.clone())).collect::<Vec<_>>(), [("Google work", vec![]), ("Google passkey", vec![]), ("Google", vec!["bob".to_string()])]);
    assert!(p.passwords_differ);
    let within = app.merge_preview(vec![shared.clone(), add(&a, &fam, "Google 2", "pw-1")]);
    assert!(!within.passwords_differ && within.rows.iter().all(|r| r.readers.is_empty()), "nobody new sees anything within one vault");

    app.sync(b.clone()).unwrap();
    // A vault two of the accounts share: its item is there once.
    assert_eq!(app.merge_preview(vec![shared.clone(), ItemKey { account: b.clone(), ..shared.clone() }]).rows.len(), 1);
    // A vault this account may only view: refused, and nothing changed.
    let seen = ItemKey { account: b.clone(), ..shared.clone() };
    assert!(matches!(app.merge_batch(seen, vec![theirs.clone()]), Err(PlaintextError::ReadOnly)));
    let r = app.merge_batch(shared.clone(), vec![mine.clone(), theirs.clone()]).unwrap();
    assert!(r.iter().all(|r| r.error.is_none() && !r.locked), "{r:?}");
    let kept = app.item(a.clone(), fam.clone(), shared.id.clone()).unwrap();
    assert!(kept.password == "pw-1" && kept.password_history.iter().any(|p| p.password == "pw-2"));
    assert_eq!(app.download_file(a.clone(), fam.clone(), shared.id.clone(), kept.files[0].id.clone()).unwrap(), b"codes");
    let mut trash: Vec<String> = app.trashed_items("".into()).into_iter().map(|i| i.title).collect();
    trash.sort();
    assert_eq!(trash, ["Google passkey", "Google work"]);
    assert!(!app.accounts().iter().any(|i| i.pending));
    other.sync(z.clone()).unwrap();
    assert_eq!(other.item(z, fam.clone(), shared.id.clone()).unwrap().files.len(), 1);

    // This device can't keep its copy (a full disk, here a file where the account's folder goes): merged all the same.
    let (four, five) = (add(&a, &fam, "Four", "4"), add(&a, &home, "Five", "5"));
    let folder = { let acct = app.acct(&a).unwrap(); let s = acct.session.lock().unwrap(); app.dir_for(&s.account) };
    std::fs::remove_dir_all(&folder).unwrap();
    std::fs::write(&folder, b"").unwrap();
    let r = app.merge_batch(four.clone(), vec![five.clone()]).unwrap();
    std::fs::remove_file(&folder).unwrap();
    assert!(r[0].error.is_none() && app.item(a.clone(), home.clone(), five.id).unwrap().trashed > 0);
    assert!(app.item(a.clone(), fam.clone(), four.id).unwrap().password_history.iter().any(|p| p.password == "5"));

    // Offline, across vaults: refused with nothing changed. Within one vault it waits here.
    let (one, two, far) = (add(&a, &home, "One", "1"), add(&a, &home, "Two", "2"), add(&a, &fam, "Three", "3"));
    app.acct(&a).unwrap().session.lock().unwrap().t.base = OFFLINE.into();
    let e = app.merge_batch(one.clone(), vec![far.clone()]).unwrap_err().to_string();
    assert!(e.contains("try again") && !e.contains("sync"), "nothing waits to be sent: {e}");
    assert!(!app.accounts().iter().any(|i| i.pending));
    assert!(app.merge_batch(one, vec![two.clone()]).unwrap()[0].error.is_none());
    assert!(app.accounts().iter().any(|i| i.pending) && app.item(a.clone(), home, two.id).unwrap().trashed > 0);
    for d in [dir, dir2] {
        let _ = std::fs::remove_dir_all(d);
    }
}

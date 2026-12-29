//! The other programs on this computer that use the app's vaults (DESIGN "Unlocking through the desktop app"): the
//! browser extension through `plaintext-native-host` (the shared `host/` crate), which Chrome, Chromium-family browsers
//! and Firefox start through native messaging, and the CLI. Both reach the app over a socket in this user's private
//! runtime folder, and only this user's processes may talk to it.
//!
//! Each program pairs once, both sides showing the same code, and every message then carries its pairing secret; an
//! unpaired program gets nothing but a pairing prompt. A paired browser is unlocked whenever the app is (pairing it
//! was the person's say-so, and the app's own unlock is the finger or password), with no prompt of its own; it only asks the
//! questions Safari's handler answers on the Mac (status, list, fill, item, totp, generate, and adding a login), with the same shapes, so
//! no key or token reaches the browser. The CLI only asks for the app's session of one account, with a prompt every
//! time. A port of windows/Core/Clients.cs.

use crate::l10n::{lookup, t, tf};
use crate::model::{Model, Screen, account_label};
use crate::store::Paired;
use adw::prelude::*;
use gtk::{gio, glib};
use plaintext_ffi::webauthn::Framed;
use plaintext_ffi::{ItemData, ItemSummary, PasskeyInfo, PasskeyPlace, PlaintextError, Recipe, Role};
use plaintext_host::{HOST, MAX_ASK, MAX_REPLY};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The extension's ids: Chrome's first comes from the `key` extension/package.py pins, its second is the Chrome
/// Web Store's, its third Edge Add-ons', its fourth Opera add-ons', and Firefox's is its gecko id.
const CHROME_ORIGINS: [&str; 4] = ["chrome-extension://oiedliedmgidafknmdphlncdppjdiapb/", "chrome-extension://gnnkojaoiihmpgkdnoakmeoiolfecnho/", "chrome-extension://iifgpbmpdfbmkfomjldgpdnhejollefe/", "chrome-extension://hkhblccfbkjfhlmcdpkcdabggjnejhfd/"];
const FIREFOX_ID: &str = "plaintext@getplaintext.org";
/// How long a question waits for the person to unlock the app or answer a prompt.
const WAIT: Duration = Duration::from_secs(120);
/// How long a passkey request waits for the sync after an unlock: the person looks at the window meanwhile.
const SYNC: Duration = Duration::from_secs(10);
/// Connections open at once; more are closed unread.
const MAX_CONNECTIONS: u32 = 32;
/// A connection that sends nothing for this long is closed.
const IDLE: Duration = Duration::from_secs(300);

thread_local! {
    /// One prompt at a time: a second dialog would hide the first, and the reader takes one check.
    static ASKING: Cell<bool> = const { Cell::new(false) };
    static CONNECTIONS: Cell<u32> = const { Cell::new(0) };
    /// Pairings whose prompt is up, by id: set once the person answered, which `pairWait` waits for.
    static PENDING: RefCell<HashMap<String, Rc<Cell<bool>>>> = RefCell::default();
    /// When the person last said no to pairing: more requests right after it are refused unasked.
    static DECLINED: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The dialog up now, so a passkey request the page gave up on can close it.
    static PROMPT: RefCell<glib::WeakRef<adw::AlertDialog>> = RefCell::default();
    /// The passkey request whose prompt is up (or about to be), and whether the page gave up on it. Set only while it
    /// holds the prompt, so `PROMPT` is its dialog.
    static PASSKEY: RefCell<Option<(String, bool)>> = const { RefCell::new(None) };
    /// Requests the page gave up on before they got here (each message has its own connection, so a cancel can
    /// overtake its request); the last few.
    static GONE: RefCell<std::collections::VecDeque<String>> = RefCell::default();
}

/// Answer the host and the CLI for as long as the app runs.
pub fn serve(model: &Rc<Model>, window: &adw::ApplicationWindow) {
    let path = match crate::store::runtime_dir() {
        Ok(d) => d.join("native.sock"),
        Err(e) => return eprintln!("plaintext: the browser extension and the CLI can't reach Plaintext, as its runtime folder isn't safe to use ({e})"),
    };
    // Another Plaintext answers there already (one in another session of this user, say): it keeps it. Probed off this
    // thread, as a connect blocks while that app's backlog is full; one that doesn't answer in a second counts as there.
    let (tx, rx) = std::sync::mpsc::channel();
    let probe = path.clone();
    std::thread::spawn(move || tx.send(std::os::unix::net::UnixStream::connect(probe).is_ok()));
    if rx.recv_timeout(Duration::from_secs(1)).unwrap_or(true) {
        eprintln!("plaintext: another Plaintext app answers the browser extension and the CLI here");
        return;
    }
    // Left by an app that was killed.
    let _ = std::fs::remove_file(&path);
    let service = gio::SocketService::new();
    let addr = gio::UnixSocketAddress::new(&path);
    if let Err(e) = service.add_address(&addr, gio::SocketType::Stream, gio::SocketProtocol::Default, None::<&glib::Object>) {
        eprintln!("plaintext: the browser extension and the CLI can't reach Plaintext ({}): {e}", path.display());
        return;
    }
    let _ = std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600));
    install_manifests();
    let (m, w) = (Rc::downgrade(model), window.downgrade());
    service.connect_incoming(move |_, conn, _| {
        // Another user can't reach the folder (0700); checked anyway, as root could hand out the socket.
        // SAFETY: getuid has no preconditions and can't fail.
        let me = unsafe { libc::getuid() };
        let mine = conn.socket().credentials().ok().and_then(|c| c.unix_user().ok()) == Some(me);
        let room = CONNECTIONS.with(Cell::get) < MAX_CONNECTIONS;
        // Dropped otherwise, which closes it.
        if let (true, true, Some(m)) = (mine, room, m.upgrade()) {
            glib::spawn_future_local(talk(Connection::open(), conn.clone(), m, w.clone()));
        }
        true
    });
    service.start();
    // Kept for the app's lifetime.
    std::mem::forget(service);
}

struct Connection;

impl Connection {
    fn open() -> Connection {
        CONNECTIONS.with(|c| c.set(c.get() + 1));
        Connection
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        CONNECTIONS.with(|c| c.set(c.get() - 1));
    }
}

/// One host process or CLI: questions and answers in native messaging's framing (a native-endian u32 length, then
/// JSON), one at a time.
async fn talk(_open: Connection, conn: gio::SocketConnection, model: Rc<Model>, window: glib::WeakRef<adw::ApplicationWindow>) {
    let (input, output) = (conn.input_stream(), conn.output_stream());
    let read = |n: usize| glib::future_with_timeout(IDLE, input.read_all_future(vec![0u8; n], glib::Priority::DEFAULT));
    loop {
        let Ok(Ok((len, n, _))) = read(4).await else { return };
        let len = u32::from_ne_bytes(len[..4].try_into().expect("4 bytes")) as usize;
        if n < 4 || len > MAX_ASK {
            return;
        }
        let Ok(Ok((msg, n, _))) = read(len).await else { return };
        if n < len {
            return;
        }
        let msg: Value = serde_json::from_slice(&msg).unwrap_or_default();
        let reply = match ask(&model, &window, &msg).await {
            Ok(v) => json!({ "ok": v }),
            Err(Fail(name, text)) => error(name, &text),
        };
        // Nor one that doesn't read its answer.
        let Ok(Ok(_)) = glib::future_with_timeout(IDLE, output.write_all_future(frame(&reply), glib::Priority::DEFAULT)).await else { return };
    }
}

pub fn frame(reply: &Value) -> Vec<u8> {
    let mut body = serde_json::to_vec(reply).unwrap_or_default();
    if body.len() > MAX_REPLY - 4 {
        body = serde_json::to_vec(&error("refused", "That's too big to send to the browser. Open it in the Plaintext app.")).unwrap_or_default();
    }
    let mut out = (body.len() as u32).to_ne_bytes().to_vec();
    out.append(&mut body);
    out
}

fn error(name: &str, text: &str) -> Value {
    json!({ "error": { "name": name, "message": text } })
}

/// An error's name and the sentence the browser or the CLI shows.
pub struct Fail(&'static str, String);

fn fail(name: &'static str, text: impl Into<String>) -> Fail {
    Fail(name, text.into())
}

fn unpaired() -> Fail {
    fail("unpaired", "This isn't paired with the Plaintext app. Pair it again.")
}

fn refused() -> Fail {
    fail("refused", "Do this in the Plaintext app.")
}

fn locked_meanwhile() -> Fail {
    fail("locked", "Plaintext locked meanwhile. Try again.")
}

impl From<PlaintextError> for Fail {
    fn from(e: PlaintextError) -> Fail {
        let name = match e {
            PlaintextError::Locked => "locked",
            PlaintextError::Network { .. } => "network",
            PlaintextError::SignedOut => "signed_out",
            PlaintextError::NotFound { .. } => "not_found",
            _ => "refused",
        };
        // English: the browser or the CLI translates it itself.
        Fail(name, e.to_string())
    }
}

/// The 8 digits both sides show while pairing: the first 32 bits of the SHA-256 of the secret and then the app's
/// nonce, as cli/src/app.rs makes them.
pub fn code(secret: &str, nonce: &str) -> String {
    let h = Sha256::digest(format!("{secret}{nonce}").as_bytes());
    let n = u32::from_be_bytes(h[..4].try_into().expect("4 bytes")) % 100_000_000;
    format!("{:04} {:04}", n / 10_000, n % 10_000)
}

fn hash(secret: &str) -> String {
    hex(&Sha256::digest(secret.as_bytes()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_of(s: &str, bytes: usize) -> bool {
    s.len() == bytes * 2 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The pairing these say they are; the hashes compared in constant time.
fn find(paired: &[Paired], id: &str, secret: &str) -> Option<Paired> {
    if !hex_of(id, 16) || !hex_of(secret, 32) {
        return None;
    }
    let p = paired.iter().find(|p| p.id == id)?;
    let (a, b) = (p.hash.as_bytes(), hash(secret));
    (a.len() == b.len() && a.iter().zip(b.as_bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0).then(|| p.clone())
}

/// Shown in the app's prompts: one short line of printable text. A CLI pairing gets sessions, so it can't call itself
/// "Chrome" in them.
fn clean_name(name: &str, cli: bool) -> String {
    if cli {
        return "Plaintext CLI".into();
    }
    // Without the characters that could reorder the prompt's heading around it.
    match short(name, 40).as_str() {
        "" => /* i18n */ "A program on this computer".into(),
        n => n.trim_end_matches('…').to_string(),
    }
}

/// Settings' Remove: the program gets nothing from now on, and pairs again to come back.
pub fn remove(model: &Model, id: &str) {
    model.settings.borrow_mut().paired.retain(|p| p.id != id);
    model.save_settings();
    model.redraw();
}

/// Unlocked, and not closing: closing waits, hidden and not yet locked, for the server (`main.rs`).
pub fn app_unlocked(model: &Model) -> bool {
    !model.locked.get() && !model.closing.get() && model.screen() == Screen::Main
}

/// A paired browser reads the vaults whenever the app is unlocked. It used to need a prompt of its own after the app's
/// unlock (a second finger, right after the one that unlocked the app); but that guarded nothing the pairing doesn't:
/// between that prompt and the app's next lock its secret alone was enough anyway (DESIGN "What it guarantees").
fn open(model: &Model, p: &Paired) -> bool {
    !p.cli && app_unlocked(model)
}

/// A browser's save shows in the window right away: the lists, the open item and what Watchtower says of it.
fn saved(model: &Model) {
    if app_unlocked(model) {
        model.reload();
    }
}

/// Still paired as it was when it asked: not removed, nor paired again under its id, while it waited.
fn still(model: &Model, p: &Paired) -> Result<(), Fail> {
    if model.settings.borrow().paired.contains(p) { Ok(()) } else { Err(unpaired()) }
}

async fn ask(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>, msg: &Value) -> Result<Value, Fail> {
    let str = |k: &str| msg[k].as_str().unwrap_or_default().to_string();
    let (id, secret) = (msg["client"]["id"].as_str().unwrap_or_default(), msg["client"]["secret"].as_str().unwrap_or_default());
    let action = str("action");
    match action.as_str() {
        "pairStart" => return pair_start(model, window, &str("name"), id, secret, str("kind") == "cli").await,
        "pairWait" => return pair_wait(model, id, secret).await,
        // Clients from before pairStart, whose code came from their own secret alone: another program that saw the
        // code could make up a secret with the same one.
        "pair" => return Err(fail("refused", "This version can't pair with the Plaintext app. Update it, then pair again.")),
        _ => {}
    }
    // Nothing, not even which accounts are here, for a program that isn't paired.
    let p = find(&model.settings.borrow().paired, id, secret).ok_or_else(unpaired)?;
    match action.as_str() {
        "status" => return Ok(status(model, &p)),
        // A browser's secret sits in its profile: it never gets a session, and the CLI never reads items.
        "unlock" if !p.cli => return unlock(model, window, &p).await,
        // The popup's Lock: a browser is unlocked whenever the app is, so locking it locks the app. (The CLI keeps
        // the session it was lent, and forgets it on its own.)
        "lock" => {
            if !p.cli && app_unlocked(model) {
                model.lock();
            }
            return Ok(json!(true));
        }
        "unpair" => {
            remove(model, &p.id);
            return Ok(json!(true));
        }
        "session" if p.cli => return session(model, window, &p, &str("server"), &str("username")).await,
        // The extension popup's Open Plaintext.
        "open" if !p.cli => {
            shown(window)?;
            return Ok(json!(true));
        }
        // Every sign-in and every new passkey asks the person, naming the browser and the site, except a sign-in with a
        // passkey they picked in the browser, once they said so in Settings.
        "passkeyGet" | "passkeyCreate" if !p.cli => return passkey(model, window, &p, msg).await,
        "passkeyCancel" if !p.cli => {
            cancel(&str("request"));
            return Ok(json!(true));
        }
        // Whether the page should offer passkeys: the browser's own prompt answers while the app is locked.
        "passkeyAvailable" if !p.cli => return Ok(json!(app_unlocked(model))),
        "generate" => {
            let pw = plaintext_ffi::generate_password(recipe(&msg["recipe"]));
            let bits = plaintext_ffi::password_strength(pw.clone()).bits;
            return Ok(json!({ "password": pw, "bits": bits }));
        }
        "totp" => return Ok(plaintext_ffi::totp_code(str("spec")).map_or(Value::Null, |t| json!([t.code, t.remaining, t.next]))),
        // The browser copies, and clears what it copied after this time (0: never), as another app's clipboard
        // isn't the app's to clear.
        "copied" => return Ok(json!({ "count": 0, "seconds": model.settings.borrow().clipboard_seconds })),
        "clearClipboard" => return Ok(json!(false)),
        _ => {}
    }
    // Everything below reads the vaults, off the window's thread. None of it counts as activity: a program could
    // otherwise keep the app from locking itself.
    if p.cli {
        return Err(refused());
    }
    if !open(model, &p) {
        return Err(fail("locked", "Unlock Plaintext first."));
    }
    let (key, vault, item) = (str("key"), str("vault"), str("id"));
    let out = match action.as_str() {
        "list" => {
            let (page, query) = (msg["page"].as_str().map(String::from), str("query"));
            // The answer is made off the window's thread too: a few hundred items take a while to turn into JSON.
            let names: HashMap<String, String> = model.known().into_iter().map(|k| (k.id.clone(), account_label(&k.server, &k.username))).collect();
            let several = model.accounts.borrow().len() > 1;
            model
                .call(move |c| {
                    let (here, passkeys) = page.map(|p| (c.logins_for(p.clone()), c.passkeys_on(p))).unwrap_or_default();
                    list(&names, c.items(None, None, query, false), here, passkeys, several)
                })
                .await
        }
        "item" => {
            let d = model.call(move |c| c.item(key, vault, item)).await?;
            let sections: Vec<Value> = plaintext_ffi::shown_sections(d.kind.clone(), d.sections.clone())
                .iter()
                .map(|s| json!({ "title": s.title, "fields": s.fields.iter().map(|f| json!({ "label": f.label, "value": f.value, "type": f.kind })).collect::<Vec<_>>() }))
                .collect();
            json!({ "title": d.title, "kind": d.kind, "username": d.username, "password": d.password, "totp": d.totp, "urls": d.urls, "notes": d.notes, "conceal_notes": d.conceal_notes, "sections": sections })
        }
        "fill" => {
            let page = str("page");
            let f = model.call(move |c| c.fill_login(key, vault, item, page)).await?;
            json!({ "username": f.username, "password": f.password })
        }
        // What the popup's generator made and the person used: the app keeps the history (DESIGN "Generated values").
        "generated" => {
            let (value, username, page) = (str("value"), msg["username"].as_bool().unwrap_or(false), str("page"));
            model.call(move |c| c.record_generated(value, username, page)).await;
            json!(true)
        }
        // The Identity items' usernames and addresses, for a new account's username.
        "ownNames" => Value::Array(model.call(|c| c.own_names()).await.iter().map(|n| json!({ "value": n.value, "title": n.title })).collect()),
        // A login submitted (or a generated password filled) in the browser: what to offer, then saving it once
        // the person says so in the popup.
        "saveOffer" => {
            let (page, username, password) = (str("page"), str("username"), str("password"));
            let o = model.call(move |c| c.save_offer(page, username, password)).await;
            o.map_or(Value::Null, |o| json!({ "key": o.account, "offer": o.offer, "username": o.username, "vault": o.vault }))
        }
        "saveLogin" => {
            let (page, username, password) = (str("page"), str("username"), str("password"));
            model.call(move |c| c.save_login(key, page, username, password)).await?;
            saved(model);
            json!(true)
        }
        // The popup's New login: where it can go, then the login. Only these fields, and the app makes the id, so it
        // never changes an existing item.
        "vaults" => {
            let names: HashMap<String, String> = model.known().into_iter().map(|k| (k.id.clone(), account_label(&k.server, &k.username))).collect();
            let rows = model.vaults.borrow().iter().filter(|v| model.account(&v.account_id).is_some() && matches!(v.role, Some(Role::Writer | Role::Owner))).map(|v| json!({ "key": v.account_id, "account": names.get(&v.account_id), "id": v.id, "name": v.name, "default": v.is_default })).collect();
            Value::Array(rows)
        }
        "addLogin" => {
            let url = str("url");
            let item = ItemData { title: str("title"), username: str("username"), password: str("password"), urls: if url.is_empty() { vec![] } else { vec![url] }, notes: str("notes"), exact_host: msg["exact"].as_bool().unwrap_or(model.settings.borrow().new_exact), ..plaintext_ffi::item_template("login".into()) };
            // Saved: said even if the app locked meanwhile (only the id goes out), or a Save again would add it twice.
            let id = model.call(move |c| c.put_item(key, vault, None, item)).await?;
            saved(model);
            return Ok(json!({ "id": id }));
        }
        _ => return Err(refused()),
    };
    // Locked or removed while it read: nothing goes out.
    still(model, &p)?;
    if !open(model, &p) {
        return Err(locked_meanwhile());
    }
    Ok(out)
}

/// Ask the person whether to pair, showing a code made with a nonce the app picks only now that the program's secret
/// is here (DESIGN "Pairing"); answers with the nonce, so the program can show the code too, while the prompt stays up.
async fn pair_start(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>, name: &str, id: &str, secret: &str, cli: bool) -> Result<Value, Fail> {
    if !hex_of(id, 16) || !hex_of(secret, 32) {
        return Err(fail("refused", "That pairing request is malformed."));
    }
    let name = clean_name(name, cli);
    let declined = || DECLINED.with(|d| d.get().is_some_and(|t| t.elapsed() < Duration::from_secs(10)));
    // A program that asks again and again, right after a no, doesn't get the window back each time.
    if declined() {
        return Err(fail("refused", "Plaintext didn't pair with it."));
    }
    let turn = turn().await?;
    if declined() {
        return Err(fail("refused", "Plaintext didn't pair with it."));
    }
    let w = shown(window)?;
    let mut n = [0u8; 16];
    // SAFETY: getrandom writes at most `n.len()` bytes into `n`.
    if unsafe { libc::getrandom(n.as_mut_ptr().cast(), n.len(), 0) } != n.len() as isize {
        return Err(fail("refused", "Plaintext couldn't start pairing. Try again."));
    }
    let nonce = hex(&n);
    let done = Rc::new(Cell::new(false));
    PENDING.with(|p| p.borrow_mut().insert(id.into(), done.clone()));
    let (model, code, id, hash) = (model.clone(), code(secret, &nonce), id.to_string(), hash(secret));
    glib::spawn_future_local(async move {
        let epoch = model.epoch();
        let yes = ask_pair(&w, &name, &code).await;
        drop(turn);
        if yes {
            let added = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            {
                let mut s = model.settings.borrow_mut();
                s.paired.retain(|p| p.id != id);
                s.paired.push(Paired { id: id.clone(), name, hash, added, cli });
            }
            model.save_settings();
            model.redraw();
        } else if model.epoch() == epoch {
            // A lock closes every dialog: that's no answer.
            DECLINED.with(|d| d.set(Some(Instant::now())));
        }
        done.set(true);
        PENDING.with(|p| {
            let mut p = p.borrow_mut();
            if p.get(&id).is_some_and(|d| Rc::ptr_eq(d, &done)) {
                p.remove(&id);
            }
        });
    });
    Ok(json!({ "nonce": nonce }))
}

/// The answer to the prompt `pairStart` brought up: true once paired.
async fn pair_wait(model: &Rc<Model>, id: &str, secret: &str) -> Result<Value, Fail> {
    while PENDING.with(|p| p.borrow().get(id).is_some_and(|d| !d.get())) {
        glib::timeout_future(Duration::from_millis(250)).await;
    }
    find(&model.settings.borrow().paired, id, secret).map(|_| json!(true)).ok_or_else(|| fail("refused", "Plaintext didn't pair with it."))
}

fn status(model: &Rc<Model>, p: &Paired) -> Value {
    let open = open(model, p);
    let accounts: Vec<Value> = model
        .known()
        .iter()
        .map(|k| json!({ "key": k.id, "server": k.server, "username": k.username, "unlocked": open && model.account(&k.id).is_some() }))
        .collect();
    // `newLogin`, `words` and `usernames`: this app adds logins, and makes passphrases and usernames (whose history it
    // keeps) for the popup (an older one doesn't). `newExact`: how its New login starts *Fill only on this subdomain*.
    // `passkeys`: this app answers `passkeyGet` and `passkeyCreate`, and its list names the passkeys a page can ask for.
    // `passkeyFrames`: it takes `top`, the page around a frame of another site that asks, and names both.
    json!({ "native": true, "accounts": accounts, "unlock": "Unlock with Plaintext", "version": env!("CARGO_PKG_VERSION"), "newLogin": true, "newExact": model.settings.borrow().new_exact, "words": true, "usernames": true, "passkeys": true, "passkeyFrames": true })
}

/// The popup's generator recipe: characters, words (`type: "memorable"`) or a username, within what the app's own
/// generator offers.
fn recipe(r: &Value) -> Recipe {
    if r["type"] == "username" {
        return Recipe::Username;
    }
    if r["type"] == "memorable" {
        let separator = r["separator"].as_str().filter(|s| ["-", ".", "_", " ", ","].contains(s)).unwrap_or("-").into();
        let words = r["words"].as_u64().unwrap_or(4).clamp(3, 10) as u32;
        return Recipe::Memorable { words, separator, capitalize: r["capitalize"].as_bool().unwrap_or(false), number: r["number"].as_bool().unwrap_or(false) };
    }
    let length = r["length"].as_u64().unwrap_or(20).clamp(8, 64) as u32;
    Recipe::Random { length, digits: r["digits"].as_bool().unwrap_or(true), symbols: r["symbols"].as_bool().unwrap_or(true) }
}

/// The window, brought to the front. Hidden, the app is quitting (`main.rs`), and showing it again would cancel that.
fn shown(window: &glib::WeakRef<adw::ApplicationWindow>) -> Result<adw::ApplicationWindow, Fail> {
    // In the tray, hidden but not quitting: it comes back.
    let w = window.upgrade().filter(|w| w.is_visible() || crate::tray::background()).ok_or_else(|| fail("no_app", "Plaintext is closing. Open it again, then try again."))?;
    w.present();
    Ok(w)
}

/// The app unlocked, after bringing up the window if it's locked; the epoch it's unlocked in.
pub async fn unlocked(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>) -> Result<u64, Fail> {
    unlocked_then(model, window, || ()).await
}

/// `unlocked`, with `opened` run as soon as the person unlocked it. The sync that follows isn't waited for: what this
/// computer has fills right away, and a server that's slow or away would hold up the browser.
async fn unlocked_then(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>, opened: impl FnOnce()) -> Result<u64, Fail> {
    let was_locked = !app_unlocked(model);
    if was_locked {
        shown(window)?;
    }
    let until = Instant::now() + WAIT;
    while !app_unlocked(model) && Instant::now() < until && !model.closing.get() {
        glib::timeout_future(Duration::from_millis(100)).await;
    }
    if was_locked && app_unlocked(model) {
        opened();
    }
    if !app_unlocked(model) {
        return Err(fail("locked", "Unlock Plaintext in its window, then try again."));
    }
    Ok(model.epoch())
}

/// This question's turn to show a prompt, until dropped.
struct Turn;

impl Drop for Turn {
    fn drop(&mut self) {
        ASKING.with(|a| a.set(false));
    }
}

/// A prompt is up, or about to be.
pub fn asking() -> bool {
    ASKING.with(Cell::get)
}

/// Wait for any other prompt to close, up to `WAIT`.
async fn turn() -> Result<Turn, Fail> {
    let until = Instant::now() + WAIT;
    while ASKING.with(Cell::get) {
        if Instant::now() > until {
            return Err(fail("refused", "Plaintext is asking about something else. Answer it there, then try again."));
        }
        glib::timeout_future(Duration::from_millis(250)).await;
    }
    ASKING.with(|a| a.set(true));
    Ok(Turn)
}

/// What a prompt asks the person to allow.
#[derive(Default)]
pub struct Question<'a> {
    pub message: &'a str,
    pub detail: &'a str,
    pub extra: Option<&'a gtk::Widget>,
    /// The person unlocked the app for this just now: Allow is enough, without a finger or a face again.
    pub fresh: bool,
    /// A passkey's: with *Use the browser or a security key*, which fails as `BROWSER`.
    pub browser: bool,
}

/// Ask the person, unless `done` already holds once it's this question's turn; then check the app hasn't locked meanwhile.
pub async fn allowed(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>, q: &Question<'_>, epoch: u64, done: impl Fn() -> bool) -> Result<(), Fail> {
    let turn = turn().await?;
    if !app_unlocked(model) || model.epoch() != epoch {
        return Err(locked_meanwhile());
    }
    if !done() {
        ask_allow(model, &shown(window)?, q, epoch).await?;
    }
    drop(turn);
    if !app_unlocked(model) || model.epoch() != epoch {
        return Err(locked_meanwhile());
    }
    Ok(())
}

/// The browser's first Unlock after it started the app has been answered.
static FOR_BROWSER_SEEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The extension's Unlock: with the app locked, its window comes up and the person unlocks it there, which unlocks
/// the browser too, with nothing more to answer.
async fn unlock(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>, p: &Paired) -> Result<Value, Fail> {
    if !open(model, p) {
        // The window comes up only to be unlocked and steps aside once it is, so the person is back in the browser,
        // which goes on signing in.
        let tray = came_from_tray(window) || for_browser();
        come_here(model, window);
        unlocked_then(model, window, || {
            // Not from under a passkey request that waited for the same unlock: it asks in the window next.
            if model.settings.borrow().step_aside && PASSKEY.with(|p| p.borrow().is_none()) {
                step_aside(model, window, tray);
            }
        })
        .await?;
        still(model, p)?;
    }
    Ok(model.accounts.borrow().iter().map(|a| json!({ "key": a.id, "ok": true })).collect())
}

/// The window is in the tray, where it goes back after a request. Read before it shows, which takes it out of there.
fn came_from_tray(window: &glib::WeakRef<adw::ApplicationWindow>) -> bool {
    crate::tray::background() && window.upgrade().is_some_and(|w| !w.is_visible())
}

/// The browser started the app for this unlock (the native host sets PLAINTEXT_FOR_BROWSER), once: its window goes to
/// the tray too.
fn for_browser() -> bool {
    std::env::var_os("PLAINTEXT_FOR_BROWSER").is_some() && !FOR_BROWSER_SEEN.swap(true, std::sync::atomic::Ordering::Relaxed)
}

/// A tiling desktop would go to the workspace the locked window is on, and stay there once it hides: hidden first, it
/// comes up in the one the browser is in.
fn come_here(model: &Model, window: &glib::WeakRef<adw::ApplicationWindow>) {
    if !app_unlocked(model) && window.upgrade().is_some_and(|w| w.is_visible() && !w.is_active() && !crate::ui::minimizes(&w)) {
        back_to_tray(model, window);
    }
}

/// Hide the window again after a request brought it up: only with a tray to come back from, as closing the window does
/// (without locking it again). Whether it did.
pub fn back_to_tray(model: &Model, window: &glib::WeakRef<adw::ApplicationWindow>) -> bool {
    if crate::tray::shown() && model.settings.borrow().keep_running && let Some(w) = window.upgrade() {
        crate::tray::set_background(true);
        w.set_visible(false);
        return true;
    }
    false
}

/// The window out of the browser's way: into the tray (`tray`), else minimized, or on a desktop that doesn't minimize
/// windows (Hyprland, Sway) into the tray too.
fn step_aside(model: &Model, window: &glib::WeakRef<adw::ApplicationWindow>, tray: bool) {
    let Some(w) = window.upgrade() else { return };
    let minimizes = crate::ui::minimizes(&w);
    if (tray || !minimizes) && back_to_tray(model, window) {
        return;
    }
    if minimizes {
        w.minimize();
    }
}

/// The sync that started with the unlock is done, or `most` has passed, or the app locked again.
async fn synced(model: &Model, most: Duration) {
    let until = Instant::now() + most;
    while app_unlocked(model) && model.syncing.get() && Instant::now() < until {
        glib::timeout_future(Duration::from_millis(100)).await;
    }
}

/// The app's own session of one open account (token and Account Key), after a prompt every time.
async fn session(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>, p: &Paired, server: &str, username: &str) -> Result<Value, Fail> {
    use zeroize::Zeroize;
    let norm = |s: &str| s.trim().trim_end_matches('/').to_lowercase();
    let matching = || model.known().into_iter().find(|k| norm(&k.server) == norm(server) && k.username == username);
    let host = server.split_once("://").map_or(server, |(_, h)| h).trim_end_matches('/');
    if matching().is_none() {
        return Err(fail("not_found", format!("The Plaintext app isn't signed in to {username} on {host}.")));
    }
    let was_locked = !app_unlocked(model);
    let epoch = unlocked(model, window).await?;
    // Unlocked here: the sync that started finds a session the server has ended, which a fingerprint or face unlock opens
    // from this computer's copies all the same, and the CLI would be lent.
    if was_locked {
        synced(model, WAIT).await;
    }
    let Some(k) = matching().filter(|k| model.account(&k.id).is_some()) else {
        return Err(fail("locked", format!("{username} on {host} is locked in Plaintext. Unlock it there, then try again.")));
    };
    let message = tf("Let {name} unlock {account}? It stays unlocked there for 12 hours.", &[("name", &lookup(&p.name)), ("account", &k.name())]);
    allowed(model, window, &Question { message: &message, ..Default::default() }, epoch, || false).await?;
    still(model, p)?;
    let id = k.id.clone();
    let mut u = model.call(move |c| c.unlock_data(id)).await?;
    let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let out = (app_unlocked(model) && model.epoch() == epoch).then(|| json!({ "token": u.token, "account_id": hex(&u.account_id), "account_key": hex(&u.account_key) }));
    u.account_key.zeroize();
    // Removed in Settings while it read: nothing goes out.
    still(model, p)?;
    out.ok_or_else(locked_meanwhile)
}

// ----- Passkeys (DESIGN "Passkeys in the browser") -----
// The extension wraps the page's `navigator.credentials` and asks here; the keys never leave the app. Until a prompt
// shows, an error lets the browser's own prompt answer instead (locked, no passkey here, a site Plaintext can't
// serve). Sites also call on load, so a locked window comes up to be unlocked only for a call right after a click or a
// key on the page (`active`). Once a prompt has shown, the window has the focus, so the browser would refuse the page
// anyway: every error from then on is `not_allowed`, which the page gets as NotAllowedError, except when the person
// picks the browser in it: the window steps aside first then.

/// The person chose *Use the browser or a security key*; the browser hears `none`.
const BROWSER: &str = "browser";

fn use_browser() -> Fail {
    fail(BROWSER, "The browser's own prompt answers.")
}

fn none_here() -> Fail {
    fail("none", "Plaintext has no passkey for this site.")
}

fn locked() -> Fail {
    fail("locked", "Plaintext is locked.")
}

fn b64(b: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// A request's bytes, base64url as the extension sends them.
fn bytes(v: &Value) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(v.as_str()?.trim_end_matches('=')).ok()
}

/// A request's credential ids (none when it has no list). One that doesn't read fails it all, as `ffi::webauthn` does:
/// an allow list left without it would allow every passkey for the site.
fn ids(v: &Value) -> Result<Vec<Vec<u8>>, Fail> {
    match v {
        Value::Null => Ok(vec![]),
        Value::Array(a) => a.iter().map(bytes).collect::<Option<_>>().ok_or_else(|| fail("refused", "That passkey request is malformed.")),
        _ => Err(fail("refused", "That passkey request is malformed.")),
    }
}

/// What a passkey request says of who asks and for what, checked.
struct Request {
    rp: String,
    origin: String,
    /// The page around the frame that asks, when that's another site's.
    framed: Option<Framed>,
    challenge: Vec<u8>,
}

impl Request {
    fn client_data(&self, kind: &str) -> Vec<u8> {
        plaintext_ffi::webauthn::framed_client_data(kind, &self.challenge, &self.origin, self.framed.as_ref().map(|f| f.origin.as_str()))
    }

    /// `detail` under a prompt's question, and for a frame in another site's page, both sites.
    fn detail(&self, detail: String) -> String {
        match &self.framed {
            Some(f) => format!("{detail}\n\n{}", tf("{site} is asking from inside a page on {top}.", &[("site", &f.site), ("top", &f.top)])),
            None => detail,
        }
    }
}

/// The relying party and origin, checked as the browser would against the page it reported (DESIGN), and the
/// request's challenge.
fn request(msg: &Value, rp_id: &Value) -> Result<Request, Fail> {
    let page = msg["page"].as_str().unwrap_or_default();
    let not_here = || fail("refused", "This page can't use passkeys for that site.");
    let (rp, origin) = plaintext_ffi::webauthn::relying_party(rp_id.as_str().unwrap_or_default(), page).ok_or_else(not_here)?;
    let framed = match &msg["top"] {
        Value::Null => None,
        top => Some(plaintext_ffi::webauthn::framed(page, top.as_str().unwrap_or_default()).ok_or_else(not_here)?),
    };
    let challenge = bytes(&msg["challenge"]).filter(|c| !c.is_empty() && c.len() <= 1024).ok_or_else(|| fail("refused", "That passkey request is malformed."))?;
    Ok(Request { rp, origin, framed, challenge })
}

/// After a prompt showed: the page is told no (a removed pairing still says so, for the extension to forget it).
fn not_allowed(f: Fail) -> Fail {
    if ["unpaired", BROWSER].contains(&f.0) { f } else { Fail("not_allowed", f.1) }
}

/// This passkey request's turn to ask, until dropped; none while another prompt is up, since the browser lets a page
/// have one request at a time and the person is answering something else.
struct Asking(String);

impl Asking {
    async fn start(request: &str) -> Result<Asking, Fail> {
        // A request the page just gave up on is closing its prompt, or about to: its cancel travels on its own
        // connection and can arrive after this retry. A retry waits for that, briefly.
        for _ in 0..20 {
            if !(ASKING.with(Cell::get) && PASSKEY.with(|p| p.borrow().is_some())) {
                break;
            }
            glib::timeout_future(Duration::from_millis(50)).await;
        }
        if ASKING.with(Cell::get) {
            return Err(fail("not_allowed", "Plaintext is asking about something else. Answer it there, then try again."));
        }
        if request.is_empty() || GONE.with(|g| g.borrow().contains(&request.to_string())) {
            return Err(stopped());
        }
        PASSKEY.with(|p| p.replace(Some((request.into(), false))));
        Ok(Asking(request.into()))
    }

    fn cancelled(&self) -> bool {
        PASSKEY.with(|p| p.borrow().as_ref().is_some_and(|(r, gone)| *r == self.0 && *gone))
    }

    /// The prompt is over: from here a cancel closes nothing, and the answer stands unless the page gave up meanwhile.
    fn asked(&self) -> Result<(), Fail> {
        let gone = self.cancelled();
        self.clear();
        if gone { Err(stopped()) } else { Ok(()) }
    }

    fn clear(&self) {
        PASSKEY.with(|p| {
            let mut p = p.borrow_mut();
            if p.as_ref().is_some_and(|(r, _)| *r == self.0) {
                *p = None;
            }
        });
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        self.clear();
    }
}

fn stopped() -> Fail {
    fail("not_allowed", "The page stopped asking.")
}

/// The page gave up on `request` (it aborted, closed or went elsewhere): its prompt closes, and nothing is saved
/// unless the person already allowed it.
fn cancel(request: &str) {
    if request.is_empty() || request.len() > 64 {
        return;
    }
    let now = PASSKEY.with(|p| match p.borrow_mut().as_mut() {
        Some((r, gone)) if r == request => {
            *gone = true;
            true
        }
        _ => false,
    });
    if !now {
        GONE.with(|g| {
            let mut g = g.borrow_mut();
            g.push_back(request.into());
            if g.len() > 16 {
                g.pop_front();
            }
        });
    } else if let Some(d) = PROMPT.with(|p| p.borrow().upgrade()) {
        d.force_close();
    }
}

/// Shown in prompts: one short line, without the characters that could reorder the rest of it.
fn short(s: &str, n: usize) -> String {
    let bidi = |c: char| matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
    let s: String = s.chars().filter(|c| !c.is_control() && !bidi(*c)).collect();
    let s = s.trim();
    if s.chars().count() > n { format!("{}…", s.chars().take(n).collect::<String>()) } else { s.into() }
}

fn who(k: &PasskeyInfo) -> String {
    if k.user_name.trim().is_empty() { short(&k.title, 60) } else { short(&k.user_name, 60) }
}

/// Sign in with a passkey or make one, and then the window out of the browser's way: where the request found it, or as
/// after the browser's Unlock when it came up to be unlocked.
async fn passkey(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>, p: &Paired, msg: &Value) -> Result<Value, Fail> {
    let was_locked = !app_unlocked(model);
    // Signed out of every account, there's nothing to unlock.
    if was_locked && (msg["active"] != true || model.known().is_empty()) {
        return Err(locked());
    }
    let tray = came_from_tray(window) || (was_locked && for_browser());
    let r = if msg["action"] == "passkeyCreate" { passkey_create(model, window, p, msg, was_locked).await } else { passkey_get(model, window, p, msg, was_locked).await };
    // Still locked, it stays up: the person may be typing the password, which mustn't end up in the page.
    let done = if was_locked { app_unlocked(model) && model.settings.borrow().step_aside } else { tray };
    // The browser's own prompt is next, and it answers only the page in front.
    let browser = matches!(&r, Err(Fail(name, _)) if *name == BROWSER || (was_locked && app_unlocked(model) && *name == "none"));
    // Nor from under something else to read or answer: another request's prompt, or why the passkey wasn't saved.
    let free = !asking() && window.upgrade().is_some_and(|w| w.is_visible() && w.visible_dialog().is_none());
    if browser || (done && free) {
        step_aside(model, window, tray);
    }
    if browser {
        let until = Instant::now() + Duration::from_secs(1);
        while window.upgrade().is_some_and(|w| w.is_active()) && Instant::now() < until {
            glib::timeout_future(Duration::from_millis(50)).await;
        }
    }
    r.map_err(|f| if f.0 == BROWSER { Fail("none", f.1) } else { f })
}

/// The app unlocked by the person for a passkey request, in the window that comes up for it. Closed, hidden or
/// minimized instead, or not answered in time, the browser's own prompt answers (`locked`).
async fn unlocked_in_sight(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>, asking: &Asking) -> Result<(), Fail> {
    let _turn = turn().await?;
    come_here(model, window);
    shown(window)?;
    let until = Instant::now() + WAIT;
    let mut seen = false;
    while !app_unlocked(model) {
        if asking.cancelled() {
            return Err(stopped());
        }
        let now = window.upgrade().is_some_and(|w| in_sight(&w));
        if (seen && !now) || model.closing.get() || Instant::now() > until {
            return Err(locked());
        }
        seen |= now;
        glib::timeout_future(Duration::from_millis(100)).await;
    }
    Ok(())
}

/// On the screen. Wayland doesn't tell a window it's minimized, but a desktop stops drawing it (`SUSPENDED`), as one on
/// another workspace.
fn in_sight(w: &adw::ApplicationWindow) -> bool {
    use gtk::gdk::{Toplevel, ToplevelState};
    w.is_visible() && w.surface().and_downcast::<Toplevel>().is_some_and(|t| !t.state().intersects(ToplevelState::MINIMIZED | ToplevelState::SUSPENDED))
}

/// The passkey the person picked in the extension's list on the page, alone; without one, or once it's gone, all of them.
/// Whether it was picked.
fn picked(found: &mut Vec<PasskeyInfo>, pick: &Value) -> bool {
    let is = |k: &PasskeyInfo| pick["account"] == *k.account_id && pick["vault"] == *k.vault_id && pick["id"] == *k.item_id && pick["credential"] == b64(&k.credential_id);
    let there = found.iter().any(is);
    if there {
        found.retain(is);
    }
    there
}

/// Whether the pick, which narrows `found` anywhere, may also stand for the second question.
fn unasked(found: &mut Vec<PasskeyInfo>, pick: &Value, framed: bool) -> bool {
    picked(found, pick) && pick["seen"] == true && !framed
}

async fn passkey_get(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>, p: &Paired, msg: &Value, was_locked: bool) -> Result<Value, Fail> {
    let asks = request(msg, &msg["rpId"])?;
    let rp = asks.rp.clone();
    let allow = ids(&msg["allow"])?;
    let find = async || {
        let r = rp.clone();
        let mut found = model.call(move |c| c.passkeys_for(r)).await;
        found.retain(|k| allow.is_empty() || allow.contains(&k.credential_id));
        found
    };
    let mut found = if was_locked { vec![] } else { find().await };
    if !was_locked && found.is_empty() {
        return Err(none_here());
    }
    let asking = Asking::start(msg["request"].as_str().unwrap_or_default()).await?;
    if was_locked {
        unlocked_in_sight(model, window, &asking).await?;
        found = find().await;
        if found.is_empty() {
            // Perhaps one another device just made.
            synced(model, SYNC).await;
            found = find().await;
        }
        still(model, p)?;
        if !app_unlocked(model) {
            return Err(locked_meanwhile());
        }
        if found.is_empty() {
            return Err(none_here());
        }
    }
    let epoch = model.epoch();
    // Settings → *Don't ask again for a passkey picked in the browser*: the pick was the person's say-so, where the
    // browser vouches that nothing covered the list (`seen`; Firefox can't). Never for a frame in another site's page.
    let unasked = unasked(&mut found, &msg["pick"], asks.framed.is_some()) && model.settings.borrow().trust_picks;
    let pick = Rc::new(Cell::new(0));
    let (message, extra) = if let [k] = found.as_slice() {
        (tf("Sign in to {site} as {user}?", &[("site", &rp), ("user", &who(k))]), None)
    } else {
        // Which one, when Plaintext has several for this site.
        let col = crate::ui::vbox(6);
        let mut first: Option<gtk::CheckButton> = None;
        for (i, k) in found.iter().enumerate() {
            let b = gtk::CheckButton::with_label(&format!("{} ({})", who(k), short(&k.title, 40)));
            b.set_group(first.as_ref());
            b.set_active(i == 0);
            let pick = pick.clone();
            b.connect_toggled(move |b| {
                if b.is_active() {
                    pick.set(i);
                }
            });
            col.append(&b);
            first.get_or_insert(b);
        }
        (tf("Sign in to {site}?", &[("site", &rp)]), Some(col.upcast::<gtk::Widget>()))
    };
    let detail = asks.detail(tf("{name} asks to sign in with a passkey from Plaintext.", &[("name", &lookup(&p.name))]));
    let signed = async {
        let q = Question { message: &message, detail: &detail, extra: extra.as_ref(), fresh: was_locked, browser: true };
        let r = if unasked { Ok(()) } else { allowed(model, window, &q, epoch, || asking.cancelled()).await };
        asking.asked()?;
        r?;
        still(model, p)?;
        let k = found.swap_remove(pick.get().min(found.len() - 1));
        let id = k.credential_id.clone();
        let client_data = asks.client_data("webauthn.get");
        let hash = Sha256::digest(&client_data).to_vec();
        let salts = plaintext_ffi::webauthn::prf_salts(&msg["prf"], &id);
        let a = model.call(move |c| c.passkey_assert(k.account_id, k.vault_id, k.item_id, k.rp_id, k.credential_id, hash, salts)).await?;
        // Locked or removed while it signed: nothing goes out.
        still(model, p)?;
        if !app_unlocked(model) || model.epoch() != epoch {
            return Err(locked_meanwhile());
        }
        let mut out = json!({ "credentialId": b64(&id), "clientDataJSON": b64(&client_data), "authenticatorData": b64(&a.authenticator_data), "signature": b64(&a.signature) });
        if !a.user_handle.is_empty() {
            out["userHandle"] = json!(b64(&a.user_handle));
        }
        if let Some(r) = plaintext_ffi::webauthn::prf_results(&a.prf) {
            out["prf"] = json!({ "results": r });
        }
        Ok(out)
    };
    // Unasked, the browser still has the focus, so its own prompt can answer when this fails.
    signed.await.map_err(|f| if unasked { f } else { not_allowed(f) })
}

/// Nothing picked (no vault of their own to save a new login in, say): the prompt's Allow waits for a pick.
fn allow_ready(inside: &impl IsA<gtk::Widget>, ready: bool) {
    if let Some(d) = inside.ancestor(adw::AlertDialog::static_type()).and_downcast::<adw::AlertDialog>() {
        d.set_response_enabled("allow", ready);
    }
}

/// Where a new passkey goes (DESIGN "Where it's saved"): the site's logins and *New login*, one of them picked, and a
/// search for any other login; the second part is the one picked. `list` asks the core for the places matching a search.
fn passkey_places(model: &Rc<Model>, list: impl Fn(String) -> Vec<PasskeyPlace> + 'static) -> (gtk::Widget, Rc<RefCell<Option<PasskeyPlace>>>) {
    use crate::ui;
    let pick: Rc<RefCell<Option<PasskeyPlace>>> = Rc::default();
    let col = ui::vbox(8);
    let rows = ui::boxed_list();
    let heading = ui::label(t("Where to save it"), &["heading"]);
    rows.update_relation(&[gtk::accessible::Relation::LabelledBy(&[heading.upcast_ref()])]);
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(260).child(&rows).build();
    let search = ui::search_entry(t("Search logins"));
    let shared = ui::note("warning-note");
    col.append(&heading);
    col.append(&search);
    col.append(&scroll);
    col.append(&shared);
    // In no list: with one row alone, its button would otherwise be a check box, which a click turns off.
    let group = gtk::CheckButton::new();
    let fill = {
        let (model, rows, shared, pick) = (model.clone(), rows.downgrade(), shared.downgrade(), pick.clone());
        move |query: String| {
            let (Some(rows), Some(shared)) = (rows.upgrade(), shared.upgrade()) else { return };
            let mut places = list(query);
            let mut mine = pick.take().or_else(|| places.iter().find(|p| p.picked).cloned());
            let same = |a: &PasskeyPlace, b: &PasskeyPlace| a.account == b.account && a.vault == b.vault && a.item == b.item;
            if let Some(m) = &mut mine {
                match places.iter().find(|p| same(p, m)) {
                    Some(p) => *m = p.clone(),
                    // Picked, then searched past: it stays in sight, since Allow saves there.
                    None => places.insert(0, m.clone()),
                }
            }
            let tell = move |p: Option<&PasskeyPlace>| {
                let text = p.filter(|p| !p.others.is_empty()).map(|p| tf("Everyone in {vault} will be able to use this passkey too: {names}.", &[("vault", &crate::sharing::vault_name(&p.vault_name)), ("names", &p.others.join(", "))]));
                ui::set_note(&shared, text.as_deref());
                allow_ready(&shared, p.is_some());
            };
            rows.remove_all();
            let several = model.accounts.borrow().len() > 1;
            for p in places {
                let row = adw::ActionRow::new();
                row.set_use_markup(false);
                row.set_title(if p.item.is_empty() { t("New login") } else if p.title.is_empty() { t("Untitled") } else { &p.title });
                let account = model.account(&p.account).filter(|_| several).map(|a| account_label(&a.server, &a.username)).unwrap_or_default();
                let mut under = [p.username.as_str(), crate::sharing::vault_name(&p.vault_name), &account].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
                if !p.others.is_empty() {
                    under = format!("{under}\n{}", tf("Shared with {names}", &[("names", &p.others.join(", "))]));
                }
                row.set_subtitle(&under);
                row.set_subtitle_lines(2);
                let check = gtk::CheckButton::new();
                check.set_valign(gtk::Align::Center);
                check.set_group(Some(&group));
                check.set_active(mine.as_ref().is_some_and(|m| same(m, &p)));
                let (pick, tell) = (pick.clone(), tell.clone());
                check.connect_toggled(move |c| {
                    if c.is_active() {
                        tell(Some(&p));
                        pick.replace(Some(p.clone()));
                    }
                });
                row.add_prefix(&check);
                row.set_activatable_widget(Some(&check));
                rows.append(&row);
            }
            tell(mine.as_ref());
            pick.replace(mine);
        }
    };
    fill(String::new());
    let p = pick.clone();
    col.connect_map(move |c| allow_ready(c, p.borrow().is_some()));
    search.connect_search_changed(move |s| fill(s.text().into()));
    (col.upcast(), pick)
}

async fn passkey_create(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>, p: &Paired, msg: &Value, was_locked: bool) -> Result<Value, Fail> {
    let asks = request(msg, &msg["rp"]["id"])?;
    let rp = asks.rp.clone();
    let user_handle = bytes(&msg["user"]["id"]).filter(|u| !u.is_empty() && u.len() <= 64).ok_or_else(|| fail("refused", "That passkey request is malformed."))?;
    let text = |v: &Value| short(v.as_str().unwrap_or_default(), 256);
    let user_name = Some(text(&msg["user"]["name"])).filter(|n| !n.is_empty()).unwrap_or_else(|| text(&msg["user"]["displayName"]));
    let rp_name = text(&msg["rp"]["name"]);
    // ES256 only (core::passkey), and a site that asks for a security key gets the browser's prompt.
    let es256 = msg["algs"].as_array().is_some_and(|a| a.iter().any(|x| x.as_i64() == Some(-7)));
    if !es256 || msg["attachment"] == "cross-platform" {
        return Err(fail("none", "Plaintext can't make the kind of passkey this site asks for."));
    }
    let (exclude, r) = (ids(&msg["exclude"])?, rp.clone());
    let asking = Asking::start(msg["request"].as_str().unwrap_or_default()).await?;
    if was_locked {
        unlocked_in_sight(model, window, &asking).await?;
        // This computer's copies may be behind: the login to save it in, or the passkey the site has already.
        synced(model, SYNC).await;
        still(model, p)?;
        if !app_unlocked(model) {
            return Err(locked_meanwhile());
        }
    }
    let exists = model.call(move |c| c.passkeys_for(r)).await.iter().any(|k| exclude.contains(&k.credential_id));
    let epoch = model.epoch();
    let user = (!user_name.is_empty()).then(|| short(&user_name, 60));
    if exists {
        // The site learns Plaintext holds one only after the person sees it (WebAuthn asks for that consent).
        let seen = async {
            let _turn = turn().await?;
            if !app_unlocked(model) || model.epoch() != epoch {
                return Err(locked_meanwhile());
            }
            if asking.cancelled() {
                return Err(stopped());
            }
            let heading = match &user {
                Some(u) => tf("Plaintext already has a passkey for {user} on {site}", &[("user", u), ("site", &rp)]),
                None => tf("Plaintext already has a passkey for {site}", &[("site", &rp)]),
            };
            let d = adw::AlertDialog::new(Some(&heading), Some(&asks.detail(tf("{name} asked to make another one. Sign in with the one you have.", &[("name", &lookup(&p.name))]))));
            // The person may have come for a second one, on a security key.
            d.add_response(BROWSER, t("Use the browser or a security key"));
            d.add_response("ok", t("OK"));
            d.set_close_response("close");
            let r = chosen(&shown(window)?, &d).await;
            asking.asked()?;
            still(model, p)?;
            match r.as_str() {
                "ok" => Ok(()),
                BROWSER => Err(use_browser()),
                _ => Err(fail("not_allowed", "Plaintext didn't make a passkey.")),
            }
        };
        seen.await.map_err(not_allowed)?;
        return Err(fail("exists", "Plaintext already has a passkey for this account on this site."));
    }
    let message = match &user {
        Some(u) => tf("Save a passkey for {user} on {site}?", &[("user", u), ("site", &rp)]),
        None => tf("Save a passkey for {site}?", &[("site", &rp)]),
    };
    let detail = asks.detail(tf("{name} asks to make a passkey. Plaintext keeps it with your logins.", &[("name", &lookup(&p.name))]));
    let list = {
        let (core, rp, rp_name, user_name, user_handle) = (model.core.clone(), rp.clone(), rp_name.clone(), user_name.clone(), user_handle.clone());
        move |query| core.passkey_places(rp.clone(), rp_name.clone(), user_name.clone(), user_handle.clone(), query)
    };
    let made = async {
        let (extra, pick) = passkey_places(model, list);
        let q = Question { message: &message, detail: &detail, extra: Some(&extra), fresh: was_locked, browser: true };
        let r = allowed(model, window, &q, epoch, || asking.cancelled()).await;
        asking.asked()?;
        r?;
        still(model, p)?;
        let place = pick.take().ok_or_else(|| fail("refused", "Plaintext couldn't make a passkey."))?;
        let salts = plaintext_ffi::webauthn::prf_salts(&msg["prf"], &[]);
        let reg = model.call(move |c| c.passkey_register(place, rp, rp_name, user_name, user_handle, salts)).await;
        let reg = reg.inspect_err(|e| {
            // The page only hears no. Not over the lock screen, which says enough.
            if let (true, Some(w)) = (app_unlocked(model), window.upgrade()) {
                let text = match e {
                    PlaintextError::Network { .. } => t("Couldn't reach your server, so the passkey wasn't saved. Try again when you're online.").to_string(),
                    e => crate::model::error_text(e),
                };
                let d = adw::AlertDialog::new(Some(t("The passkey wasn't saved")), Some(&text));
                d.add_response("ok", t("OK"));
                d.present(Some(&w));
            }
        })?;
        saved(model);
        plaintext_ffi::webauthn::registration_parts(&reg.attestation_object).map(|parts| (reg, parts)).ok_or_else(|| fail("refused", "Plaintext couldn't make a passkey."))
    };
    let (reg, (ad, spki)) = made.await.map_err(not_allowed)?;
    // Saved already, and nothing secret goes out but the PRF output the person just allowed: answered even if the app
    // locked meanwhile, or the site would never hear of its passkey.
    let client_data = asks.client_data("webauthn.create");
    let mut out = json!({
        "credentialId": b64(&reg.credential_id), "clientDataJSON": b64(&client_data), "attestationObject": b64(&reg.attestation_object),
        "authenticatorData": b64(&ad), "publicKey": b64(&spki), "publicKeyAlgorithm": -7, "transports": ["internal"],
    });
    if msg["prf"].is_object() {
        out["prf"] = json!({ "enabled": true });
        if let Some(r) = plaintext_ffi::webauthn::prf_results(&reg.prf) {
            out["prf"]["results"] = r;
        }
    }
    Ok(out)
}

/// The page's logins and the items with a passkey it can ask for (`keys`) first, then everything matching the search, as
/// many as fit in one message.
fn list(names: &HashMap<String, String>, all: Vec<ItemSummary>, here: Vec<ItemSummary>, keys: Vec<PasskeyInfo>, several: bool) -> Value {
    let here: std::collections::HashSet<(String, String, String)> = here.into_iter().map(|s| (s.account_id, s.vault_id, s.id)).collect();
    let mut passkeys: HashMap<(String, String, String), Vec<Value>> = HashMap::new();
    for k in keys {
        let passkey = json!({ "credential": b64(&k.credential_id), "user": k.user_name, "rp": k.rp_id });
        passkeys.entry((k.account_id, k.vault_id, k.item_id)).or_default().push(passkey);
    }
    let (mut first, mut rest) = (vec![], vec![]);
    for s in all {
        let id = (s.account_id.clone(), s.vault_id.clone(), s.id.clone());
        let (mine, passkeys) = (here.contains(&id), passkeys.remove(&id).unwrap_or_default());
        let up = mine || !passkeys.is_empty();
        let row = json!({
            "account": s.account_id, "account_name": names.get(&s.account_id).cloned().unwrap_or_default(), "vault": s.vault_id, "id": s.id,
            "vault_name": s.vault_name, "kind": s.kind, "title": s.title, "username": s.subtitle, "favorite": s.favorite, "here": mine,
            "has_password": s.has_password, "has_totp": s.has_totp, "sign_in": s.sign_in, "writable": false,
            "brand": s.brand, "passkeys": passkeys,
        });
        if up { first.push(row) } else { rest.push(row) }
    }
    let mut size = 1024;
    let rows: Vec<Value> = first
        .into_iter()
        .chain(rest)
        .take_while(|r| {
            size += serde_json::to_vec(r).map_or(0, |b| b.len()) + 1;
            size < MAX_REPLY
        })
        .collect();
    json!({ "rows": rows, "several": several })
}

// ----- The prompts -----

/// The dialog's response; one nobody answers closes as its close response after `WAIT`, so other requests don't
/// wait forever. A lock closes it too (it closes every dialog).
async fn chosen(w: &adw::ApplicationWindow, d: &adw::AlertDialog) -> String {
    let (done, dw) = (Rc::new(Cell::new(false)), d.downgrade());
    let late = done.clone();
    glib::timeout_add_local_once(WAIT, move || {
        if let (false, Some(d)) = (late.get(), dw.upgrade()) {
            d.force_close();
        }
    });
    PROMPT.with(|p| p.replace(d.downgrade()));
    let r = d.clone().choose_future(Some(w)).await.to_string();
    done.set(true);
    r
}

async fn ask_pair(w: &adw::ApplicationWindow, name: &str, code: &str) -> bool {
    let name = &lookup(name);
    let d = adw::AlertDialog::new(Some(&tf("Pair {name} with Plaintext?", &[("name", name)])), Some(&tf("{name} shows a pairing code. Pair only if it's this one:", &[("name", name)])));
    let col = crate::ui::vbox(12);
    let c = gtk::Label::new(Some(code));
    c.add_css_class("title-1");
    c.add_css_class("monospace");
    col.append(&c);
    let more = gtk::Label::new(Some(&tf("Once paired, {name} can ask to use your vaults, and Plaintext asks you each time it unlocks. Remove it any time in Settings.", &[("name", name)])));
    more.set_wrap(true);
    more.add_css_class("dim-label");
    col.append(&more);
    d.set_extra_child(Some(&col));
    d.add_response("cancel", t("Don't pair"));
    d.add_response("pair", t("Pair"));
    d.set_response_appearance("pair", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    chosen(w, &d).await == "pair"
}

/// Allowed in the app's dialog, then with a finger (or the PIN or password typed instead) or the system's prompt when
/// those unlock the app. The person
/// chooses Allow first either way, so a finger on the reader never says yes to a prompt nobody saw.
async fn ask_allow(model: &Rc<Model>, w: &adw::ApplicationWindow, q: &Question<'_>, epoch: u64) -> Result<(), Fail> {
    let (finger, face) = {
        let s = model.settings.borrow();
        (!q.fresh && s.biometrics && model.fingerprint_ready(), !q.fresh && s.face_unlock && model.face_ready())
    };
    let face = face && !finger;
    let next = if finger { t("Plaintext asks for your fingerprint next.") } else if face { t("Your system asks who you are next.") } else { "" };
    let body = [q.detail, next].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n");
    let d = adw::AlertDialog::new(Some(q.message), (!body.is_empty()).then_some(body.as_str()));
    d.set_extra_child(q.extra);
    if q.browser {
        d.add_response(BROWSER, t("Use the browser or a security key"));
    }
    d.add_response("cancel", t("Don't allow"));
    d.add_response("allow", t("Allow"));
    d.set_response_appearance("allow", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    // A lock closes the dialog (and cancels the checks below): that's no refusal.
    let no = |text: &str| if !app_unlocked(model) || model.epoch() != epoch { locked_meanwhile() } else { fail("refused", text) };
    match chosen(w, &d).await.as_str() {
        "allow" => {}
        BROWSER => return Err(use_browser()),
        _ => return Err(no("Plaintext didn't allow it.")),
    }
    let r = if finger {
        confirm(model, w, t("Touch the fingerprint reader")).await
    } else if face {
        face_check(model, epoch).await
    } else {
        Ok(())
    };
    r.map_err(|text| no(&text))
}

/// `confirm`, once no other prompt is up: for Settings.
pub async fn owner(model: &Rc<Model>, w: &adw::ApplicationWindow, heading: &str) -> bool {
    let Ok(_turn) = turn().await else { return false };
    confirm(model, w, heading).await.is_ok()
}

/// Wrong passwords before the prompt closes.
const TRIES: u32 = 5;

/// A finger matched, or the PIN (without one, the password) was typed: the reader may be out of reach, as over a
/// remote desktop. Or why not. A lock closes it.
async fn confirm(model: &Rc<Model>, w: &adw::ApplicationWindow, heading: &str) -> Result<(), String> {
    use crate::fprint::{Outcome, Verify};
    use crate::ui;
    let d = adw::AlertDialog::new(Some(heading), None);
    d.add_response("cancel", t("Cancel"));
    d.set_close_response("cancel");
    let form = ui::vbox(10);
    let hint = ui::label("", &["muted"]);
    let row = adw::PasswordEntryRow::new();
    let go = ui::icon_button("go-next-symbolic", t("Continue"));
    row.add_suffix(&go);
    let list = ui::boxed_list();
    list.append(&row);
    let error = ui::note("error");
    form.append(&hint);
    form.append(&list);
    form.append(&error);
    d.set_extra_child(Some(&form));
    ui::focus_when_shown(&form, &row);

    let by_pin = Rc::new(Cell::new(model.core.pin_armed()));
    let name = {
        let (row, hint, by_pin) = (row.downgrade(), hint.downgrade(), by_pin.clone());
        move || {
            let (Some(row), Some(hint)) = (row.upgrade(), hint.upgrade()) else { return };
            let pin = by_pin.get();
            row.set_title(if pin { t("PIN") } else { t("Password") });
            row.set_input_purpose(if pin { gtk::InputPurpose::Pin } else { gtk::InputPurpose::Password });
            hint.set_text(if pin { t("Can't reach the reader? Type your PIN instead.") } else { t("Can't reach the reader? Type your password instead.") });
        }
    };
    name();

    let out: Rc<Cell<Option<bool>>> = Rc::default();
    let answer = {
        let (out, d) = (out.clone(), d.downgrade());
        Rc::new(move |yes: bool| {
            // The first one counts: a finger may match while the password is being checked.
            if let Some(d) = d.upgrade().filter(|_| out.get().is_none()) {
                out.set(Some(yes));
                d.force_close();
            }
        })
    };
    let submit = {
        let (m, row, go, error, answer, tries) = (model.clone(), row.downgrade(), go.downgrade(), error.downgrade(), answer.clone(), Rc::new(Cell::new(0)));
        Rc::new(move || {
            let (Some(row), Some(go), Some(error)) = (row.upgrade(), go.upgrade(), error.upgrade()) else { return };
            if row.text().is_empty() || !row.is_sensitive() {
                return;
            }
            let typed = zeroize::Zeroizing::new(row.text().to_string());
            row.set_text("");
            row.set_sensitive(false);
            ui::busy(&go, "");
            ui::set_note(&error, None);
            let (m, answer, tries, by_pin, name) = (m.clone(), answer.clone(), tries.clone(), by_pin.clone(), name.clone());
            glib::spawn_future_local(async move {
                let wrong = if by_pin.get() {
                    match m.check_pin(typed).await {
                        Ok(()) => return answer(true),
                        Err(0) => {
                            by_pin.set(false);
                            name();
                            t("Too many wrong PINs. Use your password.").to_string()
                        }
                        Err(left) => tf("That PIN didn’t match. {n} tries left.", &[("n", &left)]),
                    }
                } else {
                    match m.check_password(typed).await {
                        Ok(()) => return answer(true),
                        Err(PlaintextError::WrongPassword) => {
                            tries.set(tries.get() + 1);
                            if tries.get() >= TRIES {
                                return answer(false);
                            }
                            t("That password didn't match. Try again.").to_string()
                        }
                        Err(e) => crate::model::error_text(&e),
                    }
                };
                ui::unbusy(&go);
                row.set_sensitive(true);
                ui::set_note(&error, Some(&wrong));
                row.grab_focus();
            });
        })
    };
    let s = submit.clone();
    row.connect_entry_activated(move |_| s());
    go.connect_clicked(move |_| submit());

    let (d1, d2, m) = (d.downgrade(), d.downgrade(), model.clone());
    let v = Verify::start(
        move |t| {
            if let Some(d) = d1.upgrade() {
                d.set_body(t);
            }
        },
        move |r| match r {
            Outcome::Matched => answer(true),
            // The prompt stays, for the PIN or password. The reader may be gone: the next request then asks without it.
            Outcome::Failed(text) => {
                if let Some(d) = d2.upgrade() {
                    d.set_body(&crate::fprint::reason(&text));
                }
                glib::spawn_future_local(async move {
                    m.check_fingerprint().await;
                });
            }
            Outcome::Cancelled => {}
        },
    );
    chosen(w, &d).await;
    v.cancel();
    match out.get() {
        Some(true) => Ok(()),
        _ => Err("Plaintext didn't allow it.".into()),
    }
}

/// The system's prompt passed, or why not. Cancelled when nobody answers it in time, or when the app locks.
async fn face_check(model: &Rc<Model>, epoch: u64) -> Result<(), String> {
    use crate::fprint::Outcome;
    let out: Rc<RefCell<Option<Outcome>>> = Rc::default();
    let o = out.clone();
    let c = crate::face::Check::start(move |r| *o.borrow_mut() = Some(r));
    let until = Instant::now() + WAIT;
    while out.borrow().is_none() {
        if Instant::now() > until || !app_unlocked(model) || model.epoch() != epoch {
            c.cancel();
            return Err("Plaintext didn't allow it.".into());
        }
        glib::timeout_future(Duration::from_millis(250)).await;
    }
    let r = out.borrow_mut().take();
    match r {
        Some(Outcome::Matched) => Ok(()),
        Some(Outcome::Failed(_)) => {
            model.check_face().await;
            Err("Your system's prompt didn't confirm it's you, so Plaintext didn't allow it. Try again.".into())
        }
        _ => Err("Plaintext didn't allow it.".into()),
    }
}

// ----- The browsers' manifests -----

/// The host in this user's data folder, which stays put (the app's own may move with an update or, as an AppImage,
/// exist only while it runs), and its manifests in each browser's own folder for this user, pointing at it. Only for
/// browsers that have run here (their folder exists), and rewritten only when they'd change. Not inside Flatpak,
/// whose sandbox has its own runtime folder and can't reach the browsers' ones, nor a snap, whose home folder is its own.
fn install_manifests() {
    if std::env::var_os("FLATPAK_ID").is_some() || crate::store::in_snap() {
        return;
    }
    let dir = crate::store::data_dir().join("native");
    let host = dir.join("plaintext-native-host");
    // A build without one next to it (`cargo run`) keeps the copy an earlier start made.
    let bytes = std::env::current_exe().ok().and_then(|e| std::fs::read(e.parent()?.join("plaintext-native-host")).ok());
    if let Some(bytes) = bytes.filter(|b| std::fs::read(&host).ok().as_ref() != Some(b)) {
        // Through a new file: a browser may be running the old one, which can't be written to.
        let tmp = dir.join("plaintext-native-host.new");
        let copied = std::fs::create_dir_all(&dir).and_then(|_| {
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o755).open(&tmp)?;
            std::io::Write::write_all(&mut f, &bytes)?;
            std::fs::rename(&tmp, &host)
        });
        if let Err(e) = copied {
            eprintln!("plaintext: couldn't install the browsers' native-messaging host in {}: {e}", dir.display());
            return;
        }
    }
    if !host.is_file() {
        return;
    }
    // How the host starts this app when a browser asks for it while it isn't running.
    if let Some(me) = crate::autostart::me() {
        let file = dir.join("app");
        if std::fs::read_to_string(&file).ok().as_deref() != Some(&*format!("{me}\n")) {
            let _ = std::fs::write(&file, format!("{me}\n"));
        }
    }
    // A manifest's path is JSON text.
    let Some(host) = host.to_str() else { return };
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let config = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".config"));
    let description = "Plaintext for Linux";
    let chrome = json!({ "name": HOST, "description": description, "path": host, "type": "stdio", "allowed_origins": CHROME_ORIGINS });
    let firefox = json!({ "name": HOST, "description": description, "path": host, "type": "stdio", "allowed_extensions": [FIREFOX_ID] });
    let firefox_here = firefox_ran(&home, &config);
    let mut targets = vec![(home.join(".mozilla"), "native-messaging-hosts", &firefox)];
    for b in ["google-chrome", "google-chrome-beta", "google-chrome-unstable", "chromium", "BraveSoftware/Brave-Browser", "microsoft-edge", "vivaldi"] {
        targets.push((config.join(b), "NativeMessagingHosts", &chrome));
    }
    for (browser, sub, manifest) in targets {
        let used = if sub == "native-messaging-hosts" { firefox_here } else { browser.is_dir() };
        if !used {
            continue;
        }
        let file = browser.join(sub).join(format!("{HOST}.json"));
        let text = serde_json::to_string_pretty(manifest).unwrap_or_default() + "\n";
        if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
            let _ = std::fs::create_dir_all(browser.join(sub)).and_then(|_| std::fs::write(&file, text));
        }
    }
}

/// Whether Firefox, or a browser made from it, has run here. Each keeps profiles in a folder of its own (Firefox 147 and
/// later may in ~/.config/mozilla), but reads hosts from ~/.mozilla, which Zen for one never makes.
fn firefox_ran(home: &std::path::Path, config: &std::path::Path) -> bool {
    ["mozilla", "zen", "librewolf", "waterfox", "floorp"].iter().any(|b| home.join(format!(".{b}")).is_dir() || config.join(b).is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zen_alone_gets_the_host_too() {
        let home = std::env::temp_dir().join(format!("plaintext-zen-{}", std::process::id()));
        let config = home.join(".config");
        std::fs::create_dir_all(&config).unwrap();
        assert!(!firefox_ran(&home, &config), "no browser made from Firefox");
        std::fs::create_dir(home.join(".zen")).unwrap();
        assert!(firefox_ran(&home, &config));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn an_allow_list_with_an_unreadable_id_is_refused() {
        assert_eq!(ids(&json!(["AQID", "BAUG"])).ok(), Some(vec![vec![1, 2, 3], vec![4, 5, 6]]));
        assert_eq!(ids(&Value::Null).ok(), Some(vec![]));
        assert_eq!(ids(&json!([])).ok(), Some(vec![]));
        // Dropped, it would leave an empty list, which offers every passkey for the site.
        assert!(ids(&json!(["!!!"])).is_err());
        assert!(ids(&json!(["AQID", 5])).is_err());
        assert!(ids(&json!("AQID")).is_err());
    }

    #[test]
    fn a_frame_in_another_sites_page() {
        let msg = |top: Value| json!({ "page": "https://login.a.com/x", "top": top, "challenge": "aGk" });
        let q = request(&msg(json!("https://b.com/pay")), &json!("a.com")).ok().unwrap();
        assert_eq!(String::from_utf8(q.client_data("webauthn.get")).unwrap(), r#"{"type":"webauthn.get","challenge":"aGk","origin":"https://login.a.com","crossOrigin":true,"topOrigin":"https://b.com"}"#);
        assert!(q.detail("Chrome asks.".into()).contains("login.a.com") && q.detail("Chrome asks.".into()).contains("b.com"));
        let q = request(&msg(Value::Null), &json!("a.com")).ok().unwrap();
        assert!(String::from_utf8(q.client_data("webauthn.get")).unwrap().ends_with(r#""crossOrigin":false}"#));
        assert_eq!(q.detail("Chrome asks.".into()), "Chrome asks.");
        // The page around it can't be told, or is one that could ask for no passkey: refused.
        for top in [json!(""), json!(1), json!("http://b.com/")] {
            assert!(request(&msg(top), &json!("a.com")).is_err());
        }
    }

    #[test]
    fn a_pick_counts_only_where_it_still_is() {
        let key = |item: &str, id: u8| PasskeyInfo { account_id: "a".into(), vault_id: "v".into(), item_id: item.into(), title: "GitHub".into(), rp_id: "github.com".into(), user_name: "me".into(), credential_id: vec![id; 3], user_handle: vec![] };
        let pick = |item: &str, id: u8| json!({ "account": "a", "vault": "v", "id": item, "credential": b64(&[id; 3]) });
        let mut found = vec![key("i", 1), key("i", 2), key("j", 2)];
        assert!(picked(&mut found, &pick("i", 2)));
        assert_eq!(found, vec![key("i", 2)]);
        // In a frame of another site's page it's asked about, and still alone.
        for (seen, framed) in [(true, false), (true, true), (false, false)] {
            let mut found = vec![key("i", 1), key("j", 2)];
            let mut pick = pick("j", 2);
            pick["seen"] = json!(seen);
            assert_eq!(unasked(&mut found, &pick, framed), seen && !framed);
            assert_eq!(found, vec![key("j", 2)]);
        }
        // Gone, not the site's, or none at all: as without one.
        for pick in [pick("i", 3), pick("k", 1), json!({ "id": "i" }), json!({}), Value::Null] {
            let mut found = vec![key("i", 1), key("j", 2)];
            assert!(!picked(&mut found, &pick), "{pick}");
            assert_eq!(found.len(), 2);
        }
    }

    #[test]
    fn a_page_passkey_is_never_cut_off_the_list() {
        let item = |id: &str, title: String| ItemSummary {
            account_id: "a".into(), vault_id: "v".into(), vault_name: "Personal".into(), id: id.into(), kind: "login".into(), icon: String::new(), title, subtitle: String::new(), favorite: false, archived: false,
            trashed: 0, has_username: false, has_password: false, has_totp: false, tags: vec![], updated: 0, brand: String::new(), icon_host: String::new(), placed: false, sign_in: String::new(),
        };
        // More than fits, and the one with the passkey, which isn't a login for the page, last.
        let mut all: Vec<_> = (0..200).map(|i| item(&format!("i{i}"), "x".repeat(10_000))).collect();
        all.push(item("key", "GitHub".into()));
        let key = PasskeyInfo { account_id: "a".into(), vault_id: "v".into(), item_id: "key".into(), title: "GitHub".into(), rp_id: "github.com".into(), user_name: "me".into(), credential_id: vec![1, 2, 3], user_handle: vec![] };
        let l = list(&HashMap::new(), all.clone(), vec![all[7].clone()], vec![key], false);
        let rows = l["rows"].as_array().unwrap();
        assert!(rows.len() > 2 && rows.len() < 201);
        assert_eq!((&rows[0]["id"], &rows[0]["here"], &rows[0]["passkeys"]), (&json!("i7"), &json!(true), &json!([])));
        assert_eq!((&rows[1]["id"], &rows[1]["here"], &rows[1]["passkeys"]), (&json!("key"), &json!(false), &json!([{ "credential": "AQID", "user": "me", "rp": "github.com" }])));
    }

    #[test]
    fn choosing_the_browser_is_no_refusal() {
        assert_eq!(not_allowed(use_browser()).0, BROWSER);
        assert_eq!(not_allowed(unpaired()).0, "unpaired");
        assert_eq!(not_allowed(none_here()).0, "not_allowed");
    }

    #[test]
    fn frames_fit_the_browser() {
        let f = frame(&json!({ "ok": true }));
        assert_eq!(u32::from_ne_bytes(f[..4].try_into().unwrap()) as usize, f.len() - 4);
        assert_eq!(&f[4..], br#"{"ok":true}"#);
        // Too big for one message: an error the popup can show instead.
        let f = frame(&json!({ "ok": "x".repeat(MAX_REPLY) }));
        assert!(f.len() < MAX_REPLY);
        assert_eq!(serde_json::from_slice::<Value>(&f[4..]).unwrap()["error"]["name"], "refused");
    }

    #[test]
    fn the_popup_recipe_stays_within_the_generator() {
        assert_eq!(recipe(&json!({ "type": "random", "length": 30, "digits": false, "symbols": true })), Recipe::Random { length: 30, digits: false, symbols: true });
        assert_eq!(recipe(&json!({ "length": 500 })), Recipe::Random { length: 64, digits: true, symbols: true });
        assert_eq!(
            recipe(&json!({ "type": "memorable", "words": 6, "separator": ".", "capitalize": true, "number": true })),
            Recipe::Memorable { words: 6, separator: ".".into(), capitalize: true, number: true }
        );
        assert_eq!(recipe(&json!({ "type": "username", "length": 9 })), Recipe::Username);
        // Only the separators the generator offers, and its word counts.
        assert_eq!(recipe(&json!({ "type": "memorable", "words": 99, "separator": "<script>" })), Recipe::Memorable { words: 10, separator: "-".into(), capitalize: false, number: false });
    }

    #[test]
    fn pairing() {
        // The same code the CLI, the extension and the Windows app show for it.
        assert_eq!(code("ab", "cd"), "9560 4847");
        let (id, secret) = ("a".repeat(32), "b".repeat(64));
        let list = vec![Paired { id: id.clone(), name: "Chrome".into(), hash: hash(&secret), added: 0, cli: false }];
        assert!(!list[0].hash.contains(&secret), "the secret itself isn't kept");
        assert_eq!(find(&list, &id, &secret).map(|p| p.name), Some("Chrome".into()));
        assert!(find(&list, &id, &"c".repeat(64)).is_none(), "a wrong secret gets nothing");
        assert!(find(&list, &"1".repeat(32), &secret).is_none(), "nor another id");
        assert!(find(&list, &id, "b").is_none(), "nor a malformed secret");
        assert_eq!(clean_name("Chrome\n", false), "Chrome");
        assert_eq!(clean_name("Chrome", true), "Plaintext CLI", "a CLI pairing can't name itself after a browser");
        assert_eq!(clean_name(" \u{7} ", false), "A program on this computer");
        // Cut by characters, never inside one.
        assert_eq!(clean_name(&"é".repeat(50), false), "é".repeat(40));
        // Nor can it turn the heading around it backwards.
        assert_eq!(clean_name("\u{202e}emorhC", false), "emorhC");
    }
}

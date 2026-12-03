//! The other programs on this computer that use the app's vaults (DESIGN "Unlocking through the desktop app"): the
//! browser extension through `plaintext-native-host` (the shared `host/` crate), which Chrome, Chromium-family browsers
//! and Firefox start through native messaging, and the CLI. Both reach the app over a socket in this user's private
//! runtime folder, and only this user's processes may talk to it.
//!
//! Each program pairs once, both sides showing the same code, and every message then carries its pairing secret; an
//! unpaired program gets nothing but a pairing prompt. A paired browser unlocks after the person allows it (with a
//! finger or the system's prompt when those are set up) and stays unlocked until the app locks; it only asks the
//! questions Safari's handler answers on the Mac (status, list, fill, item, totp, generate), with the same shapes, so
//! no key or token reaches the browser. The CLI only asks for the app's session of one account, with a prompt every
//! time. A port of windows/Core/Clients.cs.

use crate::model::{Model, Screen, account_label};
use crate::store::Paired;
use adw::prelude::*;
use gtk::{gio, glib};
use plaintext_ffi::{ItemSummary, PlaintextError, Recipe};
use plaintext_host::{HOST, MAX_ASK, MAX_REPLY};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The extension's ids: Chrome's comes from the `key` extension/package.py pins, Firefox's is its gecko id.
const CHROME_ORIGIN: &str = "chrome-extension://oiedliedmgidafknmdphlncdppjdiapb/";
const FIREFOX_ID: &str = "plaintext@getplaintext.org";
/// How long a question waits for the person to unlock the app or answer a prompt.
const WAIT: Duration = Duration::from_secs(120);
/// Connections open at once; more are closed unread.
const MAX_CONNECTIONS: u32 = 32;
/// A connection that sends nothing for this long is closed.
const IDLE: Duration = Duration::from_secs(300);

thread_local! {
    /// Pairing id → the lock epoch it was unlocked in: any lock since locks it again.
    static UNLOCKED: RefCell<HashMap<String, u64>> = RefCell::default();
    /// One prompt at a time: a second dialog would hide the first, and the reader takes one check.
    static ASKING: Cell<bool> = const { Cell::new(false) };
    static CONNECTIONS: Cell<u32> = const { Cell::new(0) };
}

pub fn socket_path() -> std::path::PathBuf {
    crate::store::runtime_dir().join("native.sock")
}

/// Answer the host and the CLI for as long as the app runs.
pub fn serve(model: &Rc<Model>, window: &adw::ApplicationWindow) {
    let path = socket_path();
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
struct Fail(&'static str, String);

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
        Fail(name, crate::model::error_text(&e))
    }
}

/// The 8 digits both sides show while pairing: the first 32 bits of the secret's SHA-256, as cli/src/app.rs makes them.
pub fn code(secret: &str) -> String {
    let h = Sha256::digest(secret.as_bytes());
    let n = u32::from_be_bytes(h[..4].try_into().expect("4 bytes")) % 100_000_000;
    format!("{:04} {:04}", n / 10_000, n % 10_000)
}

fn hash(secret: &str) -> String {
    Sha256::digest(secret.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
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
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    match name.trim() {
        "" => "A program on this computer".into(),
        n => n.chars().take(40).collect(),
    }
}

/// Settings' Remove: the program gets nothing from now on, and pairs again to come back.
pub fn remove(model: &Model, id: &str) {
    UNLOCKED.with(|u| u.borrow_mut().remove(id));
    model.settings.borrow_mut().paired.retain(|p| p.id != id);
    model.save_settings();
    model.redraw();
}

/// Unlocked, and not closing: closing waits, hidden and not yet locked, for the server (`main.rs`).
fn app_unlocked(model: &Model) -> bool {
    !model.locked.get() && !model.closing.get() && model.screen() == Screen::Main
}

fn open(model: &Model, p: &Paired) -> bool {
    app_unlocked(model) && UNLOCKED.with(|u| u.borrow().get(&p.id) == Some(&model.epoch()))
}

/// Still paired as it was when it asked: not removed, nor paired again under its id, while it waited.
fn still(model: &Model, p: &Paired) -> Result<(), Fail> {
    if model.settings.borrow().paired.contains(p) { Ok(()) } else { Err(unpaired()) }
}

async fn ask(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>, msg: &Value) -> Result<Value, Fail> {
    let str = |k: &str| msg[k].as_str().unwrap_or_default().to_string();
    let (id, secret) = (msg["client"]["id"].as_str().unwrap_or_default(), msg["client"]["secret"].as_str().unwrap_or_default());
    let action = str("action");
    if action == "pair" {
        return pair(model, window, &str("name"), id, secret, str("kind") == "cli").await;
    }
    // Nothing, not even which accounts are here, for a program that isn't paired.
    let p = find(&model.settings.borrow().paired, id, secret).ok_or_else(unpaired)?;
    match action.as_str() {
        "status" => return Ok(status(model, &p)),
        // A browser's secret sits in its profile: it never gets a session, and the CLI never reads items.
        "unlock" if !p.cli => return unlock(model, window, &p).await,
        // This program only: the app stays as it is.
        "lock" => {
            UNLOCKED.with(|u| u.borrow_mut().remove(&p.id));
            return Ok(json!(true));
        }
        "unpair" => {
            remove(model, &p.id);
            return Ok(json!(true));
        }
        "session" if p.cli => return session(model, window, &p, &str("server"), &str("username")).await,
        "generate" => {
            let r = &msg["recipe"];
            let length = r["length"].as_u64().unwrap_or(20).clamp(8, 64) as u32;
            let pw = plaintext_ffi::generate_password(Recipe::Random { length, digits: r["digits"].as_bool().unwrap_or(true), symbols: r["symbols"].as_bool().unwrap_or(true) });
            let bits = plaintext_ffi::password_strength(pw.clone()).bits;
            return Ok(json!({ "password": pw, "bits": bits }));
        }
        "totp" => return Ok(plaintext_ffi::totp_code(str("spec")).map_or(Value::Null, |t| json!([t.code, t.remaining]))),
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
            let (all, here) = model.call(move |c| (c.items(None, None, query, false), page.map(|p| c.logins_for(p)).unwrap_or_default())).await;
            list(model, all, here)
        }
        "item" => {
            let d = model.call(move |c| c.item(key, vault, item)).await?;
            let sections: Vec<Value> = d
                .sections
                .iter()
                .map(|s| json!({ "title": s.title, "fields": s.fields.iter().map(|f| json!({ "label": f.label, "value": f.value, "type": f.kind })).collect::<Vec<_>>() }))
                .collect();
            json!({ "title": d.title, "kind": d.kind, "username": d.username, "password": d.password, "totp": d.totp, "urls": d.urls, "notes": d.notes, "sections": sections })
        }
        "fill" => {
            let page = str("page");
            let f = model.call(move |c| c.fill_login(key, vault, item, page)).await?;
            json!({ "username": f.username, "password": f.password })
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

async fn pair(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>, name: &str, id: &str, secret: &str, cli: bool) -> Result<Value, Fail> {
    if !hex_of(id, 16) || !hex_of(secret, 32) {
        return Err(fail("refused", "That pairing request is malformed."));
    }
    let name = clean_name(name, cli);
    let turn = turn().await?;
    let epoch = model.epoch();
    if !ask_pair(&shown(window)?, &name, &code(secret)).await {
        // A lock closes every dialog.
        return Err(if model.epoch() != epoch { locked_meanwhile() } else { fail("refused", "Plaintext didn't pair with it.") });
    }
    drop(turn);
    // A new pairing under an old id starts locked: whoever holds it now hasn't unlocked yet.
    UNLOCKED.with(|u| u.borrow_mut().remove(id));
    let added = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    {
        let mut s = model.settings.borrow_mut();
        s.paired.retain(|p| p.id != id);
        s.paired.push(Paired { id: id.into(), name, hash: hash(secret), added, cli });
    }
    model.save_settings();
    model.redraw();
    Ok(json!(true))
}

fn status(model: &Rc<Model>, p: &Paired) -> Value {
    let open = open(model, p);
    let accounts: Vec<Value> = model
        .known()
        .iter()
        .map(|k| json!({ "key": k.id, "server": k.server, "username": k.username, "unlocked": open && model.account(&k.id).is_some() }))
        .collect();
    json!({ "native": true, "accounts": accounts, "unlock": "Unlock with Plaintext" })
}

/// The window, brought to the front. Hidden, the app is quitting (`main.rs`), and showing it again would cancel that.
fn shown(window: &glib::WeakRef<adw::ApplicationWindow>) -> Result<adw::ApplicationWindow, Fail> {
    let w = window.upgrade().filter(|w| w.is_visible()).ok_or_else(|| fail("no_app", "Plaintext is closing. Open it again, then try again."))?;
    w.present();
    Ok(w)
}

/// The app unlocked, after bringing up the window if it's locked; the epoch it's unlocked in.
async fn unlocked(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>) -> Result<u64, Fail> {
    if !app_unlocked(model) {
        shown(window)?;
    }
    let until = Instant::now() + WAIT;
    while !app_unlocked(model) && Instant::now() < until && !model.closing.get() {
        glib::timeout_future(Duration::from_millis(250)).await;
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

/// Ask the person, unless `done` already holds once it's this question's turn; then check the app hasn't locked meanwhile.
async fn allowed(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>, message: &str, epoch: u64, done: impl Fn() -> bool) -> Result<(), Fail> {
    let turn = turn().await?;
    if !app_unlocked(model) || model.epoch() != epoch {
        return Err(locked_meanwhile());
    }
    if !done() {
        ask_allow(model, &shown(window)?, message, epoch).await?;
    }
    drop(turn);
    if !app_unlocked(model) || model.epoch() != epoch {
        return Err(locked_meanwhile());
    }
    Ok(())
}

async fn unlock(model: &Rc<Model>, window: &glib::WeakRef<adw::ApplicationWindow>, p: &Paired) -> Result<Value, Fail> {
    if !open(model, p) {
        let epoch = unlocked(model, window).await?;
        // Asked only if another of its questions didn't unlock it meanwhile.
        allowed(model, window, &format!("Let {} fill from your Plaintext vaults until Plaintext locks?", p.name), epoch, || open(model, p)).await?;
        still(model, p)?;
        UNLOCKED.with(|u| u.borrow_mut().insert(p.id.clone(), epoch));
    }
    Ok(model.accounts.borrow().iter().map(|a| json!({ "key": a.id, "ok": true })).collect())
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
    let epoch = unlocked(model, window).await?;
    let Some(k) = matching().filter(|k| model.account(&k.id).is_some()) else {
        return Err(fail("locked", format!("{username} on {host} is locked in Plaintext. Unlock it there, then try again.")));
    };
    allowed(model, window, &format!("Let {} unlock {}? It stays unlocked there for 12 hours.", p.name, k.name()), epoch, || false).await?;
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

/// The page's logins first, then everything matching the search, as many as fit in one message.
fn list(model: &Rc<Model>, all: Vec<ItemSummary>, here: Vec<ItemSummary>) -> Value {
    let names: HashMap<String, String> = model.known().into_iter().map(|k| (k.id.clone(), account_label(&k.server, &k.username))).collect();
    let here: std::collections::HashSet<(String, String, String)> = here.into_iter().map(|s| (s.account_id, s.vault_id, s.id)).collect();
    let (mut first, mut rest) = (vec![], vec![]);
    for s in all {
        let mine = here.contains(&(s.account_id.clone(), s.vault_id.clone(), s.id.clone()));
        let row = json!({
            "account": s.account_id, "account_name": names.get(&s.account_id).cloned().unwrap_or_default(), "vault": s.vault_id, "id": s.id,
            "vault_name": s.vault_name, "kind": s.kind, "title": s.title, "username": s.subtitle, "favorite": s.favorite, "here": mine,
            "has_password": s.has_password, "has_totp": s.has_totp, "writable": false,
        });
        if mine { first.push(row) } else { rest.push(row) }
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
    json!({ "rows": rows, "several": model.accounts.borrow().len() > 1 })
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
    let r = d.clone().choose_future(Some(w)).await.to_string();
    done.set(true);
    r
}

async fn ask_pair(w: &adw::ApplicationWindow, name: &str, code: &str) -> bool {
    let d = adw::AlertDialog::new(Some(&format!("Pair {name} with Plaintext?")), Some(&format!("{name} shows a pairing code. Pair only if it's this one:")));
    let col = crate::ui::vbox(12);
    let c = gtk::Label::new(Some(code));
    c.add_css_class("title-1");
    c.add_css_class("monospace");
    col.append(&c);
    let more = gtk::Label::new(Some(&format!("Once paired, {name} can ask to use your vaults, and Plaintext asks you each time it unlocks. Remove it any time in Settings.")));
    more.set_wrap(true);
    more.add_css_class("dim-label");
    col.append(&more);
    d.set_extra_child(Some(&col));
    d.add_response("cancel", "Don't pair");
    d.add_response("pair", "Pair");
    d.set_response_appearance("pair", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    chosen(w, &d).await == "pair"
}

/// Allowed in the app's dialog, then with a finger or the system's prompt when those unlock the app. The person
/// chooses Allow first either way, so a finger on the reader never says yes to a prompt nobody saw.
async fn ask_allow(model: &Rc<Model>, w: &adw::ApplicationWindow, message: &str, epoch: u64) -> Result<(), Fail> {
    let (finger, face) = {
        let s = model.settings.borrow();
        (s.biometrics && model.fingerprint_ready(), s.face_unlock && model.face_ready())
    };
    let face = face && !finger;
    let next = if finger { Some("Plaintext asks for your fingerprint next.") } else if face { Some("Your system asks who you are next.") } else { None };
    let d = adw::AlertDialog::new(Some(message), next);
    d.add_response("cancel", "Don't allow");
    d.add_response("allow", "Allow");
    d.set_response_appearance("allow", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    // A lock closes the dialog (and cancels the checks below): that's no refusal.
    let no = |text: &str| if !app_unlocked(model) || model.epoch() != epoch { locked_meanwhile() } else { fail("refused", text) };
    if chosen(w, &d).await != "allow" {
        return Err(no("Plaintext didn't allow it."));
    }
    let r = if finger {
        fingerprint(model, w).await
    } else if face {
        face_check(model, epoch).await
    } else {
        Ok(())
    };
    r.map_err(|text| no(&text))
}

/// The finger matched, or why not.
async fn fingerprint(model: &Rc<Model>, w: &adw::ApplicationWindow) -> Result<(), String> {
    use crate::fprint::{Outcome, Verify};
    let d = adw::AlertDialog::new(Some("Touch the fingerprint reader"), None);
    d.add_response("cancel", "Cancel");
    d.set_close_response("cancel");
    let out: Rc<RefCell<Option<Outcome>>> = Rc::default();
    let (d1, d2, o) = (d.downgrade(), d.downgrade(), out.clone());
    let v = Verify::start(
        move |t| {
            if let Some(d) = d1.upgrade() {
                d.set_body(t);
            }
        },
        move |r| {
            *o.borrow_mut() = Some(r);
            if let Some(d) = d2.upgrade() {
                d.force_close();
            }
        },
    );
    chosen(w, &d).await;
    v.cancel();
    let r = out.borrow_mut().take();
    match r {
        Some(Outcome::Matched) => Ok(()),
        Some(Outcome::Failed(_)) => {
            // The reader may be gone: the next request then asks without it.
            model.check_fingerprint().await;
            Err("The fingerprint check didn't pass, so Plaintext didn't allow it. Try again.".into())
        }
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
/// whose sandbox has its own runtime folder and can't reach the browsers' ones.
fn install_manifests() {
    if std::env::var_os("FLATPAK_ID").is_some() {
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
    // A manifest's path is JSON text.
    let Some(host) = host.to_str() else { return };
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let config = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".config"));
    let description = "Plaintext for Linux";
    let chrome = json!({ "name": HOST, "description": description, "path": host, "type": "stdio", "allowed_origins": [CHROME_ORIGIN] });
    let firefox = json!({ "name": HOST, "description": description, "path": host, "type": "stdio", "allowed_extensions": [FIREFOX_ID] });
    // Firefox 147 and later may keep profiles in ~/.config/mozilla, but still read hosts from ~/.mozilla.
    let firefox_here = home.join(".mozilla").is_dir() || config.join("mozilla").is_dir();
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn pairing() {
        // The same code the CLI, the extension and the Windows app show for it.
        assert_eq!(code("ab"), "2039 5772");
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
    }
}

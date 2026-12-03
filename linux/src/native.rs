//! The browser extension's way into the vaults: `plaintext-native-host` (src/host.rs), which Chrome, Chromium-family
//! browsers and Firefox start through native messaging, hands each message to this socket, and the app answers the
//! questions Safari's handler answers on the Mac (status, list, fill, item, totp, generate, lock), with the same
//! shapes. Nothing that reads a vault is answered unless the app is unlocked; unlocking happens in the window. The
//! socket lives in this user's private runtime folder, and only this user's processes may talk to it. Switched off
//! for now (`ENABLED`).

use crate::model::{Model, Screen, account_label};
use adw::prelude::*;
use gtk::{gio, glib};
use plaintext_ffi::{PlaintextError, Recipe};
use serde_json::{Value, json};
use std::rc::Rc;

/// What both sides call the host: its manifests' file name and `name`.
pub const HOST: &str = "com.borodutch.plaintext";
/// The extension's ids: Chrome's comes from the `key` extension/package.py pins, Firefox's is its gecko id.
const CHROME_ORIGIN: &str = "chrome-extension://oiedliedmgidafknmdphlncdppjdiapb/";
const FIREFOX_ID: &str = "plaintext@getplaintext.org";
/// Browsers take at most 1 MB from a host in one message.
pub const MAX_REPLY: usize = 1024 * 1024;
/// Questions are small; anything bigger is refused unread.
const MAX_ASK: usize = 64 * 1024;
/// Off until the extension pairs with the app (#1315): until then any program running as this user could read
/// every item through the socket while the app is unlocked, and the extension doesn't ask it yet.
const ENABLED: bool = false;

pub fn socket_path() -> std::path::PathBuf {
    crate::store::runtime_dir().join("native.sock")
}

/// Answer the host for as long as the app runs.
pub fn serve(model: &Rc<Model>, window: &adw::ApplicationWindow) {
    if !ENABLED {
        return;
    }
    install_manifests();
    let path = socket_path();
    // Left by an app that was killed; a running one would have kept the window (GTK starts one app per user).
    let _ = std::fs::remove_file(&path);
    let service = gio::SocketService::new();
    let addr = gio::UnixSocketAddress::new(&path);
    if service.add_address(&addr, gio::SocketType::Stream, gio::SocketProtocol::Default, None::<&glib::Object>).is_err() {
        return;
    }
    let _ = std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600));
    let (m, w) = (Rc::downgrade(model), window.downgrade());
    service.connect_incoming(move |_, conn, _| {
        // Another user can't reach the folder (0700); checked anyway, as root could hand out the socket.
        // SAFETY: getuid has no preconditions and can't fail.
        let me = unsafe { libc::getuid() };
        let mine = conn.socket().credentials().ok().and_then(|c| c.unix_user().ok()) == Some(me);
        if let (true, Some(m), Some(w)) = (mine, m.upgrade(), w.upgrade()) {
            glib::spawn_future_local(talk(conn.clone(), m, w));
        }
        true
    });
    service.start();
    // Kept for the app's lifetime.
    std::mem::forget(service);
}

/// One host process: questions and answers in native messaging's framing (a native-endian u32 length, then JSON).
async fn talk(conn: gio::SocketConnection, model: Rc<Model>, window: adw::ApplicationWindow) {
    let (input, output) = (conn.input_stream(), conn.output_stream());
    let window = window.downgrade();
    loop {
        let Ok((len, n, _)) = input.read_all_future(vec![0u8; 4], glib::Priority::DEFAULT).await else { return };
        let len = u32::from_ne_bytes(len[..4].try_into().expect("4 bytes")) as usize;
        if n < 4 || len > MAX_ASK {
            return;
        }
        let Ok((msg, n, _)) = input.read_all_future(vec![0u8; len], glib::Priority::DEFAULT).await else { return };
        if n < len {
            return;
        }
        let msg: Value = serde_json::from_slice(&msg).unwrap_or_default();
        let reply = match answer(&model, &msg) {
            Ok(v) => json!({ "ok": v }),
            Err(Ask::Unlock) => {
                // The window is hidden only while quitting (`main.rs`); showing it again would cancel the quit.
                if let Some(w) = window.upgrade().filter(|w| w.is_visible()) {
                    w.present();
                }
                error("locked", "Unlock Plaintext in its window, then try again.")
            }
            Err(Ask::Fail(name, text)) => error(name, &text),
        };
        if output.write_all_future(frame(&reply), glib::Priority::DEFAULT).await.is_err() {
            return;
        }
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

enum Ask {
    /// Locked: the window comes to the front to unlock.
    Unlock,
    Fail(&'static str, String),
}

impl From<PlaintextError> for Ask {
    fn from(e: PlaintextError) -> Ask {
        let name = match e {
            PlaintextError::Locked => "locked",
            PlaintextError::Network { .. } => "network",
            PlaintextError::SignedOut => "signed_out",
            PlaintextError::NotFound { .. } => "not_found",
            _ => "refused",
        };
        Ask::Fail(name, crate::model::error_text(&e))
    }
}

fn answer(model: &Rc<Model>, msg: &Value) -> Result<Value, Ask> {
    let str = |k: &str| msg[k].as_str().unwrap_or_default().to_string();
    // Closing waits, hidden and not yet locked, for the server (`main.rs`): nothing is answered meanwhile.
    let unlocked = !model.locked.get() && !model.closing.get() && model.screen() == Screen::Main;
    match str("action").as_str() {
        "status" => return Ok(status(model, unlocked)),
        "unlock" if !unlocked => return Err(Ask::Unlock),
        "unlock" => {
            return Ok(model.accounts.borrow().iter().map(|a| json!({ "key": a.id, "ok": true })).collect());
        }
        "lock" => {
            model.lock();
            return Ok(json!(true));
        }
        "generate" => {
            let r = &msg["recipe"];
            let length = r["length"].as_u64().unwrap_or(20).clamp(8, 64) as u32;
            let pw = plaintext_ffi::generate_password(Recipe::Random { length, digits: r["digits"].as_bool().unwrap_or(true), symbols: r["symbols"].as_bool().unwrap_or(true) });
            let bits = plaintext_ffi::password_strength(pw.clone()).bits;
            return Ok(json!({ "password": pw, "bits": bits }));
        }
        "totp" => return Ok(plaintext_ffi::totp_code(str("spec")).map_or(Value::Null, |t| json!([t.code, t.remaining]))),
        // The browser copies, and clears what it copied after this time (another app's clipboard isn't the app's to clear).
        "copied" => return Ok(json!({ "count": 0, "seconds": model.settings.borrow().clipboard_seconds.max(30) })),
        "clearClipboard" => return Ok(json!(false)),
        _ => {}
    }
    // Everything below reads the vaults. None of it counts as activity: any program running as this user could
    // otherwise keep the app from locking itself.
    if !unlocked {
        return Err(Ask::Fail("locked", "Unlock Plaintext first.".into()));
    }
    let core = &model.core;
    match str("action").as_str() {
        "list" => Ok(list(model, msg["page"].as_str(), &str("query"))),
        "item" => {
            let d = core.item(str("key"), str("vault"), str("id"))?;
            let sections: Vec<Value> = d
                .sections
                .iter()
                .map(|s| json!({ "title": s.title, "fields": s.fields.iter().map(|f| json!({ "label": f.label, "value": f.value, "type": f.kind })).collect::<Vec<_>>() }))
                .collect();
            Ok(json!({ "title": d.title, "kind": d.kind, "username": d.username, "password": d.password, "totp": d.totp, "urls": d.urls, "notes": d.notes, "sections": sections }))
        }
        "fill" => {
            let f = core.fill_login(str("key"), str("vault"), str("id"), str("page"))?;
            Ok(json!({ "username": f.username, "password": f.password }))
        }
        _ => Err(Ask::Fail("refused", "Do this in the Plaintext app.".into())),
    }
}

fn status(model: &Rc<Model>, unlocked: bool) -> Value {
    let accounts: Vec<Value> = model
        .known()
        .iter()
        .map(|k| json!({ "key": k.id, "server": k.server, "username": k.username, "unlocked": unlocked && model.account(&k.id).is_some() }))
        .collect();
    json!({ "native": true, "accounts": accounts, "unlock": "Unlock in Plaintext" })
}

/// The page's logins first, then everything matching the search, as many as fit in one message.
fn list(model: &Rc<Model>, page: Option<&str>, query: &str) -> Value {
    let core = &model.core;
    let names: std::collections::HashMap<String, String> = model.known().into_iter().map(|k| (k.id.clone(), account_label(&k.server, &k.username))).collect();
    let here: std::collections::HashSet<(String, String, String)> =
        page.map(|p| core.logins_for(p.to_string())).unwrap_or_default().into_iter().map(|s| (s.account_id, s.vault_id, s.id)).collect();
    let (mut first, mut rest) = (vec![], vec![]);
    for s in core.items(None, None, query.to_string(), false) {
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

/// The host's manifests in each browser's own folder for this user, pointing at the host next to this program. Only
/// for browsers that have run here (their folder exists), and rewritten only when they'd change (the app moved).
fn install_manifests() {
    let Some(host) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("plaintext-native-host"))).filter(|h| h.is_file()) else { return };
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
}

//! Unlocking through the Plaintext desktop app on this computer (DESIGN "Unlocking through the desktop app"). The CLI
//! pairs with the app once (`plaintext pair`: both show the same code), and after that `plaintext unlock` asks the app
//! for its session of the account, which the app hands over once Windows Hello, a fingerprint or the app's own prompt says yes.
//! The CLI keeps it as it keeps its own (12 hours, this terminal) but never ends it: it's the app's.

use crate::state::{Config, Res, S, home};
use plaintext_client::plaintext_core::Account;
use plaintext_client::plaintext_core::crypto::{random, sha256};
use plaintext_client::Session;
use plaintext_host::App;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zeroize::Zeroizing;

/// What the app shows this CLI as.
const NAME: &str = "Plaintext CLI";

#[derive(Serialize, Deserialize)]
struct Pairing {
    id: String,
    secret: String,
}

fn entry() -> Res<crate::state::Store> {
    if std::env::var("PLAINTEXT_KEYCHAIN").is_ok_and(|v| v == "file") {
        return Ok(crate::state::Store::File(home().join("secrets").join("desktop app pairing")));
    }
    Ok(crate::state::Store::Os(keyring::Entry::new("plaintext", "desktop app pairing")?))
}

fn pairing() -> Option<Pairing> {
    serde_json::from_str(&Zeroizing::new(entry().ok()?.find().ok()??)).ok()
}

/// The code both sides show while pairing: the first 32 bits of the hash of the secret and the app's nonce, as 8
/// digits. The nonce comes only once the secret is sent, so another program can't make up a secret with the same code.
pub fn code(secret: &str, nonce: &str) -> String {
    let h = sha256(format!("{secret}{nonce}").as_bytes());
    let n = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) % 100_000_000;
    format!("{:04} {:04}", n / 10_000, n % 10_000)
}

/// Ask the app; its error as the error.
fn ask(app: &mut App, msg: &Value) -> Res<Value> {
    let reply = app.ask(&serde_json::to_vec(msg)?).ok_or("the Plaintext app stopped answering")?;
    let mut reply: Value = serde_json::from_slice(&reply)?;
    if let Some(e) = reply.get("error") {
        return Err(Box::new(AppError(e["name"].as_str().unwrap_or_default().into(), e["message"].as_str().unwrap_or("the Plaintext app said no").into())));
    }
    Ok(reply["ok"].take())
}

#[derive(Debug)]
struct AppError(String, String);

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}

impl std::error::Error for AppError {}

/// `plaintext pair`: pair with the app running on this computer.
pub fn pair() -> Res<()> {
    let mut app = App::connect().map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            "what answers in the Plaintext app's place isn't yours alone, so the CLI won't talk to it. Restart the Plaintext app, then try again"
        } else {
            "the Plaintext app isn't running on this computer. Open it, then try again"
        }
    })?;
    let p = Pairing { id: hex::encode(random::<16>()), secret: hex::encode(random::<32>()) };
    let client = json!({ "id": p.id, "secret": p.secret });
    eprintln!("Waiting for the Plaintext app. Don't choose Pair there until a pairing code shows here.");
    let start = ask(&mut app, &json!({ "action": "pairStart", "name": NAME, "kind": "cli", "client": client })).map_err(|e| match e.downcast_ref::<AppError>() {
        // An app from before pairStart answers it as a message from a program it doesn't know.
        Some(a) if a.0 == "unpaired" => "the Plaintext app on this computer is too old to pair with this CLI. Update it, then try again".into(),
        _ => e,
    })?;
    let nonce = start["nonce"].as_str().filter(|n| n.len() == 32 && n.bytes().all(|b| b.is_ascii_hexdigit())).ok_or("the Plaintext app's answer is malformed")?;
    eprintln!("Pairing code: {}\nCheck that the Plaintext app shows the same code, then choose Pair there.", code(&p.secret, nonce));
    ask(&mut app, &json!({ "action": "pairWait", "client": client }))?;
    // Pairing again replaces the old pairing, in the app's list too, once the new one is kept here.
    let old = pairing();
    entry()?.set(&serde_json::to_string(&p)?)?;
    if let Some(old) = old {
        let _ = ask(&mut app, &json!({ "action": "unpair", "client": { "id": old.id, "secret": old.secret } }));
    }
    Ok(())
}

/// `plaintext pair --remove`: forget the pairing, in the app too when it's running.
pub fn unpair() -> Res<bool> {
    let Some(p) = pairing() else { return Ok(false) };
    if let Ok(mut app) = App::connect() {
        let _ = ask(&mut app, &json!({ "action": "unpair", "client": { "id": p.id, "secret": p.secret } }));
    }
    entry()?.delete()?;
    Ok(true)
}

/// The app's session of this account, once the person says yes in the app's prompt. None when the CLI isn't paired or
/// the app isn't running (the caller then unlocks on its own); an error when the app said no.
pub fn session(cfg: &Config) -> Res<Option<S>> {
    // Only for a person at a console: on Windows `terminal()` can't tell, and a prompt that a script or an MCP
    // client's command brought up could be approved by mistake.
    if !(cfg!(test) || std::io::IsTerminal::is_terminal(&std::io::stdin())) {
        return Ok(None);
    }
    let Some(p) = pairing() else { return Ok(None) };
    let Ok(mut app) = App::connect() else { return Ok(None) };
    let msg = json!({ "action": "session", "server": cfg.server, "username": cfg.username, "client": { "id": p.id, "secret": p.secret } });
    let r = match ask(&mut app, &msg) {
        Ok(r) => r,
        Err(e) => {
            // Removed in the app's Settings: this side goes too, and `plaintext pair` pairs again.
            if e.downcast_ref::<AppError>().is_some_and(|e| e.0 == "unpaired") {
                let _ = entry()?.delete();
                return Err("the Plaintext app no longer knows this CLI. Run `plaintext pair` to pair them again".into());
            }
            return Err(e);
        }
    };
    let field = |k: &str| r[k].as_str().ok_or("the Plaintext app's answer is incomplete");
    let mut id = [0u8; 16];
    hex::decode_to_slice(field("account_id")?, &mut id)?;
    let mut key = Zeroizing::new([0u8; 32]);
    hex::decode_to_slice(field("account_key")?, &mut key[..])?;
    let token = field("token")?.to_string();
    // The answer's copy of the Account Key, as far as it can be reached.
    if let Value::Object(mut m) = r
        && let Some(Value::String(k)) = m.remove("account_key")
    {
        drop(Zeroizing::new(k));
    }
    let s = Session::resume(crate::state::http(&cfg.server)?, token, Account { id, account_key: key })?;
    Ok(Some(s))
}

/// Whether the app runs here but this CLI isn't paired with it: worth a hint.
pub fn could_pair() -> bool {
    pairing().is_none() && App::connect().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seckey::tests::{home, server};
    use crate::state;

    /// A stand-in for the desktop app on its Unix socket: it pairs anyone and hands `carol`'s session to a paired client.
    #[cfg(unix)]
    fn fake_app(s: &S) -> std::path::PathBuf {
        use plaintext_host::{read_frame, write_frame};
        // Short: a socket path has room for about 100 bytes, and macOS's temp folder takes most of them.
        let dir = std::path::PathBuf::from(format!("/tmp/pt-{}", hex::encode(random::<4>())));
        std::fs::create_dir_all(dir.join("plaintext-desktop")).unwrap();
        // 0700 whatever the umask: the host refuses a folder others can write in.
        std::fs::set_permissions(dir.join("plaintext-desktop"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        // SAFETY: set once, before any test connects; only this test's app listens there.
        unsafe {
            std::env::set_var("XDG_RUNTIME_DIR", &dir);
            std::env::set_var("PLAINTEXT_APP_SOCKET", dir.join("plaintext-desktop/native.sock"));
        }
        let l = std::os::unix::net::UnixListener::bind(dir.join("plaintext-desktop/native.sock")).unwrap();
        let session = json!({ "token": s.token, "account_id": hex::encode(s.account.id), "account_key": hex::encode(&s.account.account_key[..]) });
        std::thread::spawn(move || {
            let mut paired: Option<Value> = None;
            for mut c in l.incoming().flatten() {
                while let Some(msg) = read_frame(&mut c, 1 << 16) {
                    let msg: Value = serde_json::from_slice(&msg).unwrap();
                    let reply = match msg["action"].as_str() {
                        Some("pairStart") => {
                            paired = Some(msg["client"].clone());
                            json!({ "ok": { "nonce": "cd".repeat(16) } })
                        }
                        Some("pairWait") if paired.as_ref() == Some(&msg["client"]) => json!({ "ok": true }),
                        _ if paired.as_ref() != Some(&msg["client"]) => json!({ "error": { "name": "unpaired", "message": "no" } }),
                        Some("session") if msg["username"] == "carol" => json!({ "ok": session }),
                        _ => json!({ "error": { "name": "not_found", "message": "no such account" } }),
                    };
                    write_frame(&mut c, &serde_json::to_vec(&reply).unwrap()).unwrap();
                }
            }
        });
        dir
    }

    #[cfg(unix)]
    #[test]
    fn unlocks_through_the_app_and_never_ends_its_session() {
        home();
        let (url, _db) = server();
        let (sk, s) = Session::signup(state::http(&url).unwrap(), "carol", "correct horse", None, "the app").unwrap();
        let mut app = s.unwrap();
        let cfg = Config { server: url, username: "carol".into() };
        state::save_secret_key(&cfg, &sk).unwrap();
        let dir = fake_app(&app);
        assert!(session(&cfg).unwrap().is_none(), "not paired: the app isn't asked");
        pair().unwrap();
        let got = state::unlock(&cfg).unwrap();
        assert_eq!((got.token == app.token, got.account.account_key[..] == app.account.account_key[..]), (true, true));
        assert_eq!(state::stored_session(&cfg), Some(hex::encode(&plaintext_client::plaintext_core::crypto::sha256(app.token.as_bytes())[..8])));
        // Locking, a password change's forget and signing out leave the app's session working.
        state::forget(&cfg, false).unwrap();
        state::unlock(&cfg).unwrap();
        state::forget(&cfg, true).unwrap();
        state::unlock(&cfg).unwrap();
        state::remove_account(&cfg).unwrap();
        app.sync().unwrap();
        assert!(unpair().unwrap() && !unpair().unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn codes() {
        // The same code the app and the extension show for it (windows/Tests, extension/test).
        assert_eq!(super::code("ab", "cd"), "9560 4847");
    }
}

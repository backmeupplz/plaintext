//! `plaintext-native-host`: the native-messaging host Chrome, Chromium-family browsers and Firefox start for the
//! Plaintext extension (the app writes its manifests once the host is switched on, `ENABLED` in src/native.rs). It
//! holds nothing: each message goes to the running app's socket and its answer comes back, in the browser's framing
//! (a native-endian u32 length, then JSON). Without the app it says so, and "unlock" starts the app, whose window
//! unlocks.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;

/// The browser's limit for one message from a host.
const MAX_REPLY: usize = 1024 * 1024;
/// The app's limit for a question (src/native.rs).
const MAX_ASK: usize = 64 * 1024;
/// The most Chrome sends a host in one message (Firefox sends no more for this extension's questions).
const MAX_IN: usize = 64 * 1024 * 1024;

fn main() {
    let (mut stdin, mut stdout) = (std::io::stdin().lock(), std::io::stdout().lock());
    let mut app: Option<UnixStream> = None;
    // The browser closes stdin when the extension is done with this host.
    while let Some(msg) = read_frame(&mut stdin, MAX_IN) {
        // A host on a long-lived port finds an app started (or restarted) since the last message: the old
        // connection fails, so it connects again once.
        let mut reply = app.as_mut().and_then(|a| ask(a, &msg));
        if reply.is_none() {
            app = UnixStream::connect(socket_path()).ok();
            reply = app.as_mut().and_then(|a| ask(a, &msg));
        }
        let reply = reply.unwrap_or_else(|| {
            app = None;
            alone(&msg)
        });
        if write_frame(&mut stdout, &reply).is_err() {
            break;
        }
    }
}

/// `$XDG_RUNTIME_DIR/plaintext-desktop/native.sock`, as the app's `store::runtime_dir` makes it.
fn socket_path() -> PathBuf {
    let var = |v: &str| std::env::var_os(v).map(PathBuf::from).filter(|p| p.is_absolute());
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    var("XDG_RUNTIME_DIR").or_else(|| var("XDG_CACHE_HOME")).unwrap_or_else(|| home().join(".cache")).join("plaintext-desktop/native.sock")
}

fn ask(app: &mut UnixStream, msg: &[u8]) -> Option<Vec<u8>> {
    if msg.len() > MAX_ASK {
        return Some(error("refused", "That's too big to send to Plaintext."));
    }
    write_frame(app, msg).ok()?;
    read_frame(app, MAX_REPLY)
}

/// The answer when the app isn't running.
fn alone(msg: &[u8]) -> Vec<u8> {
    let action = serde_json::from_slice::<serde_json::Value>(msg).ok().and_then(|m| m["action"].as_str().map(String::from)).unwrap_or_default();
    if action == "unlock" {
        let app = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("plaintext-desktop")));
        // In its own process group: the browser stops this host when the extension is done with it, not the app.
        let child = app.and_then(|a| {
            std::process::Command::new(a).process_group(0).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().ok()
        });
        let started = child.is_some();
        // Reaped if it quits while this host still runs.
        if let Some(mut c) = child {
            std::thread::spawn(move || c.wait());
        }
        if started {
            return error("locked", "Unlock Plaintext in its window, then try again.");
        }
    }
    error("refused", "Open the Plaintext app to fill from your vaults.")
}

fn error(name: &str, text: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({ "error": { "name": name, "message": text } })).unwrap_or_default()
}

fn read_frame(r: &mut impl Read, max: usize) -> Option<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).ok()?;
    let len = u32::from_ne_bytes(len) as usize;
    if len > max {
        return None;
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).ok()?;
    Some(body)
}

fn write_frame(w: &mut impl Write, body: &[u8]) -> std::io::Result<()> {
    w.write_all(&(body.len() as u32).to_ne_bytes())?;
    w.write_all(body)?;
    w.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let mut buf = vec![];
        write_frame(&mut buf, br#"{"action":"status"}"#).unwrap();
        write_frame(&mut buf, b"{}").unwrap();
        let mut r = &buf[..];
        assert_eq!(read_frame(&mut r, 100).unwrap(), br#"{"action":"status"}"#);
        assert_eq!(read_frame(&mut r, 100).unwrap(), b"{}");
        assert!(read_frame(&mut r, 100).is_none());
        // Over the limit: not read.
        let mut buf = vec![];
        write_frame(&mut buf, &[b' '; 10]).unwrap();
        assert!(read_frame(&mut &buf[..], 9).is_none());
    }

    #[test]
    fn without_the_app() {
        let reply: serde_json::Value = serde_json::from_slice(&alone(br#"{"action":"list"}"#)).unwrap();
        assert_eq!(reply["error"]["name"], "refused");
    }
}

//! `plaintext-native-host`: the native-messaging host Chrome, Edge and Firefox start for the Plaintext extension. The
//! desktop app registers it and copies it next to its manifests. It holds nothing: each message goes to the running
//! app over the local channel (src/lib.rs) and the app's answer comes back. Without the app it says so.

use plaintext_host::{App, MAX_ASK, error, read_frame, write_frame};

/// The most Chrome sends a host in one message (Firefox sends no more for this extension's questions).
const MAX_IN: usize = 64 * 1024 * 1024;

fn main() {
    let (mut stdin, mut stdout) = (std::io::stdin().lock(), std::io::stdout().lock());
    let mut app: Option<App> = None;
    // The browser closes stdin when the extension is done with this host.
    while let Some(msg) = read_frame(&mut stdin, MAX_IN) {
        let reply = relay(&mut app, &msg);
        if write_frame(&mut stdout, &reply).is_err() {
            break;
        }
    }
}

fn relay(app: &mut Option<App>, msg: &[u8]) -> Vec<u8> {
    if msg.len() > MAX_ASK {
        return error("refused", "That's too big to send to Plaintext.");
    }
    // A host on a long-lived port finds an app started (or restarted) since the last message: sending on the old
    // connection fails, so it connects again once. A question that was sent is never sent twice.
    let mut refused = false;
    let sent = app.as_mut().is_some_and(|a| a.send(msg)) || {
        *app = App::connect().inspect_err(|e| refused = e.kind() == std::io::ErrorKind::PermissionDenied).ok();
        app.as_mut().is_some_and(|a| a.send(msg))
    };
    if !sent {
        *app = None;
        if refused {
            return error("refused", "What answers in the Plaintext app's place isn't yours alone, so Plaintext won't talk to it. Restart the Plaintext app, then try again.");
        }
        return error("no_app", "Open the Plaintext app on this computer, then try again.");
    }
    app.as_mut().and_then(App::answer).unwrap_or_else(|| {
        *app = None;
        error("no_app", "Plaintext stopped answering. Open the Plaintext app, then try again.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_the_app() {
        // No app runs for the test user: no socket where it looks (never the real app's).
        // SAFETY: single-threaded test setup.
        unsafe { std::env::set_var("PLAINTEXT_APP_SOCKET", std::env::temp_dir().join("plaintext-host-test-none/native.sock")) };
        let reply: serde_json::Value = serde_json::from_slice(&relay(&mut None, br#"{"action":"status"}"#)).unwrap();
        assert_eq!(reply["error"]["name"], "no_app");
        let big = vec![b' '; MAX_ASK + 1];
        let reply: serde_json::Value = serde_json::from_slice(&relay(&mut None, &big)).unwrap();
        assert_eq!(reply["error"]["name"], "refused");
    }
}

//! `plaintext-native-host`: the native-messaging host Chrome, Edge and Firefox start for the Plaintext extension. The
//! desktop app registers it and copies it next to its manifests. It holds nothing: each message goes to the running
//! app over the local channel (src/lib.rs) and the app's answer comes back. Without the app, a question the person
//! asked (`"launch": true`: opening the popup, Unlock) starts it and waits for it; any other says so.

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
    // Not running, and the person asked for something: start it, and wait for it to listen.
    let sent = sent || (!refused && wants_launch(msg) && launch() && {
        *app = wait_for_app();
        app.as_mut().is_some_and(|a| a.send(msg))
    });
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

/// A question the person asked for (the extension marks it), which may start the app.
fn wants_launch(msg: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(msg).ok().and_then(|v| v.get("launch")?.as_bool()).unwrap_or(false)
}

/// Start the desktop app, detached from this host (which the browser ends with the port). On the Mac by its bundle id;
/// elsewhere by the command the app wrote next to this host when it last started (`app`, one line: its executable,
/// or its AppImage). False when there's nothing to start.
fn launch() -> bool {
    use std::process::{Command, Stdio};
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = Command::new("/usr/bin/open");
        c.args(["-b", "com.borodutch.plaintext"]);
        c
    } else {
        let Some(path) = std::env::current_exe().ok().and_then(|e| std::fs::read_to_string(e.parent()?.join("app")).ok()) else { return false };
        let path = path.lines().next().unwrap_or_default().trim().to_string();
        if path.is_empty() || !std::path::Path::new(&path).is_file() {
            return false;
        }
        let mut c = Command::new(path);
        // The app goes back to the tray once this browser's unlock is done (linux/src/native.rs `unlock`).
        c.env("PLAINTEXT_FOR_BROWSER", "1");
        c
    };
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is async-signal-safe; it only moves the child into a session of its own.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    cmd.spawn().is_ok()
}

/// The app once it listens, for up to 20 seconds after starting it.
fn wait_for_app() -> Option<App> {
    for _ in 0..80 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if let Ok(a) = App::connect() {
            return Some(a);
        }
    }
    None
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
        assert!(wants_launch(br#"{"action":"unlock","launch":true}"#) && !wants_launch(br#"{"action":"list"}"#) && !wants_launch(b"nope"));
    }
}

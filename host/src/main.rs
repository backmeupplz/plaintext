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
        // Not asked to start it, though it could be (`app_closed`): the extension's locked prompt then offers Unlock,
        // which does. With nothing to start (no `app` written here, an app gone), the page shows no prompt.
        let name = if !wants_launch(msg) && launcher().is_some() { "app_closed" } else { "no_app" };
        return error(name, "Open the Plaintext app on this computer, then try again.");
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

/// Start the desktop app, detached from this host (which the browser ends with the port). False when there's nothing
/// to start.
fn launch() -> bool {
    use std::process::Stdio;
    let Some(mut cmd) = launcher() else { return false };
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
    // Firefox runs a host in a job that ends with it, everything it started included, unless that breaks away.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        cmd.creation_flags(CREATE_BREAKAWAY_FROM_JOB);
        if cmd.spawn().is_ok() {
            return true;
        }
        cmd.creation_flags(0); // a job that lets nothing out
    }
    cmd.spawn().is_ok()
}

/// The Microsoft Store's Plaintext, as Windows' shell starts it. It can't write an `app` where this host could read it
/// (windows/store/README.md), but answers a host that another copy of the app left.
const STORE_PACKAGE: &str = "BorodutchLabs.PlaintextPasswords_w7hmb7z1pensp";

/// What starts the desktop app: on the Mac its bundle id; elsewhere the command the app wrote next to this host when it
/// last started (`app`, one line: its executable, its AppImage, or the installed Windows app as the shell knows it,
/// whose folder changes with each update). None when there's nothing to start.
fn launcher() -> Option<std::process::Command> {
    use std::process::Command;
    Some(if cfg!(target_os = "macos") {
        let mut c = Command::new("/usr/bin/open");
        c.args(["-b", "com.borodutch.plaintext"]);
        c
    } else {
        let written = std::fs::read_to_string(std::env::current_exe().ok()?.parent()?.join("app")).unwrap_or_default();
        let app = written.lines().next().unwrap_or_default().trim();
        let packages = std::env::var_os("LOCALAPPDATA").map(|d| std::path::Path::new(&d).join("Packages"));
        let mut c = match start_with(app, |family| packages.as_ref().is_some_and(|p| p.join(family).is_dir()))? {
            Start::File(path) => Command::new(path),
            Start::Shell(name) => {
                let mut c = Command::new(std::path::Path::new(&std::env::var_os("SystemRoot")?).join("explorer.exe"));
                c.arg(name);
                c
            }
        };
        // The app goes back to the tray once this browser's unlock is done (linux/src/native.rs `unlock`).
        c.env("PLAINTEXT_FOR_BROWSER", "1");
        c
    })
}

#[derive(Debug, PartialEq)]
enum Start {
    File(String),
    /// `shell:AppsFolder\<package family>!<app>`, for Explorer.
    Shell(String),
}

/// How to start what the app wrote (`app`), if it's still there; on Windows, else the Store's, where it's installed.
fn start_with(app: &str, installed: impl Fn(&str) -> bool) -> Option<Start> {
    if !app.is_empty() && std::path::Path::new(app).is_file() {
        return Some(Start::File(app.into()));
    }
    if !cfg!(any(windows, test)) {
        return None;
    }
    let family = |name: &str| name.strip_prefix(r"shell:AppsFolder\").and_then(|n| n.split_once('!')).map(|(f, _)| f.to_string());
    [app.to_string(), format!(r"shell:AppsFolder\{STORE_PACKAGE}!Plaintext")].into_iter().find(|name| family(name).is_some_and(|f| installed(&f))).map(Start::Shell)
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
        // Not asked to start it: `app_closed` where something could (the Mac, always), else `no_app`.
        assert_eq!(reply["error"]["name"], if cfg!(target_os = "macos") { "app_closed" } else { "no_app" });
        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        assert_eq!(start_with(&exe, |_| true), Some(Start::File(exe.clone())));
        let msix = r"shell:AppsFolder\Plaintext_abc!Plaintext";
        assert_eq!(start_with(msix, |f| f == "Plaintext_abc"), Some(Start::Shell(msix.into())));
        // Gone: the Store's, or nothing.
        let store = format!(r"shell:AppsFolder\{STORE_PACKAGE}!Plaintext");
        assert_eq!(start_with(msix, |f| f == STORE_PACKAGE), Some(Start::Shell(store.clone())));
        assert_eq!(start_with("", |f| f == STORE_PACKAGE), Some(Start::Shell(store)));
        assert_eq!(start_with(msix, |_| false), None);
        let big = vec![b' '; MAX_ASK + 1];
        let reply: serde_json::Value = serde_json::from_slice(&relay(&mut None, &big)).unwrap();
        assert_eq!(reply["error"]["name"], "refused");
        assert!(wants_launch(br#"{"action":"unlock","launch":true}"#) && !wants_launch(br#"{"action":"list"}"#) && !wants_launch(b"nope"));
    }
}

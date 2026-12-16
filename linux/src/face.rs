//! Face unlock through Howdy. Howdy's packages keep its files readable by root only and it runs inside PAM, so the
//! app can't run it itself: it asks polkit for `com.borodutch.Plaintext.unlock` (auth_self, installed from
//! `linux/com.borodutch.Plaintext.policy`), and the desktop's polkit agent runs the `polkit-1` PAM stack as root,
//! where Howdy looks for the face. That prompt also takes the login password and anything else in the stack.
//! DESIGN.md says what that means.

use crate::fprint::Outcome;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

const ACTION: &str = "com.borodutch.Plaintext.unlock";
/// Where the PAM stacks live: the admin's, then the distribution's.
const PAM_DIRS: [&str; 3] = ["/etc/pam.d", "/usr/lib/pam.d", "/usr/etc/pam.d"];

/// Whether `service`'s auth stack (following `include`, `substack` and `@include`) has a line mentioning Howdy:
/// `pam_howdy.so` (Howdy 3) or `pam_python.so …/howdy/pam.py` (Howdy 2).
fn stack_has_howdy(dirs: &[&Path], service: &str, depth: u32) -> bool {
    let Some(text) = dirs.iter().find_map(|d| std::fs::read_to_string(d.join(service)).ok()) else { return false };
    depth < 8
        && text.lines().any(|line| {
            let line = line.split('#').next().unwrap_or("");
            let t: Vec<&str> = line.split_whitespace().collect();
            match t.as_slice() {
                ["@include", name, ..] => stack_has_howdy(dirs, name, depth + 1),
                [kind, control, name, ..] if kind.trim_start_matches('-') == "auth" && matches!(*control, "include" | "substack") => stack_has_howdy(dirs, name, depth + 1),
                [kind, ..] if kind.trim_start_matches('-') == "auth" => line.contains("howdy"),
                _ => false,
            }
        })
}

async fn authority() -> Result<gio::DBusProxy, glib::Error> {
    gio::DBusProxy::for_bus_future(
        gio::BusType::System,
        gio::DBusProxyFlags::DO_NOT_LOAD_PROPERTIES | gio::DBusProxyFlags::DO_NOT_CONNECT_SIGNALS,
        None,
        "org.freedesktop.PolicyKit1",
        "/org/freedesktop/PolicyKit1/Authority",
        "org.freedesktop.PolicyKit1.Authority",
    )
    .await
}

/// polkit's answer for this process: (authorized, would ask, the prompt was closed). `interactive` lets the agent
/// show its prompt.
async fn check(p: &gio::DBusProxy, interactive: bool, cancel_id: &str) -> Result<(bool, bool, bool), glib::Error> {
    let name = p.connection().unique_name().map(|n| n.to_string()).unwrap_or_default();
    let subject = ("system-bus-name", HashMap::from([("name".to_string(), name.to_variant())]));
    let args = (subject, ACTION, HashMap::<String, String>::new(), u32::from(interactive), cancel_id).to_variant();
    // No timeout while the prompt is up: it waits for the person.
    let timeout = if interactive { i32::MAX } else { 10_000 };
    let r = p.call_future("CheckAuthorization", Some(&args), gio::DBusCallFlags::NONE, timeout).await?;
    let (authorized, challenge, details): (bool, bool, HashMap<String, String>) = r.child_value(0).get().unwrap_or_default();
    Ok((authorized, challenge, details.get("polkit.dismissed").is_some_and(|d| d == "true")))
}

/// polkit didn't answer: not a reason to turn face unlock off.
pub const NO_ANSWER: &str = "Your system's authentication service (polkit) didn't answer. Try again in a moment.";

/// Why face unlock can't work here, or None when it can: Howdy is in polkit's PAM stack, the action is installed,
/// and polkit would ask (a rule that lets it through without asking would open the vaults for anyone).
pub async fn missing() -> Option<&'static str> {
    // Nor can a snap: snapd's polkit interface is for snaps the store trusts with it.
    if crate::store::in_snap() {
        return Some("Face unlock needs Plaintext's polkit action, which the snap can't install. Plaintext's other Linux packages include it.");
    }
    if !stack_has_howdy(&PAM_DIRS.map(Path::new), "polkit-1", 0) {
        return Some("Howdy isn't set up for your system's authentication prompts (polkit) on this computer.");
    }
    let Ok(p) = authority().await else { return Some(NO_ANSWER) };
    match check(&p, false, "").await {
        // A Flatpak can't install a polkit action, and its people have no linux folder to copy it from.
        Err(e) if e.message().contains("is not registered") && std::env::var_os("FLATPAK_ID").is_some() => {
            Some("Face unlock needs Plaintext's polkit action, which the Flatpak can't install. The .deb, .rpm and AUR packages include it.")
        }
        Err(e) if e.message().contains("is not registered") => {
            Some("Plaintext's polkit action isn't installed yet: copy com.borodutch.Plaintext.policy from Plaintext's linux folder into /usr/share/polkit-1/actions.")
        }
        Err(_) => Some(NO_ANSWER),
        Ok((false, true, _)) => None,
        Ok((true, ..)) => Some("Your system lets Plaintext through without asking who you are, so it can't use your face to unlock."),
        Ok((false, false, _)) => Some("Your system doesn't let Plaintext ask who you are in this session."),
    }
}

/// A face check in progress: the system's prompt, with Howdy looking for the face.
#[derive(Clone)]
pub struct Check {
    id: Rc<String>,
    done: Rc<Cell<bool>>,
    cancelled: Rc<Cell<bool>>,
}

thread_local! {
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

impl Check {
    /// Show the prompt; `on_done` gets the outcome once.
    pub fn start(on_done: impl FnOnce(Outcome) + 'static) -> Check {
        let n = NEXT.with(|c| c.replace(c.get() + 1));
        let c = Check { id: Rc::new(format!("plaintext-{}-{n}", std::process::id())), done: Rc::default(), cancelled: Rc::default() };
        let this = c.clone();
        glib::spawn_future_local(async move {
            let r = match authority().await {
                // Asked again first: a rule added since could let it through without asking.
                Ok(p) => match check(&p, false, "").await {
                    Ok((false, true, _)) if !this.cancelled.get() => check(&p, true, &this.id).await,
                    other => other.map(|_| (false, false, false)),
                },
                Err(e) => Err(e),
            };
            this.done.set(true);
            on_done(match r {
                _ if this.cancelled.get() => Outcome::Cancelled,
                Ok((true, ..)) => Outcome::Matched,
                Ok((_, _, true)) => Outcome::Cancelled,
                // Still "would ask" after asking: no agent took it (a desktop without a polkit agent running).
                Ok((false, true, _)) => Outcome::Failed("No authentication prompt (polkit agent) is running on this desktop, so use your password.".into()),
                Ok(_) => Outcome::Failed("Plaintext couldn't confirm it's you. Try again, or use your password.".into()),
                Err(_) => Outcome::Failed("Your system's authentication prompt isn't available. Use your password.".into()),
            });
        });
        c
    }

    /// Close the prompt; the outcome is then Cancelled.
    pub fn cancel(&self) {
        if self.done.get() || self.cancelled.replace(true) {
            return;
        }
        let id = self.id.to_string();
        glib::spawn_future_local(async move {
            if let Ok(p) = authority().await {
                let _ = p.call_future("CancelCheckAuthorization", Some(&(id,).to_variant()), gio::DBusCallFlags::NONE, 10_000).await;
            }
        });
    }

    pub fn running(&self) -> bool {
        !self.done.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_howdy_through_includes() {
        let dir = std::env::temp_dir().join(format!("plaintext-pam-{}", std::process::id()));
        let (etc, lib) = (dir.join("etc"), dir.join("lib"));
        std::fs::create_dir_all(&etc).unwrap();
        std::fs::create_dir_all(&lib).unwrap();
        let dirs = [etc.as_path(), lib.as_path()];
        let write = |d: &Path, name: &str, text: &str| std::fs::write(d.join(name), text).unwrap();
        // Ubuntu: pam-auth-update puts it in common-auth, which polkit-1 includes.
        write(&etc, "polkit-1", "#%PAM-1.0\n@include common-auth\n@include common-account\n");
        write(&etc, "common-auth", "auth [success=end default=ignore] pam_python.so /lib/security/howdy/pam.py\nauth required pam_unix.so\n");
        assert!(stack_has_howdy(&dirs, "polkit-1", 0));
        // Arch: polkit-1 includes system-auth; the line is commented out.
        write(&etc, "polkit-1", "auth include system-auth\naccount include system-auth\n");
        write(&etc, "system-auth", "# auth sufficient pam_howdy.so\n-auth [success=2 default=ignore] pam_systemd_home.so\nauth required pam_unix.so\n");
        assert!(!stack_has_howdy(&dirs, "polkit-1", 0));
        // Only for sessions: not asked when authenticating.
        write(&etc, "system-auth", "session optional pam_howdy.so\nauth required pam_unix.so\n");
        assert!(!stack_has_howdy(&dirs, "polkit-1", 0));
        // A substack from the distribution's directory.
        write(&etc, "polkit-1", "auth substack face\n");
        write(&lib, "face", "-auth sufficient pam_howdy.so\n");
        assert!(stack_has_howdy(&dirs, "polkit-1", 0));
        // A loop ends.
        write(&etc, "polkit-1", "auth include polkit-1\n");
        assert!(!stack_has_howdy(&dirs, "polkit-1", 0));
        // No polkit-1 at all.
        std::fs::remove_file(etc.join("polkit-1")).unwrap();
        assert!(!stack_has_howdy(&dirs, "polkit-1", 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

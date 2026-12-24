//! Started after an update while the older version still runs, usually in the tray: GApplication would only bring that
//! one forward, and the new version would never open. The new process asks instead, tells the older one to quit, and
//! then starts as usual.
//!
//! It's the new process that asks, not the running one, so nothing has to hand over a path to start: this is already
//! the file the person opened (its AppImage stays mounted, and it doesn't matter whether the older one's file was
//! replaced or deleted), and no other program can name one. All that crosses the session bus is the running version,
//! which is only compared, and the `quit` action that every version has and any program of this user could always
//! call. The older version quits as with Ctrl+Q: it locks, ends its sessions, and asks first about unsaved changes.

use crate::APP_ID;
use crate::l10n::{t, tf};
use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What the running app tells a newer one: an action whose state is its version. 0.1.16 and earlier don't have it.
pub fn version_action() -> gio::SimpleAction {
    gio::SimpleAction::new_stateful("version", None, &VERSION.to_variant())
}

/// Offer to restart an older Plaintext that runs, before this one registers as the app. Returns once it has quit, or
/// the person said not now, or nothing older runs; what follows is a usual start, which hands over to one still there.
pub fn offer() {
    // Not for an option: `--quick-access` is a key press, not someone opening the new version.
    if std::env::args_os().skip(1).any(|a| a.as_encoded_bytes().starts_with(b"-")) {
        return;
    }
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    let old = match call(&bus, "Describe", &("version",).to_variant()) {
        // (enabled, parameter type, [state])
        Ok(v) => v.child_value(0).try_child_value(2).and_then(|s| s.try_child_value(0)).and_then(|s| s.as_variant()).and_then(|s| s.get::<String>()),
        Err(e) if e.matches(gio::DBusError::InvalidArgs) => None,
        // Nothing runs, or it doesn't answer.
        Err(_) => return,
    };
    if !newer(VERSION, old.as_deref()) {
        return;
    }
    // The window's app id, as there's no GtkApplication yet to set it.
    glib::set_prgname(Some(APP_ID));
    if adw::init().is_err() {
        return;
    }
    gtk::Widget::set_default_direction(crate::l10n::direction());
    glib::MainContext::default().block_on(ask(&bus));
}

/// Whether `mine` is later than the running app's version (None: from before it told). Not when either can't be read.
fn newer(mine: &str, running: Option<&str>) -> bool {
    let parts = |v: &str| v.split('.').map(|n| n.parse().ok()).collect::<Option<Vec<u32>>>();
    running.is_none_or(|r| parts(mine).zip(parts(r)).is_some_and(|(m, r)| m > r))
}

async fn ask(bus: &gio::DBusConnection) {
    let mut body = tf("An older version is still running. Restarting locks it and opens version {version}.", &[("version", &VERSION)]);
    while running(bus) {
        let d = adw::AlertDialog::new(Some(t("Restart Plaintext to update?")), Some(&body));
        d.add_responses(&[("later", t("Not now")), ("restart", t("Restart"))]);
        d.set_response_appearance("restart", adw::ResponseAppearance::Suggested);
        d.set_default_response(Some("restart"));
        d.set_close_response("later");
        let (tx, rx) = futures_channel::oneshot::channel();
        let tx = Rc::new(Cell::new(Some(tx)));
        let t2 = tx.clone();
        d.connect_response(None, move |_, r| if let Some(tx) = t2.take() { let _ = tx.send(r == "restart"); });
        // The older one quit meanwhile, from its tray menu say: nothing left to ask.
        let up = d.downgrade();
        let watch = gio::bus_watch_name_on_connection(bus, APP_ID, gio::BusNameWatcherFlags::NONE, |_, _, _| {}, move |_, _| {
            // Answered here: libadwaita (1.5) gives no response for a dialog without a parent that's closed from code.
            if let Some(tx) = tx.take() {
                let _ = tx.send(false);
            }
            if let Some(d) = up.upgrade() {
                d.force_close();
            }
        });
        d.present(None::<&gtk::Widget>);
        let restart = rx.await.unwrap_or(false);
        gio::bus_unwatch_name(watch);
        if restart {
            let _ = call(bus, "Activate", &("quit", Vec::<glib::Variant>::new(), HashMap::<String, glib::Variant>::new()).to_variant());
            for _ in 0..30 {
                if !running(bus) {
                    break;
                }
                glib::timeout_future(Duration::from_millis(100)).await;
            }
        } else if running(bus) {
            return;
        }
        // Still there: a dialog took the close, or it asks about unsaved changes, or waits for the server.
        body = t("The older version is still open. Save or close what you have open there, then restart.").into();
    }
    // It lets go of the name just before it exits, and only then of the browser extension's socket (`native::serve`).
    glib::timeout_future(Duration::from_millis(300)).await;
}

fn running(bus: &gio::DBusConnection) -> bool {
    let r = bus.call_sync(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner", Some(&(APP_ID,).to_variant()), None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE);
    r.ok().and_then(|v| v.get::<(bool,)>()).is_some_and(|(b,)| b)
}

/// Call the running app's exported actions, without starting one.
fn call(bus: &gio::DBusConnection, method: &str, args: &glib::Variant) -> Result<glib::Variant, glib::Error> {
    let path = format!("/{}", APP_ID.replace('.', "/"));
    bus.call_sync(Some(APP_ID), &path, "org.gtk.Actions", method, Some(args), None, gio::DBusCallFlags::NO_AUTO_START, 2000, gio::Cancellable::NONE)
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn only_an_older_one_is_replaced() {
        assert!(newer("0.1.17", None), "from before it told its version");
        assert!(newer("0.1.17", Some("0.1.16")));
        assert!(newer("0.1.10", Some("0.1.9")), "by number, not by text");
        assert!(newer("0.2.0", Some("0.1.99")));
        assert!(!newer("0.1.17", Some("0.1.17")));
        assert!(!newer("0.1.16", Some("0.1.17")));
        assert!(!newer("0.1.17", Some("")));
        assert!(!newer("0.1.17", Some("0.1.x")));
    }
}

//! Quick Access's shortcut in any app, through the desktop portal's GlobalShortcuts (GNOME 48 and later, KDE Plasma
//! 6, Hyprland): the desktop asks the person once and keeps the key in its own settings. Where the portal has no
//! GlobalShortcuts (sway, older desktops), Settings says to bind a key to `plaintext-desktop --quick-access` instead.

use gtk::{gio, glib};
use std::cell::RefCell;
use std::rc::Rc;

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
const ID: &str = "quick-access";

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Not asked yet, or still asking.
    Asking,
    /// Bound, with the desktop's words for the keys (empty when it gave none, or the person left it unset).
    Bound(String),
    /// No GlobalShortcuts here.
    Unavailable,
}

thread_local! {
    static STATUS: RefCell<Status> = const { RefCell::new(Status::Asking) };
}

pub fn status() -> Status {
    STATUS.with(|s| s.borrow().clone())
}

/// The handle a portal request answers on: /org/freedesktop/portal/desktop/request/SENDER/TOKEN, the sender's unique
/// name without its colon and with dots as underscores.
fn request_path(unique: &str, token: &str) -> String {
    format!("{PORTAL_PATH}/request/{}/{token}", unique.trim_start_matches(':').replace('.', "_"))
}

fn options(token: &str, more: &[(&str, glib::Variant)]) -> glib::Variant {
    let d = glib::VariantDict::new(None);
    d.insert("handle_token", token);
    for (k, v) in more {
        d.insert_value(k, v);
    }
    d.end()
}

/// Call a portal method that answers on a Request object, and wait for its Response: the results when it succeeded.
async fn request(conn: &gio::DBusConnection, method: &str, args: glib::Variant, token: &str) -> Option<glib::VariantDict> {
    let path = request_path(conn.unique_name()?.as_str(), token);
    let (tx, rx) = futures_channel::oneshot::channel::<glib::Variant>();
    let tx = RefCell::new(Some(tx));
    // Subscribed before the call, as the portal may answer before the call returns.
    #[allow(deprecated)]
    let sub = conn.signal_subscribe(Some(PORTAL), Some("org.freedesktop.portal.Request"), Some("Response"), Some(&path), None, gio::DBusSignalFlags::NONE, move |_, _, _, _, _, params| {
        if let Some(tx) = tx.borrow_mut().take() {
            let _ = tx.send(params.clone());
        }
    });
    let called = conn.call_future(Some(PORTAL), PORTAL_PATH, SHORTCUTS, method, Some(&args), None, gio::DBusCallFlags::NONE, 30_000).await;
    // Answered by the person in the desktop's own dialog: no timeout but theirs.
    let answer = if called.is_ok() { rx.await.ok() } else { None };
    #[allow(deprecated)]
    conn.signal_unsubscribe(sub);
    let answer = answer?;
    (answer.child_value(0).get::<u32>() == Some(0)).then(|| glib::VariantDict::new(Some(&answer.child_value(1))))
}

/// The `activation_token` in a signal's options, if any.
fn activation_token(options: &glib::Variant) -> Option<String> {
    glib::VariantDict::new(Some(options)).lookup_value("activation_token", None).and_then(|v| v.get::<String>()).filter(|t| !t.is_empty())
}

/// The desktop's words for the bound keys, from BindShortcuts' (or ListShortcuts') results.
fn trigger(results: &glib::VariantDict) -> String {
    let Some(list) = results.lookup_value("shortcuts", None) else { return String::new() };
    list.iter()
        .find(|s| s.child_value(0).get::<String>().as_deref() == Some(ID))
        .and_then(|s| glib::VariantDict::new(Some(&s.child_value(1))).lookup_value("trigger_description", None))
        .and_then(|v| v.get::<String>())
        .unwrap_or_default()
}

/// Ask for the shortcut once, for as long as the app runs; `on` runs each time it's pressed, with the activation token
/// the portal hands over (version 2), without which Wayland won't give the window the focus. `changed` runs when the
/// status does (Settings shows it).
pub async fn bind(on: impl Fn(Option<String>) + 'static, changed: impl Fn() + 'static) {
    let set = |s: Status| {
        STATUS.with(|x| *x.borrow_mut() = s);
        changed();
    };
    let Ok(conn) = gio::bus_get_future(gio::BusType::Session).await else { return set(Status::Unavailable) };
    // The interface's version property says whether this portal has it at all.
    let version = conn
        .call_future(Some(PORTAL), PORTAL_PATH, "org.freedesktop.DBus.Properties", "Get", Some(&glib::variant::ToVariant::to_variant(&(SHORTCUTS, "version"))), None, gio::DBusCallFlags::NONE, 5000)
        .await
        .ok()
        .and_then(|v| v.child_value(0).as_variant())
        .and_then(|v| v.get::<u32>());
    if version.is_none() {
        return set(Status::Unavailable);
    }
    let pid = std::process::id();
    let create = glib::Variant::tuple_from_iter([options(&format!("plaintext_create_{pid}"), &[("session_handle_token", glib::variant::ToVariant::to_variant(&format!("plaintext_{pid}")))])]);
    let Some(session) = request(&conn, "CreateSession", create, &format!("plaintext_create_{pid}")).await.and_then(|r| r.lookup_value("session_handle", None)).and_then(|v| {
        v.get::<String>().or_else(|| v.get::<glib::variant::ObjectPath>().map(|p| p.as_str().to_string()))
    }) else {
        return set(Status::Unavailable);
    };
    let on: Rc<dyn Fn(Option<String>)> = Rc::new(on);
    let s2 = session.clone();
    #[allow(deprecated)]
    conn.signal_subscribe(Some(PORTAL), Some(SHORTCUTS), Some("Activated"), Some(PORTAL_PATH), None, gio::DBusSignalFlags::NONE, move |_, _, _, _, _, params| {
        let ours = params.child_value(0).get::<glib::variant::ObjectPath>().is_some_and(|p| p.as_str() == s2) && params.child_value(1).get::<String>().as_deref() == Some(ID);
        if ours {
            on(activation_token(&params.child_value(3)));
        }
    });
    let shortcut = {
        let d = glib::VariantDict::new(None);
        d.insert("description", "Open Plaintext Quick Access");
        d.insert("preferred_trigger", "CTRL+SHIFT+space");
        glib::Variant::tuple_from_iter([glib::variant::ToVariant::to_variant(ID), d.end()])
    };
    let list = glib::Variant::array_from_iter_with_type(glib::VariantTy::new("(sa{sv})").expect("a type"), [shortcut]);
    let Ok(path) = glib::variant::ObjectPath::try_from(session) else { return set(Status::Unavailable) };
    let token = format!("plaintext_bind_{pid}");
    let args = glib::Variant::tuple_from_iter([glib::variant::ToVariant::to_variant(&path), list, glib::variant::ToVariant::to_variant(""), options(&token, &[])]);
    match request(&conn, "BindShortcuts", args, &token).await {
        Some(r) => set(Status::Bound(trigger(&r))),
        // Declined in the desktop's dialog: the key can still be set in its settings later.
        None => set(Status::Bound(String::new())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_requests_answer_on_the_senders_path() {
        assert_eq!(request_path(":1.42", "t1"), "/org/freedesktop/portal/desktop/request/1_42/t1");
    }

    #[test]
    fn the_bound_keys_come_from_the_results() {
        let d = glib::VariantDict::new(None);
        let ours = glib::VariantDict::new(None);
        ours.insert("trigger_description", "Ctrl+Shift+Space");
        let other = glib::VariantDict::new(None);
        other.insert("trigger_description", "F1");
        let list = glib::Variant::array_from_iter_with_type(
            glib::VariantTy::new("(sa{sv})").unwrap(),
            [glib::Variant::tuple_from_iter([glib::variant::ToVariant::to_variant("other"), other.end()]), glib::Variant::tuple_from_iter([glib::variant::ToVariant::to_variant(ID), ours.end()])],
        );
        d.insert_value("shortcuts", &list);
        assert_eq!(trigger(&d), "Ctrl+Shift+Space");
        assert_eq!(trigger(&glib::VariantDict::new(None)), "");
        let o = glib::VariantDict::new(None);
        assert_eq!(activation_token(&o.end()), None);
        o.insert("activation_token", "abc");
        assert_eq!(activation_token(&o.end()).as_deref(), Some("abc"));
    }
}

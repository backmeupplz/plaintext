//! Plaintext's icon in the panel's tray: a StatusNotifierItem (KDE, the GNOME AppIndicator extension Ubuntu and
//! others ship, waybar, most bars) with its menu over com.canonical.dbusmenu, both straight on the session bus. A click
//! opens the window; the menu has Quick Access, Lock and Quit. It's what lets the app keep running once its window
//! closes (Settings → Quick Access), unlocked unless "Lock when the window closes" is on: without a tray to show the
//! icon, closing quits as before.

use gtk::{gio, glib};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Open,
    QuickAccess,
    Lock,
    Quit,
}

thread_local! {
    /// A tray took the icon and is showing it.
    static SHOWN: Cell<bool> = const { Cell::new(false) };
    /// The window is closed but the app runs on in the tray (unlocked, unless `lock_on_close` locked it).
    static BACKGROUND: Cell<bool> = const { Cell::new(false) };
    /// What the tray handed over for the click it's about to report (KDE does), so the window it opens gets the focus.
    static TOKEN: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The tray's activation token for the window an action brings up, once.
pub fn take_token() -> Option<String> {
    TOKEN.with(|t| t.borrow_mut().take())
}

pub fn shown() -> bool {
    SHOWN.with(Cell::get)
}

pub fn background() -> bool {
    BACKGROUND.with(Cell::get)
}

pub fn set_background(on: bool) {
    BACKGROUND.with(|b| b.set(on));
}

const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";

const ITEM_XML: &str = r#"<node><interface name="org.kde.StatusNotifierItem">
<property name="Category" type="s" access="read"/><property name="Id" type="s" access="read"/>
<property name="Title" type="s" access="read"/><property name="Status" type="s" access="read"/>
<property name="WindowId" type="i" access="read"/><property name="IconName" type="s" access="read"/>
<property name="IconThemePath" type="s" access="read"/><property name="ItemIsMenu" type="b" access="read"/>
<property name="Menu" type="o" access="read"/><property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
<method name="Activate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
<method name="SecondaryActivate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
<method name="ContextMenu"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
<method name="Scroll"><arg name="delta" type="i" direction="in"/><arg name="orientation" type="s" direction="in"/></method>
<method name="ProvideXdgActivationToken"><arg name="token" type="s" direction="in"/></method>
<signal name="NewIcon"/><signal name="NewTitle"/><signal name="NewToolTip"/><signal name="NewStatus"><arg type="s"/></signal>
</interface></node>"#;

const MENU_XML: &str = r#"<node><interface name="com.canonical.dbusmenu">
<property name="Version" type="u" access="read"/><property name="TextDirection" type="s" access="read"/>
<property name="Status" type="s" access="read"/><property name="IconThemePath" type="as" access="read"/>
<method name="GetLayout"><arg type="i" direction="in"/><arg type="i" direction="in"/><arg type="as" direction="in"/>
<arg type="u" direction="out"/><arg type="(ia{sv}av)" direction="out"/></method>
<method name="GetGroupProperties"><arg type="ai" direction="in"/><arg type="as" direction="in"/><arg type="a(ia{sv})" direction="out"/></method>
<method name="GetProperty"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
<method name="Event"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/><arg type="u" direction="in"/></method>
<method name="EventGroup"><arg type="a(isvu)" direction="in"/><arg type="ai" direction="out"/></method>
<method name="AboutToShow"><arg type="i" direction="in"/><arg type="b" direction="out"/></method>
<method name="AboutToShowGroup"><arg type="ai" direction="in"/><arg type="ai" direction="out"/><arg type="ai" direction="out"/></method>
<signal name="ItemsPropertiesUpdated"><arg type="a(ia{sv})"/><arg type="a(ias)"/></signal>
<signal name="LayoutUpdated"><arg type="u"/><arg type="i"/></signal>
<signal name="ItemActivationRequested"><arg type="i"/><arg type="u"/></signal>
</interface></node>"#;

/// The menu's entries: id, label (None: a separator) and the action. Lock only while something is open.
fn entries(unlocked: bool) -> Vec<(i32, Option<&'static str>, bool, Option<Action>)> {
    vec![
        (1, Some("Open Plaintext"), true, Some(Action::Open)),
        (2, Some("Quick Access"), true, Some(Action::QuickAccess)),
        (3, Some("Lock"), unlocked, Some(Action::Lock)),
        (4, None, true, None),
        (5, Some("Quit Plaintext"), true, Some(Action::Quit)),
    ]
}

fn action_for(id: i32) -> Option<Action> {
    entries(true).into_iter().find(|e| e.0 == id).and_then(|e| e.3)
}

/// The actions `events` (id, kind) click, and the ids that name no entry (EventGroup's errors).
fn clicks(events: &[(i32, String)]) -> (Vec<Action>, Vec<i32>) {
    let (mut clicked, mut unknown) = (vec![], vec![]);
    for (id, kind) in events {
        match action_for(*id) {
            Some(a) if kind == "clicked" => clicked.push(a),
            Some(_) => {}
            None => unknown.push(*id),
        }
    }
    (clicked, unknown)
}

fn props(label: Option<&str>, enabled: bool) -> HashMap<String, glib::Variant> {
    let mut p = HashMap::new();
    match label {
        Some(l) => {
            p.insert("label".into(), glib::variant::ToVariant::to_variant(l));
            p.insert("enabled".into(), glib::variant::ToVariant::to_variant(&enabled));
        }
        None => {
            p.insert("type".into(), glib::variant::ToVariant::to_variant("separator"));
        }
    }
    p
}

/// dbusmenu's layout: the root (0) with the entries as its children, as `(ia{sv}av)`.
fn layout(unlocked: bool) -> glib::Variant {
    use glib::variant::ToVariant;
    let children: Vec<glib::Variant> = entries(unlocked).into_iter().map(|(id, label, enabled, _)| (id, props(label, enabled), Vec::<glib::Variant>::new()).to_variant()).collect();
    let mut root = HashMap::new();
    root.insert("children-display".to_string(), "submenu".to_variant());
    (0i32, root, children).to_variant()
}

pub struct Tray {
    conn: gio::DBusConnection,
    revision: Cell<u32>,
}

impl Tray {
    /// The menu changed (locked, unlocked): hosts ask for it again.
    pub fn refresh(&self) {
        self.revision.set(self.revision.get() + 1);
        let _ = self.conn.emit_signal(None, MENU_PATH, "com.canonical.dbusmenu", "LayoutUpdated", Some(&glib::variant::ToVariant::to_variant(&(self.revision.get(), 0i32))));
    }
}

/// Put the icon up (whenever a tray is there, now or later); `on` runs each chosen action, `unlocked` says whether
/// Lock is offered. None without a session bus.
pub async fn start(on: impl Fn(Action) + 'static, unlocked: impl Fn() -> bool + 'static) -> Option<Rc<Tray>> {
    let conn = gio::bus_get_future(gio::BusType::Session).await.ok()?;
    let tray = Rc::new(Tray { conn: conn.clone(), revision: Cell::new(1) });
    let on: Rc<dyn Fn(Action)> = Rc::new(on);
    let unlocked: Rc<dyn Fn() -> bool> = Rc::new(unlocked);
    let item = gio::DBusNodeInfo::for_xml(ITEM_XML).ok()?.lookup_interface("org.kde.StatusNotifierItem")?;
    let o = on.clone();
    conn.register_object(ITEM_PATH, &item)
        .method_call(move |_, _, _, _, method, params, inv| {
            match method {
                "Activate" | "SecondaryActivate" => o(Action::Open),
                "ProvideXdgActivationToken" => {
                    let token = params.child_value(0).get::<String>().filter(|t| !t.is_empty());
                    TOKEN.with(|t| *t.borrow_mut() = token);
                }
                // The tray draws the menu itself from MENU_PATH.
                _ => {}
            }
            inv.return_value(None);
        })
        .property(|_, _, _, _, prop| {
            use glib::variant::ToVariant;
            match prop {
                "Category" => "ApplicationStatus".to_variant(),
                "Id" => "plaintext".to_variant(),
                "Title" => "Plaintext".to_variant(),
                "Status" => "Active".to_variant(),
                "WindowId" => 0i32.to_variant(),
                "IconName" => crate::APP_ID.to_variant(),
                // The panel looks the icon up outside the snap, where only the snap's own folder has it.
                "IconThemePath" => match std::env::var("SNAP") {
                    Ok(snap) if crate::store::in_snap() => format!("{snap}/usr/share/icons"),
                    _ => String::new(),
                }
                .to_variant(),
                "ItemIsMenu" => false.to_variant(),
                "Menu" => glib::variant::ObjectPath::try_from(MENU_PATH.to_string()).expect("a path").to_variant(),
                _ => ("", Vec::<(i32, i32, Vec<u8>)>::new(), "Plaintext", "").to_variant(),
            }
        })
        .build()
        .ok()?;
    let menu = gio::DBusNodeInfo::for_xml(MENU_XML).ok()?.lookup_interface("com.canonical.dbusmenu")?;
    let t = Rc::downgrade(&tray);
    conn.register_object(MENU_PATH, &menu)
        .method_call(move |_, _, _, _, method, params, inv| {
            use glib::variant::ToVariant;
            let rev = t.upgrade().map_or(1, |t| t.revision.get());
            match method {
                "GetLayout" => inv.return_value(Some(&glib::Variant::tuple_from_iter([rev.to_variant(), layout(unlocked())]))),
                "GetGroupProperties" => {
                    let ids: Vec<i32> = params.child_value(0).get().unwrap_or_default();
                    let all = entries(unlocked());
                    let out: Vec<(i32, HashMap<String, glib::Variant>)> = all.into_iter().filter(|e| ids.is_empty() || ids.contains(&e.0)).map(|(id, l, en, _)| (id, props(l, en))).collect();
                    inv.return_value(Some(&(out,).to_variant()));
                }
                "GetProperty" => {
                    let (id, name): (i32, String) = params.get().unwrap_or_default();
                    let v = entries(unlocked()).into_iter().find(|e| e.0 == id).and_then(|(_, l, en, _)| props(l, en).remove(&name)).unwrap_or_else(|| "".to_variant());
                    inv.return_value(Some(&(v,).to_variant()));
                }
                // libdbusmenu-glib hosts (waybar, Xfce) send clicks as EventGroup, the others as Event.
                "Event" | "EventGroup" => {
                    let events: Vec<(i32, String)> = if method == "Event" {
                        vec![(params.child_value(0).get().unwrap_or_default(), params.child_value(1).get().unwrap_or_default())]
                    } else {
                        params.child_value(0).iter().map(|e| (e.child_value(0).get().unwrap_or_default(), e.child_value(1).get().unwrap_or_default())).collect()
                    };
                    let (clicked, unknown) = clicks(&events);
                    if method == "Event" {
                        inv.return_value(None);
                    } else {
                        inv.return_value(Some(&(unknown,).to_variant()));
                    }
                    for a in clicked {
                        let on = on.clone();
                        // After the reply: the action may bring up a window or quit.
                        glib::idle_add_local_once(move || on(a));
                    }
                }
                "AboutToShow" => inv.return_value(Some(&(true,).to_variant())),
                "AboutToShowGroup" => inv.return_value(Some(&(Vec::<i32>::new(), Vec::<i32>::new()).to_variant())),
                _ => inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", "unknown method"),
            }
        })
        .property(|_, _, _, _, prop| {
            use glib::variant::ToVariant;
            match prop {
                "Version" => 3u32.to_variant(),
                "TextDirection" => "ltr".to_variant(),
                "Status" => "normal".to_variant(),
                _ => Vec::<String>::new().to_variant(),
            }
        })
        .build()
        .ok()?;
    // The name trays look items up by, then the watcher, whenever one appears (a panel restarted, say).
    let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    // Held for the app's lifetime (the ids aren't dropped into an unwatch).
    let _ = gio::bus_own_name_on_connection(&conn, &name, gio::BusNameOwnerFlags::NONE, |_, _| {}, |_, _| {});
    // Whether the watcher took our icon, for a tray that registers later.
    let ours = Rc::new(Cell::new(false));
    let o2 = ours.clone();
    let _ = gio::bus_watch_name_on_connection(
        &conn,
        WATCHER,
        gio::BusNameWatcherFlags::NONE,
        move |conn, _, _| {
            let (conn, name, ours) = (conn.clone(), name.clone(), o2.clone());
            glib::spawn_future_local(async move {
                let registered = conn
                    .call_future(Some(WATCHER), "/StatusNotifierWatcher", WATCHER, "RegisterStatusNotifierItem", Some(&glib::variant::ToVariant::to_variant(&(name.as_str(),))), None, gio::DBusCallFlags::NONE, 5000)
                    .await
                    .is_ok();
                // A watcher with no tray drawing icons (a bar without one): nowhere to see it.
                let host = conn
                    .call_future(Some(WATCHER), "/StatusNotifierWatcher", "org.freedesktop.DBus.Properties", "Get", Some(&glib::variant::ToVariant::to_variant(&(WATCHER, "IsStatusNotifierHostRegistered"))), None, gio::DBusCallFlags::NONE, 5000)
                    .await
                    .ok()
                    .and_then(|v| v.child_value(0).as_variant())
                    .and_then(|v| v.get::<bool>())
                    .unwrap_or(true);
                ours.set(registered);
                // A tray's own registration may have come meanwhile (below): never undone by an older answer.
                SHOWN.with(|s| s.set(registered && (s.get() || host)));
            });
        },
        |_, _| SHOWN.with(|s| s.set(false)),
    );
    // A bar that starts after the app: its tray registers with the watcher later.
    // Bumped by every tray coming or going, so an answer asked for before the latest one is dropped.
    let hosts = Rc::new(Cell::new(0u32));
    let (o3, h3) = (ours.clone(), hosts.clone());
    #[allow(deprecated)]
    conn.signal_subscribe(Some(WATCHER), Some(WATCHER), Some("StatusNotifierHostRegistered"), Some("/StatusNotifierWatcher"), None, gio::DBusSignalFlags::NONE, move |_, _, _, _, _, _| {
        h3.set(h3.get().wrapping_add(1));
        SHOWN.with(|s| s.set(o3.get()))
    });
    // A tray gone while its watcher stays (plasmashell restarting under kded's): asked whether any is left.
    #[allow(deprecated)]
    conn.signal_subscribe(Some(WATCHER), Some(WATCHER), Some("StatusNotifierHostUnregistered"), Some("/StatusNotifierWatcher"), None, gio::DBusSignalFlags::NONE, move |conn, _, _, _, _, _| {
        let (conn, ours, hosts) = (conn.clone(), ours.clone(), hosts.clone());
        let n = hosts.get().wrapping_add(1);
        hosts.set(n);
        glib::spawn_future_local(async move {
            let host = conn
                .call_future(Some(WATCHER), "/StatusNotifierWatcher", "org.freedesktop.DBus.Properties", "Get", Some(&glib::variant::ToVariant::to_variant(&(WATCHER, "IsStatusNotifierHostRegistered"))), None, gio::DBusCallFlags::NONE, 5000)
                .await
                .ok()
                .and_then(|v| v.child_value(0).as_variant())
                .and_then(|v| v.get::<bool>())
                .unwrap_or(false);
            if hosts.get() == n {
                SHOWN.with(|s| s.set(ours.get() && host));
            }
        });
    });
    Some(tray)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_offers_lock_only_while_unlocked() {
        let l = layout(false);
        assert_eq!(l.type_().as_str(), "(ia{sv}av)");
        let children = l.child_value(2);
        assert_eq!(children.n_children(), 5);
        let lock = children.child_value(2).as_variant().expect("boxed");
        assert_eq!(lock.child_value(0).get::<i32>(), Some(3));
        let p = glib::VariantDict::new(Some(&lock.child_value(1)));
        assert_eq!(p.lookup_value("label", None).and_then(|v| v.get::<String>()).as_deref(), Some("Lock"));
        assert_eq!(p.lookup_value("enabled", None).and_then(|v| v.get::<bool>()), Some(false));
        let sep = glib::VariantDict::new(Some(&children.child_value(3).as_variant().expect("boxed").child_value(1)));
        assert_eq!(sep.lookup_value("type", None).and_then(|v| v.get::<String>()).as_deref(), Some("separator"));
        assert_eq!(action_for(5), Some(Action::Quit));
        assert_eq!(action_for(4), None);
        let (clicked, unknown) = clicks(&[(2, "clicked".into()), (3, "hovered".into()), (9, "clicked".into())]);
        assert_eq!(clicked, vec![Action::QuickAccess]);
        assert_eq!(unknown, vec![9]);
    }
}

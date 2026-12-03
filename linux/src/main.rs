//! Plaintext for Linux: GTK4 + libadwaita on the apps' Rust layer (`plaintext-ffi`, used as a Rust library).

// GTK callbacks kept in cells read as long types; spelling each out as an alias says no more.
#![allow(clippy::type_complexity)]

mod clip;
mod editor;
mod face;
mod files;
mod fprint;
mod home;
mod kit;
mod model;
mod onboarding;
mod settings;
mod store;
mod ui;
mod unlock;

use adw::prelude::*;
use gtk::{gio, glib};
use model::{Model, Screen};
use std::cell::RefCell;
use std::rc::Rc;

const APP_ID: &str = "com.borodutch.Plaintext";

fn main() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    // In the instance that runs (a second launch only hands over to it): left over if the app was killed while unlocked.
    app.connect_startup(|_| files::wipe(None));
    app.connect_activate(|app| {
        // Hidden, it's locked and ending sessions before quitting: shown again, it stays (one model per process).
        if let Some(w) = app.windows().into_iter().next() {
            w.present();
            return;
        }
        build(app);
    });
    app.run()
}

fn build(app: &adw::Application) {
    ui::install_css();
    gtk::Window::set_default_icon_name(APP_ID);
    let model = Model::new();
    let window = adw::ApplicationWindow::builder().application(app).title("Plaintext").default_width(1100).default_height(720).width_request(360).height_request(400).build();
    let toasts = adw::ToastOverlay::new();
    let banner = adw::Banner::new("");
    banner.set_button_label(Some("Dismiss"));
    // Plain text: messages carry names and paths.
    banner.set_use_markup(false);
    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    let outer = ui::vbox(0);
    outer.append(&banner);
    outer.append(&stack);
    stack.set_vexpand(true);
    toasts.set_child(Some(&outer));
    window.set_content(Some(&toasts));

    let home: Rc<RefCell<Option<home::Home>>> = Rc::default();
    let shown_toasts: Rc<RefCell<Vec<glib::WeakRef<adw::Toast>>>> = Rc::default();
    let show_screen = {
        let (m, stack, home, win, st) = (model.clone(), stack.clone(), home.clone(), window.downgrade(), shown_toasts.clone());
        move || {
            // Each screen is built afresh: a lock drops every widget that showed a secret, dialogs and toasts too.
            let screen = m.screen();
            if screen != Screen::Main {
                if let Some(win) = win.upgrade() {
                    for _ in 0..16 {
                        let Some(d) = win.visible_dialog() else { break };
                        d.force_close();
                    }
                }
                for t in st.borrow_mut().drain(..) {
                    if let Some(t) = t.upgrade() {
                        t.dismiss();
                    }
                }
            }
            let (name, w): (&str, gtk::Widget) = match screen {
                Screen::Onboarding => ("onboarding", onboarding::onboarding(&m, false, false, None)),
                Screen::Locked => ("locked", unlock::unlock_screen(&m)),
                Screen::Main => {
                    let h = home::home(&m);
                    let root = h.root.clone();
                    *home.borrow_mut() = Some(h);
                    ("main", root)
                }
            };
            if screen != Screen::Main {
                home.borrow_mut().take();
            }
            let old: Vec<gtk::Widget> = std::iter::successors(stack.first_child(), |c| c.next_sibling()).collect();
            stack.add_named(&w, Some(&format!("{name}-{}", glib::monotonic_time())));
            stack.set_visible_child(&w);
            for c in old {
                stack.remove(&c);
            }
        }
    };
    {
        let mut h = model.hooks.borrow_mut();
        let s = show_screen.clone();
        h.screen = Some(Box::new(move || {
            let s = s.clone();
            // After the handler that changed it returns: it may belong to the screen being replaced.
            glib::idle_add_local_once(s);
        }));
        let hm = home.clone();
        h.data = Some(Box::new(move || {
            if let Some(h) = hm.borrow().as_ref() {
                h.refresh();
            }
        }));
        let (t, st) = (toasts.clone(), shown_toasts.clone());
        h.toast = Some(Box::new(move |text, undo| {
            let toast = adw::Toast::new(&glib::markup_escape_text(text));
            if let Some(undo) = undo {
                toast.set_button_label(Some("Undo"));
                toast.set_timeout(5);
                toast.connect_button_clicked(move |_| undo());
            } else {
                toast.set_timeout(3);
            }
            st.borrow_mut().retain(|w| w.upgrade().is_some());
            st.borrow_mut().push(toast.downgrade());
            t.add_toast(toast);
        }));
        let b = banner.clone();
        h.banner = Some(Box::new(move |text| {
            b.set_title(text.unwrap_or(""));
            b.set_revealed(text.is_some());
        }));
        // Said to be from the server, as plain text; either answer dismisses it everywhere.
        let (m, w) = (Rc::downgrade(&model), window.downgrade());
        h.notice = Some(Box::new(move |a, n| {
            let (Some(m), Some(w)) = (m.upgrade(), w.upgrade()) else { return };
            let d = adw::AlertDialog::new(Some(&format!("A notice from {}", a.server.split("://").last().unwrap_or(&a.server))), None);
            // A selectable label, not the body, so it can take the focus from OK (below).
            let text = gtk::Label::builder().label(n.text.as_str()).selectable(true).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).build();
            d.set_extra_child(Some(&text));
            let url = n.url.clone().filter(|u| u.starts_with("https://"));
            if let Some(host) = url.as_deref().and_then(|u| u["https://".len()..].split(['/', '?', '#']).next()) {
                d.add_response("more", &format!("Read more on {host}"));
            }
            d.add_response("ok", "OK");
            // No default response, and Escape isn't OK: it pops up after a sync, and a key meant
            // for something else mustn't dismiss it unread. Escaped, it comes back after the next unlock.
            d.set_close_response("later");
            let (account, id, w2) = (a.id.clone(), n.id.clone(), w.downgrade());
            d.connect_response(None, move |_, r| {
                // Closed by a lock, unread: it's offered again after the unlock (`Model::lock`).
                if m.locked.get() || r == "later" {
                    return;
                }
                m.dismiss_notice(account.clone(), id.clone());
                if let (Some(u), "more", Some(w)) = (&url, r, w2.upgrade()) {
                    ui::open_url(&w, u);
                }
            });
            // GTK selects a focused label's whole text, and the dialog grabs the text's focus again as it opens and
            // after a dialog over it closes, so a selection cleared afterwards comes back: no select-on-focus while it's up.
            // Notices stack and close top first, so each puts back what it found.
            if let Some(s) = gtk::Settings::default() {
                let was = s.is_gtk_label_select_on_focus();
                s.set_gtk_label_select_on_focus(false);
                d.connect_closed(move |_| s.set_gtk_label_select_on_focus(was));
            }
            // The text has the focus (below), and the viewport would scroll to its end to show it: start at the top.
            if let Some(v) = text.ancestor(gtk::Viewport::static_type()).and_downcast::<gtk::Viewport>() {
                v.set_scroll_to_focus(false);
            }
            d.present(Some(&w));
            // AlertDialog falls back to focusing the last response (OK), so Return or Space would dismiss it
            // unread: the dialog's own grab as it opens gives the text the focus instead.
            d.set_focus(Some(&text));
        }));
    }
    let m = model.clone();
    banner.connect_button_clicked(move |_| m.dismiss_banner());
    show_screen();
    if model.settings.borrow().read_only {
        model.warn(&format!("Plaintext couldn't read {}, so it won't change it this time. Check that file's owner and permissions.", store::config_dir().join("settings.json").display()));
    }

    add_actions(app, &window, &model, &home);

    // Activity for auto-lock: any key or pointer move in the window.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let m = model.clone();
    keys.connect_key_pressed(move |_, _, _, _| {
        m.touch();
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    let motion = gtk::EventControllerMotion::new();
    let m = model.clone();
    motion.connect_motion(move |_, _, _| m.touch());
    window.add_controller(motion);
    let m = model.clone();
    glib::timeout_add_seconds_local(15, move || {
        m.idle_check();
        glib::ControlFlow::Continue
    });
    // Back in front: pick up what changed meanwhile.
    let m = model.clone();
    window.connect_is_active_notify(move |w| {
        if w.is_active() && !m.locked.get() {
            m.sync_all(false);
        }
    });
    watch_screen_lock(&model);
    let m = model.clone();
    glib::spawn_future_local(async move {
        m.check_fingerprint().await;
        if m.settings.borrow().face_unlock {
            m.check_face().await;
        }
    });
    // Closing the window quits: lock first, so the clipboard is cleared and sessions nothing can resume end.
    // Quit was chosen over a Secret Key kept only in memory; asked again once the window is shown again.
    let quit_anyway = Rc::new(std::cell::Cell::new(false));
    let q = quit_anyway.clone();
    window.connect_show(move |_| q.set(false));
    let (m, app) = (model.clone(), app.clone());
    window.connect_close_request(move |w| {
        // A signup or sign-in still waiting for the server: its account (and Emergency Kit) must not be lost.
        if m.adding.get() > 0 {
            // A dialog, as the Add account dialog would cover a toast.
            let a = adw::AlertDialog::new(Some("Still adding your account"), Some("Close Plaintext once that's done, so this computer keeps its Secret Key."));
            a.add_response("ok", "OK");
            a.present(Some(w));
            return glib::Propagation::Stop;
        }
        // A Secret Key this computer couldn't store is gone once Plaintext quits: its Emergency Kit is the only copy.
        let unsaved: Vec<String> = m
            .known()
            .iter()
            .filter(|k| m.keys.unstored_secret_key(&k.id).is_some_and(|sk| !kit::saved(&sk)))
            .map(|k| k.name())
            .collect();
        if !unsaved.is_empty() && !quit_anyway.get() {
            let body = format!(
                "This computer couldn't store the Secret Key of {}, so it's gone once Plaintext quits and you'll need the Emergency Kit to sign in again. Save the kit first: it's in Settings → Accounts while the account is unlocked.",
                unsaved.join(", ")
            );
            let (q, w2) = (quit_anyway.clone(), w.clone());
            ui::confirm(w, "Quit without saving the Emergency Kit?", &body, "Quit", move || {
                q.set(true);
                // Once the dialog is done with its response.
                let w2 = w2.clone();
                glib::idle_add_local_once(move || w2.close());
            });
            return glib::Propagation::Stop;
        }
        // An unlock or a sign-out still waiting for the server: hidden, the window closes once it's done, so the session
        // it opened is ended (or kept) below and the one it ends doesn't stay open on the server.
        if m.busy() {
            // Locks are skipped while it waits, so what a lock would wipe goes now.
            m.clear_clipboard();
            crate::files::wipe(None);
            m.closing.set(true);
            w.set_visible(false);
            let (m, w, mut hold) = (m.clone(), w.clone(), Some(app.hold()));
            glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
                // Opened again meanwhile: it stays, locked (closing locks, and a screen lock or suspend meanwhile was skipped).
                let reopened = w.is_visible();
                if m.busy() && !reopened {
                    return glib::ControlFlow::Continue;
                }
                m.closing.set(false);
                if reopened {
                    m.lock();
                } else {
                    w.close();
                }
                hold.take();
                glib::ControlFlow::Break
            });
            return glib::Propagation::Stop;
        }
        // An onboarding left on the kit step keeps (or ends) its session as a lock would.
        m.abandon_setup();
        // The core, not `locked`: a sign-in or onboarding not finished yet has an account open too.
        if !m.core.is_unlocked() || m.sessions_stored() {
            m.lock();
            return glib::Propagation::Proceed;
        }
        // Locked now; the window waits, hidden, for the server to end the sessions.
        let logouts = m.core.lock_for_exit();
        m.lock();
        w.set_visible(false);
        let hold = app.hold();
        let w = w.clone();
        glib::spawn_future_local(async move {
            let _ = gio::spawn_blocking(move || logouts.join()).await;
            // Opened again meanwhile: it stays, locked.
            if !w.is_visible() {
                w.destroy();
            }
            drop(hold);
        });
        glib::Propagation::Stop
    });
    window.present();
}

fn add_actions(app: &adw::Application, window: &adw::ApplicationWindow, model: &Rc<Model>, home: &Rc<RefCell<Option<home::Home>>>) {
    let action = |name: &str, accels: &[&str], f: Box<dyn Fn()>| {
        let a = gio::SimpleAction::new(name, None);
        a.connect_activate(move |_, _| f());
        window.add_action(&a);
        app.set_accels_for_action(&format!("win.{name}"), accels);
    };
    let unlocked = {
        let m = model.clone();
        move || !m.locked.get() && m.screen() == Screen::Main
    };
    let (m, w, u) = (model.clone(), window.clone(), unlocked.clone());
    action("new-item", &["<Control>n"], Box::new(move || if u() { editor::new_item(&w, &m) }));
    let (m, w, u) = (model.clone(), window.clone(), unlocked.clone());
    action("edit", &["<Control>e"], Box::new(move || if u() { home::edit_selected(&w, &m) }));
    let (h, u) = (home.clone(), unlocked.clone());
    action(
        "find",
        &["<Control>f"],
        Box::new(move || {
            if u() && let Some(h) = h.borrow().as_ref() {
                h.search.grab_focus();
            }
        }),
    );
    // ⌃C copies the selected text, if any; otherwise the selected item's password.
    let (m, w, u) = (model.clone(), window.clone(), unlocked.clone());
    action(
        "copy-password",
        &["<Control>c"],
        Box::new(move || {
            if let Some(f) = gtk::prelude::GtkWindowExt::focus(&w) {
                let selected = f.downcast_ref::<gtk::Text>().is_some_and(|t| t.selection_bounds().is_some())
                    || f.downcast_ref::<gtk::TextView>().is_some_and(|t| t.buffer().has_selection());
                if selected {
                    let _ = f.activate_action("clipboard.copy", None);
                    return;
                }
                if let Ok(l) = f.clone().downcast::<gtk::Label>()
                    && l.selection_bounds().is_some()
                {
                    l.emit_copy_clipboard();
                    return;
                }
            }
            // Not from inside a dialog (the editor, Settings): the item behind it isn't what's in front.
            if u() && w.visible_dialog().is_none() && let Some(r) = m.selected.borrow().clone() {
                m.copy_field(&r, "password");
            }
        }),
    );
    let (m, u) = (model.clone(), unlocked.clone());
    action("copy-username", &["<Control><Shift>c"], Box::new(move || if u() && let Some(r) = m.selected.borrow().clone() { m.copy_field(&r, "username") }));
    let (m, u) = (model.clone(), unlocked.clone());
    action("copy-code", &["<Control><Alt>c"], Box::new(move || if u() && let Some(r) = m.selected.borrow().clone() { m.copy_field(&r, "totp") }));
    let m = model.clone();
    action("lock", &["<Control>l"], Box::new(move || m.lock()));
    let (m, u) = (model.clone(), unlocked.clone());
    action("sync", &["F5", "<Control>r"], Box::new(move || if u() { m.sync_all(true) }));
    let (m, w, u) = (model.clone(), window.clone(), unlocked.clone());
    action("settings", &["<Control>comma"], Box::new(move || if u() { settings::settings(&w, &m) }));
    let w = window.clone();
    action("about", &[], Box::new(move || about(&w)));
    let quit = gio::SimpleAction::new("quit", None);
    let w = window.clone();
    quit.connect_activate(move |_, _| {
        w.close();
    });
    app.add_action(&quit);
    app.set_accels_for_action("app.quit", &["<Control>q"]);
}

fn about(w: &adw::ApplicationWindow) {
    let a = adw::AboutDialog::new();
    a.set_application_name("Plaintext");
    a.set_application_icon(APP_ID);
    a.set_version(env!("CARGO_PKG_VERSION"));
    a.set_website("https://getplaintext.org");
    a.set_issue_url("https://github.com/backmeupplz/plaintext/issues");
    a.set_license_type(gtk::License::MitX11);
    a.set_comments(
        "Plaintext uses post-quantum cryptography: ML-KEM-768 with X25519 to seal vault keys, ML-DSA-65 with Ed25519 for signatures, and X25519MLKEM768 for HTTPS. Plaintext Cloud or your own server keeps your vaults only as ciphertext, so nobody who breaks in can read them or crack your password offline. The server still sees usernames, device names, IP addresses, who shares which vault, item counts, sizes and timing.",
    );
    a.present(Some(w));
}

/// Lock with the screen: logind's Lock signal (`loginctl lock-session`, which hypridle and most lockers use) and the
/// session's LockedHint (GNOME, KDE). And before the computer sleeps (logind's PrepareForSleep), as Android locks when
/// the screen goes off: a locker that doesn't tell logind (plain swaylock) mustn't leave it open after a night's sleep.
fn watch_screen_lock(model: &Rc<Model>) {
    let m = model.clone();
    glib::spawn_future_local(async move {
        let Ok(p) = gio::DBusProxy::for_bus_future(gio::BusType::System, gio::DBusProxyFlags::NONE, None, LOGIN1, "/org/freedesktop/login1", "org.freedesktop.login1.Manager").await else { return };
        // A delay inhibitor makes logind wait (up to its InhibitDelayMaxSec) until the lock is done: without it the
        // computer may sleep, or hibernate with opened attachments in memory, before this runs.
        let inhibitor: Rc<RefCell<Option<std::os::fd::OwnedFd>>> = Rc::default();
        let inhibit = {
            let (p, held) = (p.clone(), inhibitor.clone());
            move || {
                let (p, held) = (p.clone(), held.clone());
                glib::spawn_future_local(async move {
                    let args = ("sleep", "Plaintext", "Locking before the computer sleeps", "delay").to_variant();
                    let Ok((v, Some(fds))) = p.call_with_unix_fd_list_future("Inhibit", Some(&args), gio::DBusCallFlags::NONE, 5000, None::<&gio::UnixFDList>).await else { return };
                    if let Some(h) = v.get::<(glib::variant::Handle,)>() {
                        *held.borrow_mut() = fds.get(h.0.0).ok();
                    }
                });
            }
        };
        inhibit();
        p.connect_local("g-signal", false, move |args| {
            let going = args.get(3).and_then(|v| v.get::<glib::Variant>().ok()).and_then(|v| v.get::<(bool,)>()).map(|(b,)| b);
            if args[2].get::<String>().is_ok_and(|s| s == "PrepareForSleep") {
                if going == Some(true) {
                    m.clear_clipboard();
                    m.lock();
                    // After the lock screen is drawn and the clipboard handed back, well within logind's delay.
                    let fd = inhibitor.borrow_mut().take();
                    glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || drop(fd));
                } else {
                    inhibit();
                }
            }
            None
        });
        std::mem::forget(p);
    });
    let m = model.clone();
    glib::spawn_future_local(async move {
        let Some(session) = login_session().await else { return };
        let Ok(p) = gio::DBusProxy::for_bus_future(gio::BusType::System, gio::DBusProxyFlags::NONE, None, LOGIN1, &session, "org.freedesktop.login1.Session").await else { return };
        let m2 = m.clone();
        p.connect_local("g-signal", false, move |args| {
            if args[2].get::<String>().is_ok_and(|s| s == "Lock") {
                m2.lock();
            }
            None
        });
        p.connect_local("g-properties-changed", false, move |args| {
            let changed: glib::Variant = args[1].get().ok()?;
            if glib::VariantDict::new(Some(&changed)).lookup_value("LockedHint", None).and_then(|v| v.get::<bool>()) == Some(true) {
                m.lock();
            }
            None
        });
        // Kept for the app's lifetime.
        std::mem::forget(p);
    });
}

const LOGIN1: &str = "org.freedesktop.login1";

/// This session's object path (signals come from it, not from the `auto` alias).
async fn login_session() -> Option<String> {
    let mgr = gio::DBusProxy::for_bus_future(gio::BusType::System, gio::DBusProxyFlags::NONE, None, LOGIN1, "/org/freedesktop/login1", "org.freedesktop.login1.Manager").await.ok()?;
    let id = std::env::var("XDG_SESSION_ID").unwrap_or_else(|_| "auto".into());
    let r = match mgr.call_future("GetSession", Some(&(id,).to_variant()), gio::DBusCallFlags::NONE, 5000).await {
        Ok(r) => r,
        Err(_) => mgr.call_future("GetSessionByPID", Some(&(std::process::id(),).to_variant()), gio::DBusCallFlags::NONE, 5000).await.ok()?,
    };
    r.child_value(0).get::<glib::variant::ObjectPath>().map(|p| p.as_str().to_string())
}

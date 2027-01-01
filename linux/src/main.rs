//! Plaintext for Linux: GTK4 + libadwaita on the apps' Rust layer (`plaintext-ffi`, used as a Rust library).

// GTK callbacks kept in cells read as long types; spelling each out as an alias says no more.
#![allow(clippy::type_complexity)]

mod agents;
mod autostart;
mod autotype;
mod clip;
mod editor;
mod face;
mod files;
mod fprint;
mod generated;
mod history;
mod home;
mod icons;
mod inbox;
mod kit;
mod l10n;
mod location;
mod model;
mod native;
mod onboarding;
mod people;
mod quick;
mod settings;
mod shortcut;
mod signin_keys;
mod sharing;
mod ssh;
mod ssh_keys;
mod store;
mod templates;
mod tray;
mod ui;
mod unlock;
mod upgrade;

use adw::prelude::*;
use gtk::{gio, glib};
use l10n::{t, tf};
use model::{Model, Screen};
use std::cell::RefCell;
use std::rc::Rc;

const APP_ID: &str = "com.borodutch.Plaintext";

fn main() -> glib::ExitCode {
    // No core dump of an unlocked app. Not PR_SET_DUMPABLE, which would also keep other processes of this user from
    // attaching to it: the desktop portals refuse every call from a process that isn't dumpable, as they can't open its
    // /proc/PID/root (xdg-desktop-portal 1.20), and the style, shortcuts and file dialogs go through them.
    // SAFETY: setrlimit only reads the struct it's given.
    unsafe { libc::setrlimit(libc::RLIMIT_CORE, &libc::rlimit { rlim_cur: 0, rlim_max: 0 }) };
    l10n::init(&store::chosen_language());
    plaintext_ffi::set_language(l10n::language().into());
    upgrade::offer();
    let app = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_OPEN).build();
    app.add_action(&upgrade::version_action());
    // For a key bound in the desktop's own settings where its portal can't add one (shortcut.rs): handed to the
    // Plaintext that runs, or, with none running, this one starts as usual.
    app.add_main_option("quick-access", glib::Char::from(b'q'), glib::OptionFlags::NONE, glib::OptionArg::None, t("Open Quick Access in the running Plaintext"), None);
    // *Start at login* (autostart.rs): in the tray, with no window. One that runs already is left as it is.
    app.add_main_option(autostart::FLAG, glib::Char::from(0), glib::OptionFlags::NONE, glib::OptionArg::None, t("Plaintext starts in the tray, locked, with no window."), None);
    let hidden = Rc::new(std::cell::Cell::new(false));
    let h = hidden.clone();
    app.connect_handle_local_options(move |app, d| {
        if d.contains(autostart::FLAG) {
            if app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
                return std::ops::ControlFlow::Break(glib::ExitCode::SUCCESS);
            }
            h.set(true);
        }
        if d.contains("quick-access") && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
            app.activate_action("quick-access", None);
            return std::ops::ControlFlow::Break(glib::ExitCode::SUCCESS);
        }
        std::ops::ControlFlow::Continue(())
    });
    // In the instance that runs (a second launch only hands over to it): left over if the app was killed while unlocked.
    app.connect_startup(|_| {
        // GTK picks the direction from the system's language; Settings → Language may have picked another.
        gtk::Widget::set_default_direction(l10n::direction());
        files::wipe(None)
    });
    let model: Rc<RefCell<std::rc::Weak<Model>>> = Rc::default();
    let built = model.clone();
    app.connect_activate(move |app| {
        // Hidden, it's locked and ending sessions before quitting: shown again, it stays (one model per process).
        if let Some(w) = app.windows().into_iter().next() {
            w.present();
            return;
        }
        *built.borrow_mut() = Rc::downgrade(&build(app, hidden.take()));
    });
    // An item link (DESIGN "Related items and item links") or a one-time code's, also from a second launch.
    app.connect_open(move |app, files, _| {
        app.activate();
        let m = model.borrow().upgrade();
        if let (Some(m), [f]) = (m, files) {
            // Where gvfs runs, GIO writes the path anew (`%40` as `@`), but leaves the query, which has a code's secret.
            m.open_link(f.uri().into());
        }
    });
    app.run()
}

/// `hidden`: in the tray, with no window until it's asked for.
fn build(app: &adw::Application, hidden: bool) -> Rc<Model> {
    ui::install_css();
    gtk::Window::set_default_icon_name(APP_ID);
    let model = Model::new();
    let window = adw::ApplicationWindow::builder().application(app).title("Plaintext").default_width(1100).default_height(720).width_request(360).height_request(400).build();
    let toasts = adw::ToastOverlay::new();
    let banner = adw::Banner::new("");
    banner.set_button_label(Some(t("Dismiss")));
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
    let quick = quick::Quick::new(&model, &window);
    let tray: Rc<RefCell<Option<Rc<tray::Tray>>>> = Rc::default();

    let home: Rc<RefCell<Option<home::Home>>> = Rc::default();
    let shown_toasts: Rc<RefCell<Vec<glib::WeakRef<adw::Toast>>>> = Rc::default();
    let show_screen = {
        let (m, stack, home, win, st, q, t) = (model.clone(), stack.clone(), home.clone(), window.downgrade(), shown_toasts.clone(), quick.clone(), tray.clone());
        move || {
            // Each screen is built afresh: a lock drops every widget that showed a secret, dialogs and toasts too.
            let screen = m.screen();
            // The tray's Lock follows.
            if let Some(t) = t.borrow().as_ref() {
                t.refresh();
            }
            if screen != Screen::Main {
                q.hide();
                if let Some(win) = win.upgrade() {
                    close_dialogs(&win);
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
            // A link opened while it was locked.
            m.follow_link();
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
        let (hm, win) = (home.clone(), window.downgrade());
        h.show_item = Some(Rc::new(move |s| {
            win.upgrade().iter().for_each(make_way);
            let show = hm.borrow().as_ref().map(|h| h.show.clone());
            if let Some(show) = show {
                show(s);
            }
        }));
        let hm = home.clone();
        h.show_finding = Some(Rc::new(move |f| {
            let show = hm.borrow().as_ref().map(|h| h.show_finding.clone());
            if let Some(show) = show {
                show(f);
            }
        }));
        let (m, win) = (Rc::downgrade(&model), window.downgrade());
        h.add_code = Some(Rc::new(move |link| {
            let (Some(m), Some(w)) = (m.upgrade(), win.upgrade()) else { return };
            make_way(&w);
            home::code_dialog(&w, &m, link);
        }));
        let (t, st, win) = (toasts.clone(), shown_toasts.clone(), window.downgrade());
        h.toast = Some(Box::new(move |text, undo| {
            let toast = adw::Toast::new(&glib::markup_escape_text(text));
            if let Some(undo) = undo {
                toast.set_button_label(Some(l10n::t(/* i18n */ "Undo")));
                toast.set_timeout(5);
                toast.connect_button_clicked(move |_| undo());
            } else {
                // A sentence to read and act on (Send feedback's fallback) stays as long as an undo.
                toast.set_timeout(if text.len() > 60 { 5 } else { 3 });
            }
            st.borrow_mut().retain(|w| w.upgrade().is_some());
            st.borrow_mut().push(toast.downgrade());
            // Over Settings, where its import, export and vault changes happen: the window's would be hidden under it.
            match win.upgrade().and_then(|w| w.visible_dialog()).and_downcast::<adw::PreferencesDialog>() {
                Some(d) => d.add_toast(toast),
                None => t.add_toast(toast),
            }
        }));
        let (b, st, win) = (banner.clone(), shown_toasts.clone(), window.downgrade());
        let over: RefCell<glib::WeakRef<adw::Toast>> = RefCell::default();
        h.banner = Some(Box::new(move |text, offer| {
            b.set_title(text.unwrap_or(""));
            // A sync problem naming a vault offers to leave it (the only way to, for one that's no longer listed), or
            // to review the changes to it that can't be sent; Cancel there dismisses it too.
            b.set_button_label(Some(match offer {
                Some(model::Offer::Leave) => l10n::t(/* i18n */ "Leave…"),
                Some(model::Offer::Unsent) => l10n::t(/* i18n */ "Review…"),
                None => l10n::t(/* i18n */ "Dismiss"),
            }));
            b.set_revealed(text.is_some());
            // One at a time, gone with the banner: a toast up blocks the ones after it.
            if let Some(t) = over.borrow().upgrade() {
                t.dismiss();
            }
            // Under Settings the banner can't be seen: said there too for a while; the banner stays.
            if let Some(text) = text
                && let Some(d) = win.upgrade().and_then(|w| w.visible_dialog()).and_downcast::<adw::PreferencesDialog>()
            {
                // Wrapped: a toast's own title cuts off a long message.
                let l = gtk::Label::builder().label(text).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).build();
                let toast = adw::Toast::new("");
                toast.set_custom_title(Some(&l));
                toast.set_timeout(10);
                st.borrow_mut().push(toast.downgrade());
                *over.borrow_mut() = toast.downgrade();
                d.add_toast(toast);
            }
        }));
        // Said to be from the server, as plain text; either answer dismisses it everywhere.
        let (m, w) = (Rc::downgrade(&model), window.downgrade());
        h.notice = Some(Box::new(move |a, n| {
            let (Some(m), Some(w)) = (m.upgrade(), w.upgrade()) else { return };
            let d = adw::AlertDialog::new(Some(&tf("A notice from {server}", &[("server", &a.server.split("://").last().unwrap_or(&a.server))])), None);
            // A selectable label, not the body, so it can take the focus from OK (below).
            let text = gtk::Label::builder().label(n.text.as_str()).selectable(true).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).build();
            d.set_extra_child(Some(&text));
            let url = n.url.clone().filter(|u| u.starts_with("https://"));
            if let Some(host) = url.as_deref().and_then(|u| u["https://".len()..].split(['/', '?', '#']).next()) {
                d.add_response("more", &tf("Read more on {host}", &[("host", &host)]));
            }
            d.add_response("ok", l10n::t(/* i18n */ "OK"));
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
    banner.connect_button_clicked(move |b| {
        let offer = m.banner_offer();
        // A check, leave or rename of that vault is still running: keep the banner, as Leave… would do nothing now.
        if offer.as_ref().is_some_and(|(a, v, o)| *o == model::Offer::Leave && m.is_running(&model::vault_key(a, v))) {
            return m.toast(t("Still busy with this vault. Try again in a moment."));
        }
        m.dismiss_banner();
        match offer {
            Some((a, v, model::Offer::Leave)) => settings::leave(b, &m, &a, &v, Rc::new(|| {})),
            Some((a, v, model::Offer::Unsent)) => settings::review_unsent(b, &m, &a, &v),
            None => {}
        }
    });
    // Before the first screen, so a dialog it puts up is watched too.
    watch_input(&window, &model);
    let m = model.clone();
    window.connect_visible_dialog_notify(move |w| {
        if let Some(d) = w.visible_dialog() {
            watch_input(&d, &m);
        }
    });
    show_screen();
    if model.settings.borrow().read_only {
        model.warn(&tf("Plaintext couldn't read {path}, so it won't change it this time. Check that file's owner and permissions.", &[("path", &store::config_dir().join("settings.json").display())]));
    }

    // Quit from the tray's menu, Ctrl+Q or SIGTERM: closing quits instead of going back to the tray, until the window
    // shows again (a busy quit and the unsaved-kit question close it a second time).
    let quitting = Rc::new(std::cell::Cell::new(false));
    add_actions(app, &window, &model, &home, &quitting);

    let m = model.clone();
    glib::timeout_add_seconds_local(15, move || {
        m.idle_check();
        m.poll_approvals();
        glib::ControlFlow::Continue
    });
    // Back in front: pick up what changed meanwhile.
    let m = model.clone();
    window.connect_is_active_notify(move |w| {
        if w.is_active() {
            m.clipboard_focus();
        }
        if w.is_active() && !m.locked.get() {
            m.sync_on_focus();
            // Perhaps somewhere else by now. Not while the desktop's own question is up, nor after a no: it would come
            // right back.
            let finding = m.near.borrow().finding;
            if matches!(finding, location::Fix::Found | location::Fix::Failed) {
                m.look_nearby();
            }
        }
    });
    watch_screen_lock(&model);
    native::serve(&model, &window);
    autostart::refresh();
    ssh::start(&model, &window);
    {
        let (q, w, m, qt, t, m2) = (quick.clone(), window.downgrade(), model.clone(), quitting.clone(), tray.clone(), model.clone());
        glib::spawn_future_local(async move {
            let on = move |a| {
                let Some(w) = w.upgrade() else { return };
                let token = tray::take_token();
                match a {
                    tray::Action::Open => {
                        if let Some(t) = token {
                            w.set_startup_id(&t);
                        }
                        w.present();
                    }
                    tray::Action::QuickAccess => q.show(token),
                    tray::Action::Lock => m.lock(),
                    tray::Action::Quit => quit_window(&w, &qt),
                }
            };
            *t.borrow_mut() = tray::start(on, move || native::app_unlocked(&m2)).await;
        });
    }
    let quick_action = gio::SimpleAction::new("quick-access", None);
    let q = quick.clone();
    // From a second launch: GApplication hands its activation token to this one as the startup id already.
    quick_action.connect_activate(move |_, _| q.show(None));
    app.add_action(&quick_action);
    let q = quick.clone();
    // Settings shows the desktop's answer.
    let m = model.clone();
    glib::spawn_future_local(shortcut::bind(move |token| q.show(token), move || m.redraw()));
    // Settings says whether Quick Access types here.
    let m = model.clone();
    glib::spawn_future_local(autotype::detect(move || m.redraw()));
    let m = model.clone();
    glib::spawn_future_local(async move {
        m.check_fingerprint().await;
        if m.settings.borrow().face_unlock {
            m.check_face().await;
        }
    });
    guard_exit(app, &window, &model);
    // The item last selected (saved a moment after the selection settles) isn't lost to a quick quit.
    let m = model.clone();
    app.connect_shutdown(move |_| {
        m.settings.borrow().save_now();
        // Docks keep the last count they heard.
        tray::badge(0);
    });
    // Quit was chosen over a Secret Key kept only in memory; asked again once the window is shown again.
    let quit_anyway = Rc::new(std::cell::Cell::new(false));
    let (q, qt) = (quit_anyway.clone(), quitting.clone());
    window.connect_show(move |_| {
        q.set(false);
        qt.set(false);
        tray::set_background(false);
    });
    // Ask before quitting would lose an account; true while it asks. A dialog in front takes the window's close
    // (libadwaita closes the dialog instead), so a second Ctrl+Q dismisses it; a second SIGTERM leaves it up.
    let asking = Rc::new(std::cell::Cell::new(false));
    let ask_first: Rc<dyn Fn(&adw::ApplicationWindow) -> bool> = {
        let (m, quit_anyway, asking) = (model.clone(), quit_anyway.clone(), asking.clone());
        Rc::new(move |w| {
            // A signup or sign-in still waiting for the server: its account (and Emergency Kit) must not be lost.
            let adding = m.adding.get() > 0;
            // An import cut short leaves vaults made and files uploaded with none of the items that go with them.
            let importing = m.importing.get();
            // A Secret Key this computer couldn't store is gone once Plaintext quits: its Emergency Kit is the only copy.
            let unsaved: Vec<_> = m.known().into_iter().filter(|k| unsaved_kit(&m, &k.id)).collect();
            if !adding && !importing && (unsaved.is_empty() || quit_anyway.get()) {
                return false;
            }
            if asking.get() {
                return true;
            }
            let d = if adding || importing {
                // A dialog, as the Add account or Import dialog would cover a toast.
                let (heading, body) = if adding {
                    (t("Still adding your account"), t("Close Plaintext once that's done, so this computer keeps its Secret Key."))
                } else {
                    (t("Still importing"), t("Close Plaintext once the import is done, so nothing is left half-imported. Stopping it ends it after the item it's on."))
                };
                let a = adw::AlertDialog::new(Some(heading), Some(body));
                a.add_response("ok", t("OK"));
                if importing {
                    // Its dialog may be gone (a lock closes it): stopping is offered here too.
                    a.add_response("stop", t("Stop importing"));
                    let m = m.clone();
                    a.connect_response(Some("stop"), move |_, _| m.stop_import());
                }
                a.present(Some(w));
                a
            } else {
                // The signup still on its kit step, or an account past it or added before (Settings has the kit then).
                let on_kit_step = m.kit_step.borrow().as_ref().is_some_and(|id| m.setup_account().as_ref() == Some(id) && unsaved.iter().any(|k| &k.id == id));
                let names = unsaved.iter().map(|k| k.name()).collect::<Vec<_>>().join(", ");
                let body = if on_kit_step {
                    tf("This computer couldn't store the Secret Key of {name}, so it's gone once Plaintext quits and you'll need the Emergency Kit to sign in again. Save the kit first, with Save as PDF or Print, on the Emergency Kit step or later in Settings → Accounts.", &[("name", &names)])
                } else {
                    tf("This computer couldn't store the Secret Key of {name}, so it's gone once Plaintext quits and you'll need the Emergency Kit to sign in again. Save the kit first, from Settings → Accounts while the account is unlocked.", &[("name", &names)])
                };
                let (q, w2) = (quit_anyway.clone(), w.clone());
                ui::confirm(w, t("Quit without saving the Emergency Kit?"), &body, t("Quit"), move || {
                    q.set(true);
                    // Once the dialog is done with its response; a dialog SIGTERM asked over would take the close.
                    let w2 = w2.clone();
                    glib::idle_add_local_once(move || {
                        close_dialogs(&w2);
                        w2.close();
                    });
                })
            };
            asking.set(true);
            let a = asking.clone();
            d.connect_closed(move |_| a.set(false));
            // Asked by SIGTERM, it may be behind other windows.
            w.present();
            true
        })
    };
    // SIGTERM (a logout or shutdown that doesn't wait, `kill`) closes as Ctrl+Q does, over any dialog that's up.
    let (w, ask, qt) = (window.downgrade(), ask_first.clone(), quitting.clone());
    glib_unix::unix_signal_add_local(libc::SIGTERM, move || {
        let Some(w) = w.upgrade() else { return glib::ControlFlow::Continue };
        // Hidden, it's quitting and waits for the server with nothing left to lose: no waiting for it then.
        if !w.is_visible() && !tray::background() {
            std::process::exit(0);
        }
        if !ask(&w) {
            close_dialogs(&w);
            qt.set(true);
            w.close();
            if w.is_visible() {
                qt.set(false);
            }
        }
        glib::ControlFlow::Continue
    });
    // May the window hide in the tray? Not mid-signup, sign-in or import.
    let m = model.clone();
    let tray_ready = Rc::new(move || tray::shown() && m.settings.borrow().keep_running && m.adding.get() == 0 && !m.importing.get() && !m.busy() && m.screen() != Screen::Onboarding);
    let (m, q) = (model.clone(), quick.clone());
    let to_tray = Rc::new(move |w: &adw::ApplicationWindow, keep_copy: bool| {
        close_dialogs(w);
        q.hide();
        if m.settings.borrow().lock_on_close {
            m.lock_and(keep_copy);
        }
        tray::set_background(true);
        w.set_visible(false);
    });
    // *Minimize after copying*: out of the way, still running, so the paste is served and the copy cleared on time. Once
    // the copy is offered from this window while it has the focus, as Wayland wants, and only if it still is Plaintext's.
    let (w, ready, hide) = (window.downgrade(), tray_ready.clone(), to_tray.clone());
    model.hooks.borrow_mut().copied = Some(Box::new(move || {
        let (w, ready, hide) = (w.clone(), ready.clone(), hide.clone());
        glib::idle_add_local_once(move || {
            let Some(w) = w.upgrade() else { return };
            if !model::clipboard().is_some_and(|c| c.is_local()) {
                return;
            }
            if ui::minimizes(&w) {
                w.minimize();
            } else if w.visible_dialog().is_none() && ready() {
                // A tiling desktop: the tray instead, but never over a dialog, which hiding would close.
                hide(&w, true);
            }
        });
    }));
    // Closing the window quits: lock first, so the clipboard is cleared and sessions nothing can resume end.
    let (m, app, qa) = (model.clone(), app.clone(), quit_anyway.clone());
    window.connect_close_request(move |w| {
        // With a tray to come back from (Settings → Quick Access): hidden, and Quit in the tray's menu closes for real.
        // Not mid-signup, sign-in or import. It stays unlocked, so paired browsers keep filling (they ask this process,
        // which a lock here would lock for them too): the idle time (from the last key or pointer move in the window;
        // the browsers' requests don't count), a screen lock, sleep and the tray's Lock still lock it. With "Lock when
        // the window closes" (`lock_on_close`) it's locked as a screen lock would; its sessions stay, as after any lock.
        // Dialogs close either way: one left over a hidden window would come back, stale, with it.
        let quit = quitting.get() || qa.get();
        if !quit && tray_ready() {
            to_tray(w, false);
            return glib::Propagation::Stop;
        }
        // Quitting for real from here: hidden now means closing, not the tray (`native::shown`, `guard_exit`).
        tray::set_background(false);
        if ask_first(w) {
            // Asked, with the window up: Cancel leaves it, and the next close goes to the tray again.
            quitting.set(false);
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
    if !hidden {
        window.present();
        return model;
    }
    tray::set_background(true);
    let w = window.downgrade();
    glib::spawn_future_local(async move {
        // At login the panel may start after the app. Without a tray, nothing would bring the window up.
        for _ in 0..60 {
            glib::timeout_future(std::time::Duration::from_millis(250)).await;
            if tray::shown() || !tray::background() {
                return;
            }
        }
        if let Some(w) = w.upgrade() {
            w.present();
        }
    });
    model
}

/// Activity for auto-lock (any key or pointer move) and Ctrl+L, on the window and on each dialog as it shows: an
/// adw::Dialog that's up keeps both from the window's own controllers and shortcuts. Once per widget (a dialog shows
/// again when the one over it closes).
fn watch_input(w: &impl IsA<gtk::Widget>, model: &Rc<Model>) {
    let watched = w.observe_controllers().iter::<glib::Object>().any(|c| c.is_ok_and(|c| c.downcast_ref::<gtk::EventController>().is_some_and(|c| c.name().as_deref() == Some("activity"))));
    if watched {
        return;
    }
    let keys = gtk::EventControllerKey::new();
    keys.set_name(Some("activity"));
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let m = model.clone();
    keys.connect_key_pressed(move |_, _, _, _| {
        m.touch();
        glib::Propagation::Proceed
    });
    w.add_controller(keys);
    let motion = gtk::EventControllerMotion::new();
    let m = model.clone();
    motion.connect_motion(move |_, _, _| m.touch());
    w.add_controller(motion);
    let lock = gtk::ShortcutController::new();
    lock.set_propagation_phase(gtk::PropagationPhase::Capture);
    lock.add_shortcut(gtk::Shortcut::new(gtk::ShortcutTrigger::parse_string("<Control>l"), Some(gtk::NamedAction::new("win.lock"))));
    w.add_controller(lock);
}

/// Quit was chosen: close for real, not to the tray.
fn quit_window(w: &adw::ApplicationWindow, quitting: &std::cell::Cell<bool>) {
    // Settings and About have nothing to lose, and would take the close.
    for _ in 0..16 {
        let Some(d) = w.visible_dialog().filter(|d| d.is::<adw::PreferencesDialog>() || d.is::<adw::AboutDialog>()) else { break };
        d.force_close();
    }
    quitting.set(true);
    w.close();
    // A dialog took the close instead (libadwaita closes it), or Plaintext asked first: nothing is quitting.
    if w.is_visible() {
        quitting.set(false);
    }
}

/// What a link opens isn't shown under or over Settings, or the logins an earlier link asked about: neither has anything
/// to lose.
fn make_way(w: &adw::ApplicationWindow) {
    for _ in 0..2 {
        if let Some(d) = w.visible_dialog().filter(|d| d.is::<adw::PreferencesDialog>() || d.widget_name() == home::CODE_DIALOG) {
            d.close();
        }
    }
}

fn close_dialogs(w: &adw::ApplicationWindow) {
    // The shortcuts window is a window of its own, over the unlock screen otherwise.
    if let Some(h) = w.help_overlay() {
        h.set_visible(false);
    }
    for _ in 0..16 {
        let Some(d) = w.visible_dialog() else { break };
        d.force_close();
    }
}

/// This computer couldn't store the account's Secret Key and its Emergency Kit wasn't saved or printed: quitting loses
/// the key.
fn unsaved_kit(m: &Model, id: &str) -> bool {
    m.keys.unstored_secret_key(id).is_some_and(|sk| !kit::saved(&sk))
}

/// Ending the session or the process skips `close_request`, so while quitting would lose an account (a signup or
/// sign-in in flight, or a Secret Key kept only in memory with its kit unsaved) or cut an import short, Plaintext asks the session manager to
/// hold off a logout or shutdown (GNOME's, which names it and the reason) and holds a logind block inhibitor (`systemctl
/// poweroff` refuses with the reason); SIGTERM asks as closing does (`build`). A compositor that just exits, SIGKILL or
/// a forced shutdown still end it.
fn guard_exit(app: &adw::Application, window: &adw::ApplicationWindow, model: &Rc<Model>) {
    // The reason held, the session manager's cookie (0: none) and logind's lock.
    let held: Rc<std::cell::Cell<Option<&'static str>>> = Rc::default();
    let cookie = Rc::new(std::cell::Cell::new(0u32));
    let fd: Rc<RefCell<Option<std::os::fd::OwnedFd>>> = Rc::default();
    let check = {
        let (m, app, w) = (Rc::downgrade(model), app.clone(), window.downgrade());
        move || {
            let (Some(m), Some(w)) = (m.upgrade(), w.upgrade()) else { return };
            // Hidden, it's quitting: Quit was chosen, or nothing was at risk. In the tray it isn't.
            let want = if !w.is_visible() && !tray::background() {
                None
            } else if m.adding.get() > 0 {
                Some(t("Adding an account: its Secret Key isn't stored yet"))
            } else if m.known().iter().any(|k| unsaved_kit(&m, &k.id)) {
                Some(t("Save the Emergency Kit first: the Secret Key is only in memory"))
            } else if m.importing.get() {
                Some(t("Importing: stopping now would leave it half-imported"))
            } else {
                None
            };
            if want == held.get() {
                return;
            }
            held.set(want);
            // The new locks are taken before the old ones go, so nothing is unguarded in between.
            let old = cookie.replace(want.map_or(0, |why| app.inhibit(Some(&w), gtk::ApplicationInhibitFlags::LOGOUT, Some(why))));
            if old != 0 {
                app.uninhibit(old);
            }
            let Some(why) = want else {
                fd.borrow_mut().take();
                return;
            };
            let (held, fd) = (held.clone(), fd.clone());
            glib::spawn_future_local(async move {
                let got = logind_inhibit("shutdown", why, "block").await;
                // Only while still wanted for this reason: a lock that lands after the risk passed would block shutdowns.
                if got.is_some() && held.get() == Some(why) {
                    *fd.borrow_mut() = got;
                }
            });
        }
    };
    let check = Rc::new(check);
    let c = check.clone();
    model.hooks.borrow_mut().at_risk = Some(Box::new(move || c()));
    // ponytail: polled, not hooked into every place a Secret Key, kit or import changes; a second at most behind.
    glib::timeout_add_seconds_local(1, move || {
        check();
        glib::ControlFlow::Continue
    });
}

fn add_actions(app: &adw::Application, window: &adw::ApplicationWindow, model: &Rc<Model>, home: &Rc<RefCell<Option<home::Home>>>, quitting: &Rc<std::cell::Cell<bool>>) {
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
    action("new-item", &["<Control>n"], Box::new(move || if u() { editor::new_item(&w, &m, "") }));
    let (m, w, u) = (model.clone(), window.clone(), unlocked.clone());
    action("edit", &["<Control>e"], Box::new(move || if u() { home::edit_selected(&w, &m) }));
    let (h, u, m, w) = (home.clone(), unlocked.clone(), model.clone(), window.clone());
    action(
        "find",
        &["<Control>f"],
        Box::new(move || {
            // Not from inside a dialog (the editor): the list behind it stays as it is.
            if u() && w.visible_dialog().is_none() && let Some(h) = h.borrow().as_ref() {
                // On a page (the Inbox, say): back to the items first.
                if m.page.get().is_some() {
                    h.open(None);
                    // Back to Watchtower: its check waited while the page was up (the sidebar's rows do the same).
                    if *m.filter.borrow() == model::Filter::Watchtower {
                        m.breaches_wanted();
                    }
                }
                h.find();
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
                m.copy_shown(&r, "password");
            }
        }),
    );
    // ⌃A selects the text in a field other than the search; otherwise every item the list shows.
    let (h, w, u) = (home.clone(), window.clone(), unlocked.clone());
    action(
        "select-all",
        &["<Control>a"],
        Box::new(move || {
            let focus = gtk::prelude::GtkWindowExt::focus(&w);
            let search = h.borrow().as_ref().map(|h| h.search.clone());
            let in_search = focus.as_ref().zip(search.as_ref()).is_some_and(|(f, s)| f.is_ancestor(s));
            if !in_search && let Some(f) = &focus {
                if let Some(t) = f.downcast_ref::<gtk::Text>() {
                    return t.select_region(0, -1);
                }
                if let Some(t) = f.downcast_ref::<gtk::TextView>() {
                    let b = t.buffer();
                    return b.select_range(&b.start_iter(), &b.end_iter());
                }
                if let Some(l) = f.downcast_ref::<gtk::Label>().filter(|l| l.is_selectable()) {
                    return l.select_region(0, -1);
                }
            }
            if u() && w.visible_dialog().is_none() && let Some(h) = h.borrow().as_ref() {
                h.select_all();
            }
        }),
    );
    let (m, u) = (model.clone(), unlocked.clone());
    action("copy-username", &["<Control><Shift>c"], Box::new(move || if u() && let Some(r) = m.selected.borrow().clone() { m.copy_shown(&r, "username") }));
    let (m, u) = (model.clone(), unlocked.clone());
    action("copy-code", &["<Control><Alt>c"], Box::new(move || if u() && let Some(r) = m.selected.borrow().clone() { m.copy_shown(&r, "totp") }));
    let (h, u) = (home.clone(), unlocked.clone());
    action(
        "inbox",
        &["<Control>i"],
        Box::new(move || {
            if u() && let Some(h) = h.borrow().as_ref() {
                h.open(Some(model::Page::Inbox));
            }
        }),
    );
    // An agent's session waiting for approval: its desktop notification opens the Inbox (`Model::set_approvals`).
    let show_inbox = gio::SimpleAction::new("show-inbox", None);
    let w = window.downgrade();
    show_inbox.connect_activate(move |_, _| {
        if let Some(w) = w.upgrade() {
            w.present();
            let _ = WidgetExt::activate_action(&w, "win.inbox", None);
        }
    });
    app.add_action(&show_inbox);
    let m = model.clone();
    action("lock", &["<Control>l"], Box::new(move || m.lock()));
    let (m, u) = (model.clone(), unlocked.clone());
    action("sync", &["F5", "<Control>r"], Box::new(move || if u() { m.sync_all(true) }));
    // F5 before anything inside gets it: with the item list or the sidebar focused, the search's typing-anywhere
    // capture took it, so it synced only from the item pane (Ctrl+R, with its modifier, always worked).
    let f5 = gtk::ShortcutController::new();
    f5.set_propagation_phase(gtk::PropagationPhase::Capture);
    f5.add_shortcut(gtk::Shortcut::new(gtk::ShortcutTrigger::parse_string("F5"), Some(gtk::NamedAction::new("win.sync"))));
    window.add_controller(f5);
    let (m, w, u) = (model.clone(), window.clone(), unlocked.clone());
    action("settings", &["<Control>comma"], Box::new(move || if u() { settings::settings(&w, &m, None) }));
    let (m, w, u) = (model.clone(), window.clone(), unlocked.clone());
    action("import", &[], Box::new(move || if u() { settings::import_dialog(w.upcast_ref(), &m) }));
    let (m, w) = (model.clone(), window.clone());
    action("feedback", &[], Box::new(move || ui::send_feedback(&w, &m)));
    let (m, w) = (model.clone(), window.clone());
    action("about", &[], Box::new(move || about(&w, &m)));
    let quit = gio::SimpleAction::new("quit", None);
    let (w, q) = (window.clone(), quitting.clone());
    quit.connect_activate(move |_, _| quit_window(&w, &q));
    app.add_action(&quit);
    app.set_accels_for_action("app.quit", &["<Control>q"]);
    // Ctrl+?: every shortcut above, and the list's own.
    let keys = shortcuts_window();
    // A window of its own: the app's Lock and Quit reach it only through the main window.
    let forward = gtk::ShortcutController::new();
    for (accel, action) in [("<Control>l", "win.lock"), ("<Control>q", "app.quit")] {
        let w = window.downgrade();
        let to = gtk::CallbackAction::new(move |_, _| {
            if let Some(w) = w.upgrade() {
                let _ = gtk::prelude::WidgetExt::activate_action(&w, action, None);
            }
            glib::Propagation::Stop
        });
        forward.add_shortcut(gtk::Shortcut::new(gtk::ShortcutTrigger::parse_string(accel), Some(to)));
    }
    keys.add_controller(forward);
    window.set_help_overlay(Some(&keys));
    app.set_accels_for_action("win.show-help-overlay", &["<Control>question"]);
}

/// What the shortcuts window lists, by group: `add_actions`' accelerators and the item list's keys.
const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    (
        /* i18n */ "Items",
        &[
            ("<Control>f", /* i18n */ "Search (or just start typing)"),
            ("Up Down", /* i18n */ "Previous or next item"),
            ("Return", /* i18n */ "Open the item (in the search, the first match)"),
            ("<Shift>Up <Shift>Down", /* i18n */ "Select a range (also Shift+click; Ctrl+click adds one)"),
            ("<Control>n", /* i18n */ "New item"),
            ("<Control>e", /* i18n */ "Edit the item"),
            ("<Control>s", /* i18n */ "Save, in the editor"),
            ("<Control>a", /* i18n */ "Select every item in the list"),
            ("Escape", /* i18n */ "Back from an earlier version, to one item, or clear the search"),
        ],
    ),
    (/* i18n */ "Copy from the item", &[("<Control>c", /* i18n */ "Password"), ("<Control><Shift>c", /* i18n */ "Username"), ("<Control><Alt>c", /* i18n */ "One-time code")]),
    (
        "Plaintext",
        &[
            ("<Control>i", /* i18n */ "Inbox"),
            ("F5 <Control>r", /* i18n */ "Sync now"),
            ("<Control>comma", /* i18n */ "Settings"),
            ("<Control>question", /* i18n */ "Keyboard shortcuts"),
            ("<Control>l", /* i18n */ "Lock"),
            ("<Control>q", /* i18n */ "Quit"),
        ],
    ),
];

fn shortcuts_window() -> gtk::ShortcutsWindow {
    let esc = |t: &str| glib::markup_escape_text(t).to_string();
    let mut xml = String::from(r#"<interface><object class="GtkShortcutsWindow" id="shortcuts"><child><object class="GtkShortcutsSection"><property name="section-name">main</property>"#);
    for (title, keys) in SHORTCUTS {
        xml += &format!(r#"<child><object class="GtkShortcutsGroup"><property name="title">{}</property>"#, esc(t(title)));
        for (accel, what) in *keys {
            xml += &format!(r#"<child><object class="GtkShortcutsShortcut"><property name="accelerator">{}</property><property name="title">{}</property></object></child>"#, esc(accel), esc(t(what)));
        }
        xml += "</object></child>";
    }
    xml += "</object></child></object></interface>";
    gtk::Builder::from_string(&xml).object("shortcuts").expect("the shortcuts window")
}

fn about(w: &adw::ApplicationWindow, model: &Rc<Model>) {
    let a = adw::AboutDialog::new();
    a.add_link(t("Send Feedback…"), &ui::feedback_mail(model).url);
    a.set_application_name("Plaintext");
    a.set_application_icon(APP_ID);
    a.set_version(env!("CARGO_PKG_VERSION"));
    a.set_website("https://getplaintext.org");
    a.set_issue_url("https://github.com/backmeupplz/plaintext/issues");
    a.set_license_type(gtk::License::MitX11);
    // its links too, in an AppImage (ui::appimage_launch) and through ui::launch (a language chosen in Settings stays out
    // of the browser); Send Feedback… as everywhere else, with its fallback
    let (m, win) = (model.clone(), w.clone());
    a.connect_activate_link(move |a, uri| {
        if uri.starts_with("mailto:") {
            // Closed first, so the window's toast isn't hidden under it when no mail app opens.
            a.close();
            ui::send_feedback(&win, &m);
            return true;
        }
        if !ui::appimage_launch(uri) {
            ui::launch(&win, uri, |_| {});
        }
        true
    });
    let note = t(
        "Plaintext uses post-quantum cryptography: ML-KEM-768 with X25519 to seal vault keys, ML-DSA-65 with Ed25519 for signatures, and X25519MLKEM768 for HTTPS. Plaintext Cloud or your own server keeps your vaults only as ciphertext, so nobody who breaks in can read them or crack your password offline. The server still sees usernames, device names, IP addresses, who shares which vault, item counts, sizes and timing.",
    );
    // Each server's version above the note, as each answers (`/v1/info`).
    let mut servers: Vec<String> = vec![];
    for k in model.known() {
        if !servers.contains(&k.server) {
            servers.push(k.server);
        }
    }
    let versions: Rc<RefCell<Vec<Option<String>>>> = Rc::new(RefCell::new(vec![None; servers.len()]));
    let show = {
        let (a, servers, versions) = (a.downgrade(), servers.clone(), versions.clone());
        move || {
            let Some(a) = a.upgrade() else { return };
            let lines: Vec<String> = servers.iter().zip(versions.borrow().iter()).map(|(s, v)| glib::markup_escape_text(&server_line(s, v.as_deref(), servers.len() > 1)).to_string()).collect();
            // The comments are Pango markup (the note's link), and the server's own text mustn't add any.
            a.set_comments(&lines.into_iter().chain([note.to_string()]).collect::<Vec<_>>().join("\n\n"));
        }
    };
    show();
    let show = Rc::new(show);
    for (i, s) in servers.into_iter().enumerate() {
        let (m, versions, show) = (model.clone(), versions.clone(), show.clone());
        glib::spawn_future_local(async move {
            let r = m.call(move |_| plaintext_ffi::server_info(s)).await;
            versions.borrow_mut()[i] = Some(r.map_or_else(|_| t("Not reachable").to_string(), |i| i.version.chars().take(40).collect()));
            show();
        });
    }
    a.present(Some(w));
}

/// About's line for a server: its version, or that it's still being asked; with its host when there are several.
fn server_line(server: &str, version: Option<&str>, several: bool) -> String {
    let version = version.unwrap_or(t("Checking…"));
    match several {
        true => tf("Server {host}: {version}", &[("host", &server.split("://").last().unwrap_or(server)), ("version", &version)]),
        false => tf("Server version: {version}", &[("version", &version)]),
    }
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
                    if let Some(fd) = inhibit_with(&p, "sleep", "Locking before the computer sleeps", "delay").await {
                        *held.borrow_mut() = Some(fd);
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

/// A logind inhibitor lock, held until the fd is dropped. None when logind isn't there or polkit says no.
async fn logind_inhibit(what: &str, why: &str, mode: &str) -> Option<std::os::fd::OwnedFd> {
    let p = gio::DBusProxy::for_bus_future(gio::BusType::System, gio::DBusProxyFlags::NONE, None, LOGIN1, "/org/freedesktop/login1", "org.freedesktop.login1.Manager").await.ok()?;
    inhibit_with(&p, what, why, mode).await
}

async fn inhibit_with(manager: &gio::DBusProxy, what: &str, why: &str, mode: &str) -> Option<std::os::fd::OwnedFd> {
    let args = (what, "Plaintext", why, mode).to_variant();
    let (v, fds) = manager.call_with_unix_fd_list_future("Inhibit", Some(&args), gio::DBusCallFlags::NONE, 5000, None::<&gio::UnixFDList>).await.ok()?;
    fds?.get(v.get::<(glib::variant::Handle,)>()?.0.0).ok()
}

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

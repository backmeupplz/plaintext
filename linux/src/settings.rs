//! Settings: accounts (add, Emergency Kit again, sign out), security (fingerprint, auto-lock, clipboard) and the
//! list's order. The rest of the other apps' Settings (sharing, agents, import, add a device) follows them here.

use crate::model::Model;
use crate::onboarding::{fingerprint_missing, onboarding};
use crate::ui::{self, label, vbox};
use adw::prelude::*;
use gtk::glib;
use std::rc::Rc;

const AUTO_LOCK: [(u32, &str); 6] = [(1, "After 1 minute"), (5, "After 5 minutes"), (10, "After 10 minutes"), (30, "After 30 minutes"), (60, "After 1 hour"), (0, "Only when locked or closed")];
const CLIPBOARD: [(u32, &str); 4] = [(30, "After 30 seconds"), (90, "After 90 seconds"), (180, "After 3 minutes"), (0, "Never")];

pub fn settings(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>) {
    let d = adw::PreferencesDialog::new();
    d.set_title("Settings");
    let page = adw::PreferencesPage::new();
    d.add(&page);

    let accounts = adw::PreferencesGroup::new();
    accounts.set_title("Accounts");
    for k in model.known() {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(&k.username));
        row.set_subtitle(&glib::markup_escape_text(k.host()));
        let kit = ui::button("Emergency Kit", &["flat"]);
        kit.set_valign(gtk::Align::Center);
        if model.account(&k.id).is_none() {
            kit.set_sensitive(false);
            kit.set_tooltip_text(Some("Unlock this account to see its Emergency Kit"));
        }
        let (m, kk) = (model.clone(), k.clone());
        kit.connect_clicked(move |b| {
            // Only an open account's: whoever opened another one mustn't read this one's Secret Key.
            if m.locked.get() || m.account(&kk.id).is_none() {
                return;
            }
            match m.keys.secret_key(&kk.id) {
                Some(sk) => kit_dialog(b, &m, &sk, &kk.server, &kk.username),
                None => m.say("This computer lost its copy of the Secret Key. Sign in again with your Emergency Kit."),
            }
        });
        row.add_suffix(&kit);
        let out = ui::button("Sign out", &["flat", "error"]);
        out.set_valign(gtk::Align::Center);
        let (m, kk, dd) = (model.clone(), k.clone(), d.downgrade());
        out.connect_clicked(move |b| {
            let (m, id, dd) = (m.clone(), kk.id.clone(), dd.clone());
            ui::confirm(
                b,
                &format!("Sign out of {}?", kk.name()),
                "This computer forgets the account and its Secret Key. Signing in again needs your password and Emergency Kit.",
                "Sign out",
                move || {
                    if let Some(dd) = dd.upgrade() {
                        dd.close();
                    }
                    m.sign_out(&id);
                },
            );
        });
        row.add_suffix(&out);
        accounts.add(&row);
    }
    let add = adw::ActionRow::new();
    add.set_title("Add account");
    add.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
    add.set_activatable(true);
    let m = model.clone();
    add.connect_activated(move |r| {
        let a = adw::Dialog::new();
        a.set_content_width(520);
        a.set_content_height(680);
        // Escape mustn't skip the Emergency Kit of an account already made: only before that, or when it's done.
        a.set_can_close(false);
        let m2 = m.clone();
        a.connect_close_attempt(move |a| {
            if !m2.setup_pending() {
                a.force_close();
            }
        });
        let a2 = a.downgrade();
        let close: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(a) = a2.upgrade() {
                a.force_close();
            }
        });
        a.set_child(Some(&onboarding(&m, true, false, Some(close))));
        a.present(Some(r));
    });
    accounts.add(&add);
    page.add(&accounts);

    let security = adw::PreferencesGroup::new();
    security.set_title("Security");
    let finger = adw::SwitchRow::new();
    finger.set_title("Unlock with fingerprint");
    finger.set_active(model.settings.borrow().biometrics);
    finger.set_sensitive(false);
    security.add(&finger);
    {
        let (m, f) = (model.clone(), finger.clone());
        glib::spawn_future_local(async move {
            let s = m.check_fingerprint().await;
            match fingerprint_missing(&m, &s) {
                None => {
                    f.set_sensitive(true);
                    f.set_subtitle("Your session waits in your keyring until a finger you enrolled matches. Your password is never stored.");
                }
                Some(why) => f.set_subtitle(why),
            }
            f.connect_active_notify(move |f| m.biometrics_changed(f.is_active()));
        });
    }
    let face = adw::SwitchRow::new();
    face.set_title("Unlock with face");
    face.set_active(model.settings.borrow().face_unlock);
    face.set_sensitive(false);
    security.add(&face);
    {
        let (m, f) = (model.clone(), face.clone());
        glib::spawn_future_local(async move {
            let why = m.check_face().await;
            let why = why.or((!m.keys.has_secret_service()).then_some("This computer has no keyring (Secret Service, such as GNOME Keyring or KWallet) to keep your session in."));
            match why {
                None => {
                    f.set_sensitive(true);
                    f.set_subtitle("Your system asks who you are: Howdy looks for your face, and the same prompt also takes your computer's password. Your session waits in your keyring until then.");
                }
                // Still shown when on, so it can be turned off.
                Some(why) => {
                    f.set_sensitive(f.is_active());
                    f.set_subtitle(&format!("Uses Howdy. {why}"));
                }
            }
            let off = why.is_some();
            f.connect_active_notify(move |f| {
                m.face_changed(f.is_active());
                // Turned off where it can't work: it can't come back on until it can.
                if off && !f.is_active() {
                    f.set_sensitive(false);
                }
            });
        });
    }
    let lock = adw::ComboRow::new();
    lock.set_title("Lock when idle");
    lock.set_subtitle("Plaintext also locks when you lock the screen.");
    lock.set_model(Some(&gtk::StringList::new(&AUTO_LOCK.map(|a| a.1))));
    let cur = model.settings.borrow().auto_lock_minutes;
    lock.set_selected(AUTO_LOCK.iter().position(|a| a.0 == cur).unwrap_or(2) as u32);
    let m = model.clone();
    lock.connect_selected_notify(move |r| {
        m.settings.borrow_mut().auto_lock_minutes = AUTO_LOCK[r.selected() as usize].0;
        m.save_settings();
    });
    security.add(&lock);
    let clip = adw::ComboRow::new();
    clip.set_title("Clear copied secrets");
    clip.set_model(Some(&gtk::StringList::new(&CLIPBOARD.map(|a| a.1))));
    let cur = model.settings.borrow().clipboard_seconds;
    clip.set_selected(CLIPBOARD.iter().position(|a| a.0 == cur).unwrap_or(1) as u32);
    let m = model.clone();
    clip.connect_selected_notify(move |r| {
        m.settings.borrow_mut().clipboard_seconds = CLIPBOARD[r.selected() as usize].0;
        m.save_settings();
    });
    security.add(&clip);
    page.add(&security);

    let items = adw::PreferencesGroup::new();
    items.set_title("Items");
    let recent = adw::SwitchRow::new();
    recent.set_title("Most recently changed first");
    recent.set_active(model.settings.borrow().sort_recent);
    let m = model.clone();
    recent.connect_active_notify(move |r| {
        m.settings.borrow_mut().sort_recent = r.is_active();
        m.save_settings();
        m.reload();
    });
    items.add(&recent);
    page.add(&items);
    d.present(Some(parent));
}

/// The Emergency Kit again: save as PDF, print, or copy as text.
pub fn kit_dialog(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>, sk: &str, server: &str, username: &str) {
    let d = adw::Dialog::new();
    d.set_title("Emergency Kit");
    d.set_content_width(460);
    let body = vbox(14);
    body.append(&label("Your Secret Key and your password together open your account. Keep this kit somewhere safe.", &["muted"]));
    body.append(&label(sk, &["code", "monospace", "secret-key"]));
    let save = ui::pill("Save as PDF", false);
    let print = ui::pill("Print", false);
    let copy = ui::pill("Copy as text", false);
    body.append(&save);
    body.append(&print);
    body.append(&copy);
    let (m, s, sv, u) = (model.clone(), sk.to_string(), server.to_string(), username.to_string());
    save.connect_clicked(move |b| {
        let epoch = m.epoch();
        let fd = gtk::FileDialog::new();
        fd.set_initial_name(Some(&format!("Plaintext Emergency Kit - {u}.pdf")));
        let win = b.root().and_downcast::<gtk::Window>();
        let (m, s, sv, u) = (m.clone(), s.clone(), sv.clone(), u.clone());
        fd.save(win.as_ref(), gtk::gio::Cancellable::NONE, move |r| {
            // Not after a lock meanwhile.
            let Some(path) = r.ok().and_then(|f| f.path()).filter(|_| m.epoch() == epoch && !m.locked.get()) else { return };
            if crate::kit::save(&path, &s, &sv, &u) {
                m.toast("Emergency Kit saved")
            } else {
                m.say("Couldn't save the Emergency Kit there. Try another place.")
            }
        });
    });
    let (s, sv, u) = (sk.to_string(), server.to_string(), username.to_string());
    print.connect_clicked(move |b| {
        if let Some(win) = b.root().and_downcast::<gtk::Window>() {
            crate::kit::print(&win, &s, &sv, &u);
        }
    });
    let (m, s, sv, u) = (model.clone(), sk.to_string(), server.to_string(), username.to_string());
    copy.connect_clicked(move |_| m.copy(&crate::kit::text(&s, &sv, &u), "Emergency Kit", true));
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&ui::page_body(&body, 460)));
    d.set_child(Some(&tv));
    d.present(Some(parent));
}

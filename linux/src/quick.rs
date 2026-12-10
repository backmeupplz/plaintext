//! Quick Access: a small search window over every unlocked account, from the tray's menu or the shortcut, above
//! whatever app is in front, to copy a login's username, password or one-time code. It doesn't type into other apps:
//! Wayland gives no app a way to (Auto-Type), so copying is the whole of it on Linux. Locked, it shows nothing of the
//! vaults and offers the main window to unlock. It closes when it loses the focus, after a copy, with Escape and when
//! Plaintext locks, and keeps nothing drawn while hidden.

use crate::model::{ItemRef, Model};
use crate::ui::{self, label, vbox};
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::ItemSummary;
use std::cell::RefCell;
use std::rc::Rc;

/// Rows shown at most: it's for finding one login fast.
const ROWS: usize = 30;

pub struct Quick {
    window: adw::Window,
    search: gtk::SearchEntry,
    list: gtk::ListBox,
    locked: gtk::Box,
    rows: RefCell<Vec<ItemSummary>>,
    model: Rc<Model>,
    main: glib::WeakRef<adw::ApplicationWindow>,
}

/// What a search shows: logins and anything else with something to copy.
fn copyable(s: &ItemSummary) -> bool {
    s.has_username || s.has_password || s.has_totp
}

/// Which field a key copies from the selected row.
fn field_for(key: gtk::gdk::Key, state: gtk::gdk::ModifierType) -> Option<&'static str> {
    use gtk::gdk::{Key, ModifierType as M};
    let ctrl = state.contains(M::CONTROL_MASK);
    match key {
        Key::Return | Key::KP_Enter => Some("password"),
        Key::c | Key::C if ctrl && state.contains(M::ALT_MASK) => Some("totp"),
        Key::c | Key::C if ctrl && state.contains(M::SHIFT_MASK) => Some("username"),
        Key::c | Key::C if ctrl => Some("password"),
        _ => None,
    }
}

impl Quick {
    /// Not the application's: hidden, it mustn't keep the app running once the main window has closed.
    pub fn new(model: &Rc<Model>, main: &adw::ApplicationWindow) -> Rc<Quick> {
        let window = adw::Window::builder().title("Plaintext Quick Access").default_width(520).default_height(440).resizable(false).hide_on_close(true).build();
        let body = vbox(10);
        body.set_margin_top(12);
        body.set_margin_bottom(12);
        body.set_margin_start(12);
        body.set_margin_end(12);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search Plaintext"));
        search.update_property(&[gtk::accessible::Property::Label("Search Plaintext")]);
        body.append(&search);
        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::Browse);
        let scroll = gtk::ScrolledWindow::builder().child(&list).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
        body.append(&scroll);
        let locked = vbox(12);
        locked.set_valign(gtk::Align::Center);
        locked.set_vexpand(true);
        locked.append(&label("Plaintext is locked.", &["title-3"]));
        let unlock = ui::pill("Unlock in Plaintext", true);
        unlock.set_halign(gtk::Align::Center);
        locked.append(&unlock);
        body.append(&locked);
        body.append(&label("Enter or Ctrl+C copies the password, Ctrl+Shift+C the username and Ctrl+Alt+C the one-time code. Quick Access copies; it can't type into other apps on Linux.", &["muted", "caption"]));
        window.set_content(Some(&body));
        let q = Rc::new(Quick { window, search, list, locked, rows: RefCell::default(), model: model.clone(), main: main.downgrade() });

        let w = Rc::downgrade(&q);
        q.search.connect_search_changed(move |_| {
            // Not for the search emptied as it hides: nothing is drawn in a hidden window, and that isn't activity.
            if let Some(q) = w.upgrade().filter(|q| q.window.is_visible()) {
                q.model.touch();
                q.fill();
            }
        });
        let w = Rc::downgrade(&q);
        q.search.connect_stop_search(move |_| {
            if let Some(q) = w.upgrade() {
                q.hide();
            }
        });
        // Arrow keys move through the rows while typing goes on in the search.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = Rc::downgrade(&q);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(q) = w.upgrade() else { return glib::Propagation::Proceed };
            q.model.touch();
            use gtk::gdk::Key;
            match key {
                Key::Escape => {
                    q.hide();
                    return glib::Propagation::Stop;
                }
                Key::Down | Key::Up => {
                    let n = q.rows.borrow().len() as i32;
                    let at = q.list.selected_row().map_or(-1, |r| r.index());
                    let to = if key == Key::Down { (at + 1).min(n - 1) } else { (at - 1).max(0) };
                    if let Some(r) = q.list.row_at_index(to) {
                        // The typing stays in the search.
                        q.list.select_row(Some(&r));
                    }
                    return glib::Propagation::Stop;
                }
                _ => {}
            }
            // ⌃C with text selected in the search copies that text, as anywhere else.
            if key == Key::c && state.contains(gtk::gdk::ModifierType::CONTROL_MASK) && q.search.selection_bounds().is_some() {
                return glib::Propagation::Proceed;
            }
            match field_for(key, state) {
                Some(f) => {
                    q.copy_selected(f);
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        });
        q.window.add_controller(keys);
        let w = Rc::downgrade(&q);
        q.list.connect_row_activated(move |_, r| {
            if let Some(q) = w.upgrade() {
                q.list.select_row(Some(r));
                q.copy_selected("password");
            }
        });
        // It goes when another window comes to the front.
        let w = Rc::downgrade(&q);
        q.window.connect_is_active_notify(move |win| {
            if !win.is_active()
                && win.is_visible()
                && let Some(q) = w.upgrade()
            {
                q.hide();
            }
        });
        let w = Rc::downgrade(&q);
        q.window.connect_hide(move |_| {
            if let Some(q) = w.upgrade() {
                q.clear();
            }
        });
        let w = Rc::downgrade(&q);
        unlock.connect_clicked(move |_| {
            if let Some(q) = w.upgrade() {
                q.hide();
                if let Some(m) = q.main.upgrade() {
                    m.present();
                }
            }
        });
        q
    }

    /// Open it, or bring it back with its search. `token`: the desktop's activation token for the key or click that
    /// asked, which Wayland wants before it gives the window the focus.
    pub fn show(&self, token: Option<String>) {
        let open = crate::native::app_unlocked(&self.model);
        self.locked.set_visible(!open);
        self.list.set_visible(open);
        self.search.set_visible(open);
        if open {
            self.fill();
        }
        if let Some(t) = token {
            self.window.set_startup_id(&t);
        }
        self.window.present();
        if open {
            self.search.grab_focus();
        }
    }

    pub fn hide(&self) {
        self.window.set_visible(false);
        self.clear();
    }

    /// Nothing of the vaults stays drawn in a hidden window.
    fn clear(&self) {
        self.search.set_text("");
        self.rows.borrow_mut().clear();
        while let Some(c) = self.list.first_child() {
            self.list.remove(&c);
        }
    }

    fn fill(&self) {
        while let Some(c) = self.list.first_child() {
            self.list.remove(&c);
        }
        if !crate::native::app_unlocked(&self.model) {
            self.rows.borrow_mut().clear();
            return;
        }
        let rows: Vec<ItemSummary> = self.model.core.items(None, None, self.search.text().to_string(), false).into_iter().filter(copyable).take(ROWS).collect();
        let many = self.model.known().len() > 1;
        for s in &rows {
            let row = adw::ActionRow::new();
            row.set_title(&glib::markup_escape_text(&s.title));
            let sub = if many { format!("{} · {}", s.subtitle, s.vault_name) } else { s.subtitle.clone() };
            row.set_subtitle(&glib::markup_escape_text(sub.trim_start_matches(" · ")));
            row.set_activatable(true);
            for (on, icon, what, field) in [
                (s.has_username, "avatar-default-symbolic", "username", "username"),
                (s.has_password, "dialog-password-symbolic", "password", "password"),
                (s.has_totp, "preferences-system-time-symbolic", "one-time code", "totp"),
            ] {
                if !on {
                    continue;
                }
                let b = ui::icon_button(icon, &format!("Copy the {what} of {}", s.title));
                let (m, r, win) = (self.model.clone(), ItemRef { account: s.account_id.clone(), vault: s.vault_id.clone(), item: s.id.clone() }, self.window.downgrade());
                b.connect_clicked(move |_| {
                    m.copy_field(&r, field);
                    if let Some(w) = win.upgrade() {
                        glib::idle_add_local_once(move || w.set_visible(false));
                    }
                });
                row.add_suffix(&b);
            }
            self.list.append(&row);
        }
        *self.rows.borrow_mut() = rows;
        if let Some(r) = self.list.row_at_index(0) {
            self.list.select_row(Some(&r));
        }
    }

    fn copy_selected(&self, field: &str) {
        let Some(i) = self.list.selected_row().map(|r| r.index() as usize) else { return };
        let Some(s) = self.rows.borrow().get(i).cloned() else { return };
        if !crate::native::app_unlocked(&self.model) {
            return;
        }
        self.model.copy_field(&ItemRef { account: s.account_id, vault: s.vault_id, item: s.id }, field);
        // After the copy is offered, from this window while it has the focus (Wayland wants that).
        let w = self.window.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(w) = w.upgrade() {
                w.set_visible(false);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use gtk::gdk::{Key, ModifierType as M};

    #[test]
    fn keys_copy_the_field_they_name() {
        assert_eq!(super::field_for(Key::Return, M::empty()), Some("password"));
        assert_eq!(super::field_for(Key::c, M::CONTROL_MASK), Some("password"));
        assert_eq!(super::field_for(Key::C, M::CONTROL_MASK | M::SHIFT_MASK), Some("username"));
        assert_eq!(super::field_for(Key::c, M::CONTROL_MASK | M::ALT_MASK), Some("totp"));
        assert_eq!(super::field_for(Key::c, M::empty()), None);
    }
}

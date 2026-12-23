//! Quick Access: a small search window over every unlocked account, from the tray's menu or the shortcut, above
//! whatever app is in front. Where the desktop lets it (autotype.rs), Enter types the login's username and password
//! into that app and Ctrl+Enter its one-time code, as on Windows; elsewhere, and over Plaintext's own window, Enter
//! copies the password. Ctrl+C, Ctrl+Shift+C and Ctrl+Alt+C copy the password, username and code. Locked, it shows
//! nothing of the vaults and offers the main window to unlock. It closes when it loses the focus, after a copy or a
//! type, with Escape and when Plaintext locks, and keeps nothing drawn while hidden.

use crate::l10n::{t, tf};
use crate::model::{ItemRef, Model};
use crate::ui::{self, label, vbox};
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::ItemSummary;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Rows shown at most: it's for finding one login fast.
const ROWS: usize = 30;

pub struct Quick {
    window: adw::Window,
    search: gtk::SearchEntry,
    list: gtk::ListBox,
    locked: gtk::Box,
    /// The keys' hint, and under it the copy keys (while it types) or why it doesn't type.
    hint: gtk::Label,
    more: gtk::Label,
    /// Enter types (opened over another app, on a desktop that lets it), rather than copies.
    typing: Cell<bool>,
    /// Enter is down (with Ctrl: the one-time code): it types once it's let go, so its repeats don't reach the app.
    enter: Cell<Option<bool>>,
    /// The keyboard layout of the last key pressed here, which the desktop portal types with.
    layout: Cell<Option<u32>>,
    /// Counts the times it opened: a type waiting for the keys to be let go is dropped once it opens again.
    opened: Cell<u32>,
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
        let window = adw::Window::builder().title(t("Plaintext Quick Access")).default_width(520).default_height(440).resizable(false).hide_on_close(true).build();
        let body = vbox(10);
        body.set_margin_top(12);
        body.set_margin_bottom(12);
        body.set_margin_start(12);
        body.set_margin_end(12);
        let search = ui::search_entry(t("Search Plaintext"));
        search.update_property(&[gtk::accessible::Property::Label(t("Search Plaintext"))]);
        body.append(&search);
        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::Browse);
        let scroll = gtk::ScrolledWindow::builder().child(&list).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
        body.append(&scroll);
        let locked = vbox(12);
        locked.set_valign(gtk::Align::Center);
        locked.set_vexpand(true);
        locked.append(&label(t("Plaintext is locked."), &["title-3"]));
        let unlock = ui::pill(t("Unlock in Plaintext"), true);
        unlock.set_halign(gtk::Align::Center);
        locked.append(&unlock);
        body.append(&locked);
        let hint = label("", &["muted", "caption"]);
        body.append(&hint);
        let more = label("", &["muted", "caption"]);
        body.append(&more);
        window.set_content(Some(&body));
        let q = Rc::new(Quick { window, search, list, locked, hint, more, typing: Cell::new(false), enter: Cell::new(None), layout: Cell::new(None), opened: Cell::new(0), rows: RefCell::default(), model: model.clone(), main: main.downgrade() });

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
        keys.connect_key_pressed(move |c, key, _, state| {
            let Some(q) = w.upgrade() else { return glib::Propagation::Proceed };
            q.model.touch();
            // The layout in use, from a key that differs between layouts: one they share (Enter, Tab, the modifiers)
            // reports the first.
            if let Some(e) = c.current_event().and_then(|e| e.downcast::<gtk::gdk::KeyEvent>().ok())
                && crate::autotype::layouts(e.keycode()) > 1
            {
                q.layout.set(Some(e.layout()));
            }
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
            if q.typing.get() && matches!(key, Key::Return | Key::KP_Enter) {
                if !state.contains(gtk::gdk::ModifierType::ALT_MASK) {
                    q.enter.set(Some(state.contains(gtk::gdk::ModifierType::CONTROL_MASK)));
                }
                return glib::Propagation::Stop;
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
        let w = Rc::downgrade(&q);
        keys.connect_key_released(move |_, key, _, _| {
            if let Some(q) = w.upgrade()
                && matches!(key, gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter)
                && let Some(ctrl) = q.enter.take()
            {
                q.type_selected(ctrl);
            }
        });
        q.window.add_controller(keys);
        let w = Rc::downgrade(&q);
        q.list.connect_row_activated(move |_, r| {
            if let Some(q) = w.upgrade() {
                q.list.select_row(Some(r));
                if q.typing.get() {
                    q.type_selected(false);
                } else {
                    q.copy_selected("password");
                }
            }
        });
        // It goes when another window comes to the front.
        let w = Rc::downgrade(&q);
        q.window.connect_is_active_notify(move |win| {
            let Some(q) = w.upgrade() else { return };
            if win.is_active() {
                q.model.clipboard_focus();
            } else if win.is_visible() {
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
        // A login still typing would type into the search.
        crate::autotype::stop();
        self.opened.set(self.opened.get() + 1);
        let open = crate::native::app_unlocked(&self.model);
        // Over Plaintext's own window there's nothing to type into. Shown again while open, it keeps what it had.
        if !self.window.is_visible() {
            self.typing.set(crate::autotype::available() && !crate::autotype::plaintext_in_front());
        }
        let typing = self.typing.get();
        self.enter.set(None);
        if !self.window.is_visible() {
            self.layout.set(None);
        }
        self.hint.set_text(if typing { t("Enter types the login into the app you were in, and Ctrl+Enter its one-time code.") } else { t("Enter or Ctrl+C copies the password, Ctrl+Shift+C the username and Ctrl+Alt+C the one-time code.") });
        let more = if typing {
            t("Ctrl+C copies the password, Ctrl+Shift+C the username and Ctrl+Alt+C the one-time code.")
        } else if crate::autotype::available() || !crate::autotype::wayland() {
            ""
        } else {
            t("Your desktop doesn't let apps type into other apps.")
        };
        self.more.set_text(more);
        self.more.set_visible(!more.is_empty());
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
            let sub = if many { format!("{} · {}", s.subtitle, crate::sharing::vault_name(&s.vault_name)) } else { s.subtitle.clone() };
            row.set_subtitle(&glib::markup_escape_text(sub.trim_start_matches(" · ")));
            row.set_activatable(true);
            for (on, icon, what, field) in [
                (s.has_username, "avatar-default-symbolic", /* i18n */ "Copy the username of {title}", "username"),
                (s.has_password, "dialog-password-symbolic", /* i18n */ "Copy the password of {title}", "password"),
                (s.has_totp, "preferences-system-time-symbolic", /* i18n */ "Copy the one-time code of {title}", "totp"),
            ] {
                if !on {
                    continue;
                }
                let b = ui::icon_button(icon, &tf(what, &[("title", &s.title)]));
                let (m, r, win) = (self.model.clone(), ItemRef { account: s.account_id.clone(), vault: s.vault_id.clone(), item: s.id.clone() }, self.window.downgrade());
                b.connect_clicked(move |_| {
                    m.copy_quick(&r, field);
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

    /// Type the selected login (`ctrl`: its one-time code; Enter on an item with only a code types that) into the app
    /// below, once the keys of the shortcut are let go: a held Ctrl would make the keys shortcuts there.
    fn type_selected(self: &Rc<Self>, ctrl: bool) {
        let Some(i) = self.list.selected_row().map(|r| r.index() as usize) else { return };
        let Some(s) = self.rows.borrow().get(i).cloned() else { return };
        let login = s.has_username || s.has_password;
        let code = match (ctrl, login, s.has_totp) {
            (true, true, true) | (false, false, true) => true,
            (false, true, _) => false,
            _ => return,
        };
        // One at a time (one stopped, by Quick Access opening again, doesn't count).
        if crate::autotype::busy() {
            return;
        }
        let r = ItemRef { account: s.account_id, vault: s.vault_id, item: s.id };
        let (q, opened) = (self.clone(), self.opened.get());
        glib::spawn_future_local(async move {
            for _ in 0..60 {
                if !q.window.is_visible() || !q.held() {
                    break;
                }
                glib::timeout_future(std::time::Duration::from_millis(50)).await;
            }
            // It closed meanwhile (it lost the focus) or opened again, or Plaintext locked.
            if !q.window.is_visible() || q.opened.get() != opened || !crate::native::app_unlocked(&q.model) {
                return;
            }
            q.hide();
            if q.held() {
                return crate::autotype::tell(t("A key was still held, so Plaintext typed nothing. Let go of it and try again."));
            }
            crate::autotype::run(q.model.clone(), r, code, q.layout.get()).await;
        });
    }

    /// Ctrl, Shift, Alt or Super is down.
    fn held(&self) -> bool {
        use gtk::gdk::ModifierType as M;
        let keyboard = WidgetExt::display(&self.window).default_seat().and_then(|s| s.keyboard());
        keyboard.is_some_and(|k| k.modifier_state().intersects(M::CONTROL_MASK | M::SHIFT_MASK | M::ALT_MASK | M::SUPER_MASK | M::META_MASK))
    }

    fn copy_selected(&self, field: &str) {
        let Some(i) = self.list.selected_row().map(|r| r.index() as usize) else { return };
        let Some(s) = self.rows.borrow().get(i).cloned() else { return };
        if !crate::native::app_unlocked(&self.model) {
            return;
        }
        self.model.copy_quick(&ItemRef { account: s.account_id, vault: s.vault_id, item: s.id }, field);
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

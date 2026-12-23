//! The lock screen: the fingerprint right away when it's set up (waiting out another app that holds the reader),
//! the face (Howdy, through the system's prompt) on a click, the password below them, and *Sign in with your
//! Emergency Kit* behind a fingerprint when there's a reader (whoever opens one account reaches the app-wide settings).

use crate::face;
use crate::fprint::{Outcome, Reader, Verify};
use crate::l10n::{lookup, t, tf};
use crate::model::{Model, error_text};
use crate::onboarding::{KeyFinish, key_step, onboarding};
use crate::ui::{self, boxed_list, label, set_note, vbox};
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::PlaintextError;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use zeroize::Zeroizing;

/// The wordmark's size (pt) on the lock screen, and in a short window.
const LARGE_MARK: u32 = 34;
const SMALL_MARK: u32 = 20;
/// What the lock screen says when its fingerprint is clicked while another app holds the reader.
const BUSY: &str = /* i18n */ "Another app is using the fingerprint reader. Plaintext listens once it's free.";

/// A short shake: that finger didn't match, or the reader wants another try.
fn shake(target: &gtk::Button) {
    // One at a time: a shake already under way says it.
    if target.has_css_class("shake") {
        return;
    }
    target.add_css_class("shake");
    let t = target.downgrade();
    glib::timeout_add_local_once(std::time::Duration::from_millis(450), move || {
        if let Some(t) = t.upgrade() {
            t.remove_css_class("shake");
        }
    });
}

pub fn unlock_screen(model: &Rc<Model>) -> gtk::Widget {
    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    // One calm column a little above the middle: the wordmark and whose vaults, the fingerprint (and the face) as
    // round targets, "or", the password. UI.md "Unlock" has the look.
    let column = vbox(0);
    column.add_css_class("lock-column");
    let mark = ui::wordmark(LARGE_MARK);
    column.append(&mark);

    let known = model.known();
    let locked = model.locked_accounts();
    let target: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(locked.first().or(known.first()).map(|k| k.id.clone())));
    let list = boxed_list();
    let password = adw::PasswordEntryRow::new();
    // Whose vaults these are, quietly: one account by name and server, several by name (and server when two
    // share a name).
    let unique = known.iter().all(|k| known.iter().filter(|o| o.username == k.username).count() == 1);
    let names: Vec<String> = known.iter().map(|k| if unique { k.username.clone() } else { k.name() }).collect();
    let who = match &names[..] {
        [_] => tf("{name} on {host}", &[("name", &known[0].username), ("host", &known[0].host())]),
        [rest @ .., last] => tf("{names} and {name}", &[("names", &rest.join(", ")), ("name", last)]),
        [] => String::new(),
    };
    let who = label(&who, &["muted", "lock-who"]);
    who.set_xalign(0.5);
    who.set_justify(gtk::Justification::Center);
    column.append(&who);
    if known.len() == 1 {
        password.set_title(t("Password"));
    } else {
        let names: Vec<String> = locked.iter().map(|k| k.name()).collect();
        let row = ui::combo_row();
        row.set_title(t("Account"));
        row.set_model(Some(&gtk::StringList::new(&names.iter().map(String::as_str).collect::<Vec<_>>())));
        let (tg, ids, pw) = (target.clone(), locked.clone(), password.clone());
        let set_title = move |i: usize| {
            if let Some(k) = ids.get(i) {
                *tg.borrow_mut() = Some(k.id.clone());
                pw.set_title(&glib::markup_escape_text(&tf("Password for {name}", &[("name", &k.username)])));
            }
        };
        set_title(0);
        row.connect_selected_notify(move |r| set_title(r.selected() as usize));
        list.append(&row);
    }

    // The fingerprint and the face, when they can open something: round targets in the accent color.
    let finger = vbox(0);
    finger.add_css_class("lock-targets");
    finger.set_visible(false);
    let round = |icon_name: &str, text: &str| {
        let b = gtk::Button::from_icon_name(icon_name);
        b.add_css_class("lock-target");
        b.set_tooltip_text(Some(text));
        b.update_property(&[gtk::accessible::Property::Label(text)]);
        b.set_halign(gtk::Align::Center);
        b.set_visible(false);
        b
    };
    let finger_button = round("auth-fingerprint-symbolic", t("Unlock with fingerprint"));
    let face_button = round("auth-face-symbolic", t("Unlock with face"));
    let buttons = ui::hbox(28);
    buttons.set_halign(gtk::Align::Center);
    buttons.append(&finger_button);
    buttons.append(&face_button);
    finger.append(&buttons);
    // Keeps its height (two lines), so nothing moves as it changes.
    let finger_status = label("", &["muted", "lock-status"]);
    finger_status.set_xalign(0.5);
    finger_status.set_yalign(0.0);
    finger_status.set_justify(gtk::Justification::Center);
    finger.append(&finger_status);
    column.append(&finger);

    let or = ui::hbox(12);
    or.add_css_class("lock-or");
    for w in [gtk::Separator::new(gtk::Orientation::Horizontal).upcast::<gtk::Widget>(), label(t("or"), &["muted"]).upcast(), gtk::Separator::new(gtk::Orientation::Horizontal).upcast()] {
        w.set_hexpand(w.is::<gtk::Separator>());
        w.set_valign(gtk::Align::Center);
        or.append(&w);
    }
    finger.bind_property("visible", &or, "visible").sync_create().build();
    column.append(&or);

    list.append(&password);
    let form = vbox(10);
    form.add_css_class("lock-form");
    // The PIN, when it opens something, with the password a click away.
    let pin = adw::PasswordEntryRow::new();
    pin.set_title(t("PIN"));
    pin.set_input_purpose(gtk::InputPurpose::Pin);
    let pin_form = vbox(10);
    let pin_list = boxed_list();
    pin_list.append(&pin);
    pin_form.append(&pin_list);
    let use_password = ui::button(t("Use your password instead"), &["flat"]);
    use_password.set_halign(gtk::Align::Center);
    let armed = model.core.pin_armed();
    pin_form.set_visible(armed);
    list.set_visible(!armed);
    form.append(&pin_form);
    form.append(&list);
    let error = ui::note("error");
    form.append(&error);
    use_password.set_visible(armed);
    form.append(&use_password);
    let key_slot = vbox(0);
    form.append(&key_slot);
    column.append(&form);

    let kit = ui::button(t("Sign in with your Emergency Kit"), &["flat", "lock-kit"]);
    kit.set_halign(gtk::Align::Center);
    kit.set_visible(false);
    // The column centered in what's left above the kit, nudged up; the kit small at the bottom.
    let page = vbox(0);
    page.add_css_class("lock-page");
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(360);
    clamp.set_tightening_threshold(360);
    clamp.set_child(Some(&column));
    clamp.set_margin_start(16);
    clamp.set_margin_end(16);
    let (top, bottom) = (gtk::Box::default(), gtk::Box::default());
    top.set_vexpand(true);
    bottom.set_vexpand(true);
    page.append(&top);
    page.append(&clamp);
    page.append(&bottom);
    page.append(&kit);
    page.append(&ui::feedback_link(model));
    let lock_page = gtk::ScrolledWindow::new();
    lock_page.set_hscrollbar_policy(gtk::PolicyType::Never);
    lock_page.set_child(Some(&page));
    lock_page.set_vexpand(true);
    let tv = adw::ToolbarView::new();
    let hb = adw::HeaderBar::new();
    hb.set_show_title(false);
    tv.add_top_bar(&hb);
    tv.set_content(Some(&lock_page));
    // A short window (a small tile, a laptop split in four) gets the compact sizes, so the whole column fits.
    let bin = adw::BreakpointBin::new();
    bin.set_size_request(300, 300);
    bin.set_child(Some(&tv));
    let compact = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-height: 720px").expect("condition"));
    let (p, m) = (page.clone(), mark.clone());
    compact.connect_apply(move |_| {
        p.add_css_class("compact");
        ui::set_wordmark_size(&m, SMALL_MARK);
    });
    let (p, m) = (page.clone(), mark.clone());
    compact.connect_unapply(move |_| {
        p.remove_css_class("compact");
        ui::set_wordmark_size(&m, LARGE_MARK);
    });
    bin.add_breakpoint(compact);
    stack.add_named(&bin, Some("lock"));

    // ---- The fingerprint check: started when the window is in front, stopped when it isn't (so sudo can use it).
    let verify: Rc<RefCell<Option<Verify>>> = Rc::default();
    let can_finger = {
        let m = model.clone();
        move || m.settings.borrow().biometrics && m.fingerprint_ready() && m.any_session()
    };
    // The face check: the system's prompt, which keeps it open while it takes the focus (only a click starts it, so
    // closing the prompt doesn't bring it back).
    let face_check: Rc<RefCell<Option<face::Check>>> = Rc::default();
    let face_running = {
        let f = face_check.clone();
        move || f.borrow().as_ref().is_some_and(face::Check::running)
    };
    let can_face = {
        let m = model.clone();
        move || m.settings.borrow().face_unlock && m.face_ready() && m.any_session()
    };
    // Waiting for another app to let the reader go (a desktop lock screen that read a finger, a sudo prompt), and
    // whether the fingerprint was clicked meanwhile: only then is a busy reader said out loud.
    let (waiting, asked) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let start = {
        let (m, verify, status, can, st, fr, target, waiting, asked, pw) = (
            model.clone(),
            verify.clone(),
            finger_status.clone(),
            can_finger.clone(),
            stack.downgrade(),
            face_running.clone(),
            finger_button.downgrade(),
            waiting.clone(),
            asked.clone(),
            password.downgrade(),
        );
        // `clicked`: the fingerprint target, rather than the lock screen coming to the front.
        Rc::new(move |clicked: bool| {
            // Not behind the Emergency Kit sign-in: a match there would drop it half-done. Not under the face
            // prompt either: its stack may want the reader. Not while a password unlock waits for the server.
            let on_lock = st.upgrade().is_some_and(|s| s.visible_child_name().as_deref() == Some("lock"));
            let typed = pw.upgrade().is_some_and(|p| !p.is_sensitive());
            if !on_lock || !can() || fr() || typed || m.unlocking.get() {
                return;
            }
            if verify.borrow().as_ref().is_some_and(Verify::running) {
                if clicked {
                    asked.set(true);
                    if waiting.get() {
                        status.set_text(t(BUSY));
                    }
                }
                return;
            }
            asked.set(clicked);
            // Weak: the button's own click handler holds this.
            if let Some(t) = target.upgrade() {
                t.remove_css_class("matched");
            }
            let (s1, s2, s3, m2, newer, fr) = (status.clone(), status.clone(), status.clone(), m.clone(), Rc::downgrade(&verify), fr.clone());
            let (t1, t2, t3, w1, w2, a1) = (target.clone(), target.clone(), target.clone(), waiting.clone(), waiting.clone(), asked.clone());
            let v = Verify::start_when_free(
                move |t| {
                    s1.set_text(t);
                    if let Some(t) = t1.upgrade() {
                        shake(&t);
                    }
                },
                move |r| match r {
                    Reader::Busy => {
                        w1.set(true);
                        s3.set_text(if a1.get() { t(BUSY) } else { "" });
                    }
                    Reader::Listening => {
                        w1.set(false);
                        s3.set_text(t("Touch the fingerprint reader."));
                        if let Some(t) = t3.upgrade() {
                            t.add_css_class("listening");
                        }
                    }
                },
                move |o| {
                    w2.set(false);
                    let button = t2.upgrade();
                    if let Some(b) = &button {
                        b.remove_css_class("listening");
                    }
                    match o {
                        Outcome::Matched => {
                            if let Some(b) = &button {
                                b.add_css_class("matched");
                            }
                            s2.set_text(t("Opening your vaults…"));
                            m2.unlock_with_stored_sessions();
                        }
                        Outcome::Failed(text) => {
                            if let Some(b) = &button {
                                shake(b);
                            }
                            s2.set_text(&lookup(&text));
                            // The reader may be gone: Emergency Kit sign-in then stops asking for it.
                            let m3 = m2.clone();
                            glib::spawn_future_local(async move {
                                m3.check_fingerprint().await;
                            });
                        }
                        // Not over the prompt of the check that replaced this one, or of the face check that stopped it.
                        Outcome::Cancelled => {
                            if !fr() && !newer.upgrade().is_some_and(|v| v.borrow().as_ref().is_some_and(Verify::running)) {
                                s2.set_text("");
                            }
                        }
                    }
                },
            );
            *verify.borrow_mut() = Some(v);
        })
    };
    let stop = {
        let verify = verify.clone();
        move || {
            if let Some(v) = verify.borrow_mut().take() {
                v.cancel();
            }
        }
    };
    let stop_face = {
        let f = face_check.clone();
        move || {
            if let Some(c) = f.borrow_mut().take() {
                c.cancel();
            }
        }
    };
    let s = start.clone();
    finger_button.connect_clicked(move |_| s(true));
    {
        let (m, status, st, stop, f, fr, can, start, pw, verify) = (
            model.clone(),
            finger_status.clone(),
            stack.downgrade(),
            stop.clone(),
            face_check.clone(),
            face_running.clone(),
            can_face.clone(),
            start.clone(),
            password.downgrade(),
            Rc::downgrade(&verify),
        );
        face_button.connect_clicked(move |b| {
            let on_lock = st.upgrade().is_some_and(|s| s.visible_child_name().as_deref() == Some("lock"));
            // Not while a password unlock is waiting for the server either.
            let typed = pw.upgrade().is_some_and(|p| !p.is_sensitive());
            if !on_lock || !can() || fr() || typed || m.unlocking.get() {
                return;
            }
            stop();
            status.set_text(t("Look at your camera, or answer your system's prompt."));
            let (s, m2, st, e, start, pw, newer_face, verify, button, can) =
                (status.clone(), m.clone(), st.clone(), m.epoch(), start.clone(), pw.clone(), Rc::downgrade(&f), verify.clone(), b.downgrade(), can.clone());
            let c = face::Check::start(move |o: Outcome| {
                let up = st.upgrade().is_some_and(|s| s.is_mapped() && s.visible_child_name().as_deref() == Some("lock"));
                match o {
                    // Only while this lock screen is still up and nothing locked since.
                    Outcome::Matched if up && m2.epoch() == e => {
                        s.set_text(t("Opening your vaults…"));
                        m2.unlock_with_stored_sessions();
                        return;
                    }
                    Outcome::Matched => return,
                    Outcome::Failed(_) | Outcome::Cancelled => {}
                }
                // The fingerprint again, unless a password unlock cancelled the prompt (it shows the window's focus
                // came back before polkit answered; `start` skips a check already running).
                let active = st.upgrade().and_then(|s| s.root()).and_downcast::<gtk::Window>().is_some_and(|w| w.is_active());
                if up && active && pw.upgrade().is_some_and(|p| p.is_sensitive()) {
                    start(false);
                }
                if matches!(o, Outcome::Failed(_)) {
                    // Howdy or the action may be gone, or a rule may now let it through without asking.
                    let (m3, button, can) = (m2.clone(), button.clone(), can.clone());
                    glib::spawn_future_local(async move {
                        m3.check_face().await;
                        if let Some(b) = button.upgrade() {
                            b.set_visible(can());
                        }
                    });
                }
                match o {
                    Outcome::Failed(text) => s.set_text(&lookup(&text)),
                    // Not over the prompt of a newer face or fingerprint check (the Emergency Kit's, say).
                    _ if newer_face.upgrade().is_some_and(|f| f.borrow().as_ref().is_some_and(face::Check::running))
                        || verify.upgrade().is_some_and(|v| v.borrow().as_ref().is_some_and(Verify::running)) => {}
                    _ => s.set_text(""),
                }
            });
            *f.borrow_mut() = Some(c);
        });
    }
    {
        let (m, finger, finger_button, face_button, kit, start, can, can_face, stack) =
            (model.clone(), finger.clone(), finger_button.clone(), face_button.clone(), kit.clone(), start.clone(), can_finger.clone(), can_face.clone(), stack.clone());
        glib::spawn_future_local(async move {
            m.check_fingerprint().await;
            finger_button.set_visible(can());
            finger.set_visible(can());
            kit.set_visible(true);
            if stack.root().and_downcast::<gtk::Window>().is_some_and(|w| w.is_active()) {
                start(false);
            }
            // After the fingerprint: polkit may take a while to answer.
            if m.settings.borrow().face_unlock {
                m.check_face().await;
                face_button.set_visible(can_face());
                finger.set_visible(can() || can_face());
            }
        });
    }
    let active_handler: Rc<RefCell<Option<(gtk::Window, glib::SignalHandlerId)>>> = Rc::default();
    {
        let (start, stop2, ah) = (start.clone(), stop.clone(), active_handler.clone());
        stack.connect_map(move |w| {
            let Some(win) = w.root().and_downcast::<gtk::Window>() else { return };
            let (start, stop) = (start.clone(), stop2.clone());
            let id = win.connect_is_active_notify(move |win| if win.is_active() { start(false) } else { stop() });
            *ah.borrow_mut() = Some((win, id));
        });
        let (stop, stop_face) = (stop.clone(), stop_face.clone());
        stack.connect_unmap(move |_| {
            if let Some((win, id)) = active_handler.borrow_mut().take() {
                win.disconnect(id);
            }
            stop();
            stop_face();
        });
    }

    // ---- The password.
    let apply = ui::icon_button("go-next-symbolic", t("Unlock"));
    let unlock = {
        // Weak: the field (in the list) holds this through its button.
        let (m, password, error, target, list, key_slot, stop, stop_face, start, apply) =
            (model.clone(), password.downgrade(), error.clone(), target.clone(), list.downgrade(), key_slot.clone(), stop.clone(), stop_face.clone(), start.clone(), apply.downgrade());
        Rc::new(move || {
            let (Some(password), Some(list), Some(apply)) = (password.upgrade(), list.upgrade(), apply.upgrade()) else { return };
            let Some(k) = target.borrow().as_ref().and_then(|id| m.known_one(id)) else { return };
            if password.text().is_empty() || !password.is_sensitive() {
                return;
            }
            stop();
            stop_face();
            set_note(&error, None);
            password.set_sensitive(false);
            // Its arrow's dots: an unlock can take a few seconds (the key's derivation, the first sync).
            ui::busy(&apply, "");
            apply.update_property(&[gtk::accessible::Property::Label(t("Unlocking"))]);
            let pw = Zeroizing::new(password.text().to_string());
            let (m, password, error, list, key_slot, start) = (m.clone(), password.clone(), error.clone(), list.clone(), key_slot.clone(), start.clone());
            glib::spawn_future_local(async move {
                let r = m.unlock(&k, pw.to_string()).await;
                password.set_sensitive(true);
                ui::unbusy(&apply);
                apply.update_property(&[gtk::accessible::Property::Label(t("Unlock"))]);
                password.set_text("");
                match r {
                    Ok(()) => {}
                    Err(PlaintextError::KeyNeeded) => {
                        list.set_visible(false);
                        let m2 = m.clone();
                        let finish: KeyFinish = Rc::new(move |how| {
                            let m = m2.clone();
                            Box::pin(async move { m.finish_unlock(how).await })
                        });
                        // Weak: the key step's Cancel button is inside the slot.
                        let (l2, ks) = (list.downgrade(), key_slot.downgrade());
                        let cancel = Rc::new(move || {
                            let (Some(l2), Some(ks)) = (l2.upgrade(), ks.upgrade()) else { return };
                            l2.set_visible(true);
                            while let Some(c) = ks.first_child() {
                                ks.remove(&c);
                            }
                        });
                        key_slot.append(&key_step(&m, finish, cancel));
                    }
                    Err(e) => {
                        set_note(&error, Some(&error_text(&e)));
                        password.grab_focus();
                        // The finger again, as before the password (only with the window in front).
                        if password.root().and_downcast::<gtk::Window>().is_some_and(|w| w.is_active()) {
                            start(false);
                        }
                    }
                }
            });
        })
    };
    let u = unlock.clone();
    password.connect_entry_activated(move |_| u());
    apply.connect_clicked(move |_| unlock());
    password.add_suffix(&apply);
    if armed {
        ui::focus_when_shown(&lock_page, &pin);
    } else {
        ui::focus_when_shown(&lock_page, &password);
    }

    // ---- The PIN.
    let to_password = {
        let (pin_form, list, password, use_password) = (pin_form.downgrade(), list.downgrade(), password.downgrade(), use_password.downgrade());
        Rc::new(move || {
            let (Some(p), Some(l), Some(w), Some(b)) = (pin_form.upgrade(), list.upgrade(), password.upgrade(), use_password.upgrade()) else { return };
            p.set_visible(false);
            b.set_visible(false);
            l.set_visible(true);
            w.grab_focus();
        })
    };
    let (to, e) = (to_password.clone(), error.clone());
    use_password.connect_clicked(move |_| {
        set_note(&e, None);
        to();
    });
    let pin_apply = ui::icon_button("go-next-symbolic", t("Unlock"));
    let unlock_pin = {
        let (m, pin, apply, error, stop, start) = (model.clone(), pin.downgrade(), pin_apply.downgrade(), error.clone(), stop.clone(), start.clone());
        Rc::new(move || {
            let (Some(pin), Some(apply)) = (pin.upgrade(), apply.upgrade()) else { return };
            if pin.text().is_empty() || !pin.is_sensitive() || m.unlocking.get() {
                return;
            }
            stop();
            set_note(&error, None);
            pin.set_sensitive(false);
            ui::busy(&apply, "");
            apply.update_property(&[gtk::accessible::Property::Label(t("Unlocking"))]);
            let typed = Zeroizing::new(pin.text().to_string());
            let (m, error, start, to_password) = (m.clone(), error.clone(), start.clone(), to_password.clone());
            glib::spawn_future_local(async move {
                let r = m.unlock_with_pin(typed).await;
                pin.set_sensitive(true);
                ui::unbusy(&apply);
                apply.update_property(&[gtk::accessible::Property::Label(t("Unlock"))]);
                pin.set_text("");
                let Err(left) = r else { return };
                if left == 0 {
                    set_note(&error, Some(t("Too many wrong PINs. Use your password.")));
                    to_password();
                } else {
                    set_note(&error, Some(&tf("That PIN didn’t match. {n} tries left.", &[("n", &left)])));
                    pin.grab_focus();
                }
                if pin.root().and_downcast::<gtk::Window>().is_some_and(|w| w.is_active()) {
                    start(false);
                }
            });
        })
    };
    let u = unlock_pin.clone();
    pin.connect_entry_activated(move |_| u());
    pin_apply.connect_clicked(move |_| unlock_pin());
    pin.add_suffix(&pin_apply);

    // ---- Sign in with the Emergency Kit: after a fingerprint when there's a reader. Without one it's open, as the
    // keyring (and so this computer's Secret Keys) is to whoever is at the unlocked desktop anyway.
    {
        let (m, stack) = (model.clone(), stack.downgrade());
        let open_signin = Rc::new(move || {
            let Some(stack) = stack.upgrade() else { return };
            m.cancel_key_step();
            m.owner_checked.set(true);
            m.touch();
            let (m2, st) = (m.clone(), stack.downgrade());
            let close: Rc<dyn Fn()> = Rc::new(move || {
                if let Some(st) = st.upgrade()
                    && let Some(c) = st.child_by_name("signin")
                {
                    st.set_visible_child_name("lock");
                    st.remove(&c);
                }
                // An account the sign-in added but didn't finish is kept, closed, as a lock would.
                if m2.locked.get() && m2.owner_checked.get() {
                    m2.lock();
                }
            });
            let page = onboarding(&m, true, true, Some(close));
            stack.add_named(&page, Some("signin"));
            stack.set_visible_child_name("signin");
        });
        let (m, status, stop) = (model.clone(), finger_status.clone(), stop.clone());
        kit.connect_clicked(move |_| {
            stop();
            stop_face();
            if !m.fingerprint_ready() {
                return open_signin();
            }
            status.set_text(t("Touch the fingerprint reader to confirm it's you."));
            let (open, s1, s2, m3, newer) = (open_signin.clone(), status.clone(), status.clone(), m.clone(), Rc::downgrade(&verify));
            let v = Verify::start(
                move |t| s1.set_text(t),
                move |o| match o {
                    Outcome::Matched => {
                        s2.set_text("");
                        open();
                    }
                    Outcome::Failed(text) => {
                        s2.set_text(&lookup(&text));
                        // Gone, the reader stops gating this (fprintd not answering doesn't count as gone).
                        let m3 = m3.clone();
                        glib::spawn_future_local(async move {
                            m3.check_fingerprint().await;
                        });
                    }
                    // Not over the prompt of the check that replaced this one.
                    Outcome::Cancelled => {
                        if !newer.upgrade().is_some_and(|v| v.borrow().as_ref().is_some_and(Verify::running)) {
                            s2.set_text("");
                        }
                    }
                },
            );
            *verify.borrow_mut() = Some(v);
        });
    }
    stack.upcast()
}

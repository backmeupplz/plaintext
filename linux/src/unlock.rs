//! The lock screen: the fingerprint right away when it's set up, the face (Howdy, through the system's prompt) on a
//! click, the password below them, and *Sign in with your Emergency Kit* behind a fingerprint when there's a reader
//! (whoever opens one account reaches the app-wide settings).

use crate::face;
use crate::fprint::{Outcome, Verify};
use crate::model::{Model, error_text};
use crate::onboarding::{KeyFinish, key_step, onboarding};
use crate::ui::{self, boxed_list, label, set_note, vbox};
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::PlaintextError;
use std::cell::RefCell;
use std::rc::Rc;
use zeroize::Zeroizing;

pub fn unlock_screen(model: &Rc<Model>) -> gtk::Widget {
    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    let body = vbox(20);
    body.set_valign(gtk::Align::Center);
    body.set_vexpand(true);
    body.append(&ui::wordmark(28));

    let known = model.known();
    let locked = model.locked_accounts();
    let target: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(locked.first().or(known.first()).map(|k| k.id.clone())));
    let list = boxed_list();
    let password = adw::PasswordEntryRow::new();
    if known.len() == 1 {
        let k = &known[0];
        let who = label(&format!("{} on {}", k.username, k.host()), &["title-4", "muted"]);
        who.set_xalign(0.5);
        who.set_justify(gtk::Justification::Center);
        body.append(&who);
        password.set_title("Password");
    } else {
        let names: Vec<String> = locked.iter().map(|k| k.name()).collect();
        let row = adw::ComboRow::new();
        row.set_title("Account");
        row.set_model(Some(&gtk::StringList::new(&names.iter().map(String::as_str).collect::<Vec<_>>())));
        let (t, ids, pw) = (target.clone(), locked.clone(), password.clone());
        let set_title = move |i: usize| {
            if let Some(k) = ids.get(i) {
                *t.borrow_mut() = Some(k.id.clone());
                pw.set_title(&format!("Password for {}", k.username));
            }
        };
        set_title(0);
        row.connect_selected_notify(move |r| set_title(r.selected() as usize));
        list.append(&row);
    }

    // The fingerprint and the face, when they can open something.
    let finger = vbox(8);
    finger.set_visible(false);
    let big_button = |icon_name: &str, text: &str| {
        let b = gtk::Button::new();
        b.add_css_class("flat");
        b.set_visible(false);
        let content = vbox(8);
        let icon = gtk::Image::from_icon_name(icon_name);
        icon.set_pixel_size(56);
        icon.add_css_class("accent");
        content.append(&icon);
        let l = label(text, &["title-4", "accent"]);
        l.set_xalign(0.5);
        l.set_justify(gtk::Justification::Center);
        content.append(&l);
        b.set_child(Some(&content));
        b
    };
    let finger_button = big_button("auth-fingerprint-symbolic", "Unlock with fingerprint");
    let face_button = big_button("auth-face-symbolic", "Unlock with face");
    let buttons = ui::hbox(24);
    buttons.set_halign(gtk::Align::Center);
    buttons.append(&finger_button);
    buttons.append(&face_button);
    finger.append(&buttons);
    let finger_status = label("", &["muted"]);
    finger_status.set_xalign(0.5);
    finger_status.set_justify(gtk::Justification::Center);
    finger.append(&finger_status);
    body.append(&finger);

    list.append(&password);
    let form = vbox(10);
    form.append(&list);
    let error = ui::note("error");
    form.append(&error);
    let key_slot = vbox(0);
    form.append(&key_slot);
    body.append(&form);

    let kit = ui::button("Sign in with your Emergency Kit", &["flat", "dim-label"]);
    kit.set_halign(gtk::Align::Center);
    kit.set_margin_top(24);
    kit.set_visible(false);
    body.append(&kit);
    let lock_page = ui::page_body(&body, 380);
    let tv = adw::ToolbarView::new();
    let hb = adw::HeaderBar::new();
    hb.set_show_title(false);
    tv.add_top_bar(&hb);
    tv.set_content(Some(&lock_page));
    stack.add_named(&tv, Some("lock"));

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
    let start = {
        let (m, verify, status, can, st, fr) = (model.clone(), verify.clone(), finger_status.clone(), can_finger.clone(), stack.downgrade(), face_running.clone());
        Rc::new(move || {
            // Not behind the Emergency Kit sign-in: a match there would drop it half-done. Not under the face
            // prompt either: its stack may want the reader.
            let on_lock = st.upgrade().is_some_and(|s| s.visible_child_name().as_deref() == Some("lock"));
            if !on_lock || !can() || fr() || m.unlocking.get() || verify.borrow().as_ref().is_some_and(Verify::running) {
                return;
            }
            status.set_text("Touch the fingerprint reader.");
            let (s1, s2, m2, newer, fr) = (status.clone(), status.clone(), m.clone(), Rc::downgrade(&verify), fr.clone());
            let v = Verify::start(
                move |t| s1.set_text(t),
                move |o| match o {
                    Outcome::Matched => {
                        s2.set_text("Opening your vaults…");
                        m2.unlock_with_stored_sessions();
                    }
                    Outcome::Failed(t) => {
                        s2.set_text(&t);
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
    finger_button.connect_clicked(move |_| s());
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
            status.set_text("Look at your camera, or answer your system's prompt.");
            let (s, m2, st, e, start, pw, newer_face, verify, button, can) =
                (status.clone(), m.clone(), st.clone(), m.epoch(), start.clone(), pw.clone(), Rc::downgrade(&f), verify.clone(), b.downgrade(), can.clone());
            let c = face::Check::start(move |o: Outcome| {
                let up = st.upgrade().is_some_and(|s| s.is_mapped() && s.visible_child_name().as_deref() == Some("lock"));
                match o {
                    // Only while this lock screen is still up and nothing locked since.
                    Outcome::Matched if up && m2.epoch() == e => {
                        s.set_text("Opening your vaults…");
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
                    start();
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
                    Outcome::Failed(t) => s.set_text(&t),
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
                start();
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
            let id = win.connect_is_active_notify(move |win| if win.is_active() { start() } else { stop() });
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
    let unlock = {
        // Weak: the field (in the list) holds this through its button.
        let (m, password, error, target, list, key_slot, stop, stop_face) =
            (model.clone(), password.downgrade(), error.clone(), target.clone(), list.downgrade(), key_slot.clone(), stop.clone(), stop_face.clone());
        Rc::new(move || {
            let (Some(password), Some(list)) = (password.upgrade(), list.upgrade()) else { return };
            let Some(k) = target.borrow().as_ref().and_then(|id| m.known_one(id)) else { return };
            if password.text().is_empty() || !password.is_sensitive() {
                return;
            }
            stop();
            stop_face();
            set_note(&error, None);
            password.set_sensitive(false);
            let pw = Zeroizing::new(password.text().to_string());
            let (m, password, error, list, key_slot) = (m.clone(), password.clone(), error.clone(), list.clone(), key_slot.clone());
            glib::spawn_future_local(async move {
                let r = m.unlock(&k, pw.to_string()).await;
                password.set_sensitive(true);
                password.set_text("");
                match r {
                    Ok(()) => {}
                    Err(PlaintextError::KeyNeeded) => {
                        list.set_visible(false);
                        let m2 = m.clone();
                        let finish: KeyFinish = Rc::new(move |code| {
                            let m = m2.clone();
                            Box::pin(async move { m.finish_unlock(code).await })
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
                    }
                }
            });
        })
    };
    let u = unlock.clone();
    password.connect_entry_activated(move |_| u());
    let apply = ui::icon_button("go-next-symbolic", "Unlock");
    apply.connect_clicked(move |_| unlock());
    password.add_suffix(&apply);
    ui::focus_when_shown(&lock_page, &password);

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
            status.set_text("Touch the fingerprint reader to confirm it's you.");
            let (open, s1, s2, m3, newer) = (open_signin.clone(), status.clone(), status.clone(), m.clone(), Rc::downgrade(&verify));
            let v = Verify::start(
                move |t| s1.set_text(t),
                move |o| match o {
                    Outcome::Matched => {
                        s2.set_text("");
                        open();
                    }
                    Outcome::Failed(t) => {
                        s2.set_text(&t);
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

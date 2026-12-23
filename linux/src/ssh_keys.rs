//! SSH keys in items (DESIGN "SSH keys"): *Generate key* and *Import key* under a private key's field in the editor, and
//! on the item's page what its key gives beyond its fields, with *Save private key…*.

use crate::l10n::{lookup, t, tf};
use crate::model::Model;
use crate::ui::{self, boxed_list, hbox, label, vbox};
use adw::prelude::*;
use gtk::{gio, glib};
use plaintext_ffi::{ItemData, SshImport, SshKeyKind};
use std::cell::RefCell;
use std::io::Read;
use std::rc::Rc;
use zeroize::Zeroizing;

/// The two buttons; `now` gives the field's private key, and `put` takes that from when they were pressed and the new
/// one, as `ssh_fill` does. `making` hears when a key starts and stops being made: saving meanwhile would leave it out.
pub fn tools(making: Rc<dyn Fn(bool)>, now: impl Fn() -> String + 'static, put: impl Fn(String, String) + 'static) -> gtk::Box {
    let (now, put) = (Rc::new(now), Rc::new(put));
    let row = hbox(8);
    row.set_margin_top(6);
    let pop = gtk::Popover::new();
    let menu = vbox(0);
    let make = gtk::MenuButton::new();
    for (name, kind) in [(t("Ed25519 (recommended)"), SshKeyKind::Ed25519), ("RSA 3072", SshKeyKind::Rsa3072), ("RSA 4096", SshKeyKind::Rsa4096)] {
        let b = ui::button(name, &["flat"]);
        b.set_halign(gtk::Align::Fill);
        b.child().and_downcast::<gtk::Label>().into_iter().for_each(|l| l.set_xalign(0.0));
        let (now, put, pop, make, making) = (now.clone(), put.clone(), pop.downgrade(), make.downgrade(), making.clone());
        b.connect_clicked(move |_| {
            pop.upgrade().into_iter().for_each(|p| p.popdown());
            // RSA takes a second or more, off the main thread: the button waits, and the editor stays usable.
            if let Some(m) = make.upgrade() {
                ui::busy(&m, t("Generating"));
            }
            making(true);
            let (was, put, making) = (now(), put.clone(), making.clone());
            glib::spawn_future_local(async move {
                let key = gio::spawn_blocking(move || plaintext_ffi::ssh_generate(kind)).await;
                // The editor may have drawn this button anew meanwhile; it draws itself again with the key.
                if let Ok(key) = key {
                    put(was, key);
                }
                making(false);
            });
        });
        menu.append(&b);
    }
    pop.set_child(Some(&menu));
    make.set_label(t("Generate key"));
    make.set_popover(Some(&pop));
    let import = ui::button(t("Import key"), &[]);
    import.connect_clicked(move |b| {
        // In place of what's there once it's done: a key being made may have come while the dialog was open.
        let (then, put) = (now.clone(), put.clone());
        import_dialog(b, now(), Rc::new(move |key| put(then(), key)));
    });
    row.append(&make);
    row.append(&import);
    row
}

/// *Import key*: a private key pasted or from its file, and its passphrase once it turns out to have one. `now` is the
/// field's: behind a passphrase, that's the one to open.
fn import_dialog(parent: &gtk::Button, now: String, put: Rc<dyn Fn(String)>) {
    let body = vbox(12);
    body.append(&label(t("Paste the private key, or choose its file."), &[]));
    let text = gtk::TextView::new();
    text.set_monospace(true);
    text.set_wrap_mode(gtk::WrapMode::Char);
    text.set_accepts_tab(false);
    text.update_property(&[gtk::accessible::Property::Label(t("Private key"))]);
    for f in [gtk::TextView::set_top_margin, gtk::TextView::set_bottom_margin, gtk::TextView::set_left_margin, gtk::TextView::set_right_margin] {
        f(&text, 10);
    }
    let scroll = gtk::ScrolledWindow::builder().min_content_height(150).child(&text).build();
    scroll.add_css_class("card");
    body.append(&scroll);
    let choose = ui::button(t("Choose file…"), &[]);
    choose.set_halign(gtk::Align::Start);
    body.append(&choose);
    let secret = vbox(8);
    secret.append(&label(t("This key has a passphrase. Plaintext uses it once, to open the key, and doesn't keep it."), &[]));
    let list = boxed_list();
    let pass = adw::PasswordEntryRow::new();
    pass.set_title(t("Passphrase"));
    list.append(&pass);
    secret.append(&list);
    body.append(&secret);
    let error = ui::note("error");
    body.append(&error);
    let go = ui::pill(t("Import"), true);
    body.append(&go);
    let d = ui::dialog(t("Import key"), 480, &body);

    // The chosen file's text, instead of what's pasted; pasting starts over.
    let locked = matches!(plaintext_ffi::ssh_import(now.clone(), String::new()), SshImport::Passphrase { .. });
    let file = Rc::new(RefCell::new(locked.then(|| Zeroizing::new(now))));
    secret.set_visible(locked);
    let (f, s, p) = (file.clone(), secret.downgrade(), pass.downgrade());
    text.buffer().connect_changed(move |b| {
        // Not when choosing a file empties it.
        if b.char_count() > 0 {
            f.take();
            s.upgrade().into_iter().for_each(|s| s.set_visible(false));
            p.upgrade().into_iter().for_each(|p| p.set_text(""));
        }
    });
    let read: Rc<dyn Fn()> = {
        let (f, d, tv, s, p, e, g) = (file.clone(), d.downgrade(), text.downgrade(), secret.downgrade(), pass.downgrade(), error.downgrade(), go.downgrade());
        Rc::new(move || {
            let (Some(tv), Some(p), Some(s), Some(g), Some(e)) = (tv.upgrade(), p.upgrade(), s.upgrade(), g.upgrade(), e.upgrade()) else { return };
            if g.has_css_class("busy") {
                return;
            }
            let b = tv.buffer();
            let key = f.borrow().clone().unwrap_or_else(|| Zeroizing::new(b.text(&b.start_iter(), &b.end_iter(), false).to_string()));
            let passphrase = Zeroizing::new(if s.is_visible() { p.text().to_string() } else { String::new() });
            ui::set_note(&e, None);
            ui::busy(&g, t("Importing"));
            let (d, put) = (d.clone(), put.clone());
            glib::spawn_future_local(async move {
                let r = gio::spawn_blocking(move || plaintext_ffi::ssh_import(key.to_string(), passphrase.to_string())).await;
                ui::unbusy(&g);
                // Closed, or locked, meanwhile.
                let Some(d) = d.upgrade().filter(|d| d.is_mapped()) else { return };
                match r {
                    Ok(SshImport::Key { private_key }) => {
                        d.close();
                        put(private_key);
                    }
                    Ok(SshImport::Passphrase { wrong }) => {
                        if wrong {
                            ui::set_note(&e, Some(t("That isn't this key's passphrase.")));
                        }
                        s.set_visible(true);
                        p.grab_focus();
                    }
                    Ok(SshImport::Refused { why }) => ui::set_note(&e, Some(&lookup(&why))),
                    Err(_) => {}
                }
            });
        })
    };
    let r = read.clone();
    go.connect_clicked(move |_| r());
    let r = read.clone();
    pass.connect_entry_activated(move |_| r());
    let weak = (text.downgrade(), secret.downgrade(), pass.downgrade(), error.downgrade());
    choose.connect_clicked(move |b| {
        let win = b.root().and_downcast::<gtk::Window>();
        let (r, file, (text, secret, pass, error)) = (read.clone(), file.clone(), weak.clone());
        gtk::FileDialog::new().open(win.as_ref(), gio::Cancellable::NONE, move |res| {
            let (Some(path), Some(text), Some(secret), Some(pass), Some(error)) = (res.ok().and_then(|f| f.path()), text.upgrade(), secret.upgrade(), pass.upgrade(), error.upgrade()) else { return };
            // No key is this big: the rest of a wrong file isn't read.
            let mut bytes = Zeroizing::new(vec![]);
            if std::fs::File::open(&path).and_then(|f| f.take(1 << 20).read_to_end(&mut bytes)).is_err() {
                return ui::set_note(&error, Some(t("Couldn’t read that file. Check that you can open it, then try again.")));
            }
            text.buffer().set_text("");
            secret.set_visible(false);
            pass.set_text("");
            *file.borrow_mut() = Some(Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned()));
            r();
        });
    });
    d.present(Some(parent));
    text.grab_focus();
    if locked {
        pass.grab_focus();
    }
}

/// The public key and fingerprint worked out from an item's private key, where the item has none, and the key as a file.
/// None for an item without a private key that can be read.
pub fn shown(model: &Rc<Model>, d: &ItemData) -> Option<gtk::Box> {
    let k = plaintext_ffi::ssh_shown(d.clone())?;
    let v = vbox(12);
    let g = boxed_list();
    for (name, value) in [(t("Public key"), k.public_key), (t("Fingerprint"), k.fingerprint)] {
        if let Some(value) = value {
            g.append(&ui::field_row(model, name, &value, false, false, true));
        }
    }
    if g.first_child().is_some() {
        v.append(&g);
    }
    let save = ui::button(t("Save private key…"), &[]);
    save.set_halign(gtk::Align::Start);
    let (m, d) = (model.clone(), Rc::new(d.clone()));
    save.connect_clicked(move |b| {
        let (m, d, name, win) = (m.clone(), d.clone(), k.file_name.clone(), b.root().and_downcast::<gtk::Window>());
        ui::confirm(b, t("Save the private key as a file?"), t("The file has no passphrase, so anyone who opens it can use the key. The copy in Plaintext stays encrypted."), t("Save file…"), move || {
            let file = gtk::FileDialog::new();
            file.set_initial_name(Some(&name));
            let (m, d, name) = (m.clone(), d.clone(), name.clone());
            file.save(win.as_ref(), gio::Cancellable::NONE, move |res| {
                let Some(path) = res.ok().and_then(|f| f.path()) else { return };
                // Locked while the panel was open: nothing goes on disk.
                if m.locked.get() {
                    return;
                }
                let Some(key) = plaintext_ffi::ssh_file((*d).clone()).map(Zeroizing::new) else { return };
                match crate::store::write_owner_only(&path, key.as_bytes()) {
                    Ok(()) => m.toast(&tf("Saved {name}", &[("name", &name)])),
                    Err(_) => m.say(t("Couldn't save the file there. Try another place.")),
                }
            });
        });
    });
    v.append(&save);
    Some(v)
}

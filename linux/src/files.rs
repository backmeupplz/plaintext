//! Attachments: open (decrypted into a private folder in `$XDG_RUNTIME_DIR`, wiped on lock), save, add, remove.

use crate::model::{ItemRef, Model};
use crate::ui::{self, boxed_list, label};
use adw::prelude::*;
use gtk::{gio, glib};
use plaintext_ffi::{FileData, ItemData, PlaintextError};
use std::io::Read;
use std::path::PathBuf;
use std::rc::Rc;

/// Where opened attachments go: memory-backed on systemd systems, readable only by this user.
fn open_dir() -> std::io::Result<PathBuf> {
    Ok(crate::store::runtime_dir()?.join("open"))
}

/// One account's (on sign-out), or everything (on lock, and at start: left over if the app was killed while unlocked).
pub fn wipe(account: Option<&str>) {
    let Ok(dir) = open_dir() else { return };
    let _ = std::fs::remove_dir_all(account.map_or_else(|| dir.clone(), |a| dir.join(crate::store::safe_name(a))));
}

/// File names are cut to fit Linux's 255-byte limit, keeping the extension.
fn disk_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| *c != '/' && *c != '\0').collect();
    let name = if name.is_empty() || name == "." || name == ".." { "attachment".to_string() } else { name };
    if name.len() <= 200 {
        return name;
    }
    let ext = name.rsplit_once('.').map(|(_, e)| format!(".{}", e.chars().take(16).collect::<String>())).unwrap_or_default();
    let mut base: String = name.strip_suffix(&ext).unwrap_or(&name).to_string();
    while base.len() + ext.len() > 200 {
        base.pop();
    }
    base + &ext
}

pub fn attachments(model: &Rc<Model>, r: &ItemRef, d: &ItemData, can_edit: bool, body: &gtk::Box) {
    if d.files.is_empty() && !can_edit {
        return;
    }
    let h = label("Attachments", &["heading"]);
    h.set_margin_top(8);
    body.append(&h);
    let g = boxed_list();
    for f in &d.files {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(&f.name));
        row.set_subtitle(&glib::format_size(f.size));
        row.add_prefix(&gtk::Image::from_icon_name("mail-attachment-symbolic"));
        let open = ui::icon_button("document-open-symbolic", &format!("Open {}", f.name));
        let save = ui::icon_button("document-save-symbolic", &format!("Save {}", f.name));
        row.add_suffix(&open);
        row.add_suffix(&save);
        let (m, rr, ff) = (model.clone(), r.clone(), f.clone());
        open.connect_clicked(move |b| open_file(b, &m, &rr, &ff));
        let (m, rr, ff) = (model.clone(), r.clone(), f.clone());
        save.connect_clicked(move |b| save_file(b, &m, &rr, &ff));
        if can_edit {
            let rm = ui::icon_button("user-trash-symbolic", &format!("Remove {}", f.name));
            let (m, rr, ff) = (model.clone(), r.clone(), f.clone());
            rm.connect_clicked(move |b| {
                let (m, rr, id) = (m.clone(), rr.clone(), ff.id.clone());
                ui::confirm(b, &format!("Remove {}?", ff.name), "It's taken off this item on all your devices.", "Remove", move || {
                    let (rr, id) = (rr.clone(), id.clone());
                    m.act(move |c| c.remove_file(rr.account, rr.vault, rr.item, id), |_, _| {});
                });
            });
            row.add_suffix(&rm);
        }
        g.append(&row);
    }
    if can_edit {
        let row = adw::ActionRow::new();
        row.set_title("Add attachment");
        row.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
        row.set_activatable(true);
        row.add_css_class("accent");
        let (m, rr) = (model.clone(), r.clone());
        row.connect_activated(move |b| add_file(b, &m, &rr));
        g.append(&row);
    }
    body.append(&g);
}

fn download(model: &Rc<Model>, r: &ItemRef, f: &FileData, then: impl FnOnce(&Rc<Model>, Vec<u8>) + 'static) {
    let (rr, id) = (r.clone(), f.id.clone());
    model.act(move |c| c.download_file(rr.account, rr.vault, rr.item, id), then);
}

fn open_file(w: &gtk::Button, model: &Rc<Model>, r: &ItemRef, f: &FileData) {
    let (w, name, rr) = (w.clone(), f.name.clone(), r.clone());
    download(model, r, f, move |m, bytes| {
        if m.locked.get() || m.known_one(&rr.account).is_none() {
            return; // locked or signed out while downloading: nothing goes on disk
        }
        let Ok(dir) = open_dir() else { return m.say("Couldn't open the attachment on this computer: its private folder isn't safe to use.") };
        let dir = dir.join(crate::store::safe_name(&rr.account)).join(plaintext_ffi::new_item_id());
        let path = dir.join(disk_name(&name));
        let written = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .and_then(|_| std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path))
            .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes));
        if written.is_err() {
            return m.say("Couldn't open the attachment on this computer.");
        }
        let file = gio::File::for_path(&path);
        if crate::ui::appimage_launch(&file.uri()) {
            return;
        }
        let win = w.root().and_downcast::<gtk::Window>();
        gtk::FileLauncher::new(Some(&file)).launch(win.as_ref(), gio::Cancellable::NONE, |_| {});
    });
}

use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

fn save_file(w: &gtk::Button, model: &Rc<Model>, r: &ItemRef, f: &FileData) {
    let d = gtk::FileDialog::new();
    d.set_initial_name(Some(&disk_name(&f.name)));
    let win = w.root().and_downcast::<gtk::Window>();
    let (m, rr, ff) = (model.clone(), r.clone(), f.clone());
    d.save(win.as_ref(), gio::Cancellable::NONE, move |res| {
        let Some(path) = res.ok().and_then(|f| f.path()) else { return };
        let name = ff.name.clone();
        download(&m, &rr, &ff, move |m, bytes| match crate::store::write_owner_only(&path, &bytes) {
            Ok(()) => m.toast(&format!("Saved {name}")),
            Err(_) => m.say("Couldn't save the file there. Try another place."),
        });
    });
}

fn add_file(w: &adw::ActionRow, model: &Rc<Model>, r: &ItemRef) {
    let d = gtk::FileDialog::new();
    let win = w.root().and_downcast::<gtk::Window>();
    let (m, rr) = (model.clone(), r.clone());
    d.open(win.as_ref(), gio::Cancellable::NONE, move |res| {
        let Some(path) = res.ok().and_then(|f| f.path()) else { return };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "attachment".into());
        let rr = rr.clone();
        let n2 = name.clone();
        m.act(
            move |c| {
                // At most one byte past the limit, so a huge file never fills memory.
                let max = plaintext_ffi::max_attachment();
                let mut bytes = vec![];
                std::fs::File::open(&path)?.take(max + 1).read_to_end(&mut bytes)?;
                if bytes.len() as u64 > max {
                    return Err(PlaintextError::Invalid { message: "attachments can be up to 64 MB".into() });
                }
                c.attach_file(rr.account, rr.vault, rr.item, n2, bytes)
            },
            move |m, _| m.toast(&format!("Attached {name}")),
        );
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn disk_names_are_safe_and_short() {
        assert_eq!(super::disk_name("../x"), "..x");
        assert_eq!(super::disk_name(""), "attachment");
        let long = format!("{}.pdf", "a".repeat(300));
        let n = super::disk_name(&long);
        assert!(n.len() <= 200 && n.ends_with(".pdf"));
    }
}

//! An item's History: what each save changed, an earlier version shown as it was, and Restore, which asks first.

use crate::model::{ItemRef, Model, date_text};
use crate::ui::{self, boxed_list, hbox, label, vbox};
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::ItemData;
use std::rc::Rc;

/// The History section of the item's page: one row per save, newest first. The item as it is now isn't opened;
/// each earlier version opens in the pane, with Restore… there.
pub fn section(model: &Rc<Model>, r: &ItemRef, d: &ItemData, body: &gtk::Box) {
    if d.history.is_empty() {
        return;
    }
    let Ok(entries) = model.core.item_history(r.account.clone(), r.vault.clone(), r.item.clone()) else { return };
    let h = label("History", &["heading"]);
    h.set_margin_top(8);
    body.append(&h);
    let g = boxed_list();
    for e in entries {
        let row = adw::ActionRow::new();
        // Titles, labels, tags and file names come from whoever saved the item.
        row.set_title(&glib::markup_escape_text(&e.changes.join(", ")));
        if e.version.is_none() {
            row.set_subtitle(&format!("Now · {}", date_text(e.updated)));
            g.append(&row);
            continue;
        }
        row.set_subtitle(&date_text(e.updated));
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        row.set_activatable(true);
        row.set_tooltip_text(Some("Open this version"));
        if model.closed_version.borrow().as_ref() == Some(&(r.clone(), e.updated)) {
            model.closed_version.take();
            // Once laid out (a dialog that just closed can make that later than the next idle), so the page scrolls to it.
            let once = std::cell::Cell::new(true);
            row.connect_map(move |row| {
                if !once.replace(false) {
                    return;
                }
                let (row, mut tries) = (row.downgrade(), 0);
                glib::timeout_add_local(std::time::Duration::from_millis(20), move || {
                    let Some(row) = row.upgrade() else { return glib::ControlFlow::Break };
                    let Some(sw) = row.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() else { return glib::ControlFlow::Break };
                    let adj = sw.vadjustment();
                    tries += 1;
                    if adj.upper() <= 0.0 && tries < 25 {
                        return glib::ControlFlow::Continue;
                    }
                    row.grab_focus();
                    if let Some(p) = row.compute_point(&sw, &gtk::graphene::Point::zero()) {
                        adj.set_value(adj.value() + f64::from(p.y()) - (adj.page_size() - f64::from(row.height())) / 2.0);
                    }
                    glib::ControlFlow::Break
                });
            });
        }
        let (m, rr, at) = (model.clone(), r.clone(), e.updated);
        row.connect_activated(move |_| {
            m.version_opened.set(true);
            *m.open_version.borrow_mut() = Some((rr.clone(), at));
            m.redraw();
        });
        g.append(&row);
    }
    body.append(&g);
    let cap = label("Plaintext keeps the last 10 versions.", &["muted", "caption"]);
    body.append(&cap);
}

/// Back from an earlier version to the item; false when none is open.
pub fn close(model: &Model) -> bool {
    let Some(open) = model.open_version.take() else { return false };
    *model.closed_version.borrow_mut() = Some(open);
    model.redraw();
    true
}

/// An earlier version (`index` into `d.history`) read-only in the item's pane, laid out like the item: concealed
/// fields stay hidden until revealed, and copying works.
pub fn version_page(model: &Rc<Model>, r: &ItemRef, d: &ItemData, index: usize) -> gtk::Widget {
    let tv = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_show_title(false);
    // Folded, its arrow would go to the list: this one goes back to the item, as Escape does.
    header.set_show_back_button(false);
    let back = ui::icon_button("go-previous-symbolic", "Back to the item");
    let m = model.clone();
    back.connect_clicked(move |_| {
        close(&m);
    });
    header.pack_start(&back);
    let at = d.history[index].updated;
    tv.add_top_bar(&header);
    // Escape goes back to the item, before the folded window's own Escape takes it back to the list.
    let keys = gtk::EventControllerKey::new();
    let m = Rc::downgrade(model);
    keys.connect_key_pressed(move |_, key, _, mods| {
        if key == gtk::gdk::Key::Escape && (mods & gtk::accelerator_get_default_mod_mask()).is_empty() && m.upgrade().is_some_and(|m| close(&m)) {
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    tv.add_controller(keys);
    // Just opened, the keyboard stays in the pane (the row that opened it is gone), so Escape and Tab work from here.
    // Not when a sync draws it again: the keyboard may be in the search by then.
    if model.version_opened.replace(false) {
        back.connect_map(|b| {
            b.grab_focus();
        });
    }
    let Ok(v) = model.core.item_version(r.account.clone(), r.vault.clone(), r.item.clone(), index as u32) else {
        let s = adw::StatusPage::new();
        s.set_title("This version can't be read.");
        tv.set_content(Some(&s));
        return tv.upcast();
    };
    if model.can_write(&r.account, &r.vault) && d.trashed == 0 {
        let restore = ui::button("Restore…", &["suggested-action"]);
        let (m, rr) = (model.clone(), r.clone());
        restore.connect_clicked(move |b| confirm_restore(b, &m, &rr, at));
        header.pack_end(&restore);
    }
    let body = vbox(12);
    let top = hbox(14);
    let brand = plaintext_ffi::item_brand(v.title.clone(), v.urls.clone());
    top.append(&crate::icons::tile(model, &v.title, &brand, &r.account, &plaintext_ffi::site_icon_host(v.urls.clone()), 56, true));
    let t = vbox(2);
    t.set_valign(gtk::Align::Center);
    t.append(&label(if v.title.is_empty() { "Untitled" } else { &v.title }, &["title-2"]));
    t.append(&label(&format!("Version from {}", date_text(at)), &["muted"]));
    top.append(&t);
    body.append(&top);
    crate::home::fields(model, &v, &body);
    tv.set_content(Some(&ui::page_body(&body, 640)));
    tv.upcast()
}

/// Ask, then bring back the version saved at `at` (found again then: a sync meanwhile may have moved it).
fn confirm_restore(w: &gtk::Button, model: &Rc<Model>, r: &ItemRef, at: u64) {
    let (m, rr) = (model.clone(), r.clone());
    let d = ui::confirm(
        w,
        &format!("Restore the version from {}?", date_text(at)),
        "The item goes back to how it was then. What it is now stays in its history.",
        "Restore",
        move || {
            let rr = rr.clone();
            m.act(
                // Found by its date where it runs: a sync meanwhile may have moved it.
                move |c| {
                    let d = c.item(rr.account.clone(), rr.vault.clone(), rr.item.clone())?;
                    let i = d.history.iter().position(|v| v.updated == at).ok_or(plaintext_ffi::PlaintextError::NotFound { message: "that version".into() })?;
                    c.restore_version(rr.account, rr.vault, rr.item, i as u32)
                },
                |m, _| {
                    *m.open_version.borrow_mut() = None;
                    m.redraw();
                    m.toast("Version restored");
                },
            );
        },
    );
    d.set_response_appearance("yes", adw::ResponseAppearance::Suggested);
}

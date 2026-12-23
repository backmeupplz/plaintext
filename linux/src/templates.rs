//! Item templates people make themselves, next to the built-in kinds (DESIGN "Item templates"): their tiles in the kind
//! picker, and the dialog that makes and changes one.

use crate::editor::{FIELD_KINDS, kind_icon, kind_name};
use crate::l10n::{t, tf};
use crate::model::{Model, error_text};
use crate::sharing::vault_name;
use crate::ui::{self, boxed_list, hbox, label, vbox};
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::{FieldData, KindInfo, Role, SectionData, TemplateData, VaultInfo};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Every vault's templates by name, each with its vault; one in a vault two accounts here share only once.
pub fn all(model: &Model) -> Vec<(VaultInfo, TemplateData)> {
    let mut out: Vec<(VaultInfo, TemplateData)> = vec![];
    for v in model.vaults.borrow().iter() {
        for tpl in &v.templates {
            match out.iter_mut().find(|(o, x)| o.id == v.id && x.id == tpl.id) {
                Some(same) if !can_edit(&same.0) => *same = (v.clone(), tpl.clone()),
                Some(_) => {}
                None => out.push((v.clone(), tpl.clone())),
            }
        }
    }
    out.sort_by_cached_key(|(v, x)| (x.name.to_lowercase(), v.id.clone(), x.id.clone()));
    out
}

pub fn can_edit(v: &VaultInfo) -> bool {
    matches!(v.role, Some(Role::Writer | Role::Owner))
}

/// An empty one, with a field to start.
pub fn new() -> TemplateData {
    TemplateData { id: plaintext_ffi::new_item_id(), name: String::new(), kind: String::new(), icon: String::new(), sections: vec![SectionData { title: String::new(), fields: vec![field()] }] }
}

fn field() -> FieldData {
    FieldData { label: "Label".into(), kind: "text".into(), value: String::new(), extra_json: String::new() }
}

/// Send what was just saved or deleted here. Offline it waits for the next sync; a refusal is on the banner.
fn push(m: &Rc<Model>, account: String, vault: String) {
    m.act(move |c| c.push_vault(account, vault), |_, _| {});
}

/// Delete one after asking; `done` once it's gone.
pub fn delete(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>, v: &VaultInfo, tpl: &TemplateData, done: Rc<dyn Fn()>) {
    let stays = if v.members.len() > 1 { tf("Everyone in {vault} loses it. Items made from it stay as they are.", &[("vault", &vault_name(&v.name))]) } else { t("Items made from it stay as they are.").to_string() };
    let (m, a, v, id) = (model.clone(), v.account_id.clone(), v.id.clone(), tpl.id.clone());
    ui::confirm(parent, &tf("Delete the template {name}?", &[("name", &tpl.name)]), &stays, t("Delete"), move || {
        let (a, v, id, done) = (a.clone(), v.clone(), id.clone(), done.clone());
        let (a2, v2) = (a.clone(), v.clone());
        m.act(
            move |c| c.delete_template(a2, v2, id),
            move |m, _| {
                done();
                push(m, a, v);
            },
        );
    });
}

/// *New template*, *Edit template* and *Save as template*: its name, vault, picture, and its fields with their types.
/// `done` once it's kept on this device.
pub fn editor(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>, account: &str, vault: &str, tpl: TemplateData, new: bool, done: Rc<dyn Fn()>) {
    let original = tpl.clone();
    let kind = tpl.kind.clone();
    let d = Rc::new(RefCell::new(tpl));
    let to = Rc::new(RefCell::new((account.to_string(), vault.to_string())));
    let dialog = adw::Dialog::new();
    dialog.set_content_width(560);
    dialog.set_content_height(720);
    let heading = if new { t("New template") } else { t("Edit template") };
    dialog.set_title(heading);
    let error = adw::Banner::new("");
    error.set_use_markup(false);
    let body = vbox(12);

    let list = boxed_list();
    let name = adw::EntryRow::new();
    name.set_title(t("Name"));
    name.set_text(&d.borrow().name);
    up_to(&name, 60);
    let dd = d.clone();
    name.connect_changed(move |e| dd.borrow_mut().name = e.text().to_string());
    list.append(&name);
    if new {
        let vs: Vec<VaultInfo> = model.vaults.borrow().iter().filter(|v| can_edit(v)).cloned().collect();
        let several = model.accounts.borrow().len() > 1;
        let named = |v: &VaultInfo| match model.accounts.borrow().iter().find(|a| several && a.id == v.account_id) {
            Some(a) => format!("{} ({})", vault_name(&v.name), a.username),
            None => vault_name(&v.name).to_string(),
        };
        let names: Vec<String> = vs.iter().map(named).collect();
        let pick = crate::sharing::combo(t("Vault"), &names.iter().map(String::as_str).collect::<Vec<_>>());
        pick.set_selected(vs.iter().position(|v| v.account_id == account && v.id == vault).unwrap_or(0) as u32);
        let to = to.clone();
        pick.connect_selected_notify(move |p| {
            if let Some(v) = vs.get(p.selected() as usize) {
                *to.borrow_mut() = (v.account_id.clone(), v.id.clone());
            }
        });
        list.append(&pick);
    }
    body.append(&list);
    if !kind.is_empty() {
        body.append(&label(&tf("Items made from it are of the kind {kind}.", &[("kind", &kind_name(&kind))]), &["muted"]));
    }
    body.append(&label(if new { t("Everyone in this vault can use it.") } else { t("Items already made from it don’t change.") }, &["muted"]));

    body.append(&label(t("Icon"), &["heading"]));
    let icons = gtk::FlowBox::new();
    icons.set_selection_mode(gtk::SelectionMode::None);
    icons.set_min_children_per_line(5);
    icons.set_max_children_per_line(9);
    icons.set_homogeneous(true);
    let mut first: Option<gtk::ToggleButton> = None;
    for i in [KindInfo { id: String::new(), name: "The kind’s own icon".into() }].into_iter().chain(plaintext_ffi::template_icons()) {
        let b = gtk::ToggleButton::new();
        let words = if i.id.is_empty() { t("The kind’s own icon").to_string() } else { crate::l10n::lookup(&i.name) };
        b.set_icon_name(kind_icon(&kind, &i.id));
        b.set_tooltip_text(Some(&words));
        b.update_property(&[gtk::accessible::Property::Label(&words)]);
        b.set_group(first.as_ref());
        b.set_active(d.borrow().icon == i.id);
        let dd = d.clone();
        b.connect_toggled(move |b| {
            if b.is_active() {
                dd.borrow_mut().icon = i.id.clone();
            }
        });
        icons.insert(&b, -1);
        first.get_or_insert(b);
    }
    body.append(&icons);

    let sections = vbox(12);
    body.append(&sections);
    let rebuild: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
    // Weak: the rows it makes hold it, and the box holds them.
    let again = {
        let r = Rc::downgrade(&rebuild);
        Rc::new(move || {
            let f = r.upgrade().and_then(|r| r.borrow().clone());
            if let Some(f) = f {
                f();
            }
        })
    };
    let (dd, sb) = (d.clone(), sections.downgrade());
    let redraw = again.clone();
    *rebuild.borrow_mut() = Some(Rc::new(move || {
        let Some(sections) = sb.upgrade() else { return };
        ui::clear(&sections);
        for (si, s) in dd.borrow().sections.iter().enumerate() {
            sections.append(&section(&dd, si, s, &redraw));
        }
    }));
    again();
    // The dialog holds it.
    let add = gtk::Button::new();
    add.set_child(Some(&adw::ButtonContent::builder().icon_name("list-add-symbolic").label(t("Add section")).build()));
    add.add_css_class("flat");
    add.set_halign(gtk::Align::Start);
    let (dd, keep) = (d.clone(), rebuild);
    add.connect_clicked(move |_| {
        dd.borrow_mut().sections.push(SectionData { title: String::new(), fields: vec![field()] });
        let f = keep.borrow().clone();
        if let Some(f) = f {
            f();
        }
    });
    body.append(&add);
    if kind == "login" || kind == "password" {
        body.append(&label(t("The username, password, websites and one-time code are always there."), &["muted"]));
    }

    let header = adw::HeaderBar::new();
    header.set_show_end_title_buttons(false);
    header.set_show_start_title_buttons(false);
    let cancel = ui::button(t("Cancel"), &[]);
    header.pack_start(&cancel);
    let save = ui::button(t("Save"), &["suggested-action"]);
    header.pack_end(&save);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.add_top_bar(&error);
    tv.set_content(Some(&ui::page_body(&body, 560)));
    dialog.set_child(Some(&tv));

    // Leaving with changes asks first, as the item editor does.
    let busy = Rc::new(Cell::new(false));
    dialog.set_can_close(false);
    let (d2, b2, m, asking) = (d.clone(), busy.clone(), model.clone(), Rc::new(Cell::new(false)));
    dialog.connect_close_attempt(move |dlg| {
        if b2.get() || asking.get() {
            return;
        }
        if *d2.borrow() == original {
            dlg.force_close();
            return;
        }
        let a = adw::AlertDialog::new(Some(t("Discard your changes?")), None);
        a.add_response("keep", t("Keep editing"));
        a.add_response("discard", t("Discard changes"));
        a.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        a.set_close_response("keep");
        asking.set(true);
        let (dlg2, asked, m) = (dlg.clone(), asking.clone(), m.clone());
        a.connect_response(None, move |_, r| {
            asked.set(false);
            if r == "discard" {
                dlg2.force_close();
            } else if !m.finding.get() {
                // An item link asked: it isn't wanted after all.
                m.link.take();
            }
        });
        a.present(Some(dlg));
    });
    let dlg = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = dlg.upgrade() {
            d.close();
        }
    });
    let (m, dlg) = (model.clone(), dialog.downgrade());
    save.connect_clicked(move |_| {
        if busy.replace(true) {
            return;
        }
        let ((a, v), tpl) = (to.borrow().clone(), d.borrow().clone());
        let (m, dlg, busy, error, done, e) = (m.clone(), dlg.clone(), busy.clone(), error.clone(), done.clone(), m.epoch());
        glib::spawn_future_local(async move {
            let (a2, v2) = (a.clone(), v.clone());
            let r = m.call(move |c| c.save_template(a2, v2, tpl)).await;
            busy.set(false);
            // Locked meanwhile: nothing shows over the lock screen.
            if m.epoch() != e {
                return;
            }
            match r {
                Ok(_) => {
                    if let Some(d) = dlg.upgrade() {
                        d.force_close();
                    }
                    m.reload();
                    m.toast(t("Saved"));
                    done();
                    push(&m, a, v);
                }
                Err(x) => {
                    error.set_title(&error_text(&x));
                    error.set_revealed(true);
                }
            }
        });
    });
    // An item link opened meanwhile shows its item once this has closed.
    *model.editor.borrow_mut() = dialog.downgrade();
    let m = model.clone();
    dialog.connect_closed(move |_| {
        *m.editor.borrow_mut() = Default::default();
        m.follow_link();
    });
    dialog.present(Some(parent));
    name.grab_focus();
}

/// At most `n` characters, as the core keeps (`EntryRow`'s own setting needs a newer libadwaita).
fn up_to(row: &adw::EntryRow, n: i32) {
    if let Some(text) = row.delegate().and_downcast::<gtk::Text>() {
        text.set_max_length(n);
    }
}

/// One section: its name, its fields each with its type, and *Add field*.
fn section(d: &Rc<RefCell<TemplateData>>, si: usize, s: &SectionData, redraw: &Rc<impl Fn() + 'static>) -> gtk::ListBox {
    let list = boxed_list();
    let title = adw::EntryRow::new();
    title.set_title(t("Section name"));
    title.set_text(&s.title);
    up_to(&title, 100);
    let dd = d.clone();
    title.connect_changed(move |e| {
        if let Some(s) = dd.borrow_mut().sections.get_mut(si) {
            s.title = e.text().to_string();
        }
    });
    list.append(&title);
    for (fi, f) in s.fields.iter().enumerate() {
        let row = adw::EntryRow::new();
        row.set_title(t("Label"));
        row.set_text(&f.label);
        up_to(&row, 100);
        let dd = d.clone();
        row.connect_changed(move |e| {
            if let Some(f) = dd.borrow_mut().sections.get_mut(si).and_then(|s| s.fields.get_mut(fi)) {
                f.label = e.text().to_string();
            }
        });
        // One this app doesn't offer keeps its place, by its id.
        let mut kinds: Vec<(String, String)> = FIELD_KINDS.iter().map(|(k, n)| (k.to_string(), t(n).to_string())).collect();
        if !kinds.iter().any(|(k, _)| *k == f.kind) {
            kinds.push((f.kind.clone(), f.kind.replace('_', " ")));
        }
        let pick = gtk::DropDown::from_strings(&kinds.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>());
        pick.set_valign(gtk::Align::Center);
        pick.add_css_class("flat");
        pick.update_property(&[gtk::accessible::Property::Label(t("Type"))]);
        pick.set_selected(kinds.iter().position(|(k, _)| *k == f.kind).unwrap_or(0) as u32);
        let dd = d.clone();
        pick.connect_selected_notify(move |p| {
            if let (Some((k, _)), Some(f)) = (kinds.get(p.selected() as usize), dd.borrow_mut().sections.get_mut(si).and_then(|s| s.fields.get_mut(fi))) {
                f.kind = k.clone();
            }
        });
        row.add_suffix(&pick);
        let rm = ui::icon_button("list-remove-symbolic", t("Remove field"));
        let (dd, again) = (d.clone(), redraw.clone());
        rm.connect_clicked(move |_| {
            {
                let all = &mut dd.borrow_mut().sections;
                if let Some(s) = all.get_mut(si) {
                    s.fields.remove(fi);
                    if s.fields.is_empty() {
                        all.remove(si);
                    }
                }
            }
            again();
        });
        row.add_suffix(&rm);
        list.append(&row);
    }
    let add = adw::ActionRow::new();
    add.set_title(t("Add field"));
    add.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
    add.set_activatable(true);
    let (dd, again) = (d.clone(), redraw.clone());
    add.connect_activated(move |_| {
        if let Some(s) = dd.borrow_mut().sections.get_mut(si) {
            s.fields.push(field());
        }
        again();
    });
    list.append(&add);
    list
}

/// The picker's *Your templates*: a tile each, with *Edit* and *Delete* where you can write, then *New template*, which
/// goes to `account` and `vault` unless they choose another. `tile` makes one from its icon, name and vault; `pick`
/// takes the one pressed.
pub fn tiles(model: &Rc<Model>, account: &str, vault: &str, tile: fn(&str, &str, Option<&str>) -> gtk::Button, pick: Rc<dyn Fn(TemplateData)>) -> gtk::Box {
    let col = vbox(8);
    let own = vbox(8);
    let fill: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
    let again: Rc<dyn Fn()> = {
        let f = Rc::downgrade(&fill);
        Rc::new(move || {
            let f = f.upgrade().and_then(|f| f.borrow().clone());
            if let Some(f) = f {
                f();
            }
        })
    };
    let (m, ob, redraw) = (Rc::downgrade(model), own.downgrade(), again.clone());
    *fill.borrow_mut() = Some(Rc::new(move || {
        let (Some(m), Some(own)) = (m.upgrade(), ob.upgrade()) else { return };
        ui::clear(&own);
        let all = all(&m);
        if all.is_empty() {
            return;
        }
        let h = label(t("Your templates"), &["heading"]);
        h.set_margin_top(12);
        own.append(&h);
        let flow = crate::editor::kind_flow();
        for (v, tpl) in all {
            let b = tile(kind_icon(&tpl.kind, &tpl.icon), &tpl.name, Some(vault_name(&v.name)));
            let (p, x) = (pick.clone(), tpl.clone());
            b.connect_clicked(move |_| p(x.clone()));
            let o = gtk::Overlay::new();
            o.set_child(Some(&b));
            if can_edit(&v) {
                let (m1, m2, at, r1, r2) = (m.clone(), m.clone(), o.downgrade(), redraw.clone(), redraw.clone());
                let (v1, x1, at2, name) = (v.clone(), tpl.clone(), at.clone(), tpl.name.clone());
                let menu = ui::menu_button(
                    "",
                    vec![
                        (t("Edit").to_string(), Box::new(move || if let Some(w) = at.upgrade() { editor(&w, &m1, &v1.account_id, &v1.id, x1.clone(), false, r1.clone()) }) as Box<dyn Fn()>),
                        (t("Delete").to_string(), Box::new(move || if let Some(w) = at2.upgrade() { delete(&w, &m2, &v, &tpl, r2.clone()) })),
                    ],
                );
                menu.set_icon_name("view-more-symbolic");
                menu.add_css_class("flat");
                menu.set_halign(gtk::Align::End);
                menu.set_valign(gtk::Align::Start);
                let words = tf("Options for {name}", &[("name", &name)]);
                menu.set_tooltip_text(Some(&words));
                menu.update_property(&[gtk::accessible::Property::Label(&words)]);
                o.add_overlay(&menu);
            }
            flow.insert(&o, -1);
        }
        own.append(&flow);
    }));
    again();
    col.append(&own);
    let add = gtk::Button::new();
    let words = hbox(6);
    words.append(&gtk::Image::from_icon_name("list-add-symbolic"));
    words.append(&gtk::Label::new(Some(t("New template"))));
    add.set_child(Some(&words));
    add.add_css_class("flat");
    add.set_halign(gtk::Align::Start);
    // It holds `fill`, which holds everything here weakly.
    let (m, a, v) = (model.clone(), account.to_string(), vault.to_string());
    add.connect_clicked(move |b| {
        let f = fill.clone();
        editor(b, &m, &a, &v, new(), true, Rc::new(move || {
            let f = f.borrow().clone();
            if let Some(f) = f {
                f();
            }
        }))
    });
    col.append(&add);
    col
}

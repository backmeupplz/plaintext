//! The Inbox: items people sent (Save to vault, Dismiss) and your agents' access requests (Give access to a vault…,
//! Send an item…, Dismiss), newest first, as every sync reads them.

use crate::editor::kind_name;
use crate::home::Pane;
use crate::model::{Model, account_label, day_text, error_text};
use crate::sharing::{self, NO_SHAREABLE_VAULT, heading, vault_name, verified_badge};
use crate::ui::{self, hbox, label, set_note, vbox};
use adw::prelude::*;
use gtk::{glib, pango};
use plaintext_ffi::{InboxContent, InboxEntry, Role};
use std::cell::RefCell;
use std::rc::Rc;

pub fn pane(model: &Rc<Model>, start: gtk::Widget) -> Pane {
    let (tv, header) = sharing::shell("Inbox", &start);
    let sync = ui::icon_button("view-refresh-symbolic", "Check for new (F5)");
    sync.set_action_name(Some("win.sync"));
    header.pack_end(&sync);
    let body = vbox(12);
    tv.set_content(Some(&ui::page_body(&body, 680)));
    let shown = RefCell::new(String::new());
    let m = model.clone();
    let refresh = move || {
        // Drawn again only when what it shows changed, so a sync doesn't close an open menu or lose the focus.
        let sig = signature(&m);
        if *shown.borrow() != sig {
            *shown.borrow_mut() = sig;
            fill(&m, &body);
        }
    };
    refresh();
    Pane { root: tv.upcast(), refresh: Box::new(refresh) }
}

fn signature(m: &Model) -> String {
    let inbox = m.inbox.borrow();
    let accounts: Vec<String> = m.accounts.borrow().iter().map(|a| format!("{}:{}", a.id, inbox.get(&a.id).map_or(String::new(), |l| l.iter().map(|e| format!("{}{}", e.id, e.verified)).collect::<Vec<_>>().join(",")))).collect();
    let vaults: Vec<String> = m.vaults.borrow().iter().map(|v| format!("{}{}{:?}{}{}", v.id, v.name, v.role, v.is_default, v.with_access.join(","))).collect();
    let busy: Vec<String> = m.running.borrow().iter().filter(|k| k.starts_with("inbox/")).cloned().collect();
    format!("{}|{}|{}", accounts.join(";"), vaults.join(","), busy.join(","))
}

fn fill(m: &Rc<Model>, body: &gtk::Box) {
    let had = ui::begin_refill(body);
    let accounts = m.accounts.borrow().clone();
    let inbox = m.inbox.borrow();
    if accounts.iter().all(|a| inbox.get(&a.id).is_none_or(|l| l.is_empty())) {
        let s = adw::StatusPage::new();
        s.set_icon_name(Some("mail-unread-symbolic"));
        s.set_title("Your Inbox is empty");
        s.set_description(Some("Items people send you and your agents' requests show up here."));
        s.set_vexpand(true);
        body.append(&s);
    }
    for a in &accounts {
        let Some(entries) = inbox.get(&a.id).filter(|l| !l.is_empty()) else { continue };
        if accounts.len() > 1 {
            body.append(&heading(&account_label(&a.server, &a.username)));
        }
        for e in entries {
            body.append(&entry(m, &a.id, e));
        }
    }
    ui::refocus(body, had);
}

fn entry(m: &Rc<Model>, account: &str, e: &InboxEntry) -> gtk::Widget {
    // "Your agent" only when the agent is also verified: the server alone could claim an agent is yours.
    let mine = e.from_agent_of_mine && e.verified;
    // One key for everything done to this entry: a second click can't save it twice, or save what's being dismissed.
    let key = format!("inbox/{account}/{}", e.id);
    let busy = m.is_running(&key);
    let card = vbox(10);
    card.add_css_class("card");
    let col = vbox(10);
    col.set_margin_top(14);
    col.set_margin_bottom(14);
    col.set_margin_start(14);
    col.set_margin_end(14);
    card.append(&col);

    let head = hbox(6);
    let icon = gtk::Image::from_icon_name(if mine { "application-x-executable-symbolic" } else { "avatar-default-symbolic" });
    icon.add_css_class("muted");
    head.append(&icon);
    let from = label(&e.from, &["heading"]);
    from.set_wrap(false);
    from.set_ellipsize(pango::EllipsizeMode::End);
    head.append(&from);
    if e.verified {
        head.append(&verified_badge());
    } else {
        head.append(&label("not verified", &["warning-note", "caption"]));
    }
    if mine {
        head.append(&label("your agent", &["muted", "caption"]));
    }
    let gap = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    gap.set_hexpand(true);
    head.append(&gap);
    if let Some(x) = e.expires {
        let until = label(&format!("until {}", day_text(x)), &["muted", "caption"]);
        until.set_wrap(false);
        head.append(&until);
    }
    col.append(&head);

    let actions = hbox(8);
    let dismiss = ui::button("Dismiss", &["flat", "error"]);
    dismiss.set_sensitive(!busy);
    {
        let (m, a, id, key) = (m.clone(), account.to_string(), e.id.clone(), key.clone());
        dismiss.connect_clicked(move |_| {
            let (a2, id2, a3, id3) = (a.clone(), id.clone(), a.clone(), id.clone());
            m.act_key(&key, move |c| c.dismiss_message(a2, id2), move |m, _| {
                m.drop_inbox(&a3, &id3);
                m.sync_all(false);
            });
        });
    }
    match &e.content {
        InboxContent::Item { item } => {
            let row = hbox(12);
            // Someone else's item: its built-in logo, never a fetch.
            row.append(&crate::icons::tile(m, &item.title, &plaintext_ffi::item_brand(item.title.clone(), item.urls.clone()), account, "", 36, false));
            let t = vbox(2);
            t.set_valign(gtk::Align::Center);
            t.append(&label(if item.title.is_empty() { "Untitled" } else { &item.title }, &[]));
            t.append(&label(&kind_name(&item.kind), &["muted", "caption"]));
            row.append(&t);
            col.append(&row);
            let choices: Vec<(String, Box<dyn Fn()>)> = m
                .writable(account)
                .into_iter()
                .map(|v| {
                    let (m, a, id, key, title) = (m.clone(), account.to_string(), e.id.clone(), key.clone(), if item.title.is_empty() { "Untitled".to_string() } else { item.title.clone() });
                    let f: Box<dyn Fn()> = Box::new(move || {
                        let (a2, id2, vid, a3, id3, title) = (a.clone(), id.clone(), v.id.clone(), a.clone(), id.clone(), title.clone());
                        m.act_key(&key, move |c| c.save_from_inbox(a2, id2, Some(vid)), move |m, _| {
                            m.drop_inbox(&a3, &id3);
                            m.sync_all(false);
                            m.toast(&format!("Saved {title}"));
                        });
                    });
                    (vault_name(&v.name).to_string(), f)
                })
                .collect();
            let save = ui::menu_button("Save to vault", choices);
            if busy {
                save.set_sensitive(false);
            }
            actions.append(&save);
            actions.append(&dismiss);
        }
        InboxContent::Request { text } => {
            let t = label(text, &[]);
            t.set_selectable(true);
            col.append(&t);
            // Only your own (verified) agents ask for access; from anyone else it's a lure.
            if !mine {
                col.append(&label("Only your own agents can ask for access, so this request can't be granted here.", &["muted"]));
            } else {
                let shareable = m.shareable(account);
                // Not the ones it's in already: giving it view access there would lower a writer and replace the vault key.
                let offered: Vec<_> = shareable.iter().filter(|v| !v.with_access.contains(&e.from)).cloned().collect();
                if shareable.is_empty() {
                    col.append(&label(NO_SHAREABLE_VAULT, &["muted"]));
                } else if offered.is_empty() {
                    col.append(&label(&already_in_all(&e.from), &["muted"]));
                } else {
                    let choices: Vec<(String, Box<dyn Fn()>)> = offered
                        .into_iter()
                        .map(|v| {
                            let name = vault_name(&v.name).to_string();
                            let (m, a, id, key, from, n) = (m.clone(), account.to_string(), e.id.clone(), key.clone(), e.from.clone(), name.clone());
                            let f: Box<dyn Fn()> = Box::new(move || {
                                let (a2, id2, vid, from2, a3, id3, from3, n) = (a.clone(), id.clone(), v.id.clone(), from.clone(), a.clone(), id.clone(), from.clone(), n.clone());
                                m.act_key(
                                    &key,
                                    move |c| {
                                        // Only adds: refused when another device gave it access since this one synced.
                                        c.add_member(a2.clone(), vid, from2, Role::Reader)?;
                                        c.dismiss_message(a2, id2)
                                    },
                                    move |m, _| {
                                        m.drop_inbox(&a3, &id3);
                                        m.sync_all(false);
                                        m.toast(&format!("{from3} can view {n} now"));
                                    },
                                );
                            });
                            (format!("{name} (can view)"), f)
                        })
                        .collect();
                    let grant = ui::menu_button("Give access to a vault…", choices);
                    grant.set_sensitive(!busy);
                    actions.append(&grant);
                }
                let send = ui::button("Send an item…", &[]);
                let (m, a, to) = (m.clone(), account.to_string(), e.from.clone());
                send.connect_clicked(move |b| pick_item(b, &m, &a, &to));
                actions.append(&send);
            }
            actions.append(&dismiss);
        }
        InboxContent::Unreadable { reason } => col.append(&label(reason, &["warning-note"])),
    }
    if actions.first_child().is_some() {
        col.append(&actions);
    }
    card.upcast()
}

/// Pick one of an account's items to send someone (the agent that asked for it), then Send.
fn pick_item(parent: &gtk::Button, m: &Rc<Model>, account: &str, to: &str) {
    let body = vbox(12);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search"));
    body.append(&search);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::Single);
    body.append(&list);
    let error = ui::note("error");
    body.append(&error);
    let send = ui::pill("Send", true);
    send.set_sensitive(false);
    body.append(&send);
    let d = ui::dialog(&format!("Send to {to}"), 460, &body);
    d.set_content_height(560);
    // What each row is, by index: (vault, item, title).
    let shown: Rc<RefCell<Vec<(String, String, String)>>> = Rc::default();
    let fill = {
        let (m, a, list, shown) = (m.clone(), account.to_string(), list.downgrade(), shown.clone());
        move |q: String| {
            let Some(list) = list.upgrade() else { return };
            list.remove_all();
            shown.borrow_mut().clear();
            for s in m.core.items(Some(a.clone()), None, q, false) {
                let row = adw::ActionRow::new();
                let title = if s.title.is_empty() { "Untitled".to_string() } else { s.title.clone() };
                row.set_title(&glib::markup_escape_text(&title));
                row.set_subtitle(&glib::markup_escape_text(&s.vault_name));
                row.add_prefix(&crate::icons::tile(&m, &s.title, &s.brand, &s.account_id, &s.icon_host, 32, false));
                // Highlights like a button; activating only selects it.
                row.set_activatable(true);
                list.append(&row);
                shown.borrow_mut().push((s.vault_id, s.id, title));
            }
        }
    };
    fill(String::new());
    search.connect_search_changed(move |s| fill(s.text().to_string()));
    let sb = send.downgrade();
    let (m2, key) = (m.clone(), format!("send/{account}/{to}"));
    list.connect_selected_rows_changed(move |l| {
        if let Some(b) = sb.upgrade() {
            b.set_sensitive(l.selected_row().is_some() && !m2.is_running(&key));
        }
    });
    // Enter in the search picks the first match; nothing goes until Send.
    let l = list.downgrade();
    search.connect_activate(move |_| {
        let Some(l) = l.upgrade() else { return };
        if let Some(r) = l.row_at_index(0) {
            l.select_row(Some(&r));
            r.grab_focus();
        }
    });
    let (m, a, to, lw, ew, dw) = (m.clone(), account.to_string(), to.to_string(), list.downgrade(), error.downgrade(), d.downgrade());
    send.connect_clicked(move |b| {
        let (Some(list), Some(error), Some(d)) = (lw.upgrade(), ew.upgrade(), dw.upgrade()) else { return };
        let Some((v, id, title)) = list.selected_row().and_then(|r| shown.borrow().get(r.index() as usize).cloned()) else { return };
        let key = format!("send/{a}/{to}");
        // One at a time.
        if !m.running.borrow_mut().insert(key.clone()) {
            return;
        }
        set_note(&error, None);
        b.set_sensitive(false);
        d.set_can_close(false);
        let (m, a, to, ew, dw, bw, lw) = (m.clone(), a.clone(), to.clone(), ew.clone(), dw.clone(), b.downgrade(), lw.clone());
        let e = m.epoch();
        glib::spawn_future_local(async move {
            let (a2, to2) = (a.clone(), to.clone());
            let r = m.call(move |c| c.send_item(a2, v, id, to2, None)).await;
            m.running.borrow_mut().remove(&key);
            if m.epoch() != e {
                return;
            }
            if let Some(d) = dw.upgrade() {
                d.set_can_close(true);
            }
            if let (Some(b), Some(l)) = (bw.upgrade(), lw.upgrade()) {
                b.set_sensitive(l.selected_row().is_some());
            }
            match r {
                Ok(()) => {
                    m.toast(&format!("Sent {title} to {to}"));
                    if let Some(d) = dw.upgrade() {
                        d.close();
                    }
                }
                Err(x) => {
                    if let Some(error) = ew.upgrade() {
                        set_note(&error, Some(&error_text(&x)));
                    }
                }
            }
        });
    });
    ui::focus_when_shown(&body, &search);
    d.present(Some(parent));
}

fn already_in_all(name: &str) -> String {
    format!("{name} already has access to every vault you can share. To change what it can do, share that vault with it again from the vault's Members.")
}

//! The Inbox: your agents' sessions waiting to be let into a vault (Allow, Turn down), then teams inviting you (Join,
//! Decline), items people sent (Save to vault, Dismiss) and your agents' access requests (Give access to a vault…, Send an item…, Dismiss), newest
//! first, as every sync reads them.

use crate::editor::kind_name;
use crate::home::Pane;
use crate::l10n::{self, t, tf};
use crate::model::{Model, account_label, date_text, day_text, error_text};
use crate::sharing::{self, NO_SHAREABLE_VAULT, heading, vault_name, verified_badge};
use crate::ui::{self, hbox, label, set_note, vbox};
use adw::prelude::*;
use gtk::{glib, pango};
use plaintext_ffi::{AgentApproval, InboxContent, InboxEntry, PlaintextError, Role};
use std::cell::RefCell;
use std::rc::Rc;

pub fn pane(model: &Rc<Model>, start: gtk::Widget) -> Pane {
    let (tv, header) = sharing::shell(t("Inbox"), &start);
    let sync = ui::icon_button("view-refresh-symbolic", t("Check for new (F5)"));
    sync.set_action_name(Some("win.sync"));
    header.pack_end(&sync);
    let body = vbox(12);
    tv.set_content(Some(&ui::page_body(&body, 680)));
    let shown = RefCell::new(String::new());
    let m = model.clone();
    let refresh = move || {
        // Busy while a sync asked for by hand runs (F5 too).
        let since = m.running.borrow().get(crate::model::SYNC).map(|(_, t)| *t);
        match since {
            Some(t) if !sync.has_css_class("busy") => ui::busy_since(&sync, "", t),
            None if sync.has_css_class("busy") => ui::unbusy(&sync),
            _ => {}
        }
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
    let busy: Vec<String> = m.running.borrow().keys().filter(|k| k.starts_with("inbox/")).cloned().collect();
    let approvals: Vec<String> = m.approvals.borrow().iter().flat_map(|(a, l)| l.iter().map(move |x| format!("{a}/{}", x.id))).collect();
    format!("{}|{}|{}|{}", accounts.join(";"), vaults.join(","), busy.join(","), approvals.join(","))
}

fn fill(m: &Rc<Model>, body: &gtk::Box) {
    let had = ui::begin_refill(body);
    let accounts = m.accounts.borrow().clone();
    let inbox = m.inbox.borrow();
    let approvals = m.approvals.borrow();
    let none = |a: &str| inbox.get(a).is_none_or(|l| l.is_empty()) && approvals.get(a).is_none_or(|l| l.is_empty());
    if accounts.iter().all(|a| none(&a.id)) {
        let s = adw::StatusPage::new();
        s.set_icon_name(Some("mail-unread-symbolic"));
        s.set_title(t("Your Inbox is empty"));
        s.set_description(Some(t("Items people send you and your agents’ requests show up here.")));
        s.set_vexpand(true);
        body.append(&s);
    }
    for a in accounts.iter().filter(|a| !none(&a.id)) {
        if accounts.len() > 1 {
            body.append(&heading(&account_label(&a.server, &a.username)));
        }
        for x in approvals.get(&a.id).into_iter().flatten() {
            body.append(&approval(m, &a.id, x));
        }
        for e in inbox.get(&a.id).into_iter().flatten() {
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
    } else if !matches!(e.content, InboxContent::TeamInvite { .. }) {
        head.append(&label(t("not verified"), &["warning-note", "caption"]));
    }
    if mine {
        head.append(&label(t("your agent"), &["muted", "caption"]));
    }
    let gap = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    gap.set_hexpand(true);
    head.append(&gap);
    if let Some(x) = e.expires {
        let until = label(&tf("until {date}", &[("date", &day_text(x))]), &["muted", "caption"]);
        until.set_wrap(false);
        head.append(&until);
    }
    col.append(&head);

    let actions = hbox(8);
    let dismiss = ui::button(t("Dismiss"), &["flat", "error"]);
    ui::busy_for(&dismiss, m, &key, "dismiss", t("Dismissing"));
    {
        let (m, a, id, key) = (m.clone(), account.to_string(), e.id.clone(), key.clone());
        dismiss.connect_clicked(move |_| {
            let (a2, id2, a3, id3) = (a.clone(), id.clone(), a.clone(), id.clone());
            m.act_key(&key, "dismiss", move |c| c.dismiss_message(a2, id2), move |m, _| {
                m.drop_inbox(&a3, &id3);
                m.sync_all(false);
            });
        });
    }
    match &e.content {
        InboxContent::Item { item } => {
            let row = hbox(12);
            // Someone else's item: its built-in logo, never a fetch.
            row.append(&crate::icons::tile(m, &item.title, &plaintext_ffi::item_brand(item.title.clone(), item.urls.clone(), item.kind.clone(), item.sections.clone()), account, "", 36, false));
            let words = vbox(2);
            words.set_valign(gtk::Align::Center);
            words.append(&label(if item.title.is_empty() { t("Untitled") } else { &item.title }, &[]));
            words.append(&label(&kind_name(&item.kind), &["muted", "caption"]));
            row.append(&words);
            col.append(&row);
            let choices: Vec<(String, Box<dyn Fn()>)> = m
                .writable(account)
                .into_iter()
                .map(|v| {
                    let (m, a, id, key, title) = (m.clone(), account.to_string(), e.id.clone(), key.clone(), if item.title.is_empty() { t("Untitled").to_string() } else { item.title.clone() });
                    let f: Box<dyn Fn()> = Box::new(move || {
                        let (a2, id2, vid, a3, id3, title) = (a.clone(), id.clone(), v.id.clone(), a.clone(), id.clone(), title.clone());
                        m.act_key(&key, "save", move |c| c.save_from_inbox(a2, id2, Some(vid)), move |m, _| {
                            m.drop_inbox(&a3, &id3);
                            m.sync_all(false);
                            m.toast(&tf("Saved {name}", &[("name", &title)]));
                        });
                    });
                    (vault_name(&v.name).to_string(), f)
                })
                .collect();
            let save = ui::menu_button(t("Save to vault"), choices);
            ui::busy_for(&save, m, &key, "save", t("Saving"));
            actions.append(&save);
            actions.append(&dismiss);
        }
        InboxContent::Request { text } => {
            let words = label(text, &[]);
            words.set_selectable(true);
            col.append(&words);
            // Only your own (verified) agents ask for access; from anyone else it's a lure.
            if !mine {
                col.append(&label(t("Only your own agents can ask for access, so this request can't be granted here."), &["muted"]));
            } else {
                let shareable = m.shareable(account);
                // Not the ones it's in already: giving it view access there would lower a writer and replace the vault key.
                let offered: Vec<_> = shareable.iter().filter(|v| !v.with_access.contains(&e.from)).cloned().collect();
                if shareable.is_empty() {
                    col.append(&label(t(NO_SHAREABLE_VAULT), &["muted"]));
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
                                    "give",
                                    move |c| {
                                        // Only adds: refused when another device gave it access since this one synced.
                                        c.add_member(a2.clone(), vid, from2, Role::Reader)?;
                                        c.dismiss_message(a2, id2)
                                    },
                                    move |m, _| {
                                        m.drop_inbox(&a3, &id3);
                                        m.sync_all(false);
                                        m.toast(&tf("{name} can view {vault} now.", &[("name", &from3), ("vault", &n)]));
                                    },
                                );
                            });
                            (tf("{name} (can view)", &[("name", &name)]), f)
                        })
                        .collect();
                    let grant = ui::menu_button(t("Give access to a vault…"), choices);
                    ui::busy_for(&grant, m, &key, "give", t("Giving access"));
                    actions.append(&grant);
                }
                let send = ui::button(t("Send an item…"), &[]);
                let (m, a, to) = (m.clone(), account.to_string(), e.from.clone());
                send.connect_clicked(move |b| pick_item(b, &m, &a, &to));
                actions.append(&send);
            }
            actions.append(&dismiss);
        }
        InboxContent::TeamInvite { name } => {
            let vars: [(&str, &dyn std::fmt::Display); 2] = [("owner", &e.from), ("team", name)];
            col.append(&label(&tf("{owner}’s team {team} invites you.", &vars), &[]));
            let answered = |said: String| {
                let (a, id) = (account.to_string(), e.id.clone());
                move |m: &Rc<Model>, r: Result<(), PlaintextError>| {
                    match r {
                        Ok(()) => {
                            m.drop_inbox(&a, &id);
                            m.toast(&said);
                        }
                        Err(x) => m.show(&x),
                    }
                    m.cache.borrow_mut().people.remove(&a);
                    // Refused, it may be gone: the sync finds out.
                    m.sync_all(false);
                }
            };
            let join = ui::button(t("Join"), &["suggested-action"]);
            ui::says(&join, &tf("Join {owner}'s team {team}", &vars));
            ui::busy_for(&join, m, &key, "join", t("Joining"));
            let (m1, k, a, id, heading, then) = (m.clone(), key.clone(), account.to_string(), e.id.clone(), tf("Join {owner}'s team {team}?", &vars), answered(tf("You’re in {owner}’s team {team} now.", &vars)));
            join.connect_clicked(move |b| {
                let (m, k, a, id, then) = (m1.clone(), k.clone(), a.clone(), id.clone(), then.clone());
                let d = ui::confirm(b, &heading, t("It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it."), t("Join"), move || {
                    let (a, id) = (a.clone(), id.clone());
                    m.act_key(&k, "join", move |c| Ok(c.join_team(a, id)), then.clone());
                });
                d.set_response_appearance("yes", adw::ResponseAppearance::Suggested);
                d.set_default_response(Some("yes"));
            });
            let decline = ui::button(t("Decline"), &["flat"]);
            ui::says(&decline, &tf("Decline {owner}'s team {team}", &vars));
            ui::busy_for(&decline, m, &key, "decline", t("Declining"));
            let (m, k, a, id, then) = (m.clone(), key.clone(), account.to_string(), e.id.clone(), answered(tf("Declined {owner}’s team {team}.", &vars)));
            decline.connect_clicked(move |_| {
                let (a, id) = (a.clone(), id.clone());
                m.act_key(&k, "decline", move |c| Ok(c.decline_team(a, id)), then.clone());
            });
            actions.append(&join);
            actions.append(&decline);
        }
        InboxContent::Unreadable { reason } => col.append(&label(&l10n::lookup(reason), &["warning-note"])),
    }
    if actions.first_child().is_some() {
        col.append(&actions);
    }
    card.upcast()
}

/// One of your agents' sessions waiting to be let into a vault that asks you first: Allow (for up to 12 hours, while
/// that session lasts) or Turn down (for that session).
fn approval(m: &Rc<Model>, account: &str, x: &AgentApproval) -> gtk::Widget {
    let key = format!("inbox/{account}/{}", x.id);
    let card = vbox(10);
    card.add_css_class("card");
    let col = vbox(10);
    col.set_margin_top(14);
    col.set_margin_bottom(14);
    col.set_margin_start(14);
    col.set_margin_end(14);
    card.append(&col);
    let head = hbox(6);
    let icon = gtk::Image::from_icon_name("application-x-executable-symbolic");
    icon.add_css_class("muted");
    head.append(&icon);
    let from = label(&x.agent, &["heading"]);
    from.set_wrap(false);
    from.set_ellipsize(pango::EllipsizeMode::End);
    head.append(&from);
    head.append(&label(t("your agent"), &["muted", "caption"]));
    let gap = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    gap.set_hexpand(true);
    head.append(&gap);
    let when = label(&date_text(x.asked * 1000), &["muted", "caption"]);
    when.set_wrap(false);
    head.append(&when);
    col.append(&head);
    // None: it didn't say which vault.
    let vault = (!x.vault_name.is_empty()).then(|| vault_name(&x.vault_name).to_string());
    col.append(&label(&match &vault {
        Some(v) => tf("A new session of {name} wants to open {vault} and checks with you first. Allow it only if you just started it, or expected it to run now.", &[("name", &x.agent), ("vault", v)]),
        None => tf("A new session of {name} wants to open a vault and checks with you first. Allow it only if you just started it, or expected it to run now.", &[("name", &x.agent)]),
    }, &[]));
    if !x.session.is_empty() {
        let code = label(&tf("Session {code}: the agent shows the same code where it waits.", &[("code", &x.session)]), &["muted", "caption"]);
        code.set_selectable(true);
        col.append(&code);
    }
    let actions = hbox(8);
    for (text, allow, what, doing, classes) in [
        (/* i18n */ "Allow", true, "allow", /* i18n */ "Allowing", &["suggested-action"][..]),
        (/* i18n */ "Turn down", false, "turn down", /* i18n */ "Turning down", &["flat", "error"][..]),
    ] {
        let b = ui::button(t(text), classes);
        ui::busy_for(&b, m, &key, what, t(doing));
        let (m, a, id, key, agent, vault) = (m.clone(), account.to_string(), x.id.clone(), key.clone(), x.agent.clone(), vault.clone());
        b.connect_clicked(move |_| {
            let (a2, id2, a3, id3, agent, vault) = (a.clone(), id.clone(), a.clone(), id.clone(), agent.clone(), vault.clone());
            // Gone meanwhile (the session ended, or it asked again): off the Inbox all the same.
            let work = move |c: &plaintext_ffi::PlaintextApp| match c.answer_approval(a2, id2, allow) {
                Err(PlaintextError::Server { code: 404, .. } | PlaintextError::NotFound { .. }) => Ok(false),
                r => r.map(|()| true),
            };
            m.act_key(&key, what, work, move |m, answered| {
                m.drop_approval(&a3, &id3, answered);
                m.toast(&match (answered, allow, &vault) {
                    (false, _, _) => tf("{name}'s session isn't waiting any more", &[("name", &agent)]),
                    (true, true, Some(v)) => tf("{name} can open {vault} in this session", &[("name", &agent), ("vault", v)]),
                    (true, true, None) => tf("{name} can open a vault in this session", &[("name", &agent)]),
                    (true, false, _) => tf("Turned down {name}'s session", &[("name", &agent)]),
                });
            });
        });
        actions.append(&b);
    }
    col.append(&actions);
    card.upcast()
}

/// Pick one of an account's items to send someone (the agent that asked for it), then Send.
fn pick_item(parent: &gtk::Button, m: &Rc<Model>, account: &str, to: &str) {
    let body = vbox(12);
    let search = ui::search_entry(t("Search"));
    body.append(&search);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::Single);
    body.append(&list);
    let error = ui::note("error");
    body.append(&error);
    let send = ui::pill(t("Send"), true);
    send.set_sensitive(false);
    body.append(&send);
    let d = ui::dialog(&tf("Send to {name}", &[("name", &to)]), 460, &body);
    d.set_content_height(560);
    // What each row is, by index: (vault, item, title).
    let shown: Rc<RefCell<Vec<(String, String, String)>>> = Rc::default();
    let fill = {
        let (m, a, list, shown) = (m.clone(), account.to_string(), list.downgrade(), shown.clone());
        move |q: String| {
            let Some(list) = list.upgrade() else { return };
            list.remove_all();
            shown.borrow_mut().clear();
            // Enough to pick from; the search finds the rest.
            for s in m.core.items(Some(a.clone()), None, q, false).into_iter().take(crate::home::PAGE) {
                let row = adw::ActionRow::new();
                let title = if s.title.is_empty() { t("Untitled").to_string() } else { s.title.clone() };
                row.set_title(&glib::markup_escape_text(&title));
                row.set_subtitle(&glib::markup_escape_text(vault_name(&s.vault_name)));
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
        if !m.start(&key, "send") {
            return;
        }
        set_note(&error, None);
        ui::busy(b, t("Sending"));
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
                ui::unbusy(&b);
                b.set_sensitive(l.selected_row().is_some());
            }
            match r {
                Ok(()) => {
                    m.toast(&tf("Sent {title} to {name}", &[("title", &title), ("name", &to)]));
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
    tf("{name} already has access to every vault you can share.\n\nTo change what it can do, share that vault with it again from the vault's Members.", &[("name", &name)])
}

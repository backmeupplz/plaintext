//! Agents: each account's agents with their vault access, expiry and last activity, and an off switch. New agent walks
//! through name, vault and role, and expiry, then shows its key once. Access is given and taken per vault.

use crate::home::Pane;
use crate::model::{Model, account_label, date_text, day_text, error_text};
use crate::sharing::{self, EXPIRIES, NO_SHAREABLE_VAULT, combo, expires_at, heading, role_name, vault_name};
use crate::ui::{self, boxed_list, hbox, label, set_note, vbox};
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::{AccountInfo, AgentAccess, AgentInfo, Role};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// An account's agents, and the ones this account has verified (one it makes is pinned then, on any of its devices).
/// Only these are given vaults: the server alone could list a stranger as yours.
type Read = Result<(Vec<AgentInfo>, HashSet<String>), String>;

struct State {
    model: Rc<Model>,
    body: gtk::Box,
    agents: RefCell<HashMap<String, Read>>,
    /// Each account's latest read: an older one finishing after it doesn't overwrite what it read.
    reads: RefCell<HashMap<String, u32>>,
    shown: RefCell<String>,
    /// The vaults when the agents were read: leaving or sharing one elsewhere changes their access, so they're read again.
    vaults: RefCell<String>,
}

pub fn pane(model: &Rc<Model>, start: gtk::Widget) -> Pane {
    let (tv, _) = sharing::shell("Agents", &start);
    let body = vbox(12);
    tv.set_content(Some(&ui::page_body(&body, 680)));
    let st = Rc::new(State { model: model.clone(), body, agents: RefCell::default(), reads: RefCell::default(), shown: RefCell::default(), vaults: RefCell::default() });
    st.refresh();
    let s = st.clone();
    Pane { root: tv.upcast(), refresh: Box::new(move || s.refresh()) }
}

fn vaults_sig(m: &Model) -> String {
    m.vaults.borrow().iter().map(|v| format!("{}/{}/{}/{:?}/{}", v.account_id, v.id, v.name, v.role, v.members.join(","))).collect::<Vec<_>>().join(";")
}

impl State {
    fn load(self: &Rc<Self>, account: &str) {
        let read = {
            let mut r = self.reads.borrow_mut();
            let n = r.entry(account.to_string()).or_default();
            *n += 1;
            *n
        };
        let (w, m, a) = (Rc::downgrade(self), self.model.clone(), account.to_string());
        glib::spawn_future_local(async move {
            let a2 = a.clone();
            let r = m
                .call(move |c| {
                    let l = c.agents(a2.clone())?;
                    let verified = l.iter().filter(|x| c.is_verified(a2.clone(), x.name.clone())).map(|x| x.name.clone()).collect();
                    Ok::<_, plaintext_ffi::PlaintextError>((l, verified))
                })
                .await;
            let Some(st) = w.upgrade() else { return };
            if st.reads.borrow().get(&a) != Some(&read) {
                return;
            }
            st.agents.borrow_mut().insert(a, r.map_err(|e| error_text(&e)));
            st.refresh();
        });
    }

    fn reload_all(self: &Rc<Self>) {
        let ids: Vec<String> = self.model.accounts.borrow().iter().map(|a| a.id.clone()).collect();
        for id in ids {
            self.load(&id);
        }
    }

    /// Drawn again only when what it shows changed, so a sync doesn't close an open menu or lose the focus.
    fn refresh(self: &Rc<Self>) {
        let m = &self.model;
        let vs = vaults_sig(m);
        if *self.vaults.borrow() != vs {
            *self.vaults.borrow_mut() = vs.clone();
            self.reload_all();
        }
        let agents = self.agents.borrow();
        let sig = format!(
            "{}|{vs}|{}",
            m.accounts
                .borrow()
                .iter()
                .map(|a| format!(
                    "{}:{}",
                    a.id,
                    match agents.get(&a.id) {
                        None => "-".into(),
                        Some(Err(e)) => e.clone(),
                        Some(Ok((l, v))) => l
                            .iter()
                            .map(|x| format!("{}{}{}{:?}{}", x.name, x.disabled, v.contains(&x.name), x.last_active, x.access.iter().map(|y| format!("{}{:?}{:?}", y.vault_id, y.role, y.expires)).collect::<String>()))
                            .collect::<Vec<_>>()
                            .join(","),
                    }
                ))
                .collect::<Vec<_>>()
                .join(";"),
            m.running.borrow().iter().filter(|k| k.starts_with("agent/")).cloned().collect::<Vec<_>>().join(",")
        );
        if *self.shown.borrow() == sig {
            return;
        }
        *self.shown.borrow_mut() = sig;
        let b = &self.body;
        let had = ui::begin_refill(b);
        b.append(&label("An agent is an account for a script or an AI assistant. It reaches only the vaults you give it, and asks you in the Inbox when it needs more.", &["muted"]));
        let accounts = m.accounts.borrow().clone();
        for a in &accounts {
            b.append(&heading(&if accounts.len() > 1 { account_label(&a.server, &a.username) } else { "Your agents".into() }));
            match agents.get(&a.id) {
                None => {
                    let s = gtk::Spinner::new();
                    s.start();
                    s.set_halign(gtk::Align::Start);
                    b.append(&s);
                }
                Some(Err(e)) => b.append(&label(e, &["error"])),
                Some(Ok((list, verified))) => {
                    for ag in list {
                        b.append(&self.agent(&a.id, ag, verified.contains(&ag.name)));
                    }
                }
            }
            let new = ui::button("New agent", &[]);
            new.set_halign(gtk::Align::Start);
            let (w, a) = (Rc::downgrade(self), a.clone());
            new.connect_clicked(move |btn| {
                if let Some(st) = w.upgrade() {
                    new_agent(btn, &st, &a);
                }
            });
            b.append(&new);
        }
        ui::refocus(b, had);
    }

    /// The vault page's Verify, in a dialog: an agent made elsewhere can be verified here, not only from a vault it's in.
    fn verify(self: &Rc<Self>, parent: &gtk::Button, account: &str, name: &str) {
        let dw: Rc<RefCell<glib::WeakRef<adw::Dialog>>> = Rc::default();
        let (w, a, d2) = (Rc::downgrade(self), account.to_string(), dw.clone());
        let done: Rc<dyn Fn(&str)> = Rc::new(move |who: &str| {
            let Some(st) = w.upgrade() else { return };
            st.model.toast(&format!("{who} is verified"));
            st.model.reload();
            st.load(&a);
            if let Some(d) = d2.borrow().upgrade() {
                d.close();
            }
        });
        let body = sharing::verify_body(&self.model, account, name, true, done);
        let d = ui::dialog(&format!("Verify {name}"), 520, &body);
        // Room for both fingerprints: a dialog doesn't grow once it's up.
        d.set_content_height(420);
        dw.borrow().set(Some(&d));
        d.present(Some(parent));
    }

    fn agent(self: &Rc<Self>, account: &str, ag: &AgentInfo, mine: bool) -> gtk::Widget {
        let m = &self.model;
        let key = format!("agent/{account}/{}", ag.name);
        let busy = m.is_running(&key);
        let card = vbox(0);
        card.add_css_class("card");
        let col = vbox(6);
        col.set_margin_top(12);
        col.set_margin_bottom(12);
        col.set_margin_start(14);
        col.set_margin_end(14);
        card.append(&col);
        let head = hbox(8);
        let icon = gtk::Image::from_icon_name("application-x-executable-symbolic");
        icon.add_css_class("accent");
        head.append(&icon);
        let name = label(&ag.name, &["heading"]);
        name.set_hexpand(true);
        head.append(&name);
        let on = gtk::Switch::new();
        on.set_active(!ag.disabled);
        on.set_sensitive(!ag.disabled && !busy);
        on.set_valign(gtk::Align::Center);
        on.update_property(&[gtk::accessible::Property::Label(&format!("{} on", ag.name))]);
        {
            let (w, a, n, key) = (Rc::downgrade(self), account.to_string(), ag.name.clone(), key.clone());
            on.connect_state_set(move |sw, state| {
                if state {
                    return glib::Propagation::Proceed;
                }
                let (w, a, n, key, swr) = (w.clone(), a.clone(), n.clone(), key.clone(), sw.downgrade());
                let d = ui::confirm(sw, &format!("Turn off {n}?"), "Its key stops working everywhere. This can't be undone; make a new agent if you need one again.", "Turn off", move || {
                    let Some(st) = w.upgrade() else { return };
                    let (a2, n2, w2, a3) = (a.clone(), n.clone(), w.clone(), a.clone());
                    st.model.act_key(&key, move |c| c.disable_user(a2, n2), move |_, _| {
                        if let Some(st) = w2.upgrade() {
                            st.load(&a3);
                        }
                    });
                });
                // Not turned off (yet): the switch stays on until the server says so and it's read again.
                d.connect_closed(move |_| {
                    if let Some(sw) = swr.upgrade() {
                        sw.set_active(true);
                    }
                });
                glib::Propagation::Stop
            });
        }
        head.append(&on);
        col.append(&head);
        let managed = m.shareable(account);
        for x in &ag.access {
            let line = hbox(8);
            let mut text = format!("{}: {}", vault_name(&x.vault_name), role_name(Some(x.role)).to_lowercase());
            if let Some(e) = x.expires {
                text += &format!(", until {}", day_text(e));
            }
            let l = label(&text, &["muted"]);
            l.set_hexpand(true);
            line.append(&l);
            // Taking it away gives the vault a new key, as for a person.
            if !ag.disabled && managed.iter().any(|v| v.id == x.vault_id) {
                let rm = ui::button("Remove", &["flat", "error"]);
                rm.set_sensitive(!busy);
                let (w, a, n, x) = (Rc::downgrade(self), account.to_string(), ag.name.clone(), AgentAccess { vault_id: x.vault_id.clone(), vault_name: x.vault_name.clone(), role: x.role, expires: x.expires });
                rm.connect_clicked(move |b| {
                    let vault = vault_name(&x.vault_name).to_string();
                    let (w, a, n, vid) = (w.clone(), a.clone(), n.clone(), x.vault_id.clone());
                    ui::confirm(b, &format!("Take {vault} away from {n}?"), "The vault gets a new key, so its key can't open anything added from now on.", "Remove from vault", move || {
                        let Some(st) = w.upgrade() else { return };
                        let (a2, v2, n2, w2, a3, n3, vault) = (a.clone(), vid.clone(), n.clone(), w.clone(), a.clone(), n.clone(), vault.clone());
                        st.model.act_key(&format!("agent/{a}/{n}"), move |c| c.revoke(a2, v2, n2), move |m, _| {
                            m.toast(&format!("Removed {n3} from {vault}"));
                            if let Some(st) = w2.upgrade() {
                                st.load(&a3);
                            }
                        });
                    });
                });
                line.append(&rm);
            }
            col.append(&line);
        }
        if !ag.disabled && !mine {
            let line = hbox(8);
            let l = label("This agent isn't verified, so it can't be given a vault.", &["warning-note", "caption"]);
            l.set_hexpand(true);
            line.append(&l);
            let vb = ui::button("Verify", &["flat"]);
            vb.set_valign(gtk::Align::Center);
            let (w, a, n) = (Rc::downgrade(self), account.to_string(), ag.name.clone());
            vb.connect_clicked(move |b| {
                if let Some(st) = w.upgrade() {
                    st.verify(b, &a, &n);
                }
            });
            line.append(&vb);
            col.append(&line);
        }
        if !ag.disabled && mine {
            let mut choices: Vec<(String, Box<dyn Fn()>)> = vec![];
            for v in managed.iter().filter(|v| ag.access.iter().all(|x| x.vault_id != v.id)) {
                for r in [Role::Reader, Role::Writer] {
                    let (w, a, n, vid, vname, key) = (Rc::downgrade(self), account.to_string(), ag.name.clone(), v.id.clone(), vault_name(&v.name).to_string(), key.clone());
                    choices.push((
                        format!("{vname} · {}", role_name(Some(r))),
                        Box::new(move || {
                            let Some(st) = w.upgrade() else { return };
                            let (a2, v2, n2, w2, a3, n3, vname) = (a.clone(), vid.clone(), n.clone(), w.clone(), a.clone(), n.clone(), vname.clone());
                            st.model.act_key(&key, move |c| c.share_vault(a2, v2, n2, r, None), move |m, _| {
                                m.toast(&format!("{n3} can {} {vname} now", if r == Role::Writer { "edit" } else { "view" }));
                                if let Some(st) = w2.upgrade() {
                                    st.load(&a3);
                                }
                            });
                        }),
                    ));
                }
            }
            if !choices.is_empty() {
                let give = ui::menu_button("Give access to a vault", choices);
                give.set_sensitive(!busy);
                give.set_margin_top(4);
                col.append(&give);
            }
        }
        col.append(&label(&ag.last_active.map_or("Not used yet".into(), |t| format!("Last active {}", date_text(t * 1000))), &["muted", "caption"]));
        card.upcast()
    }
}

/// Name, vault and role, expiry; then the key, shown once, with how to use it. Nothing closes it then but Done (or a
/// lock).
fn new_agent(parent: &gtk::Button, st: &Rc<State>, a: &AccountInfo) {
    let m = st.model.clone();
    let owned = m.shareable(&a.id);
    let body = vbox(14);
    let form = vbox(14);
    let list = boxed_list();
    let name = adw::EntryRow::new();
    name.set_title("Name, such as deploy-bot");
    list.append(&name);
    let names: Vec<&str> = owned.iter().map(|v| vault_name(&v.name)).collect();
    let vault = combo("Vault", &names);
    let role = combo("Role", &[role_name(Some(Role::Reader)), role_name(Some(Role::Writer))]);
    let expiry = combo("Expires", &EXPIRIES.map(|e| e.1));
    if !owned.is_empty() {
        list.append(&vault);
    }
    list.append(&role);
    list.append(&expiry);
    form.append(&list);
    if owned.is_empty() {
        form.append(&label(NO_SHAREABLE_VAULT, &["muted"]));
    }
    let create = ui::pill("Create", true);
    create.set_sensitive(false);
    form.append(&create);
    body.append(&form);
    let result = vbox(12);
    result.set_visible(false);
    body.append(&result);
    let error = ui::note("error");
    body.append(&error);
    let (d, header) = ui::dialog_with_header("New agent", 480, &body);
    // Room for the key and how to use it, shown in place of the form.
    d.set_content_height(640);
    let ready = owned.len();
    let c = create.downgrade();
    name.connect_changed(move |e| {
        if let Some(c) = c.upgrade() {
            c.set_sensitive(ready > 0 && plaintext_ffi::valid_username(e.text().trim().to_lowercase()));
        }
    });
    let c = create.downgrade();
    name.connect_entry_activated(move |_| {
        if let Some(c) = c.upgrade()
            && c.is_sensitive()
        {
            c.emit_clicked();
        }
    });
    {
        let (w, account, server, name, vault, role, expiry, form, result, error, dw) =
            (Rc::downgrade(st), a.id.clone(), a.server.clone(), name.downgrade(), vault.downgrade(), role.downgrade(), expiry.downgrade(), form.downgrade(), result.downgrade(), error.downgrade(), d.downgrade());
        let header = header.downgrade();
        create.connect_clicked(move |b| {
            let (Some(st), Some(name), Some(vault), Some(role), Some(expiry), Some(error), Some(d)) = (w.upgrade(), name.upgrade(), vault.upgrade(), role.upgrade(), expiry.upgrade(), error.upgrade(), dw.upgrade()) else { return };
            let Some(v) = owned.get(vault.selected() as usize) else { return };
            let n = name.text().trim().to_lowercase();
            let r = if role.selected() == 1 { Role::Writer } else { Role::Reader };
            let until = expires_at(EXPIRIES[expiry.selected().min(3) as usize].0);
            set_note(&error, None);
            ui::set_busy(b, true, "Create");
            // Not while creating: the key it makes is shown only once.
            d.set_can_close(false);
            let (m, a, vid, b, w, form, result, error, dw, server, header) = (st.model.clone(), account.clone(), v.id.clone(), b.downgrade(), w.clone(), form.clone(), result.clone(), error.downgrade(), dw.clone(), server.clone(), header.clone());
            let e = m.epoch();
            glib::spawn_future_local(async move {
                let (a2, n2) = (a.clone(), n.clone());
                let made = m.call(move |c| c.create_agent(a2, n2, vid, r, until)).await;
                if m.epoch() != e {
                    // The server may have made it (the answer is Locked then, as nothing could be saved here), with the
                    // vault, and its key can't be shown again: say so once unlocked. So may a lost answer; a refusal
                    // made nothing (a taken name is an agent that was already there, not one to turn off).
                    use plaintext_ffi::PlaintextError::*;
                    if matches!(made, Ok(_) | Err(Locked | Network { .. } | Server { code: 500.., .. })) {
                        m.after_unlock(format!("Plaintext locked while it made the agent {n}, so its key was never shown. If {n} is on the Agents page, turn it off there, and make a new agent if you need one."));
                    }
                    return;
                }
                if let Some(b) = b.upgrade() {
                    ui::set_busy(&b, false, "Create");
                }
                let made = match made {
                    Ok(x) => x,
                    Err(x) => {
                        if let Some(d) = dw.upgrade() {
                            d.set_can_close(true);
                        }
                        if let Some(error) = error.upgrade() {
                            set_note(&error, Some(&error_text(&x)));
                        }
                        return;
                    }
                };
                m.reload();
                if let Some(st) = w.upgrade() {
                    st.load(&a);
                }
                let (Some(form), Some(result), Some(d)) = (form.upgrade(), result.upgrade(), dw.upgrade()) else { return };
                form.set_visible(false);
                result.append(&heading("Agent key"));
                // Not selectable: Copy clears it from the clipboard after a while.
                result.append(&label(&made.key, &["code", "monospace"]));
                let copy = ui::pill("Copy", false);
                let (m2, k) = (m.clone(), made.key.clone());
                copy.connect_clicked(move |_| m2.copy(&k, "Agent key", true));
                result.append(&copy);
                if let Some(w) = &made.warning {
                    result.append(&label(w, &["warning-note"]));
                }
                result.append(&label(&format!("This is the only time it's shown. Store it where the agent runs; anyone with it acts as {n}."), &["muted", "caption"]));
                result.append(&heading("Use it"));
                let snippet = label(&format!("export PLAINTEXT_SERVER={server}\nexport PLAINTEXT_AGENT_KEY=…\nAPI_TOKEN=\"pt://Vault/Item/password\" plaintext run -- ./deploy.sh"), &["code", "monospace", "caption"]);
                snippet.set_selectable(true);
                result.append(&snippet);
                result.append(&label("plaintext run swaps each pt:// reference in the environment for the secret. For an AI assistant, add the MCP server: command plaintext, argument mcp, with the first two variables.", &["muted", "caption"]));
                let done = ui::pill("Done", true);
                let dw2 = d.downgrade();
                done.connect_clicked(move |_| {
                    if let Some(d) = dw2.upgrade() {
                        d.force_close();
                    }
                });
                result.append(&done);
                result.set_visible(true);
                // Only Done closes it now (Escape doesn't): the key can't be seen again.
                if let Some(h) = header.upgrade() {
                    h.set_show_end_title_buttons(false);
                }
                copy.grab_focus();
            });
        });
    }
    ui::focus_when_shown(&body, &name);
    d.present(Some(parent));
}

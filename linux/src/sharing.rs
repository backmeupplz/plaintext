//! Vaults and sharing: each account's vaults and Invite someone. A vault opens its people: Add someone, each member's
//! role (changed where it stands by whoever manages the vault), expiry, verified or a Verify button, and Remove, and its
//! activity. The bar over a vault's list opens it too. Verify opens on top. Also
//! the pieces the Inbox and Agents use, and sharing one item (to a person's Inbox, or as a link).

use crate::home::Pane;
use crate::l10n::{lookup, t, tf};
use crate::model::{ItemRef, Model, NEW_VAULT, account_label, date_text, day_text, error_text, vault_key};
use crate::ui::{self, boxed_list, hbox, label, set_note, vbox};
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::{AuditData, MemberInfo, Role, SharedLink, UserData, VaultInfo};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

/// A vault role as the apps word it; None is a role that expired.
pub fn role_name(r: Option<Role>) -> &'static str {
    match r {
        Some(Role::Owner) => t("Can manage"),
        Some(Role::Writer) => t("Can edit"),
        Some(Role::Reader) => t("Can view"),
        None => t("Access ended"),
    }
}

/// Expiry choices for a vault role or a sent item, in seconds from now (0: never).
pub const EXPIRIES: [(u64, &str); 4] = [(0, /* i18n */ "Never"), (86_400, /* i18n */ "In a day"), (604_800, /* i18n */ "In a week"), (2_592_000, /* i18n */ "In 30 days")];
/// A share link always expires, after 30 days at most.
const LINK_EXPIRIES: [(u64, &str); 4] = [(3_600, /* i18n */ "In an hour"), (86_400, /* i18n */ "In a day"), (604_800, /* i18n */ "In a week"), (2_592_000, /* i18n */ "In 30 days")];

/// Unix seconds `seconds` from now, or None for never.
pub fn expires_at(seconds: u64) -> Option<u64> {
    (seconds > 0).then(|| glib::real_time() as u64 / 1_000_000 + seconds)
}

/// Shown through `t`.
pub const NO_SHAREABLE_VAULT: &str = /* i18n */ "Make another vault to share first.\n\nYour Account vault can't be shared: it holds the login for your Plaintext account.";

/// A vault's name as shown: the two the app makes, stored as "Personal" and "Account", in the app's language.
pub fn vault_name(name: &str) -> &str {
    match name {
        "" => crate::l10n::t("Unnamed vault"),
        "Personal" => crate::l10n::t("Personal"),
        "Account" => crate::l10n::t("Account"),
        n => n,
    }
}

/// The page's frame: a header bar with `start` (the sidebar button) and the title.
pub fn shell(title: &str, start: &gtk::Widget) -> (adw::ToolbarView, adw::HeaderBar) {
    let tv = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new(title, "")));
    header.pack_start(start);
    tv.add_top_bar(&header);
    (tv, header)
}

/// A green check for someone whose fingerprint was compared.
pub fn verified_badge() -> gtk::Image {
    let i = gtk::Image::from_icon_name("security-high-symbolic");
    i.add_css_class("accent");
    i.set_tooltip_text(Some(t("Verified")));
    i.update_property(&[gtk::accessible::Property::Label(t("Verified"))]);
    i
}

/// A choice row (role, expiry, vault) over `names`.
pub fn combo(title: &str, names: &[&str]) -> adw::ComboRow {
    let c = ui::combo_row();
    c.set_title(title);
    c.set_model(Some(&gtk::StringList::new(names)));
    c
}

/// A heading over a group, as the other pages have.
pub fn heading(text: &str) -> gtk::Label {
    let h = label(text, &["heading"]);
    h.set_margin_top(8);
    h
}

/// What the page keeps between redraws. Widgets inside reach it weakly: the page is dropped with the window's
/// content on a lock, and the secrets it showed with it.
struct State {
    model: Rc<Model>,
    nav: adw::NavigationView,
    list: gtk::Box,
    shown: RefCell<String>,
    /// Accounts whose server lets anyone sign up: everyone there gets Invite someone, not only the admin.
    open_servers: RefCell<HashSet<String>>,
    vault: RefCell<Option<Rc<VaultView>>>,
}

/// One vault's page.
struct VaultView {
    account: String,
    id: String,
    /// Its name and what's going on, drawn again as they change, as `body` is; `add` between them stays, with what's
    /// typed in it.
    head: gtk::Box,
    add: AddSomeone,
    body: gtk::Box,
    members: RefCell<Option<Result<Vec<MemberInfo>, String>>>,
    audit: RefCell<Vec<AuditData>>,
    shown: RefCell<String>,
    /// `roster_sig` when the members were last read.
    roster: RefCell<String>,
    /// The latest read: an older one finishing after it doesn't overwrite what it read.
    reads: Cell<u32>,
}

pub fn pane(model: &Rc<Model>, start: gtk::Widget) -> Pane {
    let nav = adw::NavigationView::new();
    let (tv, _) = shell(t("Vaults and sharing"), &start);
    let list = vbox(12);
    tv.set_content(Some(&ui::page_body(&list, 680)));
    let root = adw::NavigationPage::new(&tv, t("Vaults and sharing"));
    root.set_tag(Some("vaults"));
    nav.add(&root);
    let st = Rc::new(State {
        model: model.clone(),
        nav: nav.clone(),
        list,
        shown: RefCell::default(),
        open_servers: RefCell::default(),
        vault: RefCell::default(),
    });
    let w = Rc::downgrade(&st);
    nav.connect_popped(move |_, p| {
        if p.tag().as_deref() == Some("vault")
            && let Some(st) = w.upgrade()
        {
            st.vault.borrow_mut().take();
        }
    });
    for a in model.accounts.borrow().iter().filter(|a| !a.admin) {
        let (w, id, server) = (Rc::downgrade(&st), a.id.clone(), a.server.clone());
        let m = model.clone();
        glib::spawn_future_local(async move {
            // Unreachable now: no Invite someone, as on Android.
            if m.call(move |_| plaintext_ffi::server_info(server)).await.is_ok_and(|i| i.open)
                && let Some(st) = w.upgrade()
            {
                st.open_servers.borrow_mut().insert(id);
                st.refresh();
            }
        });
    }
    st.refresh();
    // Opened from the bar over a vault's list: on its people.
    if let Some((a, v)) = model.people_of.take() {
        st.open_vault(&a, &v);
    }
    let s = st.clone();
    Pane { root: nav.upcast(), refresh: Box::new(move || s.refresh()) }
}

impl State {
    /// Drawn again only when what it shows changed, so a sync doesn't close an open menu or lose the focus.
    fn refresh(self: &Rc<Self>) {
        let m = &self.model;
        let sig = format!(
            "{}|{:?}|{:?}",
            m.vaults.borrow().iter().map(|v| format!("{}/{}/{}/{:?}/{}/{}", v.account_id, v.id, v.name, v.role, v.item_count, v.members.join(","))).collect::<Vec<_>>().join(";"),
            self.open_servers.borrow(),
            // Invite someone is greyed out while its invite is made, New vault while one is.
            m.accounts.borrow().iter().filter(|a| m.is_running(&format!("invite/{}", a.id))).map(|a| a.id.clone()).collect::<Vec<_>>(),
        ) + if m.is_running(NEW_VAULT) { "|new" } else { "" };
        if *self.shown.borrow() != sig {
            *self.shown.borrow_mut() = sig;
            self.fill_list();
        }
        let v = self.vault.borrow().clone();
        if let Some(v) = v {
            if m.vault(&v.account, &v.id).is_none() {
                // Left, or no longer shared with this account.
                self.nav.pop_to_tag("vaults");
            } else {
                // Someone joined or left, or a role changed, elsewhere: read the members again.
                if *v.roster.borrow() != roster_sig(m, &v.account, &v.id) {
                    self.load(&v);
                }
                self.fill_vault(&v);
            }
        }
        // A Verify page whose account is gone (signed out) goes too.
        if self.nav.visible_page().and_then(|p| p.tag()).as_deref() == Some("verify") && self.vault.borrow().is_none() {
            self.nav.pop_to_tag("vaults");
        }
    }

    fn fill_list(self: &Rc<Self>) {
        let m = &self.model;
        let b = &self.list;
        let had = ui::begin_refill(b);
        b.append(&label(t("Share a vault to give people its items. Each person you share with gets the vault's key, sealed to their own, so the server can't read it."), &["muted"]));
        let accounts = m.accounts.borrow().clone();
        for a in &accounts {
            if accounts.len() > 1 {
                b.append(&heading(&account_label(&a.server, &a.username)));
            }
            let list = boxed_list();
            for v in m.vaults.borrow().iter().filter(|v| v.account_id == a.id) {
                let row = adw::ActionRow::new();
                row.set_title(&glib::markup_escape_text(vault_name(&v.name)));
                let others: Vec<&String> = v.members.iter().filter(|n| **n != a.username).collect();
                let mut sub = format!("{} · {}", tf("{n} items", &[("n", &v.item_count)]), role_name(v.role));
                if !others.is_empty() {
                    let names = others.iter().take(3).map(|s| s.as_str()).collect::<Vec<&str>>().join(", ");
                    sub.push('\n');
                    sub += &if others.len() > 3 { tf("With {names} and {n} more", &[("names", &names), ("n", &(others.len() - 3))]) } else { tf("With {names}", &[("names", &names)]) };
                }
                row.set_subtitle(&glib::markup_escape_text(&sub));
                row.add_prefix(&gtk::Image::from_icon_name(if others.is_empty() { "changes-prevent-symbolic" } else { "system-users-symbolic" }));
                row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                row.set_activatable(true);
                let (w, acct, id) = (Rc::downgrade(self), v.account_id.clone(), v.id.clone());
                row.connect_activated(move |_| {
                    if let Some(st) = w.upgrade() {
                        st.open_vault(&acct, &id);
                    }
                });
                list.append(&row);
            }
            b.append(&list);
            let buttons = hbox(8);
            // Also in Settings → Vaults, with Leave.
            let new = ui::button(t("New vault"), &[]);
            ui::busy_for(&new, m, NEW_VAULT, &format!("new/{}", a.id), t("Creating"));
            let (m2, id) = (m.clone(), a.id.clone());
            new.connect_clicked(move |btn| {
                let m = m2.clone();
                crate::settings::name_dialog(btn, t("New vault"), t("Create"), "", Some(vec![(id.clone(), String::new())]), move |a, name| m.create_vault(&a, &name, |_, _| {}));
            });
            buttons.append(&new);
            b.append(&buttons);
            if a.admin || self.open_servers.borrow().contains(&a.id) {
                let inv = ui::button(t("Invite someone"), &[]);
                let key = format!("invite/{}", a.id);
                ui::busy_for(&inv, m, &key, "invite", t("Making an invite"));
                let (m, id) = (m.clone(), a.id.clone());
                inv.connect_clicked(move |btn| invite(btn, &m, &id));
                buttons.append(&inv);
            }
        }
        ui::refocus(b, had);
    }

    fn open_vault(self: &Rc<Self>, account: &str, id: &str) {
        let Some(v) = self.model.vault(account, id) else { return };
        let page = vbox(12);
        let (head, body) = (vbox(12), vbox(12));
        let add = add_someone(&self.model, account, id, || {});
        page.append(&head);
        page.append(&add.root);
        page.append(&body);
        // What was read when it was last open shows at once, while it's read again.
        let (members, audit) = self.model.cache.borrow().members.get(&format!("{account}/{id}")).cloned().map_or((None, vec![]), |(m, a)| (Some(Ok(m)), a));
        let view = Rc::new(VaultView {
            account: account.into(),
            id: id.into(),
            head,
            add,
            body,
            members: RefCell::new(members),
            audit: RefCell::new(audit),
            shown: RefCell::default(),
            roster: RefCell::default(),
            reads: Cell::new(0),
        });
        *self.vault.borrow_mut() = Some(view.clone());
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&adw::HeaderBar::new());
        tv.set_content(Some(&ui::page_body(&page, 680)));
        let page = adw::NavigationPage::new(&tv, vault_name(&v.name));
        page.set_tag(Some("vault"));
        self.fill_vault(&view);
        self.nav.push(&page);
        self.load(&view);
    }

    fn load(self: &Rc<Self>, v: &Rc<VaultView>) {
        *v.roster.borrow_mut() = roster_sig(&self.model, &v.account, &v.id);
        let read = v.reads.get() + 1;
        v.reads.set(read);
        let owner = self.model.vault(&v.account, &v.id).is_some_and(|x| x.role == Some(Role::Owner));
        let (w, vw, a, i) = (Rc::downgrade(self), Rc::downgrade(v), v.account.clone(), v.id.clone());
        let (m, e) = (self.model.clone(), self.model.epoch());
        let key = format!("{a}/{i}");
        glib::spawn_future_local(async move {
            // Still this read, of an account still open since it started.
            let current = |m: &Model| m.epoch() == e && !m.locked.get() && m.account(&a).is_some();
            // The members first: they're this computer's copy of the roster, so they show before the activity, which
            // the server keeps, comes back.
            let (a2, i2) = (a.clone(), i.clone());
            let r = m.call(move |c| c.members(a2, i2)).await;
            let members = {
                let (Some(st), Some(v)) = (w.upgrade(), vw.upgrade()) else { return };
                if v.reads.get() != read || !current(&m) {
                    return;
                }
                match r {
                    Ok(l) => {
                        *v.members.borrow_mut() = Some(Ok(l.clone()));
                        st.fill_vault(&v);
                        // Someone who joined isn't offered any more; someone who left is again.
                        (v.add.offer)();
                        l
                    }
                    // Reading them again failed: the ones shown stay.
                    Err(_) if matches!(*v.members.borrow(), Some(Ok(_))) => return,
                    Err(x) => {
                        *v.members.borrow_mut() = Some(Err(error_text(&x)));
                        return st.fill_vault(&v);
                    }
                }
            };
            let (a2, i2) = (a.clone(), i.clone());
            let audit = if owner { m.call(move |c| c.audit(a2, i2).ok()).await } else { Some(vec![]) };
            let (Some(st), Some(v)) = (w.upgrade(), vw.upgrade()) else { return };
            if v.reads.get() != read || !current(&m) {
                return;
            }
            // Not read this time: the activity shown stays.
            let Some(audit) = audit else { return };
            *v.audit.borrow_mut() = audit.clone();
            m.cache.borrow_mut().members.insert(key, (members, audit));
            st.fill_vault(&v);
        });
    }

    fn fill_vault(self: &Rc<Self>, view: &Rc<VaultView>) {
        let m = &self.model;
        let Some(v) = m.vault(&view.account, &view.id) else { return };
        let (account, id) = (view.account.clone(), view.id.clone());
        // Someone's access changing: the vault's key too when it's lowered or taken away.
        let (revoking, raising) = (format!("revoke/{account}/{id}/"), format!("raise/{account}/{id}/"));
        let rekeying = m.running.borrow().keys().any(|k| k.starts_with(&revoking));
        let busy = rekeying || m.running.borrow().keys().any(|k| k.starts_with(&raising));
        // Renaming or leaving it.
        let changing = m.is_running(&vault_key(&account, &id));
        let sig = format!(
            "{}/{:?}/{}/{busy}/{rekeying}/{changing}|{}|{}",
            v.name,
            v.role,
            v.item_count,
            match &*view.members.borrow() {
                None => "-".into(),
                Some(Err(e)) => e.clone(),
                Some(Ok(l)) => l.iter().map(|x| format!("{}{:?}{}{:?}", x.username, x.role, x.verified, x.expires)).collect::<Vec<_>>().join(","),
            },
            // The server keeps the newest 1000: past that, a new entry changes the first, not the count.
            view.audit.borrow().first().map(|e| format!("{}{}{}/{}", e.ts, e.username, e.action, view.audit.borrow().len())).unwrap_or_default()
        );
        if *view.shown.borrow() == sig {
            return;
        }
        *view.shown.borrow_mut() = sig;
        let owner = v.role == Some(Role::Owner);
        let manages = shareable(&v);
        view.add.root.set_visible(manages);
        let b = &view.head;
        let had_head = ui::begin_refill(b);
        b.append(&label(vault_name(&v.name), &["title-2"]));
        b.append(&label(&format!("{} · {}", tf("{n} items", &[("n", &v.item_count)]), role_name(v.role)), &["muted"]));
        if let Some(p) = b.ancestor(adw::NavigationPage::static_type()).and_downcast::<adw::NavigationPage>() {
            p.set_title(vault_name(&v.name));
        }
        if owner {
            let rename = ui::button(t("Rename"), &["flat"]);
            rename.set_halign(gtk::Align::Start);
            rename.set_sensitive(!busy);
            ui::busy_for(&rename, m, &vault_key(&account, &id), "rename", t("Renaming"));
            let (m2, a, i, old) = (m.clone(), account.clone(), id.clone(), v.name.clone());
            rename.connect_clicked(move |btn| {
                let (m, a, i) = (m2.clone(), a.clone(), i.clone());
                crate::settings::name_dialog(btn, t("Rename vault"), t("Save"), &old, None, move |_, name| m.rename_vault(&a, &i, &name, |_| {}));
            });
            b.append(&rename);
        }
        if owner && v.is_account {
            b.append(&label(t("This vault can’t be shared: it holds the login for your Plaintext account, with its Secret Key."), &["muted"]));
        }
        if rekeying {
            // No count to show: it's a few requests, not one per item.
            let h = vbox(6);
            h.append(&label(t("Replacing the vault key…"), &["muted"]));
            h.append(&ui::bar());
            b.append(&h);
        }
        ui::refocus(b, had_head);
        let b = &view.body;
        let had = ui::begin_refill(b);
        b.append(&heading(t("Members")));
        match &*view.members.borrow() {
            // A member's row: name, role, and Verify or Remove.
            None => b.append(&ui::skeleton(3, Some(72))),
            Some(Err(e)) => b.append(&label(e, &["error"])),
            Some(Ok(members)) => {
                let list = boxed_list();
                for mem in members {
                    let row = adw::ActionRow::new();
                    row.set_title(&glib::markup_escape_text(&if mem.is_me { format!("{} {}", mem.username, t("(you)")) } else { mem.username.clone() }));
                    let access = manages && !mem.is_me;
                    let mut sub = if access { vec![] } else { vec![role_name(Some(mem.role)).to_string()] };
                    sub.extend(mem.expires.map(|x| tf("until {date}", &[("date", &day_text(x))])));
                    let mut sub = sub.join(", ");
                    if !mem.verified && !mem.is_me {
                        if !sub.is_empty() {
                            sub.push('\n');
                        }
                        sub += t("Not verified yet");
                    }
                    row.set_subtitle(&glib::markup_escape_text(&sub));
                    if mem.verified && !mem.is_me {
                        row.add_suffix(&verified_badge());
                    }
                    if !mem.is_me && !mem.verified {
                        let vb = ui::button(t("Verify"), &["flat"]);
                        vb.set_valign(gtk::Align::Center);
                        let (w, a, u) = (Rc::downgrade(self), account.clone(), mem.username.clone());
                        vb.connect_clicked(move |_| {
                            if let Some(st) = w.upgrade() {
                                st.verify(&a, &u);
                            }
                        });
                        row.add_suffix(&vb);
                    }
                    if access {
                        let pick = gtk::DropDown::from_strings(&ROLES.map(|r| role_name(Some(r))));
                        pick.set_valign(gtk::Align::Center);
                        pick.set_selected(ROLES.iter().position(|r| *r == mem.role).unwrap_or(0) as u32);
                        pick.set_sensitive(!busy);
                        pick.update_property(&[gtk::accessible::Property::Description(&tf("Access for {name}", &[("name", &mem.username)]))]);
                        let (mw, a, i, u, was, until, name) = (Rc::downgrade(m), account.clone(), id.clone(), mem.username.clone(), mem.role, mem.expires, v.name.clone());
                        pick.connect_selected_notify(move |p| {
                            let (Some(m), Some(role)) = (mw.upgrade(), ROLES.get(p.selected() as usize).copied()) else { return };
                            if role == was {
                                return;
                            }
                            let rank = |r| ROLES.iter().position(|x| *x == r);
                            let what = if rank(role) < rank(was) { "revoke" } else { "raise" };
                            // When it ends stays as it was, but an owner's access never does.
                            let until = until.filter(|_| role != Role::Owner);
                            let (a2, i2, u2, u3, name) = (a.clone(), i.clone(), u.clone(), u.clone(), name.clone());
                            // Drawn again either way: with the new role, or (refused) the one they have.
                            m.act_key(&format!("{what}/{a}/{i}/{u}"), "role", move |c| c.share_vault(a2, i2, u2, role, until), move |m, _| m.toast(&now_can(&u3, role, &name)));
                        });
                        row.add_suffix(&pick);
                    }
                    if !mem.is_me && owner {
                        let rm = ui::button(t("Remove"), &["flat", "error"]);
                        rm.set_valign(gtk::Align::Center);
                        rm.set_sensitive(!busy);
                        ui::busy_for(&rm, m, &format!("revoke/{account}/{id}/{}", mem.username), "remove", t("Removing"));
                        let (w, a, i, u) = (Rc::downgrade(self), account.clone(), id.clone(), mem.username.clone());
                        rm.connect_clicked(move |btn| {
                            let w = w.clone();
                            let (a, i, u) = (a.clone(), i.clone(), u.clone());
                            ui::confirm(
                                btn,
                                &tf("Remove {name}?", &[("name", &u)]),
                                t("The vault gets a new key, so they can't open anything added from now on. Anything they already saw may still be on their devices."),
                                t("Remove from vault"),
                                move || {
                                    let Some(st) = w.upgrade() else { return };
                                    let (a2, i2, u2, u3) = (a.clone(), i.clone(), u.clone(), u.clone());
                                    let w2 = w.clone();
                                    st.model.act_key(&format!("revoke/{a}/{i}/{u}"), "remove", move |c| c.revoke(a2, i2, u2), move |m, _| {
                                        m.toast(&tf("Removed {name}", &[("name", &u3)]));
                                        if let Some(st) = w2.upgrade()
                                            && let Some(v) = st.vault.borrow().clone()
                                        {
                                            st.load(&v);
                                        }
                                    });
                                },
                            );
                        });
                        row.add_suffix(&rm);
                    }
                    list.append(&row);
                }
                b.append(&list);
                if manages && members.len() > 1 {
                    b.append(&label(t("Lowering someone’s access replaces the vault key, as removing them does."), &["muted", "caption"]));
                }
            }
        }
        let audit = view.audit.borrow();
        if owner && !audit.is_empty() {
            b.append(&heading(t("Activity")));
            let list = boxed_list();
            // `audit` comes newest first.
            for e in audit.iter().take(50) {
                let row = adw::ActionRow::new();
                row.set_title(&glib::markup_escape_text(&e.text));
                row.set_subtitle(&date_text(e.ts * 1000));
                list.append(&row);
            }
            b.append(&list);
        }
        drop(audit);
        // Not the vault made at signup: new items go there. Also the way to turn down a vault shared with you.
        if !v.is_default {
            let leave = ui::button(if v.members.len() == 1 { t("Delete vault") } else { t("Leave vault") }, &["flat", "error"]);
            leave.set_halign(gtk::Align::Start);
            leave.set_sensitive(!busy);
            ui::busy_for(&leave, m, &vault_key(&account, &id), "leave", t("Leaving"));
            let (m2, a, i) = (m.clone(), account.clone(), id.clone());
            leave.connect_clicked(move |btn| crate::settings::leave(btn, &m2, &a, &i, Rc::new(|| {})));
            b.append(&leave);
        }
        ui::refocus(b, had);
    }

    /// Verify opens on top of the vault, and goes back to it once they're verified.
    fn verify(self: &Rc<Self>, account: &str, username: &str) {
        let w = Rc::downgrade(self);
        let done: Rc<dyn Fn(&str)> = Rc::new(move |who: &str| {
            let Some(st) = w.upgrade() else { return };
            st.model.toast(&tf("{name} is verified", &[("name", &who)]));
            st.model.reload();
            st.nav.pop_to_tag("vault");
            if let Some(v) = st.vault.borrow().clone() {
                st.load(&v);
            }
        });
        let body = verify_body(&self.model, account, username, false, done);
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&adw::HeaderBar::new());
        tv.set_content(Some(&ui::page_body(&body, 680)));
        let page = adw::NavigationPage::new(&tv, &tf("Verify {name}", &[("name", &username)]));
        page.set_tag(Some("verify"));
        self.nav.push(&page);
    }
}

/// Both fingerprints in large monospace and this account's code to scan. Their code, pasted or from an image of it, is
/// checked against the key pinned for them; "The numbers match" is the comparison in person or on a call. Never from a
/// link. An `agent` shows no code: its fingerprint is compared with what `plaintext whoami` prints where it runs. `done`
/// gets whoever was verified.
pub fn verify_body(m: &Rc<Model>, account: &str, username: &str, agent: bool, done: Rc<dyn Fn(&str)>) -> gtk::Box {
    let body = vbox(12);
    // An agent's is a dialog, whose header says it.
    if !agent {
        body.append(&label(&tf("Verify {name}", &[("name", &username)]), &["title-2"]));
    }
    body.append(&label(
        &if agent {
            tf("This makes sure your server can't swap its key for its own. Where {name} runs, with its key, plaintext whoami prints its fingerprint: check that it matches this one.", &[("name", &username)])
        } else {
            t("This makes sure your server can’t swap their key for its own. Compare the numbers in person or on a call, or scan each other’s code.").into()
        },
        &["muted"],
    ));
    let theirs = vbox(12);
    body.append(&theirs);
    let ours = vbox(12);
    ours.append(&heading(t("Your fingerprint")));
    let mine = label(&m.account(account).map(|a| a.fingerprint).unwrap_or_default(), &["code", "monospace", "title-4"]);
    mine.set_selectable(true);
    ours.append(&mine);
    body.append(&ours);
    let matched = ui::pill(t("The numbers match"), false);
    matched.set_halign(gtk::Align::Start);
    matched.set_visible(false);
    body.append(&matched);
    let their_code = vbox(12);
    their_code.append(&heading(t("Their code")));
    their_code.append(&label(&tf("Ask {name} to open Verify on their device, then paste the code it shows or pick a screenshot of it. Only use a code they gave you themselves, not one that came through Plaintext.", &[("name", &username)]), &["muted"]));
    let list = boxed_list();
    let pasted = adw::EntryRow::new();
    pasted.set_title(t("Paste their code"));
    pasted.add_css_class("monospace");
    list.append(&pasted);
    their_code.append(&list);
    body.append(&their_code);
    let error = ui::note("error");
    body.append(&error);
    let image = ui::pill(t("Choose an image of their code…"), false);
    image.set_halign(gtk::Align::Start);
    body.append(&image);
    let code_slot = vbox(12);
    body.append(&code_slot);
    for w in [ours.upcast_ref::<gtk::Widget>(), their_code.upcast_ref(), image.upcast_ref(), code_slot.upcast_ref()] {
        w.set_visible(!agent);
    }

    // Their fingerprint (pinned on first sight) and this account's code.
    {
        let (m2, a, u) = (m.clone(), account.to_string(), username.to_string());
        let (theirs, code_slot, matched, error) = (theirs.downgrade(), code_slot.downgrade(), matched.downgrade(), error.downgrade());
        let e = m.epoch();
        glib::spawn_future_local(async move {
            let (a2, u2) = (a.clone(), u.clone());
            let r = m2.call(move |c| Ok::<_, plaintext_ffi::PlaintextError>((c.fingerprint(a2.clone(), u2)?, c.my_verify_code(a2)?))).await;
            let (Some(theirs), Some(code_slot), Some(matched), Some(error)) = (theirs.upgrade(), code_slot.upgrade(), matched.upgrade(), error.upgrade()) else { return };
            if m2.epoch() != e {
                return;
            }
            match r {
                Ok((fp, code)) => {
                    theirs.append(&heading(&tf("{name}’s fingerprint", &[("name", &u)])));
                    let l = label(&fp, &["code", "monospace", "title-3"]);
                    l.set_selectable(true);
                    theirs.append(&l);
                    matched.set_visible(true);
                    code_slot.append(&heading(t("Your code")));
                    code_slot.append(&ui::qr(&code, 200, t("Your verification code")));
                    code_slot.append(&label(&tf("Let {name} scan this with Plaintext's Verify.", &[("name", &u)]), &["muted"]));
                }
                Err(x) => set_note(&error, Some(&error_text(&x))),
            }
        });
    }
    {
        let (m2, a, u, d, error) = (m.clone(), account.to_string(), username.to_string(), done.clone(), error.downgrade());
        matched.connect_clicked(move |b| {
            ui::busy(b, t("Verifying"));
            let (m3, a, u, d, b, error) = (m2.clone(), a.clone(), u.clone(), d.clone(), b.downgrade(), error.clone());
            let e = m3.epoch();
            glib::spawn_future_local(async move {
                let u2 = u.clone();
                let r = m3.call(move |c| c.mark_verified(a, u2)).await;
                if m3.epoch() != e {
                    return;
                }
                if let Some(b) = b.upgrade() {
                    ui::unbusy(&b);
                }
                match r {
                    Ok(()) => d(&u),
                    Err(x) => {
                        if let Some(error) = error.upgrade() {
                            set_note(&error, Some(&error_text(&x)));
                        }
                    }
                }
            });
        });
    }
    let scanned: Rc<dyn Fn(String)> = {
        let (m2, a, u, d, error) = (m.clone(), account.to_string(), username.to_string(), done.clone(), error.downgrade());
        Rc::new(move |code: String| {
            let Some(error) = error.upgrade() else { return };
            if !code.trim().starts_with("plaintext:verify:") {
                return set_note(&error, Some(&tf("That isn't {name}'s Plaintext code.", &[("name", &u)])));
            }
            set_note(&error, None);
            let (m3, a, d, error) = (m2.clone(), a.clone(), d.clone(), error.downgrade());
            let e = m2.epoch();
            glib::spawn_future_local(async move {
                let r = m3.call(move |c| c.verify_scanned(a, code.trim().to_string())).await;
                if m3.epoch() != e {
                    return;
                }
                match r {
                    // Whoever the code is from is verified; it may be someone else than this page's person.
                    Ok(who) => d(&who),
                    Err(x) => {
                        if let Some(error) = error.upgrade() {
                            set_note(&error, Some(&error_text(&x)));
                        }
                    }
                }
            });
        })
    };
    let s = scanned.clone();
    pasted.connect_entry_activated(move |e| s(e.text().to_string()));
    pasted.set_show_apply_button(true);
    let s = scanned.clone();
    pasted.connect_apply(move |e| s(e.text().to_string()));
    let (s, error) = (scanned, error.downgrade());
    image.connect_clicked(move |b| {
        let d = gtk::FileDialog::new();
        let filter = gtk::FileFilter::new();
        filter.add_pixbuf_formats();
        filter.set_name(Some(t("Images")));
        let filters = gtk::gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        d.set_filters(Some(&filters));
        let win = b.root().and_downcast::<gtk::Window>();
        let (s, error) = (s.clone(), error.clone());
        d.open(win.as_ref(), gtk::gio::Cancellable::NONE, move |r| {
            let Ok(file) = r else { return };
            match gtk::gdk::Texture::from_file(&file).ok().and_then(|t| crate::kit::read_qr(&t)) {
                Some(code) => s(code),
                None => {
                    if let Some(error) = error.upgrade() {
                        set_note(&error, Some(t("There's no QR code in that image.")))
                    }
                }
            }
        });
    });
    body
}

/// Who has a vault, with what role until when, and this account's role, as far as the last sync knows.
fn roster_sig(m: &Model, account: &str, id: &str) -> String {
    m.vault(account, id).map(|v| format!("{:?}/{}/{}", v.role, v.roster_version, v.members.join(","))).unwrap_or_default()
}

/// An invite code (it works once), as a link, a QR code and text to copy.
pub fn invite(parent: &gtk::Button, m: &Rc<Model>, account: &str) {
    let a = account.to_string();
    // On the window: the button may be redrawn, or the page left, before the invite comes back.
    let p = parent.root().map(|r| r.downgrade());
    m.act_key(&format!("invite/{account}"), "invite", move |c| c.invite(a), move |m, link| {
        let Some(p) = p.and_then(|p| p.upgrade()) else { return };
        let body = vbox(14);
        body.append(&label(t("An invite works once. It carries your fingerprint, so the person you invite and you are verified to each other. They scan the code with Plaintext as they create their account, or paste it there."), &["muted"]));
        body.append(&ui::qr(&link, 220, t("Invite code")));
        let text = label(&link, &["code", "monospace"]);
        text.set_selectable(true);
        body.append(&text);
        let copy = ui::pill(t("Copy invite"), true);
        let (m, l) = (m.clone(), link.clone());
        copy.connect_clicked(move |_| m.copy(&l, t("Invite"), true));
        body.append(&copy);
        // Focus on Copy, not the selectable text (which would come up all selected).
        ui::focus_when_shown(&body, &copy);
        ui::dialog(t("Invite someone"), 460, &body).present(Some(&p));
    });
}

/// The roles, least first, as every choice of one lists them.
const ROLES: [Role; 3] = [Role::Reader, Role::Writer, Role::Owner];

/// Whether you can add people to a vault and change their access. Never the Account vault: it holds the account's login.
pub fn shareable(v: &VaultInfo) -> bool {
    v.role == Some(Role::Owner) && !v.is_account
}

/// What someone may do in a vault from now on, in a toast.
fn now_can(name: &str, role: Role, vault: &str) -> String {
    let said: &[(&str, &dyn std::fmt::Display)] = &[("name", &name), ("vault", &vault_name(vault))];
    match role {
        Role::Reader => tf("{name} can view {vault} now.", said),
        Role::Writer => tf("{name} can edit {vault} now.", said),
        Role::Owner => tf("{name} can manage {vault} now.", said),
    }
}

/// `add_someone` in a dialog of its own: for a vault just made from Team.
pub fn share_vault(parent: &impl IsA<gtk::Widget>, m: &Rc<Model>, account: &str, vault: &str) {
    let dw: Rc<RefCell<glib::WeakRef<adw::Dialog>>> = Rc::default();
    let close = dw.clone();
    let add = add_someone(m, account, vault, move || {
        if let Some(d) = close.borrow().upgrade() {
            d.close();
        }
    });
    let d = ui::dialog(t("Share vault"), 460, &add.root);
    // Room for the people and the role picked after Find: a dialog doesn't grow once it's up.
    d.set_content_height(600);
    dw.borrow().set(Some(&d));
    d.present(Some(parent));
}

/// What `add_someone` made: the group, and what reads again whom it offers.
struct AddSomeone {
    root: gtk::Box,
    offer: Rc<dyn Fn()>,
}

/// Adding someone to a vault: names to pick (your team, the people of your other vaults) or an exact username, then
/// their role and an expiry. `shared` runs once they're in.
fn add_someone(m: &Rc<Model>, account: &str, vault: &str, shared: impl Fn() + 'static) -> AddSomeone {
    let m = m.clone();
    let root = vbox(12);
    root.append(&heading(t("Add someone")));
    let list = boxed_list();
    let username = adw::EntryRow::new();
    username.set_title(t("Their username"));
    username.set_input_purpose(gtk::InputPurpose::FreeForm);
    list.append(&username);
    root.append(&list);
    let people = boxed_list();
    people.set_visible(false);
    root.append(&people);
    let details = vbox(12);
    let who = hbox(6);
    details.append(&who);
    let opts = boxed_list();
    let role = combo(t("Role"), &ROLES.map(|r| role_name(Some(r))));
    role.set_selected(1);
    let expiry = combo(t("Expires"), &EXPIRIES.map(|e| t(e.1)));
    opts.append(&role);
    opts.append(&expiry);
    details.append(&opts);
    let share = ui::pill(t("Share"), true);
    share.set_halign(gtk::Align::Start);
    details.append(&share);
    details.set_visible(false);
    root.append(&details);
    let error = ui::note("error");
    root.append(&error);
    // People who can manage a vault can't be given an expiry.
    let ex = expiry.downgrade();
    role.connect_selected_notify(move |r| {
        if let Some(ex) = ex.upgrade() {
            ex.set_visible(r.selected() != 2);
        }
    });
    let found: Rc<RefCell<Option<String>>> = Rc::default();
    let names: Rc<RefCell<Vec<UserData>>> = Rc::default();
    // The names that fit what's typed, until someone is found.
    let finding: Rc<RefCell<Option<Rc<dyn Fn(String)>>>> = Rc::default();
    let draw: Rc<dyn Fn()> = {
        let (names, found, people, username, finding) = (names.clone(), found.clone(), people.downgrade(), username.downgrade(), Rc::downgrade(&finding));
        Rc::new(move || {
            let (Some(people), Some(username)) = (people.upgrade(), username.upgrade()) else { return };
            people.remove_all();
            let typed = username.text().trim().to_lowercase();
            let names = names.borrow();
            for u in names.iter().filter(|u| found.borrow().is_none() && u.username.contains(&typed)).take(5) {
                let row = adw::ActionRow::new();
                row.set_title(&glib::markup_escape_text(&u.username));
                row.add_prefix(&gtk::Image::from_icon_name("avatar-default-symbolic"));
                if u.verified {
                    row.add_suffix(&verified_badge());
                }
                row.set_activatable(true);
                let (un, f, name) = (username.downgrade(), finding.clone(), u.username.clone());
                row.connect_activated(move |_| {
                    let find = f.upgrade().and_then(|f| f.borrow().clone());
                    if let (Some(un), Some(find)) = (un.upgrade(), find) {
                        un.set_text(&name);
                        find(name.clone());
                    }
                });
                people.append(&row);
            }
            people.set_visible(people.first_child().is_some());
        })
    };
    let shown: Rc<dyn Fn(bool)> = {
        let (details, draw) = (details.downgrade(), draw.clone());
        Rc::new(move |found| {
            if let Some(details) = details.upgrade() {
                details.set_visible(found);
            }
            draw();
        })
    };
    let do_find = finder(&m, account, &username, &who, &error, &found, shown);
    *finding.borrow_mut() = Some(do_find);
    {
        // Held by the field, so the rows' weak reach to it lasts as long as they do.
        let (d, keep) = (draw.clone(), finding);
        username.connect_changed(move |_| {
            let _ = &keep;
            d()
        });
    }
    // Without them (offline, a server that lists nobody), finding by username still works.
    let offer: Rc<dyn Fn()> = {
        let (mw, a, v) = (Rc::downgrade(&m), account.to_string(), vault.to_string());
        Rc::new(move || {
            let Some(m) = mw.upgrade() else { return };
            let (a, v, names, draw) = (a.clone(), v.clone(), names.clone(), draw.clone());
            glib::spawn_future_local(async move {
                if let Ok(all) = m.call(move |c| c.people_to_add(a, v)).await {
                    *names.borrow_mut() = all;
                    draw();
                }
            });
        })
    };
    offer();
    {
        let (mw, a, v, found, role, expiry, error, field, shared) = (Rc::downgrade(&m), account.to_string(), vault.to_string(), found.clone(), role.downgrade(), expiry.downgrade(), error.downgrade(), username.downgrade(), Rc::new(shared));
        share.connect_clicked(move |b| {
            let (Some(m), Some(role), Some(expiry), Some(error), Some(field)) = (mw.upgrade(), role.upgrade(), expiry.upgrade(), error.upgrade(), field.upgrade()) else { return };
            let Some(person) = found.borrow().clone() else { return };
            let r = ROLES[role.selected().min(2) as usize];
            let until = if r == Role::Owner { None } else { expires_at(EXPIRIES[expiry.selected().min(3) as usize].0) };
            set_note(&error, None);
            ui::busy(b, t("Sharing"));
            // The name stays who it's shared with until that's done.
            field.set_sensitive(false);
            let (a, v, b, error, field, shared) = (a.clone(), v.clone(), b.downgrade(), error.downgrade(), field.downgrade(), shared.clone());
            let e = m.epoch();
            glib::spawn_future_local(async move {
                let (a2, v2, p2) = (a.clone(), v.clone(), person.clone());
                let x = m.call(move |c| c.share_vault(a2, v2, p2, r, until)).await;
                if m.epoch() != e {
                    return;
                }
                if let Some(b) = b.upgrade() {
                    ui::unbusy(&b);
                }
                let field = field.upgrade();
                if let Some(f) = &field {
                    f.set_sensitive(true);
                }
                match x {
                    Ok(()) => {
                        if let Some(f) = &field {
                            f.set_text("");
                        }
                        m.reload();
                        let vault = m.vault(&a, &v).map(|v| v.name).unwrap_or_default();
                        m.toast(&now_can(&person, r, &vault));
                        shared();
                    }
                    Err(x) => {
                        if let Some(error) = error.upgrade() {
                            set_note(&error, Some(&error_text(&x)));
                        }
                    }
                }
            });
        });
    }
    // Once someone is found, Enter shares (before that, it finds).
    let (s, fw) = (share.downgrade(), found.clone());
    username.connect_entry_activated(move |_| {
        if let Some(s) = s.upgrade()
            && fw.borrow().is_some()
            && s.is_sensitive()
        {
            s.emit_clicked();
        }
    });
    AddSomeone { root, offer }
}

/// A username field's Find: it pins their key on first sight, then shows in `who` who that is and whether they're
/// verified. `found` holds the name only while the field still says it; `shown` runs as someone is found (true) or the
/// field moves off them (false). Enter finds; the returned function finds a name put in the field.
fn finder(m: &Rc<Model>, account: &str, field: &adw::EntryRow, who: &gtk::Box, error: &gtk::Label, found: &Rc<RefCell<Option<String>>>, shown: Rc<dyn Fn(bool)>) -> Rc<dyn Fn(String)> {
    let find = ui::button(t("Find"), &["flat"]);
    find.set_valign(gtk::Align::Center);
    field.add_suffix(&find);
    let do_find: Rc<dyn Fn(String)> = {
        let (m, a, found, field, who, error, shown, fb) = (m.clone(), account.to_string(), found.clone(), field.downgrade(), who.downgrade(), error.downgrade(), shown.clone(), find.downgrade());
        // The name the latest lookup is for (not looked up twice), with Find greyed out until it answers. One for
        // another name (a person picked meanwhile) still runs: an answer the field has moved off is dropped.
        let finding: Rc<RefCell<Option<String>>> = Rc::default();
        Rc::new(move |u: String| {
            let u = u.trim().to_lowercase();
            if u.is_empty() || finding.borrow().as_deref() == Some(u.as_str()) {
                return;
            }
            let (m2, a, found, field, who, error, shown, fb, finding) = (m.clone(), a.clone(), found.clone(), field.clone(), who.clone(), error.clone(), shown.clone(), fb.clone(), finding.clone());
            if let Some(e) = error.upgrade() {
                set_note(&e, None);
            }
            *finding.borrow_mut() = Some(u.clone());
            if let Some(b) = fb.upgrade() {
                ui::busy(&b, t("Finding"));
            }
            let e = m.epoch();
            glib::spawn_future_local(async move {
                let u2 = u.clone();
                // Pins their key on first sight.
                let r = m2.call(move |c| c.fingerprint(a.clone(), u2.clone()).map(|_| c.is_verified(a, u2))).await;
                if finding.borrow().as_deref() == Some(u.as_str()) {
                    finding.borrow_mut().take();
                    if let Some(b) = fb.upgrade() {
                        ui::unbusy(&b);
                    }
                }
                let (Some(field), Some(who), Some(error)) = (field.upgrade(), who.upgrade(), error.upgrade()) else { return };
                // Locked meanwhile, or the field changed: this answer is about someone else.
                if m2.epoch() != e || field.text().trim().to_lowercase() != u {
                    return;
                }
                match r {
                    Ok(verified) => {
                        *found.borrow_mut() = Some(u.clone());
                        ui::clear(&who);
                        who.append(&label(&u, &["heading"]));
                        if verified {
                            who.append(&verified_badge());
                        } else {
                            who.append(&label(t("Not verified yet"), &["warning-note", "caption"]));
                        }
                        shown(true);
                    }
                    Err(x) => set_note(&error, Some(&error_text(&x))),
                }
            });
        })
    };
    let (f, fw) = (do_find.clone(), found.clone());
    field.connect_entry_activated(move |e| {
        // Found already: Enter is for the dialog's own button.
        if fw.borrow().is_none() {
            f(e.text().to_string())
        }
    });
    let (f, fw) = (do_find.clone(), field.downgrade());
    find.connect_clicked(move |_| {
        if let Some(u) = fw.upgrade() {
            f(u.text().to_string())
        }
    });
    let found = found.clone();
    field.connect_changed(move |e| {
        if found.borrow().as_deref() == Some(e.text().trim().to_lowercase().as_str()) {
            return;
        }
        if found.borrow_mut().take().is_some() {
            shown(false);
        }
    });
    do_find
}

/// Share one item: send it to a person (sealed to their key, to their Inbox), or make a link anyone can open until it
/// expires.
pub fn share_item(parent: &impl IsA<gtk::Widget>, m: &Rc<Model>, r: &ItemRef, title: &str) {
    let body = vbox(14);
    let modes = hbox(0);
    modes.add_css_class("linked");
    modes.set_homogeneous(true);
    let to_person = gtk::ToggleButton::with_label(t("Send to a person"));
    let to_link = gtk::ToggleButton::with_label(t("Create a link"));
    to_link.set_group(Some(&to_person));
    to_person.set_active(true);
    modes.append(&to_person);
    modes.append(&to_link);
    body.append(&modes);

    let person = vbox(14);
    person.append(&label(t("It lands in their Inbox, encrypted to their key. Attachments stay in your vault."), &["muted"]));
    let pl = boxed_list();
    let to = adw::EntryRow::new();
    to.set_title(t("Their username"));
    pl.append(&to);
    let expiry = combo(t("Expires"), &EXPIRIES.map(|e| t(e.1)));
    pl.append(&expiry);
    person.append(&pl);
    // Who Find found: a typo can be someone else.
    let who = hbox(6);
    who.set_visible(false);
    person.append(&who);
    let send = ui::pill(t("Send"), true);
    send.set_sensitive(false);
    person.append(&send);
    body.append(&person);

    let link = vbox(14);
    link.append(&label(t("Anyone with this link can see this item until it expires. The key is in the link itself, so the server can't read it."), &["muted"]));
    let ll = boxed_list();
    let link_expiry = combo(t("Expires"), &LINK_EXPIRIES.map(|e| t(e.1)));
    link_expiry.set_selected(1);
    ll.append(&link_expiry);
    let once = adw::SwitchRow::new();
    once.set_title(t("Only one view"));
    ll.append(&once);
    link.append(&ll);
    // What it shows, all of it unless the person leaves something out.
    link.append(&label(t("What the link shows"), &["heading"]));
    let what = boxed_list();
    let parts: Rc<Vec<(String, gtk::CheckButton)>> = Rc::new(
        m.core
            .share_parts(r.account.clone(), r.vault.clone(), r.item.clone())
            .into_iter()
            .map(|p| {
                let row = adw::ActionRow::new();
                row.set_use_markup(false);
                row.set_title(&if p.label.is_empty() { t("Field").to_string() } else { lookup(&p.label) });
                let check = gtk::CheckButton::new();
                check.set_active(true);
                check.set_valign(gtk::Align::Center);
                row.add_prefix(&check);
                row.set_activatable_widget(Some(&check));
                what.append(&row);
                (p.id, check)
            })
            .collect(),
    );
    link.append(&what);
    let create = ui::pill(t("Create a link"), true);
    for (_, c) in parts.iter() {
        let (create, parts) = (create.downgrade(), Rc::downgrade(&parts));
        c.connect_toggled(move |_| {
            if let (Some(create), Some(parts)) = (create.upgrade(), parts.upgrade()) {
                create.set_sensitive(parts.iter().any(|(_, c)| c.is_active()));
            }
        });
    }
    link.append(&create);
    let mine = ui::button(t("Your share links"), &["flat"]);
    mine.set_halign(gtk::Align::Center);
    let (mw, account) = (Rc::downgrade(m), r.account.clone());
    mine.connect_clicked(move |b| {
        if let Some(m) = mw.upgrade() {
            links_dialog(b, &m, &account);
        }
    });
    link.append(&mine);
    link.set_visible(false);
    body.append(&link);

    let made = vbox(14);
    made.set_visible(false);
    body.append(&made);
    let error = ui::note("error");
    body.append(&error);
    let title = if title.is_empty() { t("Untitled") } else { title };
    let d = ui::dialog(&tf("Share {title}", &[("title", &title)]), 460, &body);
    d.set_content_height(520);

    let (p, l) = (person.downgrade(), link.downgrade());
    to_person.connect_toggled(move |b| {
        if let (Some(p), Some(l)) = (p.upgrade(), l.upgrade()) {
            p.set_visible(b.is_active());
            l.set_visible(!b.is_active());
        }
    });
    // Send only to whom Find found, as the field still says.
    let found: Rc<RefCell<Option<String>>> = Rc::default();
    let shown: Rc<dyn Fn(bool)> = {
        let (s, w, t) = (send.downgrade(), who.downgrade(), to.downgrade());
        Rc::new(move |found| {
            if let (Some(s), Some(w), Some(t)) = (s.upgrade(), w.upgrade(), t.upgrade()) {
                // Not while a send runs (the field waits for it): a Find started before it can answer now.
                s.set_sensitive(found && t.is_sensitive());
                w.set_visible(found);
            }
        })
    };
    finder(m, &r.account, &to, &who, &error, &found, shown);
    let (s, fw) = (send.downgrade(), found.clone());
    to.connect_entry_activated(move |_| {
        if let Some(s) = s.upgrade()
            && fw.borrow().is_some()
            && s.is_sensitive()
        {
            s.emit_clicked();
        }
    });
    // One request at a time; errors show here, as the banner is behind the dialog. The username field waits meanwhile,
    // and Send comes back only for someone found.
    let settle = {
        let (to, send, found) = (to.downgrade(), send.downgrade(), found.clone());
        move |busy: bool| {
            if let (Some(to), Some(send)) = (to.upgrade(), send.upgrade()) {
                to.set_sensitive(!busy);
                if !busy {
                    send.set_sensitive(found.borrow().is_some());
                }
            }
        }
    };
    let run = {
        let (m, dw, error) = (m.clone(), d.downgrade(), error.downgrade());
        move |b: &gtk::Button, doing: &'static str, work: Box<dyn FnOnce(&plaintext_ffi::PlaintextApp) -> Result<Option<String>, plaintext_ffi::PlaintextError> + Send>, then: Box<dyn Fn(&Rc<Model>, Option<String>)>| {
            let (Some(d), Some(error)) = (dw.upgrade(), error.upgrade()) else { return };
            set_note(&error, None);
            ui::busy(b, doing);
            settle(true);
            d.set_can_close(false);
            let (m, b, dw, error, settle) = (m.clone(), b.downgrade(), dw.clone(), error.downgrade(), settle.clone());
            let e = m.epoch();
            glib::spawn_future_local(async move {
                let r = m.call(work).await;
                if m.epoch() != e {
                    return;
                }
                if let Some(d) = dw.upgrade() {
                    d.set_can_close(true);
                }
                if let Some(b) = b.upgrade() {
                    ui::unbusy(&b);
                }
                settle(false);
                match r {
                    Ok(v) => then(&m, v),
                    Err(x) => {
                        if let Some(error) = error.upgrade() {
                            set_note(&error, Some(&error_text(&x)));
                        }
                    }
                }
            });
        }
    };
    let run = Rc::new(run);
    {
        let (run, r, found, expiry, dw) = (run.clone(), r.clone(), found.clone(), expiry.downgrade(), d.downgrade());
        send.connect_clicked(move |b| {
            let (Some(u), Some(expiry)) = (found.borrow().clone(), expiry.upgrade()) else { return };
            let until = expires_at(EXPIRIES[expiry.selected().min(3) as usize].0);
            let (r, u2) = (r.clone(), u.clone());
            let dw = dw.clone();
            run(
                b,
                t("Sending"),
                // Sealed to the key Find pinned.
                Box::new(move |c| c.send_item(r.account, r.vault, r.item, u2, until).map(|_| None)),
                Box::new(move |m, _| {
                    m.toast(&tf("Sent to {name}", &[("name", &u)]));
                    if let Some(d) = dw.upgrade() {
                        d.close();
                    }
                }),
            );
        });
    }
    {
        let (run, r, link_expiry, once, modes, link, made, mw) = (run.clone(), r.clone(), link_expiry.downgrade(), once.downgrade(), modes.downgrade(), link.downgrade(), made.downgrade(), Rc::downgrade(m));
        create.connect_clicked(move |b| {
            let (Some(link_expiry), Some(once), Some(m)) = (link_expiry.upgrade(), once.upgrade(), mw.upgrade()) else { return };
            let (secs, one) = (LINK_EXPIRIES[link_expiry.selected().min(3) as usize].0, once.is_active());
            // Empty is the default getplaintext.org page.
            let page = m.settings.borrow().link_page.clone();
            let r = r.clone();
            let ids = parts.iter().filter(|(_, c)| c.is_active()).map(|(id, _)| id.clone()).collect();
            let (modes, link, made) = (modes.clone(), link.clone(), made.clone());
            run(
                b,
                t("Creating the link"),
                Box::new(move |c| c.create_link(r.account, r.vault, r.item, ids, page, secs, one).map(Some)),
                Box::new(move |m, url| {
                    let (Some(url), Some(modes), Some(link), Some(made)) = (url, modes.upgrade(), link.upgrade(), made.upgrade()) else { return };
                    modes.set_visible(false);
                    link.set_visible(false);
                    made.append(&label(t("Anyone with this link can see this item until it expires."), &["muted"]));
                    let shown = label(&url, &["code", "monospace"]);
                    shown.set_selectable(true);
                    made.append(&shown);
                    let copy = ui::pill(t("Copy link"), true);
                    let m = m.clone();
                    // Sensitive: the link carries the item's key.
                    copy.connect_clicked(move |_| m.copy(&url, t("Link"), true));
                    made.append(&copy);
                    made.set_visible(true);
                    copy.grab_focus();
                }),
            );
        });
    }
    ui::focus_when_shown(&body, &to);
    d.present(Some(parent));
}

/// The account's own share links that still open (UI.md "Share links"): what each shows, and *Delete link*.
pub fn links_dialog(parent: &impl IsA<gtk::Widget>, m: &Rc<Model>, account: &str) {
    let body = vbox(14);
    let d = ui::dialog(t("Share links"), 460, &body);
    d.set_content_height(520);
    load_links(&body, m, account);
    d.present(Some(parent));
}

fn load_links(body: &gtk::Box, m: &Rc<Model>, account: &str) {
    ui::clear(body);
    body.append(&ui::skeleton(3, None));
    let (m, account, body, e) = (m.clone(), account.to_string(), body.downgrade(), m.epoch());
    glib::spawn_future_local(async move {
        let a = account.clone();
        let r = m.call(move |c| c.links(a)).await;
        let Some(body) = body.upgrade() else { return };
        if m.epoch() != e {
            return;
        }
        ui::clear(&body);
        match r {
            Ok(links) => show_links(&body, &m, &account, links),
            Err(x) => {
                let error = ui::note("error");
                set_note(&error, Some(&error_text(&x)));
                body.append(&error);
                let retry = ui::pill(t("Try again"), false);
                let (m, b) = (m.clone(), body.downgrade());
                retry.connect_clicked(move |_| {
                    if let Some(b) = b.upgrade() {
                        load_links(&b, &m, &account);
                    }
                });
                body.append(&retry);
            }
        }
    });
}

fn no_links(body: &gtk::Box) {
    body.append(&label(t("No share links are open right now. To make one, open an item and choose Share."), &["muted"]));
}

fn show_links(body: &gtk::Box, m: &Rc<Model>, account: &str, links: Vec<SharedLink>) {
    if links.is_empty() {
        return no_links(body);
    }
    let intro = label(t("Anyone who has one of these links can open it. Delete a link, and it stops opening."), &["muted"]);
    body.append(&intro);
    // Errors show here, as the banner is behind the dialog.
    let error = ui::note("error");
    body.append(&error);
    let left = Rc::new(Cell::new(links.len()));
    for l in links {
        let card = boxed_list();
        let row = adw::ActionRow::new();
        row.set_use_markup(false);
        let title = match &l.title {
            Some(s) if s.is_empty() => t("Untitled").to_string(),
            Some(s) => s.clone(),
            None => t("Link without a title").to_string(),
        };
        row.set_title(&title);
        let shows = if l.title.is_none() {
            t("Made by an older version of Plaintext, so what it shows is unknown.").to_string()
        } else if l.shows.is_empty() {
            t("Shows only the title").to_string()
        } else {
            let what = l.shows.iter().map(|s| if s.is_empty() { t("Field").to_string() } else { lookup(s) }).collect::<Vec<_>>().join(", ");
            tf("Shows {what}", &[("what", &what)])
        };
        let mut when = tf("Expires {date}", &[("date", &date_text(l.expires.saturating_mul(1000)))]);
        if let Some(n) = l.views_left {
            when = format!("{when} · {}", tf("{n} views left", &[("n", &n)]));
        }
        row.set_subtitle(&format!("{shows}\n{when}"));
        row.set_subtitle_lines(0);
        card.append(&row);
        let acts = hbox(8);
        acts.set_margin_top(6);
        acts.set_margin_bottom(6);
        acts.set_margin_start(6);
        if let Some(url) = l.url.clone() {
            let copy = ui::button(t("Copy link"), &["flat"]);
            copy.update_property(&[gtk::accessible::Property::Description(&title)]);
            let m = m.clone();
            // Sensitive: the link carries the item's key.
            copy.connect_clicked(move |_| m.copy(&url, t("Link"), true));
            acts.append(&copy);
        }
        let delete = ui::button(t("Delete link"), &["flat", "error"]);
        delete.update_property(&[gtk::accessible::Property::Description(&title)]);
        let (m, account, id, left) = (m.clone(), account.to_string(), l.id.clone(), left.clone());
        let (cw, bw, iw, ew) = (card.downgrade(), body.downgrade(), intro.downgrade(), error.downgrade());
        delete.connect_clicked(move |b| {
            let (m, account, id, left, cw, bw, iw, ew, del) = (m.clone(), account.clone(), id.clone(), left.clone(), cw.clone(), bw.clone(), iw.clone(), ew.clone(), b.downgrade());
            ui::confirm(b, t("Delete this link?"), t("It stops opening for everyone who has it, for good."), t("Delete link"), move || {
                let Some(b) = del.upgrade() else { return };
                ui::busy(&b, t("Deleting"));
                if let Some(e) = ew.upgrade() {
                    set_note(&e, None);
                }
                let (m, account, id, left, cw, bw, iw, ew, del) = (m.clone(), account.clone(), id.clone(), left.clone(), cw.clone(), bw.clone(), iw.clone(), ew.clone(), del.clone());
                let e = m.epoch();
                glib::spawn_future_local(async move {
                    let r = m.call(move |c| c.delete_link(account, id)).await;
                    if m.epoch() != e {
                        return;
                    }
                    let Some(body) = bw.upgrade() else {
                        // Closed meanwhile: the link still opens, so the banner says so.
                        if let Err(x) = r {
                            m.show(&x);
                        }
                        return;
                    };
                    match r {
                        // Off the list only once the server says it's gone.
                        Ok(()) => {
                            if let Some(c) = cw.upgrade() {
                                body.remove(&c);
                            }
                            left.set(left.get() - 1);
                            if left.get() == 0 {
                                if let Some(i) = iw.upgrade() {
                                    body.remove(&i);
                                }
                                no_links(&body);
                            }
                            body.child_focus(gtk::DirectionType::TabForward);
                        }
                        Err(x) => {
                            if let Some(b) = del.upgrade() {
                                ui::unbusy(&b);
                            }
                            if let Some(e) = ew.upgrade() {
                                set_note(&e, Some(&error_text(&x)));
                            }
                        }
                    }
                });
            });
        });
        acts.append(&delete);
        card.append(&acts);
        body.append(&card);
    }
}

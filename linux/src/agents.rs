//! Agents (UI.md "Agents"): a row per agent with its access in one line, when it was last used and its switch, opening
//! its own page: its access per vault, more vaults, its recent activity and Remove. The header's + makes one: a name, a
//! checklist of vaults each with what it may see and change, an expiry, then its key, shown once.

use crate::home::Pane;
use crate::l10n::{self, t, tf};
use crate::model::{Model, account_label, date_text, day_text, error_text};
use crate::sharing::{self, EXPIRIES, NO_SHAREABLE_VAULT, combo, expires_at, heading, vault_name};
use crate::ui::{self, boxed_list, label, set_note, vbox};
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::{AccountInfo, AgentAccess, AgentChanges, AgentContents, AgentEvent, AgentInfo, AgentPolicy, ChildAgent, VaultGrant, VaultInfo};
use std::cell::RefCell;
use std::rc::Rc;

/// What enforces what (DESIGN "Agents"), on the agent's page and where one is made.
/// What's enforced and what's only kept by Plaintext's tools, in short paragraphs.
const ENFORCED: [&str; 3] = [
    /* i18n */ "Keys and the server enforce which vaults it's in, what it may change, Add new items only, and Ask me first.",
    /* i18n */ "What it may see, comparing values and tag limits hold only in Plaintext's own tools. Its key opens each whole vault, so code of its own could read everything there.",
    /* i18n */ "With code of its own, an agent that may change a vault could also make items vanish from it, as anyone who may change it can.",
];

const SEE: [&str; 3] = [/* i18n */ "Names only", /* i18n */ "Use without seeing", /* i18n */ "See"];
const SEE_HELP: [&str; 3] = [/* i18n */ "Titles, usernames, websites, tags and field names", /* i18n */ "Secrets go into commands, never shown to it", /* i18n */ "Everything, as someone who can view"];
const CHANGE: [&str; 4] = [/* i18n */ "Nothing", /* i18n */ "Add new items", /* i18n */ "Edit", /* i18n */ "Edit and delete"];
const CHANGE_HELP: [&str; 4] = [
    /* i18n */ "It can't change the vault",
    /* i18n */ "Never changes or deletes an item",
    /* i18n */ "Changes and merges items, deletes none (merged copies go to Archive)",
    /* i18n */ "Deleted items go to Recently Deleted",
];

/// A new grant's starting point: secrets used, never shown, nothing changed.
fn start() -> AgentPolicy {
    AgentPolicy { contents: AgentContents::Use, changes: AgentChanges::None, tags: vec![], ask: false, compare: false }
}

fn see_index(p: &AgentPolicy) -> u32 {
    match p.contents {
        AgentContents::Names => 0,
        AgentContents::Use => 1,
        AgentContents::See => 2,
    }
}

fn change_index(p: &AgentPolicy) -> u32 {
    match p.changes {
        AgentChanges::None => 0,
        AgentChanges::Add => 1,
        AgentChanges::Edit => 2,
        AgentChanges::Delete => 3,
    }
}

/// "Names only · adds items", with the expiry; on the agent's page (`tag_line`) its tags on a line of their own. As
/// the core's agent_policy_summary says it, in the app's language.
fn summary(p: &AgentPolicy, expires: Option<u64>, tag_line: bool) -> String {
    level_text(p.contents).to_string() + &rest(p, expires, tag_line)
}

/// The summary after what it may see: " · adds items · tagged x".
fn rest(p: &AgentPolicy, expires: Option<u64>, tag_line: bool) -> String {
    let mut s = String::from(" · ");
    s += match p.changes {
        AgentChanges::None => t("no changes"),
        AgentChanges::Add => t("adds items"),
        AgentChanges::Edit => t("edits"),
        AgentChanges::Delete => t("edits and deletes"),
    };
    if !p.tags.is_empty() {
        let tags = p.tags.join(", ");
        s += &if tag_line { format!("\n{}", tf("Only items tagged {tags}", &[("tags", &tags)])) } else { format!(" · {}", tf("tagged {tags}", &[("tags", &tags)])) };
    }
    if p.ask {
        s = s + " · " + t("asks you first");
    }
    if p.compare && p.contents == AgentContents::Names {
        s = s + " · " + t("compares values");
    }
    if let Some(e) = expires {
        s = s + " · " + &tf("until {date}", &[("date", &day_text(e))]);
    }
    s
}

/// What it may see and change in one vault, and its tags: three rows for a list or an expander.
struct Access {
    see: adw::ComboRow,
    change: adw::ComboRow,
    tags: adw::EntryRow,
    /// Ask me first: each new session of the agent waits for you in the Inbox (DESIGN "Agents").
    ask: adw::SwitchRow,
    /// Let it compare values, with names only: fingerprints, never the values (DESIGN "Agents").
    compare: adw::SwitchRow,
}

impl Access {
    /// An organizer (made so, #1551) sees names only whatever this says, so it can't be changed here.
    fn new(p: &AgentPolicy, organizer: bool) -> Access {
        let see = combo(t("Can see"), &SEE.map(t));
        see.set_selected(if organizer { 0 } else { see_index(p) });
        see.set_sensitive(!organizer);
        let change = combo(t("Can change"), &CHANGE.map(t));
        change.set_selected(change_index(p));
        for (row, help) in [(&see, &SEE_HELP[..]), (&change, &CHANGE_HELP[..])] {
            let help: Vec<&'static str> = help.iter().map(|h| t(h)).collect();
            row.set_subtitle(help[row.selected() as usize]);
            row.connect_selected_notify(move |r| r.set_subtitle(help[(r.selected() as usize).min(help.len() - 1)]));
        }
        let tags = adw::EntryRow::new();
        tags.set_title(t("Only items tagged (optional)"));
        tags.set_text(&p.tags.join(", "));
        let ask = adw::SwitchRow::new();
        ask.set_title(t("Ask me first"));
        ask.set_subtitle(t("Each time it starts, it waits for you to allow it in your Inbox"));
        ask.set_active(p.ask);
        let compare = adw::SwitchRow::new();
        compare.set_title(t("Let it compare values"));
        compare.set_subtitle(t("With names only, it sees fingerprints instead of values. It can tell which items share a password, never what it is."));
        compare.set_active(p.compare);
        // Only with names only: where it may use secrets, it could compare a value it chose with the others'.
        compare.set_sensitive(see.selected() == 0);
        let c = compare.downgrade();
        see.connect_selected_notify(move |r| {
            if let Some(c) = c.upgrade() {
                c.set_sensitive(r.selected() == 0);
                c.set_active(c.is_active() && r.selected() == 0);
            }
        });
        Access { see, change, tags, ask, compare }
    }

    fn policy(&self) -> AgentPolicy {
        AgentPolicy {
            contents: [AgentContents::Names, AgentContents::Use, AgentContents::See][(self.see.selected() as usize).min(2)],
            changes: [AgentChanges::None, AgentChanges::Add, AgentChanges::Edit, AgentChanges::Delete][(self.change.selected() as usize).min(3)],
            tags: self.tags.text().split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect(),
            ask: self.ask.is_active(),
            compare: self.compare.is_active() && self.see.selected() == 0,
        }
    }

    /// `f` each time any of it changes.
    fn on_change(&self, f: impl Fn() + 'static) {
        let f = Rc::new(f);
        let g = f.clone();
        self.see.connect_selected_notify(move |_| g());
        let g = f.clone();
        self.change.connect_selected_notify(move |_| g());
        let g = f.clone();
        self.tags.connect_changed(move |_| g());
        let g = f.clone();
        self.ask.connect_active_notify(move |_| g());
        self.compare.connect_active_notify(move |_| f());
    }
}

/// Each vault of a checklist, with its row (ticked when its switch is on) and its access.
type Checklist = Rc<Vec<(VaultInfo, adw::ExpanderRow, Access)>>;

/// `vaults`, none ticked yet, each opening to its own access.
fn checklist(model: &Rc<Model>, vaults: &[VaultInfo], organizer: bool) -> (gtk::ListBox, Checklist) {
    let list = boxed_list();
    let mut rows = vec![];
    for v in vaults {
        let x = adw::ExpanderRow::new();
        x.set_title(&glib::markup_escape_text(vault_name(&v.name)));
        x.set_show_enable_switch(true);
        x.set_enable_expansion(false);
        x.set_subtitle(t("Not given"));
        let a = Access::new(&start(), organizer);
        x.add_row(&a.see);
        x.add_row(&a.change);
        x.add_row(&a.tags);
        x.add_row(&ui::tag_chips(model, &a.tags));
        x.add_row(&a.ask);
        x.add_row(&a.compare);
        let sub = {
            let (xw, see, change, tags, ask, compare) = (x.downgrade(), a.see.downgrade(), a.change.downgrade(), a.tags.downgrade(), a.ask.downgrade(), a.compare.downgrade());
            Rc::new(move || {
                let (Some(x), Some(see), Some(change), Some(tags), Some(ask), Some(compare)) = (xw.upgrade(), see.upgrade(), change.upgrade(), tags.upgrade(), ask.upgrade(), compare.upgrade()) else { return };
                let text = if x.enables_expansion() { summary(&Access { see, change, tags, ask, compare }.policy(), None, false) } else { t("Not given").into() };
                x.set_subtitle(&glib::markup_escape_text(&text));
            })
        };
        let s2 = sub.clone();
        a.on_change(move || s2());
        x.connect_enable_expansion_notify(move |_| sub());
        list.append(&x);
        rows.push((v.clone(), x, a));
    }
    (list, Rc::new(rows))
}

/// The ticked vaults and their access.
fn ticked(c: &Checklist) -> Vec<VaultGrant> {
    c.iter().filter(|(_, x, _)| x.enables_expansion()).map(|(v, _, a)| VaultGrant { vault_id: v.id.clone(), policy: a.policy() }).collect()
}

/// The open agent's page: drawn again when what it shows changes.
struct Open {
    account: String,
    name: String,
    body: gtk::Box,
    shown: RefCell<String>,
    /// Older activity from Load more, and whether still more waits (`agent_activity`).
    older: RefCell<(Vec<AgentEvent>, bool)>,
}

struct State {
    model: Rc<Model>,
    nav: adw::NavigationView,
    body: gtk::Box,
    shown: RefCell<String>,
    /// The vaults when the agents were read: leaving or sharing one elsewhere changes their access, so they're read again.
    vaults: RefCell<String>,
    open: RefCell<Option<Rc<Open>>>,
}

pub fn pane(model: &Rc<Model>, start: gtk::Widget) -> Pane {
    let nav = adw::NavigationView::new();
    let (tv, header) = sharing::shell(t("Agents"), &start);
    let add = ui::icon_button("list-add-symbolic", t("New agent"));
    header.pack_end(&add);
    let body = vbox(24);
    tv.set_content(Some(&ui::page_body(&body, 680)));
    let root = adw::NavigationPage::new(&tv, t("Agents"));
    root.set_tag(Some("agents"));
    nav.add(&root);
    let st = Rc::new(State { model: model.clone(), nav: nav.clone(), body, shown: RefCell::default(), vaults: RefCell::default(), open: RefCell::default() });
    let w = Rc::downgrade(&st);
    add.connect_clicked(move |b| {
        if let Some(st) = w.upgrade() {
            st.add(b);
        }
    });
    let w = Rc::downgrade(&st);
    nav.connect_popped(move |_, p| {
        if p.tag().as_deref() == Some("agent")
            && let Some(st) = w.upgrade()
        {
            st.open.borrow_mut().take();
        }
    });
    st.refresh();
    let s = st.clone();
    Pane { root: nav.upcast(), refresh: Box::new(move || s.refresh()) }
}

fn vaults_sig(m: &Model) -> String {
    m.vaults.borrow().iter().map(|v| format!("{}/{}/{}/{:?}/{}", v.account_id, v.id, v.name, v.role, v.members.join(","))).collect::<Vec<_>>().join(";")
}

fn agent_sig(x: &AgentInfo) -> String {
    format!(
        "{}{}{}{:?}{}{}",
        x.name,
        x.disabled,
        x.organizer,
        x.last_active,
        x.access.iter().map(|y| format!("{}{}{:?}{:?}{:?}", y.vault_id, y.vault_name, y.role, y.expires, y.policy)).collect::<String>(),
        x.activity.iter().map(|e| format!("{e:?}")).collect::<String>()
    ) + if x.more_activity { "+more" } else { "" } + &x.children.iter().map(|c| format!("{}{:?}{:?}{:?}{:?}", c.name, c.items, c.level, c.expires, c.last_active) + if c.ask { "+ask" } else { "" }).collect::<String>()
}

/// A child agent's level, in the page's words.
fn level_text(l: AgentContents) -> &'static str {
    match l {
        AgentContents::Names => t("Names only"),
        AgentContents::Use => t("Uses without seeing"),
        AgentContents::See => t("Sees contents"),
    }
}

/// Agents worth a row: one removed (turned off, with no vault left) is gone for good.
fn listed(l: &[AgentInfo]) -> impl Iterator<Item = &AgentInfo> {
    l.iter().filter(|a| !(a.disabled && a.access.is_empty()))
}

impl State {
    fn reload_all(self: &Rc<Self>) {
        let ids: Vec<String> = self.model.accounts.borrow().iter().map(|a| a.id.clone()).collect();
        for id in ids {
            self.model.load_agents(&id);
        }
    }

    fn agent(&self, account: &str, name: &str) -> Option<(AgentInfo, bool)> {
        match self.model.cache.borrow().agents.get(account) {
            Some(Ok((l, verified))) => l.iter().find(|a| a.name == name).map(|a| (a.clone(), verified.contains(name))),
            _ => None,
        }
    }

    /// The header's +: New agent for the only account, or a choice of account first.
    fn add(self: &Rc<Self>, b: &gtk::Button) {
        let accounts = self.model.accounts.borrow().clone();
        match accounts.as_slice() {
            [] => {}
            [a] => new_agent(b, self, a),
            _ => {
                let pop = gtk::Popover::new();
                pop.set_parent(b);
                let col = vbox(0);
                for a in &accounts {
                    let item = ui::button(&tf("New agent on {account}", &[("account", &account_label(&a.server, &a.username))]), &["flat"]);
                    if let Some(l) = item.child().and_downcast::<gtk::Label>() {
                        l.set_xalign(0.0);
                    }
                    let (w, a, pw, bw) = (Rc::downgrade(self), a.clone(), pop.downgrade(), b.downgrade());
                    item.connect_clicked(move |_| {
                        if let Some(p) = pw.upgrade() {
                            p.popdown();
                        }
                        if let (Some(st), Some(b)) = (w.upgrade(), bw.upgrade()) {
                            new_agent(&b, &st, &a);
                        }
                    });
                    col.append(&item);
                }
                pop.set_child(Some(&col));
                pop.connect_closed(|p| p.unparent());
                pop.popup();
            }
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
        let sig = {
            let cache = m.cache.borrow();
            format!(
                "{}|{vs}|{}",
                m.accounts
                    .borrow()
                    .iter()
                    .map(|a| format!(
                        "{}:{}",
                        a.id,
                        match cache.agents.get(&a.id) {
                            None => "-".into(),
                            Some(Err(e)) => e.clone(),
                            Some(Ok((l, v))) => l.iter().map(|x| format!("{}{}", agent_sig(x), v.contains(&x.name))).collect::<Vec<_>>().join(","),
                        }
                    ))
                    .collect::<Vec<_>>()
                    .join(";"),
                m.running.borrow().keys().filter(|k| k.starts_with("agent/")).cloned().collect::<Vec<_>>().join(",")
            )
        };
        if *self.shown.borrow() != sig {
            *self.shown.borrow_mut() = sig;
            self.fill_list();
        }
        let open = self.open.borrow().clone();
        if let Some(o) = open {
            let gone = m.account(&o.account).is_none() || matches!(m.cache.borrow().agents.get(&o.account), Some(Ok((l, _))) if !listed(l).any(|a| a.name == o.name));
            if gone {
                // Removed, here or elsewhere, or signed out.
                self.nav.pop_to_tag("agents");
            } else {
                self.fill_agent(&o);
            }
        }
    }

    fn fill_list(self: &Rc<Self>) {
        let m = &self.model;
        let b = &self.body;
        let had = ui::begin_refill(b);
        let accounts = m.accounts.borrow().clone();
        let cache = m.cache.borrow();
        let none = accounts.iter().all(|a| matches!(cache.agents.get(&a.id), Some(Ok((l, _))) if listed(l).next().is_none()));
        if none {
            let s = adw::StatusPage::new();
            s.set_icon_name(Some("application-x-executable-symbolic"));
            s.set_title(t("No agents yet"));
            s.set_description(Some(t("An account for a script or an AI assistant. It reaches only the vaults you give it, with the access you choose.\n\nIt asks you in the Inbox for more. Make one with the + button.")));
            s.add_css_class("compact");
            s.set_vexpand(true);
            b.append(&s);
        } else {
            for a in &accounts {
                let group = vbox(8);
                if accounts.len() > 1 {
                    group.append(&heading(&account_label(&a.server, &a.username)));
                }
                match cache.agents.get(&a.id) {
                    None => group.append(&ui::skeleton(2, Some(48))),
                    Some(Err(e)) => group.append(&label(e, &["error"])),
                    Some(Ok((list, verified))) => {
                        let rows = boxed_list();
                        for ag in listed(list) {
                            rows.append(&self.row(&a.id, ag, verified.contains(&ag.name)));
                        }
                        if rows.first_child().is_some() {
                            group.append(&rows);
                        } else {
                            group.append(&label(t("No agents on this account yet."), &["muted"]));
                        }
                    }
                }
                b.append(&group);
            }
        }
        drop(cache);
        ui::refocus(b, had);
    }

    /// An agent's row: its name, its access in a line, when it was last used, its switch; it opens its page.
    fn row(self: &Rc<Self>, account: &str, ag: &AgentInfo, verified: bool) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(&ag.name));
        let access = match ag.access.as_slice() {
            [] => t("No vaults").to_string(),
            [x] => format!("{} · {}{}", vault_name(&x.vault_name), l10n::lower(level_text(x.policy.contents)), rest(&x.policy, None, false)),
            l => tf("{n} vaults", &[("n", &l.len())]),
        };
        let access = match ag.children.len() {
            0 => access,
            k => format!("{access} · {}", tf("{n} child agents", &[("n", &k)])),
        };
        let used = if ag.disabled {
            t("Turned off").to_string()
        } else if !verified {
            t("Not verified").to_string()
        } else {
            last_used(ag.last_active)
        };
        row.set_subtitle(&glib::markup_escape_text(&format!("{access}\n{used}")));
        let icon = gtk::Image::from_icon_name("application-x-executable-symbolic");
        icon.add_css_class(if ag.disabled { "dim-label" } else { "accent" });
        row.add_prefix(&icon);
        row.add_suffix(&self.switch(account, ag));
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        row.set_activatable(true);
        let (w, a, n) = (Rc::downgrade(self), account.to_string(), ag.name.clone());
        row.connect_activated(move |_| {
            if let Some(st) = w.upgrade() {
                st.open_agent(&a, &n);
            }
        });
        row
    }

    /// Its on/off switch: off is for good, so it asks first.
    fn switch(self: &Rc<Self>, account: &str, ag: &AgentInfo) -> gtk::Switch {
        let key = format!("agent/{account}/{}", ag.name);
        let on = gtk::Switch::new();
        on.set_active(!ag.disabled);
        on.set_sensitive(!ag.disabled && !self.model.is_running(&key));
        on.set_valign(gtk::Align::Center);
        on.update_property(&[gtk::accessible::Property::Label(&tf("{name} on", &[("name", &ag.name)]))]);
        let (w, a, n) = (Rc::downgrade(self), account.to_string(), ag.name.clone());
        let text = match ag.children.len() {
            0 => t("Its key stops working everywhere. This can't be undone; make a new agent if you need one again."),
            1 => t("Its key stops working everywhere, and its child agent goes too, with its copies. This can't be undone; make a new agent if you need one again."),
            _ => t("Its key stops working everywhere, and its child agents go too, with their copies. This can't be undone; make a new agent if you need one again."),
        };
        on.connect_state_set(move |sw, state| {
            if state {
                return glib::Propagation::Proceed;
            }
            let (w, a, n, key, swr) = (w.clone(), a.clone(), n.clone(), key.clone(), sw.downgrade());
            let d = ui::confirm(sw, &tf("Turn off {name}?", &[("name", &n)]), text, t("Turn off"), move || {
                let Some(st) = w.upgrade() else { return };
                let (a2, n2, a3, n3) = (a.clone(), n.clone(), a.clone(), n.clone());
                st.model.act_key(&key, "off", move |c| c.disable_user(a2, n2), move |m, _| {
                    // Off at once, not only once they're read again.
                    if let Some(Ok((l, _))) = m.cache.borrow_mut().agents.get_mut(&a3)
                        && let Some(ag) = l.iter_mut().find(|x| x.name == n3)
                    {
                        ag.disabled = true;
                    }
                    m.redraw();
                    // Read again even if the page has been left: what's kept is out of date.
                    m.load_agents(&a3);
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
        on
    }

    fn open_agent(self: &Rc<Self>, account: &str, name: &str) {
        let body = vbox(24);
        let o = Rc::new(Open { account: account.into(), name: name.into(), body: body.clone(), shown: RefCell::default(), older: RefCell::default() });
        *self.open.borrow_mut() = Some(o.clone());
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&adw::HeaderBar::new());
        tv.set_content(Some(&ui::page_body(&body, 680)));
        let page = adw::NavigationPage::new(&tv, name);
        page.set_tag(Some("agent"));
        self.fill_agent(&o);
        self.nav.push(&page);
    }

    /// The agent's page: whether it's on, its access per vault, more vaults, what it did lately, and Remove.
    fn fill_agent(self: &Rc<Self>, o: &Rc<Open>) {
        let m = &self.model;
        let Some((ag, verified)) = self.agent(&o.account, &o.name) else { return };
        let busy = m.is_running(&format!("agent/{}/{}", o.account, o.name));
        let managed = m.shareable(&o.account);
        let act_key = format!("agent/{}/{}/activity", o.account, o.name);
        let older = o.older.borrow().clone();
        let sig = format!(
            "{}{verified}{busy}{}{:?}{:?}",
            agent_sig(&ag),
            managed.iter().map(|v| v.id.as_str()).collect::<String>(),
            older,
            m.running.borrow().get(&act_key).map(|(w, _)| w.clone())
        );
        if *o.shown.borrow() == sig {
            return;
        }
        *o.shown.borrow_mut() = sig;
        let b = &o.body;
        let had = ui::begin_refill(b);

        let status = boxed_list();
        let on = adw::ActionRow::new();
        on.set_title(if ag.disabled { t("Turned off") } else { t("On") });
        on.set_subtitle(&last_used(ag.last_active));
        on.add_suffix(&self.switch(&o.account, &ag));
        status.append(&on);
        b.append(&status);

        if !ag.disabled && !verified {
            let line = vbox(8);
            line.append(&label(t("This agent isn't verified, so it can't be given a vault."), &["warning-note"]));
            let vb = ui::button(t("Verify"), &[]);
            vb.set_halign(gtk::Align::Start);
            let (w, a, n) = (Rc::downgrade(self), o.account.clone(), o.name.clone());
            vb.connect_clicked(move |b| {
                if let Some(st) = w.upgrade() {
                    st.verify(b, &a, &n);
                }
            });
            line.append(&vb);
            b.append(&line);
        }

        // Its access, a row per vault; one this account manages opens Change.
        let access = vbox(8);
        access.append(&heading(t("Access")));
        if ag.access.is_empty() {
            access.append(&label(t("It has no vaults of yours."), &["muted"]));
        } else {
            let list = boxed_list();
            for x in &ag.access {
                let row = adw::ActionRow::new();
                row.set_title(&glib::markup_escape_text(vault_name(&x.vault_name)));
                row.set_subtitle(&glib::markup_escape_text(&summary(&x.policy, x.expires, true)));
                if !ag.disabled && managed.iter().any(|v| v.id == x.vault_id) {
                    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                    row.set_activatable(!busy);
                    let (w, a, n, x, org) = (Rc::downgrade(self), o.account.clone(), o.name.clone(), x.clone(), ag.organizer);
                    row.connect_activated(move |r| {
                        if let Some(st) = w.upgrade() {
                            change_access(r, &st, &a, &n, &x, org);
                        }
                    });
                }
                list.append(&row);
            }
            access.append(&list);
        }
        if !ag.disabled && verified {
            let more: Vec<VaultInfo> = managed.iter().filter(|v| ag.access.iter().all(|x| x.vault_id != v.id)).cloned().collect();
            if !more.is_empty() {
                let give = ui::button(t("Give access to more vaults"), &[]);
                give.set_halign(gtk::Align::Start);
                give.set_sensitive(!busy);
                let (w, a, n, org) = (Rc::downgrade(self), o.account.clone(), o.name.clone(), ag.organizer);
                give.connect_clicked(move |b| {
                    if let Some(st) = w.upgrade() {
                        give_access(b, &st, &a, &n, &more, org);
                    }
                });
                access.append(&give);
            }
        }
        for p in ENFORCED {
            access.append(&label(t(p), &["muted", "caption"]));
        }
        b.append(&access);

        // The child agents it made, each reading only copies of a few of its items (DESIGN "Agents").
        if !ag.children.is_empty() {
            let kids = vbox(8);
            kids.append(&heading(t("Child agents")));
            let list = boxed_list();
            for c in &ag.children {
                list.append(&self.child_row(&o.account, c));
            }
            kids.append(&list);
            kids.append(&label(&tf("{name} made these for its scripts. Each reads only up-to-date copies of the items listed.", &[("name", &o.name)]), &["muted", "caption"]));
            kids.append(&label(&tf("They never get more than {name} may, and stop when {name}'s own access ends.", &[("name", &o.name)]), &["muted", "caption"]));
            b.append(&kids);
        }

        // What it did, from the logs of the vaults you own, newest first, a page at a time.
        let act = vbox(8);
        act.append(&heading(t("Activity")));
        // Load more's pages go after the first (which a sync reads again): older than its last event, without repeats.
        let first_end = ag.activity.last().map_or(u64::MAX, |e| e.seq);
        let events: Vec<&AgentEvent> = ag.activity.iter().chain(older.0.iter().filter(|e| e.seq < first_end)).collect();
        let more = if older.0.is_empty() { ag.more_activity } else { older.1 };
        if events.is_empty() {
            act.append(&label(t("Nothing yet. What it opens, uses and changes in your vaults shows here."), &["muted"]));
        } else {
            let list = boxed_list();
            for e in &events {
                let row = adw::ActionRow::new();
                row.set_title(&glib::markup_escape_text(&e.text));
                row.set_title_lines(3);
                row.set_subtitle(&glib::markup_escape_text(&format!("{} · {}", vault_name(&e.vault_name), date_text(e.ts * 1000))));
                list.append(&row);
            }
            act.append(&list);
            let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            if more {
                let load = ui::button(t("Load more"), &[]);
                ui::busy_for(&load, m, &act_key, "more", t("Loading"));
                let (w, a, n, before) = (Rc::downgrade(self), o.account.clone(), o.name.clone(), events.last().map_or(0, |e| e.seq));
                let key = act_key.clone();
                load.connect_clicked(move |_| {
                    let Some(st) = w.upgrade() else { return };
                    let (a2, n2, a3, n3, w) = (a.clone(), n.clone(), a.clone(), n.clone(), w.clone());
                    st.model.act_key(&key, "more", move |c| c.agent_activity(a2, n2, before), move |_, page| {
                        let Some(st) = w.upgrade() else { return };
                        let open = st.open.borrow().clone();
                        if let Some(o) = open.filter(|o| o.account == a3 && o.name == n3) {
                            {
                                let mut older = o.older.borrow_mut();
                                older.0.extend(page.events);
                                older.1 = page.more;
                            }
                            st.fill_agent(&o);
                        }
                    });
                });
                buttons.append(&load);
            }
            let clear = ui::button(t("Clear activity"), &["destructive-action"]);
            ui::busy_for(&clear, m, &act_key, "clear", t("Clearing"));
            let (w, a, n) = (Rc::downgrade(self), o.account.clone(), o.name.clone());
            let key = act_key.clone();
            clear.connect_clicked(move |b| {
                let (w, a, n, key) = (w.clone(), a.clone(), n.clone(), key.clone());
                ui::confirm(b, &tf("Clear {name}'s activity?", &[("name", &n)]), t("It's deleted for good from the vaults you own.\n\nEach vault's own activity notes that you cleared it."), t("Clear"), move || {
                    let Some(st) = w.upgrade() else { return };
                    let (a2, n2, a3, w) = (a.clone(), n.clone(), a.clone(), w.clone());
                    st.model.act_key(&key, "clear", move |c| c.clear_agent_activity(a2, n2), move |m, ()| {
                        if let Some(o) = w.upgrade().and_then(|st| st.open.borrow().clone()) {
                            *o.older.borrow_mut() = Default::default();
                        }
                        m.toast(t("Activity cleared"));
                        m.load_agents(&a3);
                    });
                });
            });
            buttons.append(&clear);
            act.append(&buttons);
        }
        act.append(&label(t("What it used comes from Plaintext's own tools. Code of its own could leave that out."), &["muted", "caption"]));
        b.append(&act);

        // Remove, at the bottom, asked first: its key stops working and it leaves every vault this account manages.
        let rm = ui::pill(t("Remove agent"), false);
        rm.add_css_class("destructive-action");
        rm.set_halign(gtk::Align::Center);
        ui::busy_for(&rm, m, &format!("agent/{}/{}", o.account, o.name), "remove", t("Removing"));
        let vaults: Vec<(String, String)> = ag.access.iter().filter(|x| managed.iter().any(|v| v.id == x.vault_id)).map(|x| (x.vault_id.clone(), vault_name(&x.vault_name).to_string())).collect();
        let (w, a, n, off) = (Rc::downgrade(self), o.account.clone(), o.name.clone(), ag.disabled);
        let kids = ag.children.len();
        rm.connect_clicked(move |b| {
            // Whole sentences, one after another.
            let mut text = match vaults.len() {
                0 => t("Its key stops working everywhere.").to_string(),
                1 => tf("Its key stops working everywhere, and {vault} gets a new key.", &[("vault", &vaults[0].1)]),
                k => tf("Its key stops working everywhere, and the {n} vaults it's in get new keys.", &[("n", &k)]),
            };
            match kids {
                0 => {}
                1 => text = text + " " + t("Its child agent goes too, with its copies."),
                k => text = text + " " + &tf("Its {n} child agents go too, with their copies.", &[("n", &k)]),
            }
            let text = text + " " + t("This can't be undone.");
            let (w, a, n, vaults) = (w.clone(), a.clone(), n.clone(), vaults.clone());
            ui::confirm(b, &tf("Remove {name}?", &[("name", &n)]), &text, t("Remove"), move || {
                let Some(st) = w.upgrade() else { return };
                let (a2, n2, a3, n3, vaults) = (a.clone(), n.clone(), a.clone(), n.clone(), vaults.clone());
                st.model.act_key(
                    &format!("agent/{a}/{n}"),
                    "remove",
                    move |c| {
                        // Off first: its key stops working at once, whatever happens to the rest. Each vault is tried
                        // even if one fails, and the page is read again either way, so Remove can simply be tried again.
                        if !off {
                            c.disable_user(a2.clone(), n2.clone())?;
                        }
                        let failed: Vec<String> = vaults.into_iter().filter_map(|(v, name)| c.revoke(a2.clone(), v, n2.clone()).err().map(|_| name)).collect();
                        Ok(failed)
                    },
                    move |m, failed: Vec<String>| {
                        m.toast(&if failed.is_empty() { tf("Removed {name}", &[("name", &n3)]) } else { tf("{name} is off, but taking it out of {vaults} failed: try Remove again", &[("name", &n3), ("vaults", &failed.join(", "))]) });
                        m.reload();
                        m.load_agents(&a3);
                    },
                );
            });
        });
        b.append(&rm);
        ui::refocus(b, had);
    }

    /// A child agent's row: its name, items, level, expiry and last use, and Remove. There's no off switch apart
    /// from that: a child turned off can't come back, so the server deletes its copies with it (DESIGN "Agents").
    fn child_row(self: &Rc<Self>, account: &str, c: &ChildAgent) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(&c.name));
        let until = c.expires.map(|e| format!(" · {}", tf("until {date}", &[("date", &day_text(e))]))).unwrap_or_default();
        let used = last_used(c.last_active);
        let items = if c.items.is_empty() { t("No items").to_string() } else { c.items.join(", ") };
        let ask = if c.ask { format!(" · {}", t("asks you first")) } else { String::new() };
        row.set_subtitle(&glib::markup_escape_text(&format!("{items}\n{}{ask}{until} · {used}", level_text(c.level))));
        row.set_subtitle_lines(3);
        let rm = ui::icon_button("user-trash-symbolic", &tf("Remove {name}", &[("name", &c.name)]));
        rm.add_css_class("flat");
        rm.set_valign(gtk::Align::Center);
        ui::busy_for(&rm, &self.model, &format!("agent/{account}/{}", c.name), "remove", t("Removing"));
        let (w, a, n) = (Rc::downgrade(self), account.to_string(), c.name.clone());
        rm.connect_clicked(move |b| {
            let (w, a, n2) = (w.clone(), a.clone(), n.clone());
            ui::confirm(b, &tf("Remove {name}?", &[("name", &n)]), t("Its key stops working everywhere and its copies are deleted. This can't be undone."), t("Remove"), move || {
                if let Some(st) = w.upgrade() {
                    st.remove_child(&a, &n2);
                }
            });
        });
        row.add_suffix(&rm);
        row
    }

    /// Remove child agent `name`: its key stops working and its copies go.
    fn remove_child(self: &Rc<Self>, account: &str, name: &str) {
        let (a2, n2, a3, n3) = (account.to_string(), name.to_string(), account.to_string(), name.to_string());
        self.model.act_key(&format!("agent/{account}/{name}"), "remove", move |c| c.remove_child(a2, n2), move |m, ()| {
            m.toast(&tf("Removed {name}", &[("name", &n3)]));
            m.load_agents(&a3);
        });
    }

    /// The vault page's Verify, in a dialog: an agent made elsewhere can be verified here, not only from a vault it's in.
    fn verify(self: &Rc<Self>, parent: &gtk::Button, account: &str, name: &str) {
        let dw: Rc<RefCell<glib::WeakRef<adw::Dialog>>> = Rc::default();
        let (w, a, d2) = (Rc::downgrade(self), account.to_string(), dw.clone());
        let done: Rc<dyn Fn(&str)> = Rc::new(move |who: &str| {
            let Some(st) = w.upgrade() else { return };
            st.model.toast(&tf("{name} is verified", &[("name", &who)]));
            st.model.reload();
            st.model.load_agents(&a);
            if let Some(d) = d2.borrow().upgrade() {
                d.close();
            }
        });
        let body = sharing::verify_body(&self.model, account, name, true, done);
        let d = ui::dialog(&tf("Verify {name}", &[("name", &name)]), 520, &body);
        // Room for both fingerprints: a dialog doesn't grow once it's up.
        d.set_content_height(420);
        dw.borrow().set(Some(&d));
        d.present(Some(parent));
    }
}

/// When it expires: today's first ("Until …") when it has one, then the usual; and the choice as Unix seconds.
fn expiry_combo(current: Option<u64>) -> (adw::ComboRow, Rc<dyn Fn(u32) -> Option<u64>>) {
    let mut names: Vec<String> = vec![];
    if let Some(e) = current {
        names.push(tf("Until {date}", &[("date", &day_text(e))]));
    }
    names.extend(EXPIRIES.iter().map(|e| t(e.1).to_string()));
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let c = combo(t("Expires"), &refs);
    let pick: Rc<dyn Fn(u32) -> Option<u64>> = Rc::new(move |i: u32| match (current, i) {
        (Some(e), 0) => Some(e),
        (Some(_), i) => expires_at(EXPIRIES[(i as usize - 1).min(3)].0),
        (None, i) => expires_at(EXPIRIES[(i as usize).min(3)].0),
    });
    (c, pick)
}

/// "Last used …", or "Not used yet".
fn last_used(when: Option<u64>) -> String {
    when.map_or(t("Not used yet").into(), |s| tf("Last used {date}", &[("date", &date_text(s * 1000))]))
}

/// A dialog's action from its button `b`: busy meanwhile, then the dialog closed with `done`, or the error under it.
fn run_in_dialog(m: &Rc<Model>, b: &gtk::Button, doing: &'static str, error: &gtk::Label, account: &str, work: impl FnOnce(&plaintext_ffi::PlaintextApp) -> Result<(), plaintext_ffi::PlaintextError> + Send + 'static, done: String) {
    ui::busy(b, doing);
    let d = b.ancestor(adw::Dialog::static_type()).and_downcast::<adw::Dialog>();
    // Open until it's done: closed early, the page could start a Remove that this grant then undoes.
    if let Some(d) = &d {
        d.set_can_close(false);
    }
    let (m, a, bw, dw, ew, ep) = (m.clone(), account.to_string(), b.downgrade(), d.map(|d| d.downgrade()), error.downgrade(), m.epoch());
    glib::spawn_future_local(async move {
        let r = m.call(work).await;
        let d = dw.and_then(|d| d.upgrade());
        if let Some(d) = &d {
            d.set_can_close(true);
        }
        if m.epoch() != ep {
            return;
        }
        m.reload();
        m.load_agents(&a);
        match r {
            Ok(()) => {
                m.toast(&done);
                if let Some(d) = d {
                    d.close();
                }
            }
            Err(x) => {
                if let Some(b) = bw.upgrade() {
                    ui::unbusy(&b);
                }
                if let Some(e) = ew.upgrade() {
                    set_note(&e, Some(&error_text(&x)));
                }
            }
        }
    });
}

/// Change what an agent may do in one vault, or take the vault away.
fn change_access(parent: &impl IsA<gtk::Widget>, st: &Rc<State>, account: &str, name: &str, x: &AgentAccess, organizer: bool) {
    let body = vbox(16);
    let list = boxed_list();
    let a = Rc::new(Access::new(&x.policy, organizer));
    list.append(&a.see);
    list.append(&a.change);
    list.append(&a.tags);
    list.append(&ui::tag_chips(&st.model, &a.tags));
    list.append(&a.ask);
    list.append(&a.compare);
    let (exp, pick) = expiry_combo(x.expires);
    list.append(&exp);
    body.append(&list);
    body.append(&label(t("Taking away all its changes gives the vault a new key, as when someone is removed."), &["muted", "caption"]));
    let error = ui::note("error");
    body.append(&error);
    let save = ui::pill(t("Save"), true);
    save.set_sensitive(false);
    body.append(&save);
    let remove = ui::button(&tf("Take {vault} away", &[("vault", &vault_name(&x.vault_name))]), &["flat", "error"]);
    remove.set_halign(gtk::Align::Center);
    body.append(&remove);
    // Not while it saves: the save would finish after the take-away, with the dialog left open.
    let rw = remove.downgrade();
    save.connect_css_classes_notify(move |s| {
        if let Some(r) = rw.upgrade() {
            r.set_sensitive(!s.has_css_class("busy"));
        }
    });
    let d = ui::dialog(&tf("{name} in {vault}", &[("name", &name), ("vault", &vault_name(&x.vault_name))]), 440, &body);
    {
        // Save once something changed.
        let (sw, was, ew, aw, pick) = (save.downgrade(), (x.policy.clone(), x.expires), exp.downgrade(), Rc::downgrade(&a), pick.clone());
        let check = Rc::new(move || {
            // Not while it saves.
            let (Some(s), Some(e), Some(a)) = (sw.upgrade().filter(|s| !s.has_css_class("busy")), ew.upgrade(), aw.upgrade()) else { return };
            s.set_sensitive((a.policy(), pick(e.selected())) != was);
        });
        let c2 = check.clone();
        a.on_change(move || c2());
        exp.connect_selected_notify(move |_| check());
    }
    let (w, acct, n, vid, ew, err) = (Rc::downgrade(st), account.to_string(), name.to_string(), x.vault_id.clone(), exp.downgrade(), error.downgrade());
    save.connect_clicked(move |b| {
        let (Some(st), Some(e), Some(err)) = (w.upgrade(), ew.upgrade(), err.upgrade()) else { return };
        let (p, until, a2, n2, v2) = (a.policy(), pick(e.selected()), acct.clone(), n.clone(), vid.clone());
        run_in_dialog(&st.model, b, t("Saving"), &err, &acct, move |c| c.set_agent_access(a2, v2, n2, p, until), tf("Changed what {name} may do", &[("name", &n)]));
    });
    let (w, acct, n, vid, vname, dw) = (Rc::downgrade(st), account.to_string(), name.to_string(), x.vault_id.clone(), vault_name(&x.vault_name).to_string(), d.downgrade());
    remove.connect_clicked(move |b| {
        let (w, acct, n, vid, vname, dw) = (w.clone(), acct.clone(), n.clone(), vid.clone(), vname.clone(), dw.clone());
        ui::confirm(b, &tf("Take {vault} away from {name}?", &[("vault", &vname), ("name", &n)]), t("The vault gets a new key, so its key can't open anything added from now on."), t("Take away"), move || {
            let Some(st) = w.upgrade() else { return };
            if let Some(d) = dw.upgrade() {
                d.close();
            }
            let (a2, v2, n2, a3, n3, vname) = (acct.clone(), vid.clone(), n.clone(), acct.clone(), n.clone(), vname.clone());
            st.model.act_key(&format!("agent/{acct}/{n}"), "take", move |c| c.revoke(a2, v2, n2), move |m, _| {
                m.toast(&tf("Took {vault} away from {name}", &[("vault", &vname), ("name", &n3)]));
                m.reload();
                m.load_agents(&a3);
            });
        });
    });
    d.present(Some(parent));
}

/// More vaults for an agent: the same checklist as New agent's.
fn give_access(parent: &gtk::Button, st: &Rc<State>, account: &str, name: &str, vaults: &[VaultInfo], organizer: bool) {
    let body = vbox(16);
    body.append(&label(t("Tick the vaults it may use, and open each to choose what it may do there."), &["muted"]));
    let (list, rows) = checklist(&st.model, vaults, organizer);
    body.append(&list);
    let more = boxed_list();
    let (exp, pick) = expiry_combo(None);
    more.append(&exp);
    body.append(&more);
    let error = ui::note("error");
    body.append(&error);
    let give = ui::pill(t("Give access"), true);
    give.set_sensitive(false);
    body.append(&give);
    let d = ui::dialog(&tf("More vaults for {name}", &[("name", &name)]), 480, &body);
    d.set_content_height(560);
    for (_, x, _) in rows.iter() {
        let (gw, r) = (give.downgrade(), Rc::downgrade(&rows));
        x.connect_enable_expansion_notify(move |_| {
            if let (Some(g), Some(r)) = (gw.upgrade().filter(|g| !g.has_css_class("busy")), r.upgrade()) {
                g.set_sensitive(!ticked(&r).is_empty());
            }
        });
    }
    let (w, acct, n, ew, err) = (Rc::downgrade(st), account.to_string(), name.to_string(), exp.downgrade(), error.downgrade());
    give.connect_clicked(move |b| {
        let (Some(st), Some(e), Some(err)) = (w.upgrade(), ew.upgrade(), err.upgrade()) else { return };
        let (grants, until, a2, n2) = (ticked(&rows), pick(e.selected()), acct.clone(), n.clone());
        run_in_dialog(
            &st.model,
            b,
            t("Giving access"),
            &err,
            &acct,
            move |c| grants.into_iter().try_for_each(|g| c.set_agent_access(a2.clone(), g.vault_id, n2.clone(), g.policy, until)),
            tf("Gave {name} more vaults", &[("name", &n)]),
        );
    });
    d.present(Some(parent));
}

/// Name, the vaults it may use (each with its access), expiry; then the key, shown once, with how to use it. Nothing
/// closes it then but Done (or a lock).
fn new_agent(parent: &impl IsA<gtk::Widget>, st: &Rc<State>, a: &AccountInfo) {
    let m = st.model.clone();
    let owned = m.shareable(&a.id);
    let body = vbox(16);
    let form = vbox(16);
    let list = boxed_list();
    let name = adw::EntryRow::new();
    name.set_title(t("Name, such as deploy-bot"));
    list.append(&name);
    form.append(&list);
    let vaults = vbox(8);
    vaults.append(&heading(t("Vaults")));
    let (checks, rows) = checklist(&m, &owned, false);
    if owned.is_empty() {
        vaults.append(&label(t(NO_SHAREABLE_VAULT), &["muted"]));
    } else {
        vaults.append(&label(t("Tick the vaults it may use, and open each to choose what it may do there."), &["muted", "caption"]));
        vaults.append(&checks);
    }
    form.append(&vaults);
    let more = boxed_list();
    let (expiry, pick) = expiry_combo(None);
    more.append(&expiry);
    form.append(&more);
    for p in ENFORCED {
        form.append(&label(t(p), &["muted", "caption"]));
    }
    let create = ui::pill(t("Create"), true);
    create.set_sensitive(false);
    form.append(&create);
    body.append(&form);
    let result = vbox(12);
    result.set_visible(false);
    body.append(&result);
    let error = ui::note("error");
    body.append(&error);
    let (d, header) = ui::dialog_with_header(t("New agent"), 520, &body);
    // Room for the vaults and, after, the key and how to use it, shown in place of the form.
    d.set_content_height(680);
    let ready = {
        let (nw, cw, r) = (name.downgrade(), create.downgrade(), Rc::downgrade(&rows));
        Rc::new(move || {
            // Not while it creates.
            if let (Some(n), Some(c), Some(r)) = (nw.upgrade(), cw.upgrade().filter(|c| !c.has_css_class("busy")), r.upgrade()) {
                c.set_sensitive(!ticked(&r).is_empty() && plaintext_ffi::valid_username(n.text().trim().to_lowercase()));
            }
        })
    };
    let r2 = ready.clone();
    name.connect_changed(move |_| r2());
    for (_, x, _) in rows.iter() {
        let r3 = ready.clone();
        x.connect_enable_expansion_notify(move |_| r3());
    }
    let c = create.downgrade();
    name.connect_entry_activated(move |_| {
        if let Some(c) = c.upgrade()
            && c.is_sensitive()
        {
            c.emit_clicked();
        }
    });
    {
        let (w, account, server, name, expiry, form, result, error, dw) =
            (Rc::downgrade(st), a.id.clone(), a.server.clone(), name.downgrade(), expiry.downgrade(), form.downgrade(), result.downgrade(), error.downgrade(), d.downgrade());
        let header = header.downgrade();
        create.connect_clicked(move |b| {
            let ready = ready.clone();
            let (Some(st), Some(name), Some(expiry), Some(error), Some(d)) = (w.upgrade(), name.upgrade(), expiry.upgrade(), error.upgrade(), dw.upgrade()) else { return };
            let grants = ticked(&rows);
            if grants.is_empty() {
                return;
            }
            let blind = grants.iter().all(|g| g.policy.contents == AgentContents::Names);
            let n = name.text().trim().to_lowercase();
            let until = pick(expiry.selected());
            set_note(&error, None);
            ui::busy(b, t("Creating"));
            // Not while creating: the key it makes is shown only once.
            d.set_can_close(false);
            let (m, a, b, form, result, error, dw, server, header) = (st.model.clone(), account.clone(), b.downgrade(), form.clone(), result.clone(), error.downgrade(), dw.clone(), server.clone(), header.clone());
            let e = m.epoch();
            glib::spawn_future_local(async move {
                let (a2, n2) = (a.clone(), n.clone());
                let made = m.call(move |c| c.create_agent_with(a2, n2, grants, until)).await;
                if m.epoch() != e {
                    // The server may have made it (the answer is Locked then, as nothing could be saved here), with the
                    // vaults, and its key can't be shown again: say so once unlocked. So may a lost answer; a refusal
                    // made nothing (a taken name is an agent that was already there, not one to turn off).
                    use plaintext_ffi::PlaintextError::*;
                    if matches!(made, Ok(_) | Err(Locked | Network { .. } | Server { code: 500.., .. })) {
                        m.after_unlock(tf("Plaintext locked while it made the agent {name}, so its key was never shown. If {name} is on the Agents page, remove it there, and make a new agent if you need one.", &[("name", &n)]));
                    }
                    return;
                }
                if let Some(b) = b.upgrade() {
                    ui::unbusy(&b);
                    // The name and vaults may have changed meanwhile.
                    ready();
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
                m.load_agents(&a);
                let (Some(form), Some(result), Some(d)) = (form.upgrade(), result.upgrade(), dw.upgrade()) else { return };
                form.set_visible(false);
                result.append(&heading(t("Agent key")));
                // Not selectable: Copy clears it from the clipboard after a while.
                result.append(&label(&made.key, &["code", "monospace"]));
                let copy = ui::pill(t("Copy"), false);
                copy.set_halign(gtk::Align::Start);
                let (m2, k) = (m.clone(), made.key.clone());
                copy.connect_clicked(move |_| m2.copy(&k, t("Agent key"), true));
                result.append(&copy);
                if let Some(w) = &made.warning {
                    result.append(&label(&l10n::lookup(w), &["warning-note"]));
                }
                result.append(&label(&tf("This is the only time it's shown. Store it where the agent runs; anyone with it acts as {name}.", &[("name", &n)]), &["muted", "caption"]));
                result.append(&heading(t("Use it")));
                let (code, how) = if blind {
                    (
                        format!("export PLAINTEXT_SERVER={server}\nexport PLAINTEXT_AGENT_KEY=…\nclaude -p \"Tidy up my vaults\" --tools \"\" \\\n  --strict-mcp-config --allowedTools mcp__plaintext \\\n  --mcp-config '{{\"mcpServers\":{{\"plaintext\":{{\"command\":\"plaintext\",\"args\":[\"mcp\"]}}}}}}'"),
                        t("It sees names only, so give the assistant only the Plaintext MCP server (command plaintext, argument mcp, with the first two variables), as above.\n\nGive it no shell or file access: with a shell it could use the key to read contents."),
                    )
                } else {
                    (
                        format!("export PLAINTEXT_SERVER={server}\nexport PLAINTEXT_AGENT_KEY=…\nAPI_TOKEN=\"pt://Vault/Item/password\" plaintext run -- ./deploy.sh"),
                        t("plaintext run swaps each pt:// reference in the environment for the secret.\n\nFor an AI assistant, add the MCP server: command plaintext, argument mcp, with the first two variables. It offers only the tools its access allows."),
                    )
                };
                let snippet = label(&code, &["code", "monospace", "caption"]);
                snippet.set_selectable(true);
                result.append(&snippet);
                result.append(&label(how, &["muted", "caption"]));
                let done = ui::pill(t("Done"), true);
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

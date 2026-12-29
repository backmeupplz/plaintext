//! People (UI.md "People"): an account's team with its payment, then everyone it shares vaults with, invited or, for the
//! server's admin, may turn off. Someone's own page has every vault they're in, with their role there, and what you can
//! do about them. *Add people* shares vaults, gives a seat in the team and makes invite links. Paying always shows: Linux
//! has no app store between us and paying.

use crate::home::Pane;
use crate::l10n::{self, t, tf};
use crate::model::{Model, account_label, day_text, error_text};
use crate::settings::{PasswordRun, day, link_row, password_dialog};
use crate::sharing::{ROLES, combo, finder, heading, now_can, role_name, vault_name, verified_badge, verify_page};
use crate::ui::{self, boxed_list, hbox, label, vbox};
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::{OpenLink, PeoplePage, PersonGroup, PersonRow, PersonVault, PlaintextApp, PlaintextError, Role, Seat, TeamInfo, TeamState, VaultPick};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

const LEAVING: &str = /* i18n */ "They keep the team’s cover for as long as they were in it, up to 30 days, then their own plan applies. Their items stay theirs.";
/// Shown through `t`, as the next one is.
const PRICE: &str = /* i18n */ "You count as one. On Plaintext Cloud each costs $0.99 a month or $3.49 a year.";
const UNPAID: &str = /* i18n */ "Once it’s paid for, invite the people it pays for.";

/// A form's change, run off the main thread: its words for a toast, or the error to show in the form.
type Work = Box<dyn FnOnce(&PlaintextApp) -> Result<String, String> + Send>;

fn esc(s: &str) -> glib::GString {
    glib::markup_escape_text(s)
}

/// `day`, for a day the server sent that may be past what the calendar here holds.
fn day_or(seconds: u64) -> String {
    Some(day(seconds)).filter(|d| !d.is_empty()).unwrap_or_else(|| t("a day this computer can't show").into())
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// What someone is, in a line: on their page (`full`) with where they stand, which the list's headings say, and in the
/// list with how many vaults they're in.
fn about(p: &PersonRow, full: bool) -> String {
    let m = p.member.as_ref();
    let vaults = p.vaults.iter().filter(|v| v.role.is_some()).count();
    let parts = [
        p.is_agent.then(|| tf("agent of {name}", &[("name", &p.owner.as_deref().unwrap_or_default())])),
        p.admin.then(|| t("admin").into()),
        (full && p.disabled).then(|| t("disabled").into()),
        (full && p.group == PersonGroup::Invited).then(|| t("Invited").into()),
        m.filter(|_| full).map(|m| tf("joined {date}", &[("date", &day_or(m.joined))])),
        m.map(|m| m.last_active.map_or(t("never signed in").into(), |s| tf("last signed in {date}", &[("date", &day_or(s))]))),
        m.filter(|m| !m.covered).map(|_| t("No seat").into()),
        (!full && !p.is_agent && vaults > 0).then(|| tf("{n} vaults", &[("n", &vaults)])),
    ];
    cap(&parts.into_iter().flatten().collect::<Vec<String>>().join(" · "))
}

/// An account's People page. What's in it reaches this weakly; the page holds it.
pub struct View {
    model: Rc<Model>,
    pub account: String,
    everyone: gtk::Box,
    /// Everyone's row, by username.
    rows: RefCell<Vec<(String, glib::WeakRef<adw::ActionRow>)>>,
    /// Whose page was opened last; its content is gone once that's closed.
    person: RefCell<Option<(String, glib::WeakRef<gtk::Box>)>>,
    /// The person page's roles and Remove buttons: off while a change runs, one at a time.
    controls: RefCell<Vec<gtk::Widget>>,
    shown: RefCell<Option<Rc<PeoplePage>>>,
    error: RefCell<Option<String>>,
    /// The latest read: an older one finishing after it doesn't overwrite what it read.
    reads: Cell<u32>,
}

/// The People of the account the sidebar opened them for; `start` is the sidebar button.
pub fn pane(m: &Rc<Model>, start: gtk::Widget) -> Pane {
    let account = m.people_account.borrow().clone();
    let (page, view) = page(m, &account, Some(start));
    let nav = adw::NavigationView::new();
    nav.add(&page);
    Pane { root: nav.upcast(), refresh: Box::new(move || view.refresh()) }
}

/// `account`'s People page, for the caller to push where its window has its pages: the rest opens on top of it there.
/// `start` goes first in its header bar.
pub fn page(m: &Rc<Model>, account: &str, start: Option<gtk::Widget>) -> (adw::NavigationPage, Rc<View>) {
    let everyone = vbox(12);
    let tv = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    if let Some(a) = m.account(account).filter(|_| m.accounts.borrow().len() > 1) {
        header.set_title_widget(Some(&adw::WindowTitle::new(t("People"), &account_label(&a.server, &a.username))));
    }
    if let Some(w) = start {
        header.pack_start(&w);
    }
    tv.add_top_bar(&header);
    tv.set_content(Some(&ui::page_body(&everyone, 680)));
    let page = adw::NavigationPage::new(&tv, t("People"));
    let v = Rc::new(View {
        model: m.clone(),
        account: account.into(),
        everyone,
        rows: RefCell::default(),
        person: RefCell::default(),
        controls: RefCell::default(),
        shown: RefCell::new(m.cache.borrow().people.get(account).cloned()),
        error: RefCell::default(),
        reads: Cell::new(0),
    });
    v.draw(false);
    v.load(false);
    let keep = RefCell::new(Some(v.clone()));
    page.connect_destroy(move |_| drop(keep.take()));
    (page, v)
}

/// Before drawing `b` again (`ui::begin_refill`): whether the focus was there. Changing something greyed out its
/// control, which may have dropped the focus already.
fn refill(b: &gtk::Box) -> bool {
    ui::begin_refill(b) || (b.is_mapped() && b.root().is_some_and(|r| r.focus().is_none()))
}

fn person_icon(agent: bool) -> gtk::Image {
    gtk::Image::from_icon_name(if agent { "application-x-executable-symbolic" } else { "avatar-default-symbolic" })
}

impl View {
    /// Read it again; `changed`, after a change made here, always draws it again.
    fn load(self: &Rc<Self>, changed: bool) {
        let read = self.reads.get() + 1;
        self.reads.set(read);
        let (w, m, id, e) = (Rc::downgrade(self), self.model.clone(), self.account.clone(), self.model.epoch());
        glib::spawn_future_local(async move {
            let r = m.call(move |c| c.people_page(id)).await;
            let Some(v) = w.upgrade() else { return };
            if m.epoch() != e || v.reads.get() != read || m.account(&v.account).is_none() {
                return;
            }
            let failed = v.error.take().is_some();
            match r {
                Ok(p) if !failed && v.shown.borrow().as_deref() == Some(&p) => {
                    if changed {
                        v.draw(true);
                    }
                }
                Ok(p) => {
                    let p = Rc::new(p);
                    *v.shown.borrow_mut() = Some(p.clone());
                    m.cache.borrow_mut().people.insert(v.account.clone(), p);
                    v.draw(changed);
                    // The same page behind Settings.
                    m.redraw();
                }
                Err(x) => {
                    *v.error.borrow_mut() = Some(error_text(&x));
                    v.draw(changed);
                }
            }
        });
    }

    /// What another People page (Settings has one too) read since. A sync alone draws nothing here.
    pub fn refresh(self: &Rc<Self>) {
        let Some(p) = self.model.cache.borrow().people.get(&self.account).cloned() else { return };
        if self.shown.borrow().as_ref().is_none_or(|s| !Rc::ptr_eq(s, &p)) {
            *self.shown.borrow_mut() = Some(p);
            self.draw(false);
        }
    }

    fn draw(self: &Rc<Self>, changed: bool) {
        let page = self.shown.borrow().clone();
        let b = &self.everyone;
        let had = refill(b);
        self.failure(b);
        match &page {
            Some(p) => self.fill_everyone(b, p),
            None if self.error.borrow().is_none() => b.append(&ui::skeleton(4, None)),
            None => {}
        }
        ui::refocus(b, had);
        self.draw_person(changed);
    }

    /// Why the last read failed, over what an earlier one read.
    fn failure(self: &Rc<Self>, b: &gtk::Box) {
        let Some(e) = self.error.borrow().clone() else { return };
        let list = boxed_list();
        let row = adw::ActionRow::new();
        row.set_title(&esc(&e));
        let retry = ui::button(t("Try again"), &["flat"]);
        retry.set_valign(gtk::Align::Center);
        self.on(&retry, |v, b| {
            ui::busy(b, t("Loading…"));
            v.load(true);
        });
        row.add_suffix(&retry);
        list.append(&row);
        b.append(&list);
    }

    fn on(self: &Rc<Self>, b: &gtk::Button, f: impl Fn(&Rc<View>, &gtk::Button) + 'static) {
        let w = Rc::downgrade(self);
        b.connect_clicked(move |b| {
            if let Some(v) = w.upgrade() {
                f(&v, b);
            }
        });
    }

    /// Ask first; then `yes` runs, whatever was drawn meanwhile: the page read again may have replaced the button.
    fn ask(self: &Rc<Self>, b: &gtk::Button, heading: &str, body: &str, yes: &str, then: impl Fn(&Rc<View>, &gtk::Button) + 'static) -> adw::AlertDialog {
        let (w, held) = (Rc::downgrade(self), b.clone());
        ui::confirm(b, heading, body, yes, move || {
            if let Some(v) = w.upgrade() {
                then(&v, &held);
            }
        })
    }

    /// One change, at most one at a time per `key`, from a button that says it's `doing` it: then `said` as a toast, or
    /// the error on the banner, and the page is read again.
    fn run(self: &Rc<Self>, key: &str, button: Option<(&gtk::Button, &str)>, said: String, work: impl FnOnce(&PlaintextApp) -> Result<(), PlaintextError> + Send + 'static) {
        self.run_then(key, button, said, |_, _| (), work);
    }

    /// `run`, with `then` told whether it went through.
    fn run_then(self: &Rc<Self>, key: &str, button: Option<(&gtk::Button, &str)>, said: String, then: impl FnOnce(&Rc<Model>, bool) + 'static, work: impl FnOnce(&PlaintextApp) -> Result<(), PlaintextError> + Send + 'static) {
        let m = self.model.clone();
        if !m.hold(key, "people") {
            return;
        }
        for c in self.controls.borrow().iter() {
            c.set_sensitive(false);
        }
        if let Some((b, doing)) = button {
            ui::busy(b, doing);
        }
        let (w, key, e) = (Rc::downgrade(self), key.to_string(), m.epoch());
        glib::spawn_future_local(async move {
            let r = m.call(work).await;
            m.release(&key);
            if m.epoch() != e {
                return;
            }
            m.reload();
            match &r {
                Ok(()) => m.toast(&said),
                Err(x) => m.show(x),
            }
            then(&m, r.is_ok());
            if let Some(v) = w.upgrade() {
                v.load(true);
            }
        });
    }

    /// `run` for what isn't a vault's: a team, or an account the admin turns off.
    fn run_team(self: &Rc<Self>, b: &gtk::Button, doing: &str, said: String, work: impl FnOnce(&PlaintextApp, String) -> Result<(), PlaintextError> + Send + 'static) {
        let a = self.account.clone();
        self.run(&format!("people/{a}"), Some((b, doing)), said, move |c| work(c, a));
    }

    /// Join or decline `team`, whose invite is off the Inbox then too. Refused, it may be gone: the sync finds out.
    fn answer_team(self: &Rc<Self>, b: &gtk::Button, doing: &str, said: String, team: String, work: impl FnOnce(&PlaintextApp, String, String) -> Result<(), PlaintextError> + Send + 'static) {
        let (a, a2, t) = (self.account.clone(), self.account.clone(), team.clone());
        self.run_then(&format!("people/{a}"), Some((b, doing)), said, move |m, ok| if ok { m.drop_inbox(&a2, &t) } else { m.sync_all(false) }, move |c| work(c, a, team));
    }

    // ----- Everyone -----

    fn fill_everyone(self: &Rc<Self>, b: &gtk::Box, page: &Rc<PeoplePage>) {
        let add = ui::pill(t("Add people"), true);
        add.set_halign(gtk::Align::Start);
        let p = page.clone();
        self.on(&add, move |v, b| add_people(v, b, &p, None));
        b.append(&add);
        if let Some(s) = &page.teams {
            b.append(&heading(t("Team")));
            self.fill_team(b, s);
        }
        self.rows.borrow_mut().clear();
        for (group, title) in [
            (PersonGroup::Team, Some(t("In your team"))),
            (PersonGroup::Invited, Some(t("Invited"))),
            (PersonGroup::Other, page.teams.is_some().then(|| t("Other people"))),
            (PersonGroup::Disabled, Some(t("Disabled"))),
        ] {
            let some: Vec<&PersonRow> = page.people.iter().filter(|p| p.group == group).collect();
            let links = if group == PersonGroup::Invited { page.links.as_slice() } else { &[] };
            if some.is_empty() && links.is_empty() {
                continue;
            }
            if let Some(title) = title {
                b.append(&heading(title));
            }
            let list = boxed_list();
            if title.is_none() {
                // Apart from the team above it.
                list.set_margin_top(12);
            }
            for p in some {
                let row = adw::ActionRow::new();
                row.set_title(&esc(&p.username));
                let judged = !p.is_agent && p.group != PersonGroup::Disabled;
                let sub: Vec<String> = [Some(about(p, false)), (judged && !p.verified).then(|| t("Not verified yet").into())].into_iter().flatten().filter(|s| !s.is_empty()).collect();
                row.set_subtitle(&esc(&sub.join("\n")));
                row.add_prefix(&person_icon(p.is_agent));
                if judged && p.verified {
                    row.add_suffix(&verified_badge());
                }
                row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                row.set_activatable(true);
                let (w, name) = (Rc::downgrade(self), p.username.clone());
                row.connect_activated(move |r| {
                    if let Some(v) = w.upgrade() {
                        v.open_person(r, &name);
                    }
                });
                self.rows.borrow_mut().push((p.username.clone(), row.downgrade()));
                list.append(&row);
            }
            for l in links {
                list.append(&self.link_row(l, page));
            }
            b.append(&list);
        }
        if page.people.is_empty() && page.links.is_empty() {
            b.append(&label(t("Nobody here yet. Add people to share your vaults with them."), &["muted"]));
        }
        if let Some(tm) = page.teams.as_ref().and_then(|s| s.team.as_ref()).filter(|t| t.is_owner) {
            let delete = ui::button(t("Delete team"), &["destructive-action", "pill"]);
            delete.set_halign(gtk::Align::Start);
            delete.set_margin_top(12);
            let name = tm.name.clone();
            self.on(&delete, move |v, b| {
                let said = tf("{team} is deleted.", &[("team", &name)]);
                v.ask(
                    b,
                    &tf("Delete {team}?", &[("team", &name)]),
                    t("Its subscription is cancelled, and everyone in it keeps its cover for as long as they were in it, up to 30 days. Nobody's items or vaults change."),
                    t("Delete team"),
                    move |v, b| v.run_team(b, t("Deleting"), said.clone(), |c, a| c.delete_team(a)),
                );
            });
            b.append(&delete);
        }
    }

    /// An invite link nobody has used yet: until when it works and what it gives, with *Copy link* and *Take back*.
    fn link_row(self: &Rc<Self>, l: &OpenLink, page: &PeoplePage) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        row.set_title(t("Invite link"));
        let team = page.teams.as_ref().and_then(|s| s.team.as_ref()).filter(|_| l.team);
        let gives = (!l.vaults.is_empty()).then(|| l.vaults.iter().map(|v| vault_name(v)).collect::<Vec<_>>().join(", "));
        let about: Vec<String> = [Some(tf("until {date}", &[("date", &day_or(l.expires))])), team.map(|tm| tf("a seat in {team}", &[("team", &tm.name)])), gives].into_iter().flatten().collect();
        let about = cap(&about.join(" · "));
        row.set_subtitle(&esc(&about));
        row.add_prefix(&gtk::Image::from_icon_name("insert-link-symbolic"));
        if let Some(link) = l.link.clone() {
            let copy = ui::button(t("Copy link"), &["flat"]);
            copy.update_property(&[gtk::accessible::Property::Description(&about)]);
            copy.set_valign(gtk::Align::Center);
            self.on(&copy, move |v, _| v.model.copy(&link, t("Invite"), true));
            row.add_suffix(&copy);
        }
        let back = ui::button(t("Take back"), &["flat", "error"]);
        back.update_property(&[gtk::accessible::Property::Description(&about)]);
        back.set_valign(gtk::Align::Center);
        let id = l.id.clone();
        self.on(&back, move |v, b| {
            let id = id.clone();
            v.ask(b, t("Take this invite link back?"), t("Nobody can sign up with it any more."), t("Take back"), move |v, b| {
                let id = id.clone();
                v.run_team(b, t("Cancelling"), t("Took the invite link back.").into(), move |c, a| c.take_back_invite(a, id));
            });
        });
        row.add_suffix(&back);
        row
    }

    /// The team, its seats and payment: the owner's; a member's team and Leave; an invitee's Join and Decline.
    fn fill_team(self: &Rc<Self>, b: &gtk::Box, s: &TeamState) {
        if !s.invites.is_empty() {
            let list = boxed_list();
            for i in &s.invites {
                let row = adw::ActionRow::new();
                let vars: [(&str, &dyn std::fmt::Display); 2] = [("owner", &i.owner), ("team", &i.name)];
                row.set_title(&esc(&tf("{owner}’s team {team} invites you.", &vars)));
                let join = ui::button(t("Join"), &["suggested-action"]);
                join.set_valign(gtk::Align::Center);
                ui::says(&join, &tf("Join {owner}'s team {team}", &vars));
                let (heading, joined, id) = (tf("Join {owner}'s team {team}?", &vars), tf("You’re in {owner}’s team {team} now.", &vars), i.team.clone());
                self.on(&join, move |v, b| {
                    let (joined, id) = (joined.clone(), id.clone());
                    let d = v.ask(b, &heading, t("It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it."), t("Join"), move |v, b| {
                        let id = id.clone();
                        v.answer_team(b, t("Joining"), joined.clone(), id, |c, a, id| c.join_team(a, id));
                    });
                    d.set_response_appearance("yes", adw::ResponseAppearance::Suggested);
                    d.set_default_response(Some("yes"));
                });
                let decline = ui::button(t("Decline"), &["flat"]);
                decline.set_valign(gtk::Align::Center);
                ui::says(&decline, &tf("Decline {owner}'s team {team}", &vars));
                let (declined, id) = (tf("Declined {owner}’s team {team}.", &vars), i.team.clone());
                self.on(&decline, move |v, b| {
                    let id = id.clone();
                    v.answer_team(b, t("Declining"), declined.clone(), id, |c, a, id| c.decline_team(a, id));
                });
                row.add_suffix(&join);
                row.add_suffix(&decline);
                list.append(&row);
            }
            b.append(&list);
        }
        let Some(tm) = &s.team else {
            if s.invites.is_empty() {
                b.append(&label(t("Pay for your family or team: one person pays for everyone’s plan, and nobody can see anyone else’s items."), &["muted"]));
                let make = ui::pill(t("Make a team"), false);
                make.set_halign(gtk::Align::Start);
                self.on(&make, |v, b| v.new_team(b));
                b.append(&make);
            }
            return;
        };
        let links = boxed_list();
        // A former owner whose card still pays for it (a handover) manages that subscription, and leaving cancels it.
        let manage = tm.manage.clone().and_then(|u| link_row(t("Manage subscription"), "At", u));
        let date = tm.until.map(day_or).unwrap_or_default();
        if !tm.is_owner {
            let vars: [(&str, &dyn std::fmt::Display); 3] = [("owner", &tm.owner), ("team", &tm.name), ("date", &date)];
            b.append(&label(
                &match tm.until {
                    None => tf("You’re in {owner}’s team {team}, not paid for yet.", &vars),
                    Some(_) if tm.paid => tf("You’re in {owner}’s team {team}, paid until {date}.", &vars),
                    Some(_) => tf("You’re in {owner}’s team {team}, its payment ran out on {date}.", &vars),
                },
                &[],
            ));
            if let Some(row) = manage {
                links.append(&row);
                b.append(&links);
            }
            let leave = ui::button(t("Leave team"), &["destructive-action", "pill"]);
            leave.set_halign(gtk::Align::Start);
            let mut text = t("It keeps paying for your plan for as long as you were in it, up to 30 days, then your own plan applies. Your items stay yours.").to_string();
            if tm.bought {
                text = text + " " + t("Your subscription for it is cancelled, so it runs out unless its owner subscribes.");
            }
            let (heading, left) = (tf("Leave {owner}'s team {team}?", &vars), tf("You’ve left {team}.", &[("team", &tm.name)]));
            self.on(&leave, move |v, b| {
                let left = left.clone();
                v.ask(b, &heading, &text, t("Leave team"), move |v, b| v.run_team(b, t("Leaving"), left.clone(), |c, a| c.leave_team(a)));
            });
            b.append(&leave);
            return;
        }
        let mut seats = tf("{n} seats paid for", &[("n", &tm.seats)]);
        if tm.asked != tm.seats {
            seats = seats + " " + &tf("({count} asked for)", &[("count", &l10n::grouped(tm.asked as u64))]);
        }
        let vars: [(&str, &dyn std::fmt::Display); 3] = [("team", &tm.name), ("seats", &seats), ("date", &date)];
        b.append(&label(
            &match tm.until {
                None => tf("{team}: {seats}, not paid for yet.", &vars),
                Some(_) if tm.paid => tf("{team}: {seats}, paid until {date}.", &vars),
                Some(_) => tf("{team}: {seats}, its payment ran out on {date}.", &vars),
            },
            &[],
        ));
        b.append(&label(t(PRICE), &["muted"]));
        if tm.until.is_none() {
            b.append(&label(t(UNPAID), &["muted"]));
        }
        if let Some(row) = tm.checkout.clone().and_then(|u| link_row(&tf("Pay for {n} seats", &[("n", &tm.asked)]), "At", u)) {
            links.append(&row);
        }
        if let Some(row) = manage {
            links.append(&row);
        }
        let row = adw::ActionRow::new();
        row.set_title(t("Seats"));
        row.set_activatable(true);
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let (w, min, now, charges) = (Rc::downgrade(self), tm.members.len().max(1) as f64, tm.asked.max(tm.seats) as f64, tm.paid && tm.bought);
        row.connect_activated(move |r| {
            if let Some(v) = w.upgrade() {
                v.seats_form(r, min, now, charges);
            }
        });
        links.append(&row);
        b.append(&links);
    }

    // ----- One person -----

    fn open_person(self: &Rc<Self>, from: &adw::ActionRow, name: &str) {
        let Some(nav) = from.ancestor(adw::NavigationView::static_type()).and_downcast::<adw::NavigationView>() else { return };
        let body = vbox(12);
        *self.person.borrow_mut() = Some((name.into(), body.downgrade()));
        self.draw_person(false);
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&adw::HeaderBar::new());
        tv.set_content(Some(&ui::page_body(&body, 680)));
        let page = adw::NavigationPage::new(&tv, name);
        // Closed: back on their row, which a change made here drew again.
        let (w, name) = (Rc::downgrade(self), name.to_string());
        page.connect_hidden(move |_| {
            let Some(v) = w.upgrade().filter(|v| v.everyone.is_mapped()) else { return };
            let row = v.rows.borrow().iter().find(|r| r.0 == name).and_then(|r| r.1.upgrade());
            if let Some(row) = row {
                row.grab_focus();
            }
        });
        nav.push(&page);
        self.load(false);
    }

    fn draw_person(self: &Rc<Self>, changed: bool) {
        let Some((name, b)) = self.person.borrow().as_ref().and_then(|(n, b)| Some((n.clone(), b.upgrade()?))) else { return };
        let Some(page) = self.shown.borrow().clone() else { return };
        let p = page.people.iter().find(|p| p.username == name);
        if changed && p.is_none() {
            // Gone with that change (deleted, or out of the team with no vault shared): back to everyone.
            return self.close_person(&b);
        }
        self.controls.borrow_mut().clear();
        let had = refill(&b);
        self.failure(&b);
        match p {
            Some(p) => self.fill_person(&b, &page, p),
            None => b.append(&label(t("They’re not on your People page any more."), &["muted"])),
        }
        ui::refocus(&b, had);
    }

    /// Back to everyone, from the page holding `b` or one on top of it.
    fn close_person(&self, b: &gtk::Box) {
        let nav = b.ancestor(adw::NavigationView::static_type()).and_downcast::<adw::NavigationView>();
        if let (Some(nav), Some(p)) = (nav, self.everyone.ancestor(adw::NavigationPage::static_type()).and_downcast::<adw::NavigationPage>()) {
            nav.pop_to_page(&p);
        }
    }

    fn fill_person(self: &Rc<Self>, b: &gtk::Box, page: &Rc<PeoplePage>, p: &PersonRow) {
        let name = &p.username;
        let vars: [(&str, &dyn std::fmt::Display); 1] = [("name", name)];
        let top = hbox(8);
        top.append(&label(name, &["title-2"]));
        if !p.is_agent && p.verified {
            top.append(&verified_badge());
        }
        b.append(&top);
        let line = about(p, true);
        if !line.is_empty() {
            b.append(&label(&line, &["muted"]));
        }
        let button = |text: &str, classes: &[&str], says: Option<String>| {
            let x = ui::button(text, classes);
            x.set_halign(gtk::Align::Start);
            if let Some(says) = says {
                ui::says(&x, &says);
            }
            x
        };
        if !p.is_agent {
            if !p.verified {
                b.append(&label(t("Verify them first if you can, so your server can’t swap their key for its own."), &["muted"]));
                let verify = button(t("Verify"), &["pill"], Some(tf("Verify {name}", &vars)));
                let who = name.clone();
                self.on(&verify, move |v, b| v.verify(b, &who));
                b.append(&verify);
            }
            b.append(&heading(t("Vaults they can open")));
            let list = boxed_list();
            for v in &p.vaults {
                if let Some(role) = v.role {
                    list.append(&self.vault_row(name, v, role));
                }
            }
            if list.first_child().is_some() {
                b.append(&list);
            } else {
                b.append(&label(t("You share no vault with them."), &["muted"]));
            }
            if p.vaults.iter().any(|v| v.manage && v.role.is_some()) {
                b.append(&label(t("Lowering someone’s access replaces the vault key, as removing them does."), &["muted", "caption"]));
            }
            if !p.disabled && p.vaults.iter().any(|v| v.role.is_none()) {
                let share = button(t("Share a vault"), &["pill", "suggested-action"], None);
                let (page, p) = (page.clone(), p.clone());
                self.on(&share, move |v, b| add_people(v, b, &page, Some(&p)));
                b.append(&share);
            }
        }
        if let Some(tm) = page.teams.as_ref().and_then(|s| s.team.as_ref()).filter(|t| t.is_owner && (p.member.is_some() || p.group == PersonGroup::Invited)) {
            b.append(&heading(t("Team")));
            if p.member.is_some() {
                let over = button(t("Hand over the team"), &["pill"], None);
                let (who, bought) = (name.clone(), tm.bought);
                self.on(&over, move |v, b| v.hand_over(b, &who, bought));
                b.append(&over);
                let out = button(t("Remove from team"), &["destructive-action", "pill"], None);
                let who = name.clone();
                self.on(&out, move |v, b| v.remove_from_team(b, &who));
                b.append(&out);
            } else {
                let cancel = button(t("Cancel invite"), &["pill"], Some(tf("Cancel the invite for {name}", &vars)));
                let (who, said) = (name.clone(), tf("{name} isn’t invited any more.", &vars));
                self.on(&cancel, move |v, b| {
                    let who = who.clone();
                    v.run_team(b, t("Cancelling"), said.clone(), move |c, a| c.team_uninvite(a, who));
                });
                b.append(&cancel);
            }
        }
        if page.admin {
            b.append(&heading(t("Account")));
            self.fill_admin(b, p);
        }
    }

    /// A vault they're in: their role, changed where it stands by whoever manages the vault, and Remove, as on the
    /// vault's own page.
    fn vault_row(self: &Rc<Self>, name: &str, v: &PersonVault, was: Role) -> adw::ActionRow {
        let vault = vault_name(&v.name);
        let row = adw::ActionRow::new();
        row.set_title(&esc(vault));
        let ends = v.expires.map(|x| {
            let vars: [(&str, &dyn std::fmt::Display); 1] = [("date", &day_text(x))];
            if x > glib::real_time() as u64 / 1_000_000 { tf("until {date}", &vars) } else { tf("expired {date}", &vars) }
        });
        let sub: Vec<String> = [(!v.manage).then(|| role_name(Some(was)).to_string()), ends].into_iter().flatten().collect();
        row.set_subtitle(&esc(&sub.join(" · ")));
        row.add_prefix(&gtk::Image::from_icon_name("system-users-symbolic"));
        if !v.manage {
            return row;
        }
        let key = |what: &str| format!("{what}/{}/{}/{name}", self.account, v.id);
        let (raise, revoke) = (key("raise"), key("revoke"));
        let pick = gtk::DropDown::from_strings(&ROLES.map(|r| role_name(Some(r))));
        pick.set_valign(gtk::Align::Center);
        let rank = |r: Role| ROLES.iter().position(|x| *x == r).unwrap_or(0);
        let old = rank(was);
        pick.set_selected(old as u32);
        pick.update_property(&[gtk::accessible::Property::Description(&tf("Access to {vault}", &[("vault", &vault)]))]);
        let (w, id, who, until, title, lower) = (Rc::downgrade(self), v.id.clone(), name.to_string(), v.expires, v.name.clone(), revoke.clone());
        pick.connect_selected_notify(move |p| {
            let new = p.selected() as usize;
            let (Some(v), Some(role)) = (w.upgrade(), ROLES.get(new).copied()) else { return };
            if new == old {
                return;
            }
            // When it ends stays as it was, but an owner's access never does.
            let until = until.filter(|_| role != Role::Owner);
            let (a, id, who2) = (v.account.clone(), id.clone(), who.clone());
            v.run(if new < old { &lower } else { &raise }, None, now_can(&who, role, &title), move |c| c.share_vault(a, id, who2, role, until));
        });
        // An icon: with the role beside it, a word here would leave the vault's name no room in a narrow window.
        let yes = tf("Remove from {vault}", &[("vault", &vault)]);
        let rm = ui::icon_button("list-remove-symbolic", &yes);
        rm.add_css_class("error");
        let (id, who) = (v.id.clone(), name.to_string());
        self.on(&rm, move |v, b| {
            let (id, who, revoke) = (id.clone(), who.clone(), revoke.clone());
            v.ask(
                b,
                &tf("Remove {name}?", &[("name", &who)]),
                t("The vault gets a new key, so they can't open anything added from now on. Anything they already saw may still be on their devices."),
                &yes,
                move |v, b| {
                    let (a, id, who2) = (v.account.clone(), id.clone(), who.clone());
                    v.run(&revoke, Some((b, "")), tf("Removed {name}", &[("name", &who)]), move |c| c.revoke(a, id, who2));
                },
            );
        });
        self.controls.borrow_mut().extend([pick.clone().upcast(), rm.clone().upcast()]);
        row.add_suffix(&pick);
        row.add_suffix(&rm);
        row
    }

    /// The server admin's *Disable* (confirmed first), then *Enable* or *Delete* (which asks for the admin's password).
    fn fill_admin(self: &Rc<Self>, b: &gtk::Box, p: &PersonRow) {
        let agent = p.is_agent;
        let button = |text: &str, says: String, classes: &[&str]| {
            let x = ui::button(text, classes);
            x.set_halign(gtk::Align::Start);
            ui::says(&x, &says);
            b.append(&x);
            x
        };
        let name = p.username.clone();
        let vars: [(&str, &dyn std::fmt::Display); 1] = [("name", &p.username)];
        if !p.disabled {
            let off = button(t("Disable"), tf("Disable {name}", &vars), &["destructive-action", "pill"]);
            self.on(&off, move |v, b| {
                let body = if agent {
                    t("The agent can’t sign in any more. You can enable it again here, or delete it.").to_string()
                } else {
                    format!(
                        "{}\n\n{}",
                        t("They can’t sign in or sync any more, on any device. You can enable them again here, or delete the account."),
                        t("This also ends a team they own and their Stripe subscription, and turns off their agents. Enabling them again doesn’t bring those back.")
                    )
                };
                let name = name.clone();
                v.ask(b, &tf("Disable {name}?", &[("name", &name)]), &body, t("Disable"), move |v, b| {
                    let who = name.clone();
                    v.run_team(b, t("Disabling"), tf("Disabled {name}.", &[("name", &name)]), move |c, a| c.disable_user(a, who));
                });
            });
            return;
        }
        let on = button(t("Enable"), tf("Enable {name}", &vars), &["pill"]);
        let who = name.clone();
        self.on(&on, move |v, b| {
            let who2 = who.clone();
            v.run_team(b, t("Enabling"), tf("{name} can sign in again.", &[("name", &who)]), move |c, a| c.enable_user(a, who2));
        });
        let gone = button(t("Delete"), tf("Delete {name}", &vars), &["destructive-action", "pill"]);
        self.on(&gone, move |v, b| {
            let Some(me) = v.model.account(&v.account) else { return };
            let (w, m, id, n) = (Rc::downgrade(v), v.model.clone(), v.account.clone(), name.clone());
            let run: PasswordRun = Rc::new(move |password| {
                let (w, m, id, n) = (w.clone(), m.clone(), id.clone(), n.clone());
                Box::pin(async move {
                    let sk = m.keys.secret_key(&id).ok_or(t("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit."))?.to_string();
                    let (e, n2) = (m.epoch(), n.clone());
                    match m.call(move |c| c.delete_user(id, n2, sk, password.to_string())).await {
                        Ok(()) => {
                            m.toast(&tf("Deleted {name}", &[("name", &n)]));
                            if let Some(v) = w.upgrade() {
                                v.load(true);
                            }
                            Ok(())
                        }
                        Err(x) if m.epoch() == e => Err(error_text(&x)),
                        Err(_) => Ok(()),
                    }
                })
            });
            let vars: [(&str, &dyn std::fmt::Display); 1] = [("name", &name)];
            let text = if agent {
                tf("This deletes the agent {name} for good, so its key never works again. Nobody can undo this.", &vars)
            } else {
                tf("This deletes {name}’s account for good, with its agents, inbox and share links, and every vault nobody else uses. Vaults they share stay with the other members. Nobody can undo this or recover the data.", &vars)
            };
            let text = format!("{text}\n\n{}", tf("Enter your own password, the one for {name}, to confirm.", &[("name", &me.username)]));
            password_dialog(b, &tf("Delete {name}?", &vars), &text, None, t("Delete"), t("Deleting"), true, run);
        });
    }

    /// Verify opens on top of their page, and goes back to it once they're verified.
    fn verify(self: &Rc<Self>, b: &gtk::Button, name: &str) {
        let Some(nav) = b.ancestor(adw::NavigationView::static_type()).and_downcast::<adw::NavigationView>() else { return };
        let (w, back, navw) = (Rc::downgrade(self), nav.visible_page().map(|p| p.downgrade()), nav.downgrade());
        nav.push(&verify_page(&self.model, &self.account, name, move |m| {
            if let (Some(nav), Some(p)) = (navw.upgrade(), back.as_ref().and_then(|p| p.upgrade())) {
                nav.pop_to_page(&p);
            }
            m.reload();
            if let Some(v) = w.upgrade() {
                v.load(true);
            }
        }));
    }

    // ----- The team's forms -----

    /// A dialog with `body`, then an error line and `go`: `work`, made from the fields when it's clicked, runs off the
    /// main thread; done, the dialog closes with its words as a toast, or the error shows here. The page is read again
    /// either way, and then `after` runs.
    #[allow(clippy::too_many_arguments)]
    fn form(self: &Rc<Self>, title: &str, body: &gtk::Box, go: &str, doing: &str, destructive: bool, work: impl Fn() -> Work + 'static, after: impl Fn() + 'static) -> adw::Dialog {
        let error = ui::note("error");
        body.append(&error);
        let b = ui::button(go, &["pill", if destructive { "destructive-action" } else { "suggested-action" }]);
        body.append(&b);
        let d = ui::dialog(title, 460, body);
        d.set_default_widget(Some(&b));
        let (w, dw, doing, after) = (Rc::downgrade(self), d.downgrade(), doing.to_string(), Rc::new(after));
        b.connect_clicked(move |b| {
            let (Some(v), Some(d)) = (w.upgrade(), dw.upgrade()) else { return };
            let (dw, after) = (d.downgrade(), after.clone());
            v.submit(b, &d, &error, &doing, work(), move |v, r| {
                after();
                if let (Some(said), Some(d)) = (r, dw.upgrade()) {
                    d.close();
                    if !said.is_empty() {
                        v.model.toast(&said);
                    }
                }
            });
        });
        d
    }

    /// Run a dialog's `work` from its button `b`, not closed meanwhile; then the page is read again, and `then` gets what
    /// it gave, or None with why not in `error`.
    fn submit<T: Send + 'static>(self: &Rc<Self>, b: &gtk::Button, d: &adw::Dialog, error: &gtk::Label, doing: &str, work: impl FnOnce(&PlaintextApp) -> Result<T, String> + Send + 'static, then: impl FnOnce(&Rc<View>, Option<T>) + 'static) {
        ui::set_note(error, None);
        ui::busy(b, doing);
        d.set_can_close(false);
        let (v, bw, dw, ew) = (self.clone(), b.downgrade(), d.downgrade(), error.downgrade());
        let e = v.model.epoch();
        glib::spawn_future_local(async move {
            let r = v.model.call(work).await;
            if v.model.epoch() != e {
                return;
            }
            if let Some(d) = dw.upgrade() {
                d.set_can_close(true);
            }
            if let Some(b) = bw.upgrade() {
                ui::unbusy(&b);
            }
            v.model.reload();
            v.load(true);
            let r = r.map_err(|x| {
                if let Some(error) = ew.upgrade() {
                    ui::set_note(&error, Some(&x));
                }
            });
            then(&v, r.ok());
        });
    }

    /// Make a team: its name and how many people it pays for, the owner included.
    fn new_team(self: &Rc<Self>, parent: &gtk::Button) {
        let body = vbox(12);
        body.append(&label(t("For your family or team. You pay for everyone’s plan, and nobody can see anyone else’s items."), &["muted"]));
        let list = boxed_list();
        let name = adw::EntryRow::new();
        name.set_title(t("Name"));
        name.set_activates_default(true);
        list.append(&name);
        let seats = adw::SpinRow::with_range(1.0, 100_000.0, 1.0);
        seats.set_title(t("People"));
        seats.set_value(2.0);
        list.append(&seats);
        body.append(&list);
        body.append(&label(t(PRICE), &["muted", "caption"]));
        let (a, n, s) = (self.account.clone(), name.downgrade(), seats.downgrade());
        let d = self.form(t("Make a team"), &body, t("Make team"), t("Making the team"), false, move || {
            let name = n.upgrade().map(|n| n.text().trim().to_string()).unwrap_or_default();
            let seats = s.upgrade().map_or(2, |s| {
                s.update();
                s.value() as u32
            });
            let a = a.clone();
            Box::new(move |c| c.create_team(a, name, seats).map(|_| String::new()).map_err(|e| error_text(&e)))
        }, || {});
        ui::focus_when_shown(&body, &name);
        d.present(Some(parent));
    }

    /// Remove someone from the team, and from the vaults you own that list them (with a new key), if you like.
    fn remove_from_team(self: &Rc<Self>, parent: &gtk::Button, username: &str) {
        // The button may be redrawn before the vaults come back: the dialog goes on the window then.
        let (p, root) = (parent.upcast_ref::<gtk::Widget>().downgrade(), parent.root().map(|w| w.upcast::<gtk::Widget>().downgrade()));
        let (v, a, u) = (self.clone(), self.account.clone(), username.to_string());
        let e = v.model.epoch();
        // A second click while the vaults load would open a second dialog.
        ui::busy(parent, t("Remove from team"));
        glib::spawn_future_local(async move {
            let m = v.model.clone();
            let (a2, u2) = (a.clone(), u.clone());
            let ids = m.call(move |c| c.team_vaults(a2, u2)).await;
            if let Some(b) = p.upgrade().and_downcast::<gtk::Button>() {
                ui::unbusy(&b);
            }
            if m.epoch() != e {
                return;
            }
            let ids = match ids {
                Ok(ids) => ids,
                Err(x) => return m.show(&x),
            };
            let Some(p) = p.upgrade().filter(|p| p.root().is_some()).or_else(|| root.and_then(|w| w.upgrade())) else { return };
            let vaults: Vec<(String, String)> = ids
                .into_iter()
                .map(|id| {
                    let name = m.vault(&a, &id).map_or_else(|| vault_name("").to_string(), |v| vault_name(&v.name).to_string());
                    (id, name)
                })
                .collect();
            let state = Arc::new(Mutex::new(Removal { removed: false, vaults }));
            let body = vbox(12);
            body.append(&label(t(LEAVING), &[]));
            let names = state.lock().map(|s| s.names()).unwrap_or_default();
            let also = gtk::CheckButton::with_label(&also_text(&names));
            also.set_active(true);
            also.set_visible(!names.is_empty());
            if let Some(l) = also.child().and_downcast::<gtk::Label>() {
                l.set_wrap(true);
            }
            body.append(&also);
            let (aw, st) = (also.downgrade(), state.clone());
            // A failed try may have done some of them.
            let after = move || {
                if let (Some(also), Ok(s)) = (aw.upgrade(), st.lock()) {
                    also.set_label(Some(&also_text(&s.names())));
                }
            };
            let aw = also.downgrade();
            let d = v.form(&tf("Remove {name}?", &[("name", &u)]), &body, t("Remove"), t("Removing"), true, move || {
                let (st, a, u, on) = (state.clone(), a.clone(), u.clone(), aw.upgrade().is_some_and(|c| c.is_active()));
                Box::new(move |c| {
                    let mut s = st.lock().map_err(|_| t("Something went wrong. Try again.").to_string())?;
                    let (a2, u2) = (a.clone(), u.clone());
                    s.run(&u, on, move || c.remove_team_member(a2, u2).map_err(|e| e.to_string()), |id| c.revoke(a.clone(), id.to_string(), u.clone()).map_err(|e| error_text(&e)))
                })
            }, after);
            d.present(Some(&p));
        });
    }

    /// How many people the team pays for. Once it pays, Stripe charges or credits the difference at once.
    fn seats_form(self: &Rc<Self>, parent: &adw::ActionRow, min: f64, now: f64, charges: bool) {
        let body = vbox(12);
        let list = boxed_list();
        let seats = adw::SpinRow::with_range(min, 100_000.0, 1.0);
        seats.set_title(t("People"));
        seats.set_value(now);
        list.append(&seats);
        body.append(&list);
        body.append(&label(
            if charges { t("Your card is charged or credited the difference right away. Remove someone first to go below the people in it.") } else { t("What paying for the team buys. Remove someone first to go below the people in it.") },
            &["muted", "caption"],
        ));
        let (a, s) = (self.account.clone(), seats.downgrade());
        let d = self.form(t("Seats"), &body, t("Save"), t("Saving"), false, move || {
            let n = s.upgrade().map_or(now as u32, |s| {
                s.update();
                s.value() as u32
            });
            let a = a.clone();
            Box::new(move |c| c.set_team_seats(a, n).map(|_| String::new()).map_err(|e| error_text(&e)))
        }, || {});
        ui::focus_when_shown(&body, &seats);
        d.present(Some(parent));
    }

    /// Hand the team to `name`, a member.
    fn hand_over(self: &Rc<Self>, parent: &gtk::Button, name: &str, bought: bool) {
        let body = vbox(12);
        let mut note = t("They manage it from then on.").to_string();
        if bought {
            note = note + " " + t("Its subscription keeps billing your card until they subscribe themselves, and it’s cancelled then.");
        }
        body.append(&label(&note, &[]));
        let (a, u) = (self.account.clone(), name.to_string());
        self.form(&tf("Hand over the team to {name}?", &[("name", &name)]), &body, t("Hand over"), t("Handing over"), false, move || {
            let (a, u) = (a.clone(), u.clone());
            Box::new(move |c| c.set_team_owner(a, u.clone()).map(|_| tf("{name} owns the team now.", &[("name", &u)])).map_err(|e| error_text(&e)))
        }, || {})
        .present(Some(parent));
    }
}

/// *Add people*, or with a `person` *Share a vault* from their page.
struct Add {
    view: Rc<View>,
    person: Option<String>,
    /// The seats the team would have with one more, when a seat has to be bought for them.
    buy: Option<u32>,
    link: gtk::ToggleButton,
    /// The username, and who that is.
    find: gtk::Box,
    username: adw::EntryRow,
    found: Rc<RefCell<Option<String>>>,
    link_note: gtk::Label,
    seat: adw::SwitchRow,
    joins: gtk::Label,
    /// The vaults to share, by id, each with what they get: *No access* first, then `ROLES`.
    vaults: Vec<(String, adw::ComboRow)>,
    later: gtk::Label,
    price: gtk::Label,
    error: gtk::Label,
    go: gtk::Button,
}

/// *Add people*: by username or with an invite link, the vaults to share with them at once, and a seat in your team,
/// buying one when none is free. With `person` (someone's page), only vaults for them.
fn add_people(view: &Rc<View>, parent: &gtk::Button, page: &PeoplePage, person: Option<&PersonRow>) {
    let m = &view.model;
    let team: Option<&TeamInfo> = page.teams.as_ref().and_then(|s| s.team.as_ref()).filter(|t| t.is_owner && person.is_none());
    let vaults: Vec<(String, String)> = match person {
        Some(p) => p.vaults.iter().filter(|v| v.role.is_none()).map(|v| (v.id.clone(), v.name.clone())).collect(),
        None => m.shareable(&view.account).into_iter().map(|v| (v.id, v.name)).collect(),
    };
    let choices = [t("No access")].into_iter().chain(ROLES.map(|r| role_name(Some(r)))).collect::<Vec<_>>();
    let muted = |s: &str| label(s, &["muted"]);
    let add = Rc::new(Add {
        view: view.clone(),
        person: person.map(|p| p.username.clone()),
        buy: (page.seat == Seat::Buy).then_some(page.next_seats),
        link: gtk::ToggleButton::with_label(t("With a link")),
        find: vbox(12),
        username: adw::EntryRow::new(),
        found: Rc::default(),
        link_note: muted(t("For someone new to Plaintext: they sign up with it, and the two of you are verified to each other. It works once, for 7 days.")),
        seat: adw::SwitchRow::new(),
        joins: label(t("They join from People in their own Plaintext."), &["muted", "caption"]),
        vaults: vaults
            .into_iter()
            .map(|(id, name)| {
                let name = vault_name(&name);
                let c = combo("", &choices);
                c.set_use_markup(false);
                c.set_title(name);
                c.upcast_ref::<gtk::Widget>().update_property(&[gtk::accessible::Property::Description(&tf("Access to {vault}", &[("vault", &name)]))]);
                (id, c)
            })
            .collect(),
        later: muted(t("They get the vaults the next time you open Plaintext after they sign up. Until then, whoever has the link can use it, so send it only to them.")),
        price: label(t("One more seat costs $0.99 a month or $3.49 a year on Plaintext Cloud. Your card is charged for it right away."), &[]),
        error: ui::note("error"),
        go: ui::pill(t("Share"), true),
    });
    let body = vbox(12);
    if person.is_none() && page.link {
        let modes = hbox(0);
        modes.add_css_class("linked");
        modes.set_homogeneous(true);
        modes.update_property(&[gtk::accessible::Property::Label(t("How to add them"))]);
        let by_name = gtk::ToggleButton::with_label(t("By username"));
        add.link.set_group(Some(&by_name));
        by_name.set_active(true);
        modes.append(&by_name);
        modes.append(&add.link);
        body.append(&modes);
        let w = Rc::downgrade(&add);
        add.link.connect_toggled(move |_| {
            if let Some(a) = w.upgrade() {
                ui::set_note(&a.error, None);
                a.draw();
            }
        });
    }
    if person.is_none() {
        let (list, who) = (boxed_list(), hbox(6));
        add.username.set_title(t("Their username"));
        list.append(&add.username);
        add.find.append(&list);
        add.find.append(&who);
        who.set_visible(false);
        body.append(&add.find);
        let (w, whow) = (Rc::downgrade(&add), who.downgrade());
        let shown: Rc<dyn Fn(bool)> = Rc::new(move |found| {
            if let (Some(a), Some(who)) = (w.upgrade(), whow.upgrade()) {
                who.set_visible(found);
                a.draw();
            }
        });
        finder(m, &view.account, &add.username, &who, &add.error, &add.found, shown);
        // Once someone is found, Enter goes on (before that, it finds), but never buys a seat.
        let w = Rc::downgrade(&add);
        add.username.connect_entry_activated(move |_| {
            if let Some(a) = w.upgrade().filter(|a| a.found.borrow().is_some() && a.go.is_sensitive() && !a.buys()) {
                a.go.emit_clicked();
            }
        });
    }
    body.append(&add.link_note);
    if let Some(tm) = team {
        if page.seat == Seat::Unpaid {
            body.append(&muted(t(UNPAID)));
        } else {
            let list = boxed_list();
            add.seat.set_use_markup(false);
            add.seat.set_title(&tf("Give them a seat in {team}", &[("team", &tm.name)]));
            let free = page.seat != Seat::Full;
            add.seat.set_active(free);
            add.seat.set_sensitive(free);
            let w = Rc::downgrade(&add);
            add.seat.connect_active_notify(move |_| {
                if let Some(a) = w.upgrade() {
                    a.draw();
                }
            });
            list.append(&add.seat);
            body.append(&list);
            if !free {
                body.append(&muted(&tf("No seat is free in {team}. Remove someone, cancel an invite or add seats first.", &[("team", &tm.name)])));
            }
        }
    }
    body.append(&add.joins);
    if !add.vaults.is_empty() {
        body.append(&heading(t("Vaults to share")));
        let list = boxed_list();
        for (_, c) in &add.vaults {
            let w = Rc::downgrade(&add);
            c.connect_selected_notify(move |_| {
                if let Some(a) = w.upgrade() {
                    a.draw();
                }
            });
            list.append(c);
        }
        body.append(&list);
    }
    for w in [&add.later, &add.price, &add.error] {
        body.append(w);
    }
    body.append(&add.go);
    add.draw();
    let title = person.map_or_else(|| t("Add people").to_string(), |p| tf("Share with {name}", &[("name", &p.username)]));
    let d = ui::dialog(&title, 460, &body);
    // Room for what shows later, and the link's code: a dialog doesn't grow once it's up.
    d.set_content_height(if person.is_some() { -1 } else { 640 });
    let (w, dw, bw) = (Rc::downgrade(&add), d.downgrade(), body.downgrade());
    add.go.connect_clicked(move |_| {
        if let (Some(a), Some(d), Some(b)) = (w.upgrade(), dw.upgrade(), bw.upgrade()) {
            a.submit(&d, &b);
        }
    });
    if person.is_none() {
        ui::focus_when_shown(&body, &add.username);
    }
    // Held by the dialog: its widgets reach it weakly.
    let keep = RefCell::new(Some(add));
    d.connect_closed(move |_| drop(keep.take()));
    d.present(Some(parent));
}

impl Add {
    /// Whether adding them takes a seat (the switch is on only where one can be given), and whether it buys it.
    fn seated(&self) -> bool {
        self.seat.is_active()
    }
    fn buys(&self) -> bool {
        self.seated() && self.buy.is_some()
    }

    fn picks(&self) -> Vec<VaultPick> {
        self.vaults.iter().filter_map(|(id, c)| Some(VaultPick { vault: id.clone(), role: *ROLES.get((c.selected() as usize).checked_sub(1)?)? })).collect()
    }

    fn draw(&self) {
        // It's on its way: drawn again once it's done.
        if self.go.has_css_class("busy") {
            return;
        }
        let (link, seated, picked) = (self.link.is_active(), self.seated(), !self.picks().is_empty());
        self.find.set_visible(!link);
        self.link_note.set_visible(link);
        self.joins.set_visible(seated);
        self.later.set_visible(link && picked);
        self.price.set_visible(self.buys());
        self.go.set_label(if self.buys() {
            t("Add a seat and invite")
        } else if link {
            t("Make an invite link")
        } else if seated {
            t("Invite")
        } else {
            t("Share")
        });
        self.go.set_sensitive(link || ((self.person.is_some() || self.found.borrow().is_some()) && (seated || picked)));
    }

    fn submit(self: &Rc<Self>, d: &adw::Dialog, body: &gtk::Box) {
        let (link, seated, seats, picks) = (self.link.is_active(), self.seated(), self.buy.filter(|_| self.buys()), self.picks());
        let name = if link { String::new() } else { self.person.clone().or_else(|| self.found.borrow().clone()).unwrap_or_default() };
        let (acct, who) = (self.view.account.clone(), name.clone());
        let work = move |c: &PlaintextApp| {
            if link { c.add_by_link(acct, seated, seats, picks).map(Some) } else { c.add_person(acct, who, seated, seats, picks).map(|()| None) }.map_err(|e| error_text(&e))
        };
        let doing = if link { t("Making a link") } else if seated { t("Inviting") } else { t("Sharing") };
        let (w, dw, bw) = (Rc::downgrade(self), d.downgrade(), body.downgrade());
        self.view.submit(&self.go, d, &self.error, doing, work, move |v, done| match done {
            Some(Some(link)) => {
                if let (Some(d), Some(b)) = (dw.upgrade(), bw.upgrade()) {
                    show_link(&v.model, &d, &b, &link);
                }
            }
            Some(None) => {
                if let Some(d) = dw.upgrade() {
                    d.close();
                }
                let vars: [(&str, &dyn std::fmt::Display); 1] = [("name", &name)];
                v.model.toast(&if seated { tf("Invited {name}.", &vars) } else { tf("Shared with {name}.", &vars) });
            }
            // What did work shows behind it, a seat bought too: the next try doesn't buy another.
            None => {
                if let Some(a) = w.upgrade() {
                    a.draw();
                }
            }
        });
    }
}

/// An invite link (it works once), as a QR code and text to copy, in the dialog it was made in.
fn show_link(m: &Rc<Model>, d: &adw::Dialog, body: &gtk::Box, link: &str) {
    ui::clear(body);
    body.append(&ui::qr(link, 220, t("Invite code")));
    let text = label(link, &["code", "monospace"]);
    text.set_selectable(true);
    // No hyphens where it wraps: they'd read as part of it.
    let plain = gtk::pango::AttrList::new();
    plain.insert(gtk::pango::AttrInt::new_insert_hyphens(false));
    text.set_attributes(Some(&plain));
    body.append(&text);
    body.append(&label(t("Send it to them yourself. They scan the code with Plaintext as they create their account, or paste it there."), &["muted"]));
    let copy = ui::pill(t("Copy invite"), true);
    let (m, l) = (m.clone(), link.to_string());
    copy.connect_clicked(move |_| m.copy(&l, t("Invite"), true));
    body.append(&copy);
    let done = ui::pill(t("Done"), false);
    let dw = d.downgrade();
    done.connect_clicked(move |_| {
        if let Some(d) = dw.upgrade() {
            d.close();
        }
    });
    body.append(&done);
    // Once GTK has moved the focus off the button that's gone, to the text, and selected all of it.
    glib::idle_add_local_once(move || {
        copy.grab_focus();
        text.select_region(0, 0);
    });
}

/// What's left of removing someone, kept across tries: the team doesn't remove them twice, nor a vault once done.
struct Removal {
    removed: bool,
    /// The vaults (id, name) still to take them out of.
    vaults: Vec<(String, String)>,
}

impl Removal {
    fn names(&self) -> String {
        self.vaults.iter().map(|v| v.1.as_str()).collect::<Vec<_>>().join(", ")
    }

    /// Out of the team (unless already), then out of each vault (with a new key), when `also`: what to say, or why not.
    /// `remove`'s error is the core's English (it's compared here); `revoke`'s is shown as it is.
    fn run(&mut self, user: &str, also: bool, remove: impl FnOnce() -> Result<(), String>, mut revoke: impl FnMut(&str) -> Result<(), String>) -> Result<String, String> {
        if !self.removed {
            // Out already (they left, or another device removed them): the vaults are what's left.
            match remove() {
                Err(e) if !e.contains("aren't in the team") && !e.contains("aren’t in the team") => return Err(l10n::lookup(&e)),
                _ => self.removed = true,
            }
        }
        if !also || self.vaults.is_empty() {
            return Ok(tf("{name} is out of your team.", &[("name", &user)]));
        }
        while let Some((id, _)) = self.vaults.first() {
            if let Err(e) = revoke(id) {
                return Err(tf("{name} is out of your team, but still in {vaults}: {error}", &[("name", &user), ("vaults", &self.names()), ("error", &e)]));
            }
            self.vaults.remove(0);
        }
        Ok(tf("{name} is out of your team and its vaults.", &[("name", &user)]))
    }
}

fn also_text(names: &str) -> String {
    tf("Also remove them from {vaults} (each gets a new key)", &[("vaults", &names)])
}

#[cfg(test)]
mod tests {
    use super::{Removal, about};
    use plaintext_ffi::{PersonGroup, PersonRow, PersonVault, Role, TeamMemberInfo};
    use std::cell::RefCell;

    fn vaults() -> Vec<(String, String)> {
        vec![("v1".into(), "Family".into()), ("v2".into(), "Work".into())]
    }

    #[test]
    fn removal_survives_a_failed_try() {
        let mut r = Removal { removed: false, vaults: vaults() };
        let tried = RefCell::new(vec![]);
        // Out of the team, then the second vault fails: the first is done and not tried again.
        let e = r.run("bob", true, || Ok(()), |id| {
            tried.borrow_mut().push(id.to_string());
            if id == "v2" { Err("offline".into()) } else { Ok(()) }
        });
        assert_eq!(e, Err("bob is out of your team, but still in Work: offline".into()));
        assert!(r.removed);
        // The retry doesn't remove them from the team again, and goes on with what's left.
        let ok = r.run("bob", true, || panic!("removed twice"), |id| {
            tried.borrow_mut().push(id.to_string());
            Ok(())
        });
        assert_eq!(ok, Ok("bob is out of your team and its vaults.".into()));
        assert_eq!(*tried.borrow(), ["v1", "v2", "v2"]);
    }

    #[test]
    fn removal_counts_already_out_and_other_errors() {
        // Left already, in either apostrophe: the vaults are what's left.
        for msg in ["they aren't in the team", "they aren’t in the team"] {
            let mut r = Removal { removed: false, vaults: vaults() };
            assert_eq!(r.run("bob", false, || Err(msg.into()), |_| panic!("not asked")), Ok("bob is out of your team.".into()));
            assert!(r.removed);
        }
        let mut r = Removal { removed: false, vaults: vaults() };
        assert_eq!(r.run("bob", true, || Err("offline".into()), |_| panic!("vaults before the team")), Err("offline".into()));
        assert!(!r.removed);
        assert_eq!(r.vaults.len(), 2);
    }

    #[test]
    fn a_line_about_someone() {
        let vault = |role| PersonVault { id: "v".into(), name: "Family".into(), role, expires: None, manage: true };
        let mut p = PersonRow { username: "bob".into(), group: PersonGroup::Invited, verified: true, is_agent: false, owner: None, admin: true, disabled: false, member: None, vaults: vec![vault(Some(Role::Reader)), vault(None)] };
        // The list's headings say who is invited; only the vaults they're in count.
        assert_eq!(about(&p, false), "Admin · 1 vault");
        assert_eq!(about(&p, true), "Admin · Invited");
        p = PersonRow { group: PersonGroup::Team, admin: false, vaults: vec![], ..p };
        p.member = Some(TeamMemberInfo { username: "bob".into(), joined: 0, last_active: None, covered: false, verified: true, is_me: false });
        assert_eq!(about(&p, false), "Never signed in · No seat");
        let agent = PersonRow { is_agent: true, owner: Some("bob".into()), group: PersonGroup::Disabled, disabled: true, member: None, ..p };
        assert_eq!((about(&agent, false), about(&agent, true)), ("Agent of bob".into(), "Agent of bob · disabled".into()));
    }
}

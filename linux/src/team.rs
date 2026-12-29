//! Account → Team (UI.md "Team"): the owner's members, seats, invites and payment; a member's team and Leave; an
//! invitee's Join and Decline. Hidden where the server has no teams. Paying always shows: Linux has no app store
//! between us and paying.

use crate::l10n::{self, t, tf};
use crate::model::{Model, error_text};
use crate::settings::{day, link_row, name_dialog};
use crate::sharing::{combo, share_vault, vault_name, verified_badge, verify_body};
use crate::store::Known;
use crate::ui::{self, boxed_list, label, vbox};
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::{PlaintextApp, PlaintextError, TeamState};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

const LEAVING: &str = /* i18n */ "They keep the team’s cover for as long as they were in it, up to 30 days, then their own plan applies. Their items stay theirs.";

type Redraw = Rc<dyn Fn()>;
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

/// The account page's Team: hidden until the server says it has teams, then drawn again after each change here.
pub fn group(model: &Rc<Model>, k: &Known, again: &Rc<dyn Fn()>) -> adw::PreferencesGroup {
    let g = crate::settings::group(t("Team"));
    g.set_visible(false);
    let body = vbox(12);
    g.add(&body);
    let fill: Rc<RefCell<Option<Redraw>>> = Rc::default();
    let f2 = Rc::downgrade(&fill);
    // The latest read: an older one finishing after it doesn't overwrite what it read.
    let reads = Rc::new(Cell::new(0u32));
    let (m, id, gw, bw, again) = (model.clone(), k.id.clone(), g.downgrade(), body.downgrade(), again.clone());
    *fill.borrow_mut() = Some(Rc::new(move || {
        let Some(f) = f2.upgrade() else { return };
        let fw = Rc::downgrade(&f);
        let redraw: Redraw = Rc::new(move || {
            if let Some(g) = fw.upgrade().and_then(|f| f.borrow().clone()) {
                g();
            }
        });
        let read = reads.get() + 1;
        reads.set(read);
        let (m, id, gw, bw, again, reads) = (m.clone(), id.clone(), gw.clone(), bw.clone(), again.clone(), reads.clone());
        let e = m.epoch();
        glib::spawn_future_local(async move {
            let i2 = id.clone();
            let r = m.call(move |c| c.team(i2)).await;
            let (Some(g), Some(b)) = (gw.upgrade(), bw.upgrade()) else { return };
            if m.epoch() != e || reads.get() != read {
                return;
            }
            // A one-click change (Decline, Cancel invite, Leave, Delete) greyed out its button and dropped the focus: it
            // comes back here. Not on the first fill, before the group shows.
            let had = ui::begin_refill(&b) || (g.is_visible() && b.root().is_some_and(|r| r.focus().is_none()));
            match r {
                // The server has no teams.
                Ok(None) => return g.set_visible(false),
                Ok(Some(v)) => draw(&b, &m, &id, v, &redraw, &again),
                Err(x) => {
                    let list = boxed_list();
                    let row = adw::ActionRow::new();
                    row.set_title(&esc(&error_text(&x)));
                    let retry = ui::button(t("Try again"), &["flat"]);
                    retry.set_valign(gtk::Align::Center);
                    retry.connect_clicked(move |_| redraw());
                    row.add_suffix(&retry);
                    list.append(&row);
                    b.append(&list);
                }
            }
            g.set_visible(true);
            ui::refocus(&b, had);
        });
    }));
    let f = fill.borrow().clone();
    if let Some(f) = f {
        f();
    }
    // Kept with the group: what's in it holds it only weakly.
    let keep = RefCell::new(Some(fill));
    body.connect_destroy(move |_| drop(keep.take()));
    g
}

fn draw(b: &gtk::Box, m: &Rc<Model>, account: &str, v: TeamState, redraw: &Redraw, again: &Rc<dyn Fn()>) {
    if !v.invites.is_empty() {
        let list = boxed_list();
        for i in v.invites {
            let row = adw::ActionRow::new();
            let vars: [(&str, &dyn std::fmt::Display); 2] = [("owner", &i.owner), ("team", &i.name)];
            row.set_title(&esc(&tf("{owner}’s team {team} invites you.", &vars)));
            let join = ui::button(t("Join"), &["suggested-action"]);
            join.set_valign(gtk::Align::Center);
            join.update_property(&[gtk::accessible::Property::Label(&tf("Join {owner}'s team {team}", &vars))]);
            let (heading, joined) = (tf("Join {owner}'s team {team}?", &vars), tf("You’re in {owner}’s team {team} now.", &vars));
            let (m2, a, id, again) = (m.clone(), account.to_string(), i.team.clone(), again.clone());
            join.connect_clicked(move |b| {
                let (m, a, id, joined, again, bw) = (m2.clone(), a.clone(), id.clone(), joined.clone(), again.clone(), b.downgrade());
                let d = ui::confirm(b, &heading, t("It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it."), t("Join"), move || {
                    let Some(b) = bw.upgrade() else { return };
                    let (a, id, again) = (a.clone(), id.clone(), again.clone());
                    // Joining syncs, so the plan above shows the team's.
                    run(&b, t("Joining"), &m, joined.clone(), move |c| c.join_team(a, id), again);
                });
                d.set_response_appearance("yes", adw::ResponseAppearance::Suggested);
                d.set_default_response(Some("yes"));
            });
            let decline = ui::button(t("Decline"), &["flat"]);
            decline.set_valign(gtk::Align::Center);
            decline.update_property(&[gtk::accessible::Property::Label(&tf("Decline {owner}'s team {team}", &vars))]);
            let declined = tf("Declined {owner}’s team {team}.", &vars);
            let (m2, a, id, r) = (m.clone(), account.to_string(), i.team, redraw.clone());
            decline.connect_clicked(move |b| {
                let (a, id) = (a.clone(), id.clone());
                run(b, t("Declining"), &m2, declined.clone(), move |c| c.decline_team(a, id), r.clone());
            });
            row.add_suffix(&join);
            row.add_suffix(&decline);
            list.append(&row);
        }
        b.append(&list);
    }
    let Some(tm) = v.team else {
        if b.first_child().is_none() {
            b.append(&label(t("Pay for your family or team: one person pays for everyone’s plan, and nobody can see anyone else’s items."), &["muted"]));
            let make = ui::pill(t("Make a team"), true);
            make.set_halign(gtk::Align::Start);
            let (m, a, r) = (m.clone(), account.to_string(), redraw.clone());
            make.connect_clicked(move |b| new_team(b, &m, &a, r.clone()));
            b.append(&make);
        }
        return;
    };
    let links = boxed_list();
    if !tm.is_owner {
        let vars: [(&str, &dyn std::fmt::Display); 3] = [("owner", &tm.owner), ("team", &tm.name), ("date", &tm.until.map(day_or).unwrap_or_default())];
        b.append(&label(
            &match tm.until {
                None => tf("You’re in {owner}’s team {team}, not paid for yet.", &vars),
                Some(_) if tm.paid => tf("You’re in {owner}’s team {team}, paid until {date}.", &vars),
                Some(_) => tf("You’re in {owner}’s team {team}, its payment ran out on {date}.", &vars),
            },
            &[],
        ));
        // A former owner whose card still pays for it (a handover) manages that subscription, and leaving cancels it.
        if let Some(row) = tm.manage.clone().and_then(|u| link_row(t("Manage subscription"), "At", u)) {
            links.append(&row);
            b.append(&links);
        }
        let leave = ui::button(t("Leave team"), &["destructive-action", "pill"]);
        leave.set_halign(gtk::Align::Start);
        let mut text = t("It keeps paying for your plan for as long as you were in it, up to 30 days, then your own plan applies. Your items stay yours.").to_string();
        if tm.bought {
            text = text + " " + t("Your subscription for it is cancelled, so it runs out unless its owner subscribes.");
        }
        let (m, a, r, heading, name) = (m.clone(), account.to_string(), redraw.clone(), tf("Leave {owner}'s team {team}?", &[("owner", &tm.owner), ("team", &tm.name)]), tm.name.clone());
        leave.connect_clicked(move |b| {
            let (m, a, r, bw, name) = (m.clone(), a.clone(), r.clone(), b.downgrade(), name.clone());
            ui::confirm(b, &heading, &text, t("Leave team"), move || {
                let Some(b) = bw.upgrade() else { return };
                let a = a.clone();
                run(&b, t("Leaving"), &m, tf("You’ve left {team}.", &[("team", &name)]), move |c| c.leave_team(a), r.clone());
            });
        });
        b.append(&leave);
        return;
    }

    let mut seats = tf("{n} seats paid for", &[("n", &tm.seats)]);
    if tm.asked != tm.seats {
        seats = seats + " " + &tf("({count} asked for)", &[("count", &l10n::grouped(tm.asked as u64))]);
    }
    let vars: [(&str, &dyn std::fmt::Display); 3] = [("team", &tm.name), ("seats", &seats), ("date", &tm.until.map(day_or).unwrap_or_default())];
    b.append(&label(
        &match tm.until {
            None => tf("{team}: {seats}, not paid for yet.", &vars),
            Some(_) if tm.paid => tf("{team}: {seats}, paid until {date}.", &vars),
            Some(_) => tf("{team}: {seats}, its payment ran out on {date}.", &vars),
        },
        &[],
    ));
    if let Some(row) = tm.checkout.clone().and_then(|u| link_row(&tf("Pay for {n} seats", &[("n", &tm.asked)]), "At", u)) {
        links.append(&row);
    }
    if let Some(row) = tm.manage.clone().and_then(|u| link_row(t("Manage subscription"), "At", u)) {
        links.append(&row);
    }
    if links.first_child().is_some() {
        b.append(&links);
    }
    if tm.until.is_none() {
        b.append(&label(t("Once it’s paid for, invite the people it pays for."), &["muted"]));
    }

    let people = boxed_list();
    for p in &tm.members {
        let row = adw::ActionRow::new();
        row.set_title(&esc(&p.username));
        let seen = p.last_active.map_or(t("never signed in").into(), |s| tf("last signed in {date}", &[("date", &day_or(s))]));
        let mut about = vec![if p.is_me { t("you, the owner").into() } else { tf("joined {date}", &[("date", &day_or(p.joined))]) }];
        if !p.is_me {
            about.push(seen);
        }
        if !p.covered {
            about.push(t("No seat").into());
        }
        row.set_subtitle(&esc(&cap(&about.join(" · "))));
        row.add_prefix(&gtk::Image::from_icon_name("avatar-default-symbolic"));
        if p.verified {
            row.add_suffix(&verified_badge());
        } else {
            let vb = ui::button(t("Verify"), &["flat"]);
            vb.set_valign(gtk::Align::Center);
            vb.update_property(&[gtk::accessible::Property::Label(&tf("Verify {name}", &[("name", &p.username)]))]);
            let (m, a, u, r) = (m.clone(), account.to_string(), p.username.clone(), redraw.clone());
            vb.connect_clicked(move |b| verify(b, &m, &a, &u, r.clone()));
            row.add_suffix(&vb);
        }
        if !p.is_me {
            let rm = ui::button(t("Remove"), &["flat", "error"]);
            rm.set_valign(gtk::Align::Center);
            rm.update_property(&[gtk::accessible::Property::Label(&tf("Remove {name}", &[("name", &p.username)]))]);
            let (m, a, u, r) = (m.clone(), account.to_string(), p.username.clone(), redraw.clone());
            rm.connect_clicked(move |b| remove(b, &m, &a, &u, r.clone()));
            row.add_suffix(&rm);
        }
        people.append(&row);
    }
    for u in &tm.invited {
        let row = adw::ActionRow::new();
        row.set_title(&esc(u));
        row.set_subtitle(t("Invited"));
        row.add_prefix(&gtk::Image::from_icon_name("avatar-default-symbolic"));
        let cancel = ui::button(t("Cancel invite"), &["flat"]);
        cancel.set_valign(gtk::Align::Center);
        cancel.update_property(&[gtk::accessible::Property::Label(&tf("Cancel the invite for {name}", &[("name", u)]))]);
        let (m, a, u, r) = (m.clone(), account.to_string(), u.clone(), redraw.clone());
        cancel.connect_clicked(move |b| {
            let (a, u2) = (a.clone(), u.clone());
            run(b, t("Cancelling"), &m, tf("{name} isn’t invited any more.", &[("name", &u)]), move |c| c.team_uninvite(a, u2), r.clone());
        });
        row.add_suffix(&cancel);
        people.append(&row);
    }
    b.append(&people);

    let actions = boxed_list();
    let action = |title: &str, f: Box<dyn Fn(&adw::ActionRow)>| {
        let row = adw::ActionRow::new();
        row.set_title(title);
        row.set_activatable(true);
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        row.connect_activated(move |r| f(r));
        actions.append(&row);
    };
    let (m2, a, r) = (m.clone(), account.to_string(), redraw.clone());
    action(t("Invite"), Box::new(move |row| invite(row, &m2, &a, r.clone())));
    let (m2, a) = (m.clone(), account.to_string());
    action(t("Team vault"), Box::new(move |row| team_vault(row, &m2, &a)));
    let (m2, a, r) = (m.clone(), account.to_string(), redraw.clone());
    let min = tm.members.len().max(1) as f64;
    let (now, charges) = (tm.asked.max(tm.seats) as f64, tm.paid && tm.bought);
    action(t("Seats"), Box::new(move |row| seats_form(&m2, &a, min, now, charges, r.clone()).present(Some(row))));
    let others: Vec<String> = tm.members.iter().filter(|p| !p.is_me).map(|p| p.username.clone()).collect();
    if !others.is_empty() {
        let (m2, a, r, bought) = (m.clone(), account.to_string(), redraw.clone(), tm.bought);
        action(t("Hand over"), Box::new(move |row| hand_over(&m2, &a, others.clone(), bought, r.clone()).present(Some(row))));
    }
    b.append(&actions);

    let delete = ui::button(t("Delete team"), &["destructive-action", "pill"]);
    delete.set_halign(gtk::Align::Start);
    let (m, a, r, name) = (m.clone(), account.to_string(), redraw.clone(), tm.name.clone());
    delete.connect_clicked(move |b| {
        let (m, a, r, bw, name) = (m.clone(), a.clone(), r.clone(), b.downgrade(), name.clone());
        ui::confirm(
            b,
            &tf("Delete {team}?", &[("team", &name)]),
            t("Its subscription is cancelled, and everyone in it keeps its cover for as long as they were in it, up to 30 days. Nobody's items or vaults change."),
            t("Delete team"),
            move || {
                let Some(b) = bw.upgrade() else { return };
                let a = a.clone();
                run(&b, t("Deleting"), &m, tf("{team} is deleted.", &[("team", &name)]), move |c| c.delete_team(a), r.clone());
            },
        );
    });
    b.append(&delete);
}

/// One change from a button: busy meanwhile, then `said` as a toast and `done`, or the error on the banner.
fn run(b: &gtk::Button, doing: &str, m: &Rc<Model>, said: String, work: impl FnOnce(&PlaintextApp) -> Result<(), PlaintextError> + Send + 'static, done: Redraw) {
    ui::busy(b, doing);
    let (m, bw) = (m.clone(), b.downgrade());
    let e = m.epoch();
    glib::spawn_future_local(async move {
        let r = m.call(work).await;
        if m.epoch() != e {
            return;
        }
        match r {
            Ok(()) => {
                m.reload();
                m.toast(&said);
                done();
            }
            Err(x) => {
                if let Some(b) = bw.upgrade() {
                    ui::unbusy(&b);
                }
                m.show(&x);
            }
        }
    });
}

/// A dialog with `body`, then an error line and `go`: `work`, made from the fields when it's clicked, runs off the
/// main thread; done, the dialog closes with its words as a toast, or the error shows here. `after` runs either way.
/// Not closed while it runs.
#[allow(clippy::too_many_arguments)]
fn form(m: &Rc<Model>, title: &str, body: &gtk::Box, go: &str, doing: &str, destructive: bool, work: impl Fn() -> Work + 'static, after: impl Fn() + 'static) -> adw::Dialog {
    let error = ui::note("error");
    body.append(&error);
    let b = ui::button(go, &["pill", if destructive { "destructive-action" } else { "suggested-action" }]);
    body.append(&b);
    let d = ui::dialog(title, 460, body);
    d.set_default_widget(Some(&b));
    let (mw, dw, after, doing) = (Rc::downgrade(m), d.downgrade(), Rc::new(after), doing.to_string());
    b.connect_clicked(move |b| {
        let (Some(m), Some(d)) = (mw.upgrade(), dw.upgrade()) else { return };
        let work = work();
        ui::set_note(&error, None);
        ui::busy(b, &doing);
        d.set_can_close(false);
        let (bw, dw, ew, after) = (b.downgrade(), dw.clone(), error.downgrade(), after.clone());
        let e = m.epoch();
        glib::spawn_future_local(async move {
            let r = m.call(work).await;
            if m.epoch() != e {
                return;
            }
            if let Some(d) = dw.upgrade() {
                d.set_can_close(true);
            }
            if let Some(b) = bw.upgrade() {
                ui::unbusy(&b);
            }
            after();
            match r {
                Ok(said) => {
                    if !said.is_empty() {
                        m.toast(&said);
                    }
                    if let Some(d) = dw.upgrade() {
                        d.close();
                    }
                }
                Err(x) => {
                    if let Some(error) = ew.upgrade() {
                        ui::set_note(&error, Some(&x));
                    }
                }
            }
        });
    });
    d
}

/// Make a team: its name and how many people it pays for, the owner included.
fn new_team(parent: &gtk::Button, m: &Rc<Model>, account: &str, redraw: Redraw) {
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
    body.append(&label(t("You count as one. On Plaintext Cloud each costs $0.99 a month or $3.49 a year."), &["muted", "caption"]));
    let (a, n, s) = (account.to_string(), name.downgrade(), seats.downgrade());
    let d = form(
        m,
        t("Make a team"),
        &body,
        t("Make team"),
        t("Making the team"),
        false,
        move || {
            let name = n.upgrade().map(|n| n.text().trim().to_string()).unwrap_or_default();
            let seats = s.upgrade().map_or(2, |s| {
                s.update();
                s.value() as u32
            });
            let a = a.clone();
            Box::new(move |c| c.create_team(a, name, seats).map(|_| String::new()).map_err(|e| error_text(&e)))
        },
        move || redraw(),
    );
    ui::focus_when_shown(&body, &name);
    d.present(Some(parent));
}

/// Invite someone by username, or make an invite link that brings whoever signs up with it into the team.
fn invite(parent: &adw::ActionRow, m: &Rc<Model>, account: &str, redraw: Redraw) {
    let body = vbox(12);
    let list = boxed_list();
    let name = adw::EntryRow::new();
    name.set_title(t("Username"));
    name.set_activates_default(true);
    list.append(&name);
    body.append(&list);
    body.append(&label(t("They join from Team in their own Plaintext."), &["muted", "caption"]));
    let (a, n) = (account.to_string(), name.downgrade());
    let d = form(
        m,
        t("Invite to your team"),
        &body,
        t("Invite"),
        t("Inviting"),
        false,
        move || {
            let u = n.upgrade().map(|n| n.text().trim().to_lowercase()).unwrap_or_default();
            let a = a.clone();
            Box::new(move |c| c.team_invite(a, u.clone()).map(|_| tf("Invited {name}.", &[("name", &u)])).map_err(|e| error_text(&e)))
        },
        move || redraw(),
    );
    // Room for the link's code: a dialog doesn't grow once it's up.
    d.set_content_height(640);
    let make = ui::button(t("Make an invite link instead"), &["flat"]);
    make.set_halign(gtk::Align::Start);
    body.append(&make);
    let shown = vbox(12);
    body.append(&shown);
    let (m, a, sw) = (m.clone(), account.to_string(), shown.downgrade());
    make.connect_clicked(move |b| {
        ui::busy(b, t("Making a link"));
        let (m, a, sw, bw) = (m.clone(), a.clone(), sw.clone(), b.downgrade());
        let e = m.epoch();
        glib::spawn_future_local(async move {
            let r = m.call(move |c| c.team_invite_link(a)).await;
            let (Some(shown), Some(b)) = (sw.upgrade(), bw.upgrade()) else { return };
            if m.epoch() != e {
                return;
            }
            ui::unbusy(&b);
            ui::clear(&shown);
            let link = match r {
                Ok(l) => l,
                Err(x) => return shown.append(&label(&error_text(&x), &["error"])),
            };
            shown.append(&ui::qr(&link, 220, t("Invite code")));
            let text = label(&link, &["code", "monospace"]);
            text.set_selectable(true);
            shown.append(&text);
            let copy = ui::pill(t("Copy invite"), true);
            let (m, l) = (m.clone(), link.clone());
            copy.connect_clicked(move |_| m.copy(&l, t("Invite"), true));
            shown.append(&copy);
            shown.append(&label(t("It works once, for 7 days, for someone new to Plaintext: signing up with it invites them to your team, and verifies the two of you to each other."), &["muted"]));
            copy.grab_focus();
        });
    });
    ui::focus_when_shown(&body, &name);
    d.present(Some(parent));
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

/// Remove someone from the team, and from the vaults you own that list them (with a new key), if you like.
fn remove(parent: &gtk::Button, m: &Rc<Model>, account: &str, username: &str, redraw: Redraw) {
    // The button may be redrawn before the vaults come back: the dialog goes on the window then.
    let (p, root) = (parent.upcast_ref::<gtk::Widget>().downgrade(), parent.root().map(|w| w.upcast::<gtk::Widget>().downgrade()));
    let (m, a, u) = (m.clone(), account.to_string(), username.to_string());
    let e = m.epoch();
    // A second click while the vaults load would open a second dialog.
    ui::busy(parent, t("Remove"));
    glib::spawn_future_local(async move {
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
        let (st, aw, mw) = (state.clone(), also.downgrade(), Rc::downgrade(&m));
        let after = move || {
            if let Some(m) = mw.upgrade() {
                // Vaults it left.
                m.reload();
            }
            redraw();
            if let (Some(also), Ok(s)) = (aw.upgrade(), st.lock()) {
                also.set_label(Some(&also_text(&s.names())));
            }
        };
        let aw = also.downgrade();
        let d = form(
            &m,
            &tf("Remove {name}?", &[("name", &u)]),
            &body,
            t("Remove"),
            t("Removing"),
            true,
            move || {
                let (st, a, u, on) = (state.clone(), a.clone(), u.clone(), aw.upgrade().is_some_and(|c| c.is_active()));
                Box::new(move |c| {
                    let mut s = st.lock().map_err(|_| t("Something went wrong. Try again.").to_string())?;
                    let (a2, u2) = (a.clone(), u.clone());
                    s.run(&u, on, move || c.remove_team_member(a2, u2).map_err(|e| e.to_string()), |id| c.revoke(a.clone(), id.to_string(), u.clone()).map_err(|e| error_text(&e)))
                })
            },
            after,
        );
        d.present(Some(&p));
    });
}

/// A vault for the team: made, then Add someone, to add a member with a role.
fn team_vault(parent: &adw::ActionRow, m: &Rc<Model>, account: &str) {
    let (p, root) = (parent.upcast_ref::<gtk::Widget>().downgrade(), parent.root().map(|w| w.upcast::<gtk::Widget>().downgrade()));
    let (m, a) = (m.clone(), account.to_string());
    name_dialog(parent, t("New team vault"), t("Create"), "", None, move |_, name| {
        let (a2, p, root) = (a.clone(), p.clone(), root.clone());
        m.create_vault(&a, &name, move |m, id| {
            let Some(p) = p.upgrade().filter(|p| p.root().is_some()).or_else(|| root.and_then(|w| w.upgrade())) else { return };
            share_vault(&p, m, &a2, id);
        });
    });
}

/// How many people the team pays for. Once it pays, Stripe charges or credits the difference at once.
fn seats_form(m: &Rc<Model>, account: &str, min: f64, now: f64, charges: bool, redraw: Redraw) -> adw::Dialog {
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
    let (a, s) = (account.to_string(), seats.downgrade());
    let d = form(
        m,
        t("Seats"),
        &body,
        t("Save"),
        t("Saving"),
        false,
        move || {
            let n = s.upgrade().map_or(now as u32, |s| {
                s.update();
                s.value() as u32
            });
            let a = a.clone();
            Box::new(move |c| c.set_team_seats(a, n).map(|_| String::new()).map_err(|e| error_text(&e)))
        },
        move || redraw(),
    );
    ui::focus_when_shown(&body, &seats);
    d
}

/// Hand the team to another member.
fn hand_over(m: &Rc<Model>, account: &str, others: Vec<String>, bought: bool, redraw: Redraw) -> adw::Dialog {
    let body = vbox(12);
    let list = boxed_list();
    let pick = combo(t("New owner"), &others.iter().map(String::as_str).collect::<Vec<_>>());
    list.append(&pick);
    body.append(&list);
    let mut note = t("They manage it from then on.").to_string();
    if bought {
        note = note + " " + t("Its subscription keeps billing your card until they subscribe themselves, and it’s cancelled then.");
    }
    body.append(&label(&note, &["muted", "caption"]));
    let (a, pw) = (account.to_string(), pick.downgrade());
    form(
        m,
        t("Hand over the team"),
        &body,
        t("Hand over"),
        t("Handing over"),
        false,
        move || {
            let u = pw.upgrade().and_then(|p| others.get(p.selected() as usize).cloned()).unwrap_or_default();
            let a = a.clone();
            Box::new(move |c| c.set_team_owner(a, u.clone()).map(|_| tf("{name} owns the team now.", &[("name", &u)])).map_err(|e| error_text(&e)))
        },
        move || redraw(),
    )
}

/// Verify a member, as a vault's Verify does, in a dialog.
fn verify(parent: &gtk::Button, m: &Rc<Model>, account: &str, username: &str, redraw: Redraw) {
    let dw: Rc<RefCell<glib::WeakRef<adw::Dialog>>> = Rc::default();
    let (mw, d2) = (Rc::downgrade(m), dw.clone());
    let done: Rc<dyn Fn(&str)> = Rc::new(move |who: &str| {
        let Some(m) = mw.upgrade() else { return };
        m.toast(&tf("{name} is verified", &[("name", &who)]));
        m.reload();
        redraw();
        if let Some(d) = d2.borrow().upgrade() {
            d.close();
        }
    });
    let body = verify_body(m, account, username, false, done);
    let d = ui::dialog(&tf("Verify {name}", &[("name", &username)]), 520, &body);
    // Room for both fingerprints and the code: a dialog doesn't grow once it's up.
    d.set_content_height(640);
    dw.borrow().set(Some(&d));
    d.present(Some(parent));
}

#[cfg(test)]
mod tests {
    use super::Removal;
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
}

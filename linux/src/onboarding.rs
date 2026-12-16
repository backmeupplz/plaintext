//! Welcome → Server → Create account → Emergency Kit → fingerprint, or Welcome → Server → username → Secret Key
//! (the code from another device, or typed) → password → fingerprint. Also *Add account* in Settings, and with
//! `sign_in` the lock screen's *Sign in with your Emergency Kit*, which starts at Server.

use crate::editor::{GenScope, generator};
use crate::fprint;
use crate::model::{Model, error_text};
use crate::ui::{self, boxed_list, busy, hbox, label, pill, set_note, unbusy, vbox};
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::{LoginResult, PlaintextError, ServerInfo, SignupResult};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use zeroize::Zeroizing;

/// The onboarding state. Lives only as long as the flow: it holds the Secret Key while it's typed.
struct Flow {
    model: Rc<Model>,
    /// Weak: the pages hold the flow, and the view holds the pages.
    nav: glib::WeakRef<adw::NavigationView>,
    sign_in: bool,
    on_close: Option<Rc<dyn Fn()>>,
    create: Cell<bool>,
    server: RefCell<String>,
    info: RefCell<Option<ServerInfo>>,
    username: RefCell<String>,
    secret_key: RefCell<Zeroizing<String>>,
    signup: RefCell<Option<SignupResult>>,
    login: RefCell<Option<LoginResult>>,
    /// Saving the new account's login in its Account vault: whether the kit got attached, or that it failed.
    account_login: RefCell<Option<Result<bool, ()>>>,
    /// The kit step's note about that login, while it's on screen.
    kit_note: RefCell<Option<gtk::Label>>,
}

impl Flow {
    fn push(&self, page: &adw::NavigationPage) {
        match self.nav.upgrade() {
            Some(n) => n.push(page),
            // Closed while the server answered: keep what it added, as a lock on the kit step would.
            None => self.model.abandon_setup(),
        }
    }

    fn pop(&self) {
        if let Some(n) = self.nav.upgrade() {
            n.pop();
        }
    }
}

/// Rust's network message talks about items already on this device, and there are none yet.
fn setup_error(e: &PlaintextError, typed_address: bool) -> String {
    match e {
        PlaintextError::Network { .. } if typed_address => "Couldn't reach that server. Check the address, and add http:// if it doesn't use https.".into(),
        PlaintextError::Network { .. } => "Couldn't reach the server. Check your connection and try again.".into(),
        e => error_text(e),
    }
}

pub fn onboarding(model: &Rc<Model>, adding: bool, sign_in: bool, on_close: Option<Rc<dyn Fn()>>) -> gtk::Widget {
    let nav = adw::NavigationView::new();
    let flow = Rc::new(Flow {
        model: model.clone(),
        nav: nav.downgrade(),
        sign_in,
        on_close,
        create: Cell::new(!sign_in),
        server: RefCell::default(),
        info: RefCell::default(),
        username: RefCell::default(),
        secret_key: RefCell::default(),
        signup: RefCell::default(),
        login: RefCell::default(),
        account_login: RefCell::default(),
        kit_note: RefCell::default(),
    });
    if sign_in {
        nav.add(&server_page(&flow));
    } else {
        nav.add(&welcome(&flow, adding));
    }
    // Gone before finishing (the app locked on the kit step, say): the added account keeps its session.
    let m = model.clone();
    nav.connect_destroy(move |_| m.abandon_setup());
    nav.upcast()
}

/// A step: title, subtitle, the fields, then the buttons.
fn step(title: &str, subtitle: &str, content: &gtk::Box, actions: &gtk::Box, can_pop: bool, tag: &str) -> adw::NavigationPage {
    step_with(title, subtitle, content, actions, can_pop, tag, None)
}

/// A step with a button at the start of its header bar (Cancel).
fn step_with(title: &str, subtitle: &str, content: &gtk::Box, actions: &gtk::Box, can_pop: bool, tag: &str, start: Option<&gtk::Button>) -> adw::NavigationPage {
    let body = vbox(18);
    let t = label(title, &["title-1"]);
    t.set_xalign(0.0);
    body.append(&t);
    if !subtitle.is_empty() {
        body.append(&label(subtitle, &["muted"]));
    }
    body.append(content);
    actions.set_margin_top(8);
    body.append(actions);
    let tv = adw::ToolbarView::new();
    let hb = adw::HeaderBar::new();
    hb.set_show_title(false);
    if let Some(b) = start {
        hb.pack_start(b);
    }
    tv.add_top_bar(&hb);
    tv.set_content(Some(&ui::page_body(&body, 460)));
    let p = adw::NavigationPage::new(&tv, title);
    p.set_tag(Some(tag));
    p.set_can_pop(can_pop);
    p
}

fn welcome(flow: &Rc<Flow>, adding: bool) -> adw::NavigationPage {
    let body = vbox(16);
    body.set_valign(gtk::Align::Center);
    body.set_vexpand(true);
    body.append(&ui::app_mark(56));
    body.append(&ui::wordmark(30));
    let tag = label(
        if adding {
            "Add an account on any server: your family's, your work's, or Plaintext Cloud."
        } else {
            "Your passwords, encrypted on your devices with post-quantum cryptography. Even a breached server sees them only as ciphertext."
        },
        &["title-4", "muted"],
    );
    tag.set_justify(gtk::Justification::Center);
    tag.set_xalign(0.5);
    body.append(&tag);
    let buttons = vbox(12);
    buttons.set_margin_top(24);
    let create = pill("Create account", true);
    let sign_in = pill("Sign in", false);
    buttons.append(&create);
    buttons.append(&sign_in);
    body.append(&buttons);
    if !adding {
        body.append(&ui::feedback_link(&flow.model));
    }
    let f = flow.clone();
    create.connect_clicked(move |_| {
        f.create.set(true);
        f.push(&server_page(&f));
    });
    let f = flow.clone();
    sign_in.connect_clicked(move |_| {
        f.create.set(false);
        f.push(&server_page(&f));
    });
    let tv = adw::ToolbarView::new();
    let hb = adw::HeaderBar::new();
    hb.set_show_title(false);
    if let Some(close) = flow.on_close.clone() {
        let cancel = ui::button("Cancel", &[]);
        cancel.connect_clicked(move |_| close());
        hb.pack_start(&cancel);
    }
    tv.add_top_bar(&hb);
    tv.set_content(Some(&ui::page_body(&body, 420)));
    adw::NavigationPage::new(&tv, "Welcome")
}

/// A radio choice row: title, the sentence under it, and the check.
fn choice(title: &str, detail: &str, icon: &str, group: Option<&gtk::CheckButton>) -> (adw::ActionRow, gtk::CheckButton) {
    let row = adw::ActionRow::new();
    row.set_title(title);
    row.set_subtitle(detail);
    row.add_prefix(&gtk::Image::from_icon_name(icon));
    let check = gtk::CheckButton::new();
    check.set_group(group);
    row.add_suffix(&check);
    row.set_activatable_widget(Some(&check));
    (row, check)
}

fn server_page(flow: &Rc<Flow>) -> adw::NavigationPage {
    let model = flow.model.clone();
    let content = vbox(14);
    let choices = boxed_list();
    let (cloud_row, cloud) = choice(
        "Plaintext Cloud",
        "We run the server, so there's nothing to set up. Your vaults reach it already encrypted, and neither we nor anyone who breaks in can read them.",
        "weather-overcast-symbolic",
        None,
    );
    let (own_row, own) = choice(
        "My own server",
        "The Plaintext server you or your family run. Your vaults reach it already encrypted too, so nobody who breaks in can read them.",
        "network-server-symbolic",
        Some(&cloud),
    );
    own.set_active(true);
    choices.append(&cloud_row);
    choices.append(&own_row);
    content.append(&choices);

    let custom = vbox(8);
    let address_list = boxed_list();
    let address = adw::EntryRow::new();
    address.set_title("Server address");
    address.set_input_purpose(gtk::InputPurpose::Url);
    address_list.append(&address);
    custom.append(&address_list);
    custom.append(&label("A domain, an IP address or a Tailscale name, with a port if it needs one.", &["muted", "caption"]));
    let insecure = ui::note("warning-note");
    custom.append(&insecure);
    let cloud_url = plaintext_ffi::cloud_server();
    let recents: Vec<String> = model.settings.borrow().recent_servers.iter().filter(|r| **r != cloud_url).cloned().collect();
    if !recents.is_empty() {
        custom.append(&label("Recent", &["heading"]));
        let list = boxed_list();
        for r in recents {
            let row = adw::ActionRow::new();
            row.set_title(&glib::markup_escape_text(&r));
            row.add_prefix(&gtk::Image::from_icon_name("document-open-recent-symbolic"));
            row.set_activatable(true);
            let a = address.clone();
            row.connect_activated(move |_| a.set_text(&r));
            list.append(&row);
        }
        custom.append(&list);
    }
    content.append(&custom);
    let error = ui::note("error");
    content.append(&error);

    let actions = vbox(10);
    let next = pill("Continue", true);
    actions.append(&next);
    let instead = ui::button("Create a new account instead", &["flat"]);
    instead.set_visible(flow.sign_in);
    actions.append(&instead);
    let slow_box = hbox(8);
    let slow = label("", &["muted", "caption"]);
    slow.set_hexpand(true);
    let stop = ui::button("Stop waiting", &["flat"]);
    slow_box.append(&slow);
    slow_box.append(&stop);
    slow_box.set_visible(false);
    actions.append(&slow_box);

    let refresh = {
        // Weak here and below: these widgets hold the handlers that run this.
        let (cloud, custom, address, next, instead, insecure) = (cloud.downgrade(), custom.downgrade(), address.downgrade(), next.downgrade(), instead.downgrade(), insecure.downgrade());
        move || {
            let (Some(cloud), Some(custom), Some(address), Some(next), Some(instead), Some(insecure)) =
                (cloud.upgrade(), custom.upgrade(), address.upgrade(), next.upgrade(), instead.upgrade(), insecure.upgrade())
            else {
                return;
            };
            let use_cloud = cloud.is_active();
            custom.set_visible(!use_cloud);
            let ready = use_cloud || !address.text().trim().is_empty();
            // Not while it connects (Stop gives it back).
            if !next.has_css_class("busy") {
                next.set_sensitive(ready);
                instead.set_sensitive(ready);
            }
            let warn = !use_cloud && plaintext_ffi::server_address(address.text().to_string()).is_ok_and(|a| a.insecure);
            set_note(&insecure, warn.then_some("Without https, anyone on your network can see which server you use."));
        }
    };
    refresh();
    let r = refresh.clone();
    cloud.connect_toggled(move |_| r());
    let r = refresh.clone();
    address.connect_changed(move |_| r());

    // Bumped by each check and by Stop waiting: a check given up on still runs to its timeout, and its answer is ignored.
    let attempt = Rc::new(Cell::new(0u32));
    let go = {
        let (flow, cloud, address, next, error, slow_box, slow, attempt) =
            (flow.clone(), cloud.downgrade(), address.downgrade(), next.downgrade(), error.downgrade(), slow_box.downgrade(), slow.downgrade(), attempt.clone());
        Rc::new(move |create: bool| {
            let (Some(cloud), Some(address), Some(next), Some(error), Some(slow_box), Some(slow)) =
                (cloud.upgrade(), address.upgrade(), next.upgrade(), error.upgrade(), slow_box.upgrade(), slow.upgrade())
            else {
                return;
            };
            if !next.is_sensitive() {
                return;
            }
            flow.create.set(create);
            set_note(&error, None);
            let typed = if cloud.is_active() { plaintext_ffi::cloud_server() } else { address.text().to_string() };
            let addr = match plaintext_ffi::server_address(typed) {
                Ok(a) => a,
                Err(e) => return set_note(&error, Some(&error_text(&e))),
            };
            let a = attempt.get() + 1;
            attempt.set(a);
            let host = addr.url.split_once("://").map_or(addr.url.clone(), |(_, h)| h.to_string());
            busy(&next, "Connecting");
            let (flow, next, error, slow_box, slow, attempt) = (flow.clone(), next.clone(), error.clone(), slow_box.clone(), slow.clone(), attempt.clone());
            let typed_address = !cloud.is_active();
            let sb = slow_box.clone();
            let at = attempt.clone();
            glib::timeout_add_seconds_local_once(8, move || {
                if at.get() == a {
                    slow.set_text(&format!("Still connecting to {host}…"));
                    sb.set_visible(true);
                }
            });
            glib::spawn_future_local(async move {
                let url = addr.url.clone();
                let r = flow.model.call(move |_| plaintext_ffi::server_info(url)).await;
                if attempt.get() != a {
                    return;
                }
                unbusy(&next);
                slow_box.set_visible(false);
                match r {
                    Ok(info) => {
                        *flow.server.borrow_mut() = addr.url.clone();
                        *flow.info.borrow_mut() = Some(info);
                        {
                            let mut s = flow.model.settings.borrow_mut();
                            s.recent_servers.retain(|r| *r != addr.url);
                            s.recent_servers.insert(0, addr.url.clone());
                            s.recent_servers.truncate(5);
                        }
                        flow.model.save_settings();
                        let page = if flow.create.get() { create_page(&flow) } else { username_page(&flow) };
                        flow.push(&page);
                    }
                    Err(e) => set_note(&error, Some(&setup_error(&e, typed_address))),
                }
            });
        })
    };
    let sign_in = flow.sign_in;
    let (g, f) = (go.clone(), flow.clone());
    next.connect_clicked(move |_| g(!sign_in && f.create.get()));
    let (g, f) = (go.clone(), flow.clone());
    address.connect_entry_activated(move |_| g(!sign_in && f.create.get()));
    let g = go.clone();
    instead.connect_clicked(move |_| g(true));
    let (next2, at, sb) = (next.clone(), attempt.clone(), slow_box.downgrade());
    stop.connect_clicked(move |_| {
        at.set(at.get() + 1);
        unbusy(&next2);
        if let Some(sb) = sb.upgrade() {
            sb.set_visible(false);
        }
    });
    let (t, s) = if flow.sign_in {
        ("Sign in to your account", "Start with the server your account is on. Your Emergency Kit names it.")
    } else {
        ("Where are your vaults?", "Pick the server that keeps your encrypted vaults. You can add accounts on other servers later.")
    };
    // The lock screen's sign-in starts here: backing out closes it.
    let cancel = flow.on_close.clone().filter(|_| flow.sign_in).map(|close| {
        let b = ui::button("Cancel", &[]);
        b.connect_clicked(move |_| close());
        b
    });
    let page = step_with(t, s, &content, &actions, cancel.is_none(), "server", cancel.as_ref());
    let e = address.clone();
    page.connect_shown(move |_| {
        e.grab_focus();
    });
    page
}

fn create_page(flow: &Rc<Flow>) -> adw::NavigationPage {
    let (first, setup, open) = flow.info.borrow().as_ref().map_or((false, false, true), |i| (i.first, i.setup, i.open));
    let needs_invite = !open && !first;
    let content = vbox(14);
    let list = boxed_list();
    let username = adw::EntryRow::new();
    username.set_title("Username");
    list.append(&username);
    let password = adw::PasswordEntryRow::new();
    password.set_title("Password");
    let wand = ui::icon_button("pt-wand-symbolic", "Generate a password");
    password.add_suffix(&wand);
    list.append(&password);
    content.append(&list);
    content.append(&label("Lowercase letters, digits, dots, dashes or underscores. People share vaults with you by this name.", &["muted", "caption"]));
    let (meter, update_meter) = ui::strength_meter();
    content.append(&meter);
    content.append(&label("Not sure? The wand in the password field suggests one that's easy to remember.", &["muted", "caption"]));
    let code = adw::EntryRow::new();
    if setup || needs_invite {
        let l = boxed_list();
        code.set_title(if setup { "Setup code" } else { "Invite code" });
        l.append(&code);
        content.append(&l);
        content.append(&label(
            if setup { "The code the person who runs this server set, so nobody else can claim it first." } else { "From the person who invited you. It also confirms who they are." },
            &["muted", "caption"],
        ));
    }
    if first {
        content.append(&label("Nobody has an account on this server yet, so yours becomes its admin.", &["muted"]));
    }
    let error = ui::note("error");
    content.append(&error);
    let actions = vbox(10);
    let create = pill("Create account", true);
    actions.append(&create);

    let ready = {
        let (username, password, code, create) = (username.downgrade(), password.downgrade(), code.downgrade(), create.downgrade());
        move || {
            let (Some(username), Some(password), Some(code), Some(create)) = (username.upgrade(), password.upgrade(), code.upgrade(), create.upgrade()) else {
                return;
            };
            let u = username.text().to_lowercase();
            let ok = plaintext_ffi::valid_username(u)
                && plaintext_ffi::password_strength(password.text().to_string()).level >= 1
                && (!(setup || needs_invite) || !code.text().trim().is_empty());
            // Not while it creates.
            if !create.has_css_class("busy") {
                create.set_sensitive(ok);
            }
        }
    };
    ready();
    let r = ready.clone();
    username.connect_changed(move |e| {
        let t = e.text();
        let lower = t.to_lowercase();
        if lower != t.as_str() {
            e.set_text(&lower);
            return;
        }
        r();
    });
    let r = ready.clone();
    password.connect_changed(move |e| {
        update_meter(&e.text());
        r();
    });
    let r = ready.clone();
    code.connect_changed(move |_| r());
    // Weak: the field holds the wand.
    let (m, pw) = (flow.model.clone(), password.downgrade());
    wand.connect_clicked(move |b| {
        let pw = pw.clone();
        generator(b, &m, GenScope::Account, move |p| {
            if let Some(pw) = pw.upgrade() {
                pw.set_text(&p);
            }
        });
    });

    let f = flow.clone();
    let (u, p, c, err, rd) = (username.clone(), password.clone(), code.clone(), error.clone(), ready.clone());
    create.connect_clicked(move |b| {
        set_note(&err, None);
        busy(b, "Creating your account");
        let server = f.server.borrow().clone();
        let username = u.text().trim().to_lowercase();
        let password = Zeroizing::new(p.text().to_string());
        // A fresh server's first account needs no invite.
        let invite = if first && !setup { String::new() } else { c.text().trim().to_string() };
        let (f, b, err, p, rd) = (f.clone(), b.clone(), err.clone(), p.clone(), rd.clone());
        glib::spawn_future_local(async move {
            let pw = password.clone();
            let r = f
                .model
                .add_account(
                    move |c| c.signup(server, username, pw.to_string(), (!invite.is_empty()).then_some(invite)),
                    |r: &SignupResult| (r.account.clone(), r.secret_key.clone(), r.unlock.clone()),
                )
                .await;
            unbusy(&b);
            // The fields may have changed meanwhile.
            rd();
            match r {
                Ok(r) => {
                    // Best effort, with the password still at hand: signup has succeeded either way, and the kit
                    // shows meanwhile.
                    if r.unlock.is_none() {
                        *f.account_login.borrow_mut() = Some(Err(()));
                    } else {
                        let kit = crate::kit::pdf(&r.secret_key, &r.account.server, &r.account.username);
                        let (id, sk) = (r.account.id.clone(), r.secret_key.clone());
                        let f2 = f.clone();
                        glib::spawn_future_local(async move {
                            let res = f2.model.call(move |c| c.save_account_login(id, password.to_string(), sk, kit)).await;
                            // Locked mid-save: it may have been pushed, so say nothing rather than "couldn't".
                            if matches!(res, Err(PlaintextError::Locked)) {
                                return;
                            }
                            *f2.account_login.borrow_mut() = Some(res.map_err(|_| ()));
                            match f2.kit_note.borrow().as_ref() {
                                Some(l) => set_kit_note(&f2, l),
                                None if f2.account_login.borrow().as_ref().is_some_and(|r| r.is_err()) && !f2.model.locked.get() => {
                                    f2.model.say("Plaintext couldn't save a login for this account in your Account vault. You can add it yourself.")
                                }
                                None => {}
                            }
                        });
                    }
                    p.set_text("");
                    *f.signup.borrow_mut() = Some(r);
                    f.push(&kit_page(&f));
                }
                Err(e) => set_note(&err, Some(&setup_error(&e, false))),
            }
        });
    });
    // Weak: the button's own handler holds these fields.
    for e in [username.upcast_ref::<adw::EntryRow>(), password.upcast_ref(), &code] {
        let c = create.downgrade();
        e.connect_entry_activated(move |_| {
            if let Some(c) = c.upgrade()
                && c.is_sensitive()
            {
                c.emit_clicked();
            }
        });
    }
    let host = flow.server.borrow().split_once("://").map(|(_, h)| h.to_string()).unwrap_or_default();
    let page = step("Create your account", &format!("on {host}"), &content, &actions, true, "create");
    let e = username.clone();
    page.connect_shown(move |_| {
        e.grab_focus();
    });
    page
}

fn set_kit_note(flow: &Flow, l: &gtk::Label) {
    let text = match flow.account_login.borrow().as_ref() {
        None => return set_note(l, None),
        Some(Ok(attached)) => {
            l.remove_css_class("warning-note");
            format!(
                "Your password and Secret Key are also in a login in your Account vault{}. Keep the kit outside the vault too: a copy inside can't open it.",
                if *attached { ", with this kit attached" } else { ", but the kit couldn't be attached to it" }
            )
        }
        Some(Err(())) => {
            l.add_css_class("warning-note");
            "Plaintext couldn't save a login for this account in your Account vault. Save the kit as usual; you can add the login yourself later.".into()
        }
    };
    set_note(l, Some(&text));
}

fn kit_page(flow: &Rc<Flow>) -> adw::NavigationPage {
    let signup = flow.signup.borrow();
    let r = signup.as_ref().expect("signed up");
    let (sk, server, username) = (r.secret_key.clone(), r.account.server.clone(), r.account.username.clone());
    *flow.model.kit_step.borrow_mut() = Some(r.account.id.clone());
    let content = vbox(14);
    let v = vbox(6);
    v.append(&label("Secret Key", &["heading"]));
    let key = label(&sk, &["code", "monospace", "secret-key"]);
    key.update_property(&[gtk::accessible::Property::Label(&format!("Secret Key {}", sk.chars().map(String::from).collect::<Vec<_>>().join(" ")))]);
    v.append(&key);
    content.append(&v);
    let facts = boxed_list();
    for (t, val) in [("Server", &server), ("Username", &username)] {
        let row = adw::ActionRow::new();
        row.set_title(t);
        row.set_subtitle(&glib::markup_escape_text(val));
        row.add_css_class("property");
        facts.append(&row);
    }
    content.append(&facts);
    if let Some(w) = &r.warning {
        content.append(&label(w, &["warning-note"]));
    }
    let note = ui::note("muted");
    content.append(&note);
    *flow.kit_note.borrow_mut() = Some(note.clone());
    set_kit_note(flow, &note);

    let actions = vbox(10);
    let row = hbox(10);
    row.set_homogeneous(true);
    let save = pill("Save as PDF", false);
    let print = pill("Print", false);
    row.append(&save);
    row.append(&print);
    actions.append(&row);
    let copy = pill("Copy as text", false);
    actions.append(&copy);
    let done = pill("I've saved it", true);
    done.set_sensitive(false);
    actions.append(&done);
    let hint = label("Save, print or copy the kit first.", &["muted", "caption"]);
    hint.set_xalign(0.5);
    actions.append(&hint);
    let saved = {
        let (done, hint) = (done.clone(), hint.clone());
        move || {
            done.set_sensitive(true);
            hint.set_visible(false);
        }
    };

    let (m, s2, sv2, u2, sd) = (flow.model.clone(), sk.clone(), server.clone(), username.clone(), saved.clone());
    save.connect_clicked(move |b| {
        let epoch = m.epoch();
        let d = gtk::FileDialog::new();
        d.set_initial_name(Some(&format!("Plaintext Emergency Kit - {u2}.pdf")));
        let win = b.root().and_downcast::<gtk::Window>();
        let (m, s2, sv2, u2, sd) = (m.clone(), s2.clone(), sv2.clone(), u2.clone(), sd.clone());
        d.save(win.as_ref(), gtk::gio::Cancellable::NONE, move |r| {
            // Not after a lock meanwhile (on first run `locked` is still set, so the epoch says it).
            let Some(path) = r.ok().and_then(|f| f.path()).filter(|_| m.epoch() == epoch) else { return };
            let ok = crate::kit::save(&path, &s2, &sv2, &u2);
            if ok {
                sd();
                m.toast("Emergency Kit saved");
            } else {
                m.say("Couldn't save the Emergency Kit there. Try another place.");
            }
        });
    });
    let (s2, sv2, u2, sd) = (sk.clone(), server.clone(), username.clone(), saved.clone());
    print.connect_clicked(move |b| {
        if let Some(win) = b.root().and_downcast::<gtk::Window>()
            && crate::kit::print(&win, &s2, &sv2, &u2)
        {
            sd();
        }
    });
    let (m, s2, sv2, u2, sd) = (flow.model.clone(), sk.clone(), server.clone(), username.clone(), saved.clone());
    copy.connect_clicked(move |_| {
        m.copy(&crate::kit::text(&s2, &sv2, &u2), "Emergency Kit", true);
        sd();
    });
    let f = flow.clone();
    done.connect_clicked(move |_| {
        f.kit_note.borrow_mut().take();
        // The fingerprint step can't go back to it.
        f.model.kit_step.borrow_mut().take();
        f.push(&fingerprint_page(&f));
    });
    step(
        "Save your Emergency Kit",
        "Your Secret Key and your password together open your account. Nobody can recover them for you, not even whoever runs your server, so keep this kit somewhere safe.",
        &content,
        &actions,
        false,
        "kit",
    )
}

/// What this computer's fingerprint unlock can do, for the onboarding step and Settings: None when it works.
pub fn fingerprint_missing(model: &Model, s: &fprint::Status) -> Option<&'static str> {
    match s {
        fprint::Status::NoReader if crate::store::in_snap() => {
            Some("The snap can't reach your system's fingerprint service, so you'll type your password to unlock. Plaintext's other Linux packages have fingerprint unlock.")
        }
        fprint::Status::NoReader => Some("This computer has no fingerprint reader set up, so you'll type your password to unlock."),
        fprint::Status::NotEnrolled => Some(
            "No fingerprint is set up on this computer yet, so you'll type your password to unlock. Add one in your system's settings (or with fprintd-enroll), then turn fingerprint unlock on in Plaintext's settings.",
        ),
        fprint::Status::NoAnswer => Some("The fingerprint reader didn't answer, so fingerprint unlock can't be turned on right now. Open Plaintext's settings again in a moment to try again."),
        fprint::Status::Ready if !model.keys.has_secret_service() => Some(
            "This computer has no keyring (Secret Service, such as GNOME Keyring or KWallet) to keep your session in, so you'll type your password to unlock.",
        ),
        fprint::Status::Ready => None,
    }
}

fn fingerprint_page(flow: &Rc<Flow>) -> adw::NavigationPage {
    let content = vbox(14);
    let icon = gtk::Image::from_icon_name("auth-fingerprint-symbolic");
    icon.set_pixel_size(80);
    icon.add_css_class("accent");
    icon.set_margin_top(12);
    icon.set_margin_bottom(12);
    content.append(&icon);
    let why = label("", &["muted"]);
    content.append(&why);
    let actions = vbox(10);
    let on = pill("Turn on fingerprint unlock", true);
    let off = pill("Not now", false);
    on.set_visible(false);
    actions.append(&on);
    actions.append(&off);
    let finish = {
        let f = flow.clone();
        Rc::new(move |enable: bool| {
            // "Not now" while adding another account leaves the others' fingerprint unlock alone.
            if enable || f.model.known().len() <= 1 {
                f.model.biometrics_changed(enable);
            }
            let sk = if let Some(s) = f.signup.borrow().as_ref() { s.secret_key.clone() } else { f.secret_key.borrow().to_string() };
            let open = if let Some(s) = f.signup.borrow_mut().take() {
                f.model.added(&s.account, s.unlock, &sk)
            } else if let Some(l) = f.login.borrow_mut().take() {
                f.model.added(&l.account, Some(l.unlock), &sk)
            } else {
                true
            };
            *f.secret_key.borrow_mut() = Zeroizing::new(String::new());
            // Not after a lock meanwhile: it closed this screen already.
            if open && let Some(close) = &f.on_close {
                close();
            }
        })
    };
    let fi = finish.clone();
    on.connect_clicked(move |_| fi(true));
    let fi = finish.clone();
    off.connect_clicked(move |_| fi(false));
    let (m, on2, off2, why2) = (flow.model.clone(), on.clone(), off.clone(), why.clone());
    glib::spawn_future_local(async move {
        let s = m.check_fingerprint().await;
        match fingerprint_missing(&m, &s) {
            None => {
                why2.set_text("Open Plaintext with your fingerprint instead of typing your password each time. Your password isn't stored; your session waits in your keyring until a finger you enrolled matches.");
                on2.set_visible(true);
            }
            Some(text) => {
                why2.set_text(text);
                off2.set_label("Continue");
                off2.add_css_class("suggested-action");
            }
        }
    });
    why.set_text("Checking for a fingerprint reader…");
    step("Unlock with your fingerprint", "", &content, &actions, false, "fingerprint")
}

fn username_page(flow: &Rc<Flow>) -> adw::NavigationPage {
    let content = vbox(14);
    let list = boxed_list();
    let username = adw::EntryRow::new();
    username.set_title("Username");
    username.set_text(&flow.username.borrow());
    list.append(&username);
    content.append(&list);
    let actions = vbox(10);
    let show = pill("Show a code to scan", true);
    let scan = pill("Scan from another device", false);
    let typed = pill("Enter Secret Key", false);
    actions.append(&show);
    actions.append(&scan);
    actions.append(&typed);
    let f = flow.clone();
    show.connect_clicked(move |_| f.push(&show_code_page(&f)));
    let t = typed.clone();
    let f = flow.clone();
    let check = move |e: &adw::EntryRow| {
        let lower = e.text().to_lowercase();
        t.set_sensitive(plaintext_ffi::valid_username(lower.clone()));
        *f.username.borrow_mut() = lower;
    };
    check(&username);
    username.connect_changed(check);
    let f = flow.clone();
    scan.connect_clicked(move |_| f.push(&scan_page(&f)));
    let f = flow.clone();
    typed.connect_clicked(move |_| f.push(&secret_key_page(&f)));
    let e = username.clone();
    let page = step(
        "Sign in",
        "Show a code your phone scans, if it's signed in to this account. Or use the code on your Emergency Kit, or the one under Settings → Add a device on a device where you're already signed in, or type your Secret Key from the kit.",
        &content,
        &actions,
        true,
        "username",
    );
    page.connect_shown(move |_| {
        e.grab_focus();
    });
    page
}

/// The other way round: this computer shows a code, and a signed-in phone scans it and sends the username and Secret
/// Key, sealed to this computer (DESIGN "Signing in by showing a code"). Then only the password is left.
fn show_code_page(flow: &Rc<Flow>) -> adw::NavigationPage {
    let content = vbox(14);
    let text: Rc<RefCell<String>> = Rc::default();
    let code = gtk::DrawingArea::new();
    code.set_content_width(260);
    code.set_content_height(260);
    code.set_halign(gtk::Align::Center);
    code.update_property(&[gtk::accessible::Property::Label("Sign-in code for your phone")]);
    let t = text.clone();
    code.set_draw_func(move |_, cr, w, _| {
        let t = t.borrow();
        if !t.is_empty() {
            crate::kit::draw_qr(cr, &t, 0.0, 0.0, w as f64);
        }
    });
    content.append(&code);
    // In the code's place until it's here.
    let placeholder = qr_placeholder(260);
    content.append(&placeholder);
    let waiting = hbox(8);
    waiting.set_halign(gtk::Align::Center);
    let status = label("Opening a code…", &["muted"]);
    waiting.append(&status);
    content.append(&waiting);
    let error = ui::note("error");
    content.append(&error);
    let actions = vbox(10);
    let refresh = pill("Refresh the code", true);
    refresh.set_visible(false);
    actions.append(&refresh);

    // Bumped by each new code and when the page goes: an older code's wait still runs out, and its answer is ignored.
    let attempt = Rc::new(Cell::new(0u32));
    let start: Rc<dyn Fn()> = {
        let (f, text, code, placeholder, waiting, status, error, refresh, attempt) =
            (flow.clone(), text.clone(), code.downgrade(), placeholder.downgrade(), waiting.downgrade(), status.downgrade(), error.downgrade(), refresh.downgrade(), attempt.clone());
        Rc::new(move || {
            let (Some(code), Some(placeholder), Some(waiting), Some(status), Some(error), Some(refresh)) =
                (code.upgrade(), placeholder.upgrade(), waiting.upgrade(), status.upgrade(), error.upgrade(), refresh.upgrade())
            else {
                return;
            };
            let a = attempt.get() + 1;
            attempt.set(a);
            text.borrow_mut().clear();
            code.set_visible(false);
            placeholder.set_visible(true);
            ui::reveal_later(&placeholder);
            refresh.set_visible(false);
            set_note(&error, None);
            status.set_text("Opening a code…");
            waiting.set_visible(true);
            let (f, text, attempt) = (f.clone(), text.clone(), attempt.clone());
            glib::spawn_future_local(async move {
                let server = f.server.borrow().clone();
                let answer = match f.model.call(move |c| c.start_pairing(server)).await {
                    Err(e) => Err(e),
                    Ok(p) => {
                        if attempt.get() != a {
                            return;
                        }
                        *text.borrow_mut() = p.code();
                        placeholder.set_visible(false);
                        code.set_visible(true);
                        code.queue_draw();
                        status.set_text("Waiting for your phone…");
                        // Each wait gives up after about 20 seconds; leaving the page or a new code stops asking again.
                        loop {
                            if attempt.get() != a {
                                return;
                            }
                            let p = p.clone();
                            match f.model.call(move |_| p.wait()).await {
                                Ok(None) => {}
                                r => break r,
                            }
                        }
                    }
                };
                if attempt.get() != a {
                    return;
                }
                waiting.set_visible(false);
                match answer {
                    Ok(Some(d)) => {
                        attempt.set(a + 1);
                        *f.username.borrow_mut() = d.username;
                        *f.secret_key.borrow_mut() = Zeroizing::new(d.secret_key);
                        f.pop();
                        f.push(&password_page(&f));
                    }
                    Ok(None) => {}
                    Err(e) => {
                        text.borrow_mut().clear();
                        code.set_visible(false);
                        placeholder.set_visible(false);
                        set_note(&error, Some(&setup_error(&e, false)));
                        refresh.set_visible(true);
                        refresh.grab_focus();
                    }
                }
            });
        })
    };
    let s = start.clone();
    refresh.connect_clicked(move |_| s());
    let page = step(
        "Scan this code with your phone",
        "On a phone or tablet that's signed in to this account, open Settings, choose the account, then Add a device → Scan a code on the new device. Your password stays here: you'll type it next.",
        &content,
        &actions,
        true,
        "show-code",
    );
    let s = start.clone();
    page.connect_showing(move |_| s());
    // Leaving stops waiting; coming back shows a new code.
    let at = attempt.clone();
    page.connect_hidden(move |_| at.set(at.get() + 1));
    page
}

/// A QR code's outline, `size` on a side: its three corner squares and its small one, for while the code is on its way.
fn qr_placeholder(size: i32) -> gtk::Overlay {
    let frame = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    frame.add_css_class("skeleton-code");
    frame.set_size_request(size, size);
    let o = gtk::Overlay::new();
    o.set_child(Some(&frame));
    o.set_halign(gtk::Align::Center);
    let corner = size * 27 / 100;
    for (h, v, s) in [(gtk::Align::Start, gtk::Align::Start, corner), (gtk::Align::End, gtk::Align::Start, corner), (gtk::Align::Start, gtk::Align::End, corner), (gtk::Align::End, gtk::Align::End, corner / 2)] {
        let b = ui::block(s, s);
        b.set_halign(h);
        b.set_valign(v);
        // The small square sits in from the corner, as on a real code.
        let m = if s == corner { size / 14 } else { size / 5 };
        b.set_margin_start(m);
        b.set_margin_end(m);
        b.set_margin_top(m);
        b.set_margin_bottom(m);
        o.add_overlay(&b);
    }
    o
}

/// The sign-in code: pasted, or read from an image of it (a photo of the kit, a screenshot of the other device).
fn scan_page(flow: &Rc<Flow>) -> adw::NavigationPage {
    let content = vbox(14);
    let list = boxed_list();
    let pasted = adw::EntryRow::new();
    pasted.set_title("Paste the code");
    pasted.add_css_class("monospace");
    list.append(&pasted);
    content.append(&list);
    let image = pill("Choose an image of the code…", false);
    content.append(&image);
    let error = ui::note("error");
    content.append(&error);
    let actions = vbox(10);
    let use_it = pill("Use this code", true);
    actions.append(&use_it);
    let submit = {
        let (f, error) = (flow.clone(), error.clone());
        Rc::new(move |code: &str| {
            let Some(d) = plaintext_ffi::parse_device_code(code.trim().to_string()) else {
                return set_note(&error, Some("That isn't a Plaintext sign-in code."));
            };
            let addr = match plaintext_ffi::server_address(d.server.clone()) {
                Ok(a) => a,
                Err(e) => return set_note(&error, Some(&error_text(&e))),
            };
            *f.server.borrow_mut() = addr.url;
            *f.username.borrow_mut() = d.username;
            *f.secret_key.borrow_mut() = Zeroizing::new(d.secret_key);
            f.pop();
            f.push(&password_page(&f));
        })
    };
    let (s, p) = (submit.clone(), pasted.clone());
    use_it.connect_clicked(move |_| s(&p.text()));
    let s = submit.clone();
    pasted.connect_entry_activated(move |e| s(&e.text()));
    let (s, error) = (submit.clone(), error.clone());
    image.connect_clicked(move |b| {
        let (s, error) = (s.clone(), error.clone());
        crate::kit::choose_qr_image(b, move |code| match code {
            Some(code) => s(&code),
            None => set_note(&error, Some("There's no QR code in that image.")),
        });
    });
    let e = pasted.clone();
    let page = step("Sign in from another device", "Paste the code from your Emergency Kit or from a signed-in device under Settings → Add a device, or pick a photo or screenshot of it.", &content, &actions, true, "scan");
    page.connect_shown(move |_| {
        e.grab_focus();
    });
    page
}

fn secret_key_page(flow: &Rc<Flow>) -> adw::NavigationPage {
    let content = vbox(14);
    let list = boxed_list();
    let key = adw::EntryRow::new();
    key.set_title("Secret Key");
    key.add_css_class("monospace");
    list.append(&key);
    content.append(&list);
    let error = ui::note("error");
    content.append(&error);
    let actions = vbox(10);
    let next = pill("Continue", true);
    next.set_sensitive(false);
    actions.append(&next);
    let n = next.clone();
    key.connect_changed(move |e| n.set_sensitive(e.text().len() >= 10));
    let go = {
        let (f, key, error) = (flow.clone(), key.downgrade(), error.clone());
        Rc::new(move || match plaintext_ffi::normalize_secret_key(key.upgrade().map(|k| k.text().to_string()).unwrap_or_default()) {
            Ok(sk) => {
                set_note(&error, None);
                *f.secret_key.borrow_mut() = Zeroizing::new(sk);
                f.push(&password_page(&f));
            }
            Err(e) => set_note(&error, Some(&error_text(&e))),
        })
    };
    let g = go.clone();
    next.connect_clicked(move |_| g());
    key.connect_entry_activated(move |_| go());
    let page = step("Enter your Secret Key", "It's on your Emergency Kit and starts with A1. Dashes and capitals don't matter.", &content, &actions, true, "secret-key");
    let e = key.clone();
    page.connect_shown(move |_| {
        e.grab_focus();
    });
    page
}

fn password_page(flow: &Rc<Flow>) -> adw::NavigationPage {
    let content = vbox(14);
    let list = boxed_list();
    let password = adw::PasswordEntryRow::new();
    password.set_title("Password");
    list.append(&password);
    content.append(&list);
    if plaintext_ffi::server_address(flow.server.borrow().clone()).is_ok_and(|a| a.insecure) {
        content.append(&label("Without https, anyone on your network can see which server you use.", &["warning-note"]));
    }
    let error = ui::note("error");
    content.append(&error);
    let key_slot = vbox(0);
    content.append(&key_slot);
    let actions = vbox(10);
    let sign_in = pill("Sign in", true);
    actions.append(&sign_in);
    let go = {
        let (f, password, error, sign_in, list, key_slot, actions) =
            (flow.clone(), password.downgrade(), error.clone(), sign_in.downgrade(), list.downgrade(), key_slot.clone(), actions.downgrade());
        Rc::new(move || {
            let (Some(password), Some(sign_in), Some(list), Some(actions)) = (password.upgrade(), sign_in.upgrade(), list.upgrade(), actions.upgrade()) else {
                return;
            };
            if password.text().is_empty() || !sign_in.is_sensitive() {
                return;
            }
            set_note(&error, None);
            busy(&sign_in, "Signing in");
            let (server, sk, pw) = (f.server.borrow().clone(), f.secret_key.borrow().to_string(), Zeroizing::new(password.text().to_string()));
            let (f, password, error, sign_in, list, key_slot, actions) = (f.clone(), password.clone(), error.clone(), sign_in.clone(), list.clone(), key_slot.clone(), actions.clone());
            glib::spawn_future_local(async move {
                let sk2 = sk.clone();
                let r = f.model.add_account(move |c| c.login(server, sk2, pw.to_string()), move |r: &LoginResult| (r.account.clone(), sk, Some(r.unlock.clone()))).await;
                unbusy(&sign_in);
                password.set_text("");
                match r {
                    Ok(r) => {
                        *f.login.borrow_mut() = Some(r);
                        f.push(&fingerprint_page(&f));
                    }
                    Err(PlaintextError::KeyNeeded) => {
                        *f.model.key_page.borrow_mut() = f.model.core.pending_key_page();
                        list.set_visible(false);
                        actions.set_visible(false);
                        let f2 = f.clone();
                        let finish: KeyFinish = Rc::new(move |how| {
                            let f = f2.clone();
                            Box::pin(async move {
                                let sk = f.secret_key.borrow().to_string();
                                let r = f.model.add_account(how, move |r: &LoginResult| (r.account.clone(), sk, Some(r.unlock.clone()))).await?;
                                *f.login.borrow_mut() = Some(r);
                                f.push(&fingerprint_page(&f));
                                Ok(())
                            })
                        });
                        // Weak: the key step's Cancel button is inside these.
                        let (l2, a2, ks) = (list.downgrade(), actions.downgrade(), key_slot.downgrade());
                        let cancel = Rc::new(move || {
                            let (Some(l2), Some(a2), Some(ks)) = (l2.upgrade(), a2.upgrade(), ks.upgrade()) else { return };
                            l2.set_visible(true);
                            a2.set_visible(true);
                            while let Some(c) = ks.first_child() {
                                ks.remove(&c);
                            }
                        });
                        key_slot.append(&key_step(&f.model, finish, cancel));
                    }
                    Err(e) => set_note(&error, Some(&setup_error(&e, false))),
                }
            });
        })
    };
    let g = go.clone();
    sign_in.connect_clicked(move |_| g());
    password.connect_entry_activated(move |_| go());
    let label_text = crate::model::account_label(&flow.server.borrow(), &flow.username.borrow());
    let page = step("Enter your password", &label_text, &content, &actions, true, "password");
    let e = password.clone();
    page.connect_shown(move |_| {
        e.grab_focus();
    });
    page
}

/// How a sign-in waiting for the security key finishes: the key's answer, the approval page's, or a recovery code.
pub type Finish = Box<dyn FnOnce(&plaintext_ffi::PlaintextApp) -> Result<LoginResult, PlaintextError> + Send>;
pub type KeyFinish = Rc<dyn Fn(Finish) -> Pin<Box<dyn Future<Output = Result<(), PlaintextError>>>>>;

thread_local! {
    /// A key being asked by any sign-in's key step. A touch still waiting can't be called off, so after Cancel or a lock
    /// a new sign-in's step waits for it rather than meeting a busy key (as the Mac's `usbAsking`).
    static KEY_ASKING: Cell<bool> = const { Cell::new(false) };
}

/// A sign-in waiting for the account's security key: this computer asks the key once it's plugged in (a touch, and its
/// PIN only if it wants it for every use), as the CLI does. Or the server's page in the browser asks it, then Continue
/// finishes here, unless the account refuses the page. Or a recovery code.
pub fn key_step(model: &Rc<Model>, finish: KeyFinish, on_cancel: Rc<dyn Fn()>) -> gtk::Box {
    let b = vbox(12);
    b.append(&label("This account needs your security key to sign in on this computer.", &["heading"]));
    // None of the account's keys was added for this address: the key can't answer here, so it isn't asked.
    let request = model.core.pending_key_request();
    let direct = model.core.pending_direct_only();
    let use_key = pill("Use my security key", true);
    let pin_list = boxed_list();
    let pin = adw::PasswordEntryRow::new();
    pin.set_title("Security key PIN");
    pin_list.append(&pin);
    pin_list.set_visible(false);
    let error = ui::note("error");
    if request.is_ok() {
        b.append(&use_key);
        b.append(&label("Plug it in, and touch it when it blinks.", &["muted", "caption"]));
        b.append(&pin_list);
    }
    b.append(&error);
    if let Err(e) = &request {
        set_note(&error, Some(&error_text(e)));
    }
    let approve = ui::button("Approve on my server's page instead", &["pill"]);
    if direct {
        b.append(&label("This account refuses sign-ins approved on your server's page, so only your key or one of your recovery codes signs in here.", &["muted", "caption"]));
    } else {
        b.append(&approve);
        b.append(&label(
            "That opens a page on your server in the browser, which asks your key. Then come back here and continue. Only approve a sign-in you just started yourself. Because that page could be sent to you by someone else, this computer will ask for the key again at its next sign-in.",
            &["muted", "caption"],
        ));
    }
    let list = boxed_list();
    let code = adw::EntryRow::new();
    code.set_title(if direct { "Recovery code" } else { "Or a recovery code" });
    list.append(&code);
    b.append(&list);
    let row = hbox(10);
    let cancel = ui::button("Cancel", &["pill"]);
    let cont = pill("Continue", false);
    cont.set_hexpand(true);
    row.append(&cancel);
    row.append(&cont);
    b.append(&row);
    // Cleared by Cancel or a finished sign-in: a touch still waiting (it can't be called off) then finishes nothing.
    let alive = Rc::new(Cell::new(true));
    // The page's browser asks the key itself from then on: this computer no longer asks it by itself as well.
    let paged = Rc::new(Cell::new(false));
    let (m, pg) = (model.clone(), paged.clone());
    approve.connect_clicked(move |b| {
        pg.set(true);
        if let Some(page) = m.key_page.borrow().clone() {
            if crate::ui::appimage_launch(&page) {
                return;
            }
            let win = b.root().and_downcast::<gtk::Window>();
            gtk::UriLauncher::new(&page).launch(win.as_ref(), gtk::gio::Cancellable::NONE, |_| {});
        }
    });
    let (m, a) = (model.clone(), alive.clone());
    cancel.connect_clicked(move |_| {
        a.set(false);
        m.cancel_key_step();
        on_cancel();
    });
    // Set by each ask, cleared once no key is plugged in: the key is asked by itself once per plug-in.
    let asked = Rc::new(Cell::new(false));
    let can_ask = request.is_ok();
    let ask: Rc<dyn Fn()> = {
        let (m, finish, alive, asked, error, pin, pin_list, use_key, cont, cancel) =
            (model.clone(), finish.clone(), alive.clone(), asked.clone(), error.clone(), pin.downgrade(), pin_list.downgrade(), use_key.downgrade(), cont.downgrade(), cancel.downgrade());
        Rc::new(move || {
            let (Ok(req), Some(pin), Some(pin_list), Some(use_key), Some(cont), Some(cancel)) =
                (&request, pin.upgrade(), pin_list.upgrade(), use_key.upgrade(), cont.upgrade(), cancel.upgrade())
            else {
                return;
            };
            // Busy asking already, or finishing with Continue.
            if !use_key.is_sensitive() {
                return;
            }
            if KEY_ASKING.get() {
                set_note(&error, Some("Your security key is still busy with an earlier sign-in. Touch it or wait a moment, then try again."));
                return;
            }
            asked.set(true);
            KEY_ASKING.set(true);
            busy(&use_key, "Waiting for your key");
            cont.set_sensitive(false);
            set_note(&error, None);
            let p = Zeroizing::new(pin.text().to_string());
            let page = m.key_page.borrow().clone();
            let (rp, creds, cd) = (req.rp_id.clone(), req.credential_ids.clone(), req.client_data.clone());
            let (m, finish, alive, error, pin, pin_list, use_key) = (m.clone(), finish.clone(), alive.clone(), error.clone(), pin.clone(), pin_list.clone(), use_key.clone());
            glib::spawn_future_local(async move {
                let touched = gtk::gio::spawn_blocking(move || plaintext_ffi::usb_key::sign_in(&rp, &creds, &cd, Some(p.as_str()).filter(|p| !p.is_empty())))
                    .await
                    .unwrap_or_else(|_| Err("The security key couldn't be asked.".into()));
                KEY_ASKING.set(false);
                let r = match touched {
                    // Cancelled or locked meanwhile, or another sign-in waits now: this one is gone.
                    _ if !alive.get() || page.is_none() || *m.key_page.borrow() != page => return,
                    Ok(plaintext_ffi::UsbKeyAnswer { credential_id: id, auth_data, signature }) => {
                        // Not while the server answers: a cancelled sign-in would still finish.
                        cancel.set_sensitive(false);
                        let r = finish(Box::new(move |c: &plaintext_ffi::PlaintextApp| c.finish_login_with_key(id, auth_data, signature, None))).await;
                        cancel.set_sensitive(true);
                        r.map_err(|e| error_text(&e))
                    }
                    Err(e) => Err(e),
                };
                unbusy(&use_key);
                cont.set_sensitive(true);
                pin.set_text("");
                match r {
                    Ok(()) => alive.set(false),
                    Err(e) => {
                        if e == plaintext_ffi::usb_key::NEEDS_PIN {
                            pin_list.set_visible(true);
                            pin.grab_focus();
                        }
                        set_note(&error, Some(&e));
                    }
                }
            });
        })
    };
    let a = ask.clone();
    use_key.connect_clicked(move |_| a());
    let a = ask.clone();
    pin.connect_entry_activated(move |_| a());
    let (a, uk, ck) = (alive.clone(), use_key.downgrade(), cancel.downgrade());
    cont.connect_clicked(move |b| {
        busy(b, "Signing in");
        // Not while the server answers: a cancelled sign-in would still finish.
        let others: Vec<gtk::Button> = [uk.upgrade(), ck.upgrade()].into_iter().flatten().collect();
        for o in &others {
            o.set_sensitive(false);
        }
        set_note(&error, None);
        let c = code.text().trim().to_string();
        let code = (!c.is_empty()).then_some(c);
        let fut = finish(Box::new(move |app: &plaintext_ffi::PlaintextApp| app.finish_login(code)));
        let (b, error, a) = (b.clone(), error.clone(), a.clone());
        glib::spawn_future_local(async move {
            let r = fut.await;
            unbusy(&b);
            for o in &others {
                o.set_sensitive(true);
            }
            match r {
                Ok(()) => a.set(false),
                Err(e) => set_note(&error, Some(&error_text(&e))),
            }
        });
    });
    // Asked right away when a key is plugged in already, else as soon as one is (the caption says so), rather than saying
    // at once that none is. By itself once per plug-in (after a failed ask, the button asks again). Checked about once a
    // second, off the main thread and only while nothing is asked, until the step goes (Cancel, a finished sign-in or a
    // lock) or the server's page is opened. A key just plugged in is asked at the next check, once the system has set it
    // up.
    // ponytail: only whether any key is plugged in, so a second key plugged in beside one that failed waits for the
    // button; count the keys if that matters.
    if can_ask {
        let (m, uk, pin) = (model.clone(), use_key.downgrade(), pin.downgrade());
        let page = model.key_page.borrow().clone();
        glib::spawn_future_local(async move {
            let mut before: Option<bool> = None;
            loop {
                let gone = || !alive.get() || paged.get() || page.is_none() || *m.key_page.borrow() != page;
                let Some(idle) = uk.upgrade().map(|b| b.is_sensitive()) else { return };
                if gone() {
                    return;
                }
                // Not while another step's touch still waits: asked once it's over.
                if idle && !KEY_ASKING.get() {
                    let here = gtk::gio::spawn_blocking(plaintext_ffi::usb_key::present).await.unwrap_or(false);
                    if gone() {
                        return;
                    }
                    // Seen first at this check (not already there when the step showed): asked at the next.
                    let fresh = before.replace(here) == Some(false);
                    // Not with a PIN half typed: the ask would spend one of the key's tries on it.
                    let typing = pin.upgrade().is_some_and(|p| !p.text().is_empty());
                    if plugged_in(here, &asked) && !fresh && !typing && !KEY_ASKING.get() {
                        ask();
                    }
                }
                glib::timeout_future_seconds(1).await;
            }
        });
    }
    b
}

/// Whether the key step asks by itself, with a key `here` or not: once per plug-in (each ask sets `asked`, which is
/// cleared once no key is plugged in).
fn plugged_in(here: bool, asked: &Cell<bool>) -> bool {
    if !here {
        asked.set(false);
    }
    here && !asked.get()
}

#[cfg(test)]
mod tests {
    use super::plugged_in;
    use std::cell::Cell;

    #[test]
    fn asks_by_itself_once_per_plug_in() {
        let asked = Cell::new(false);
        // Nothing plugged in: no ask, so no "no key" error.
        assert!(!plugged_in(false, &asked));
        // Plugged in: asked once; still plugged in after a failed ask, the button asks again.
        assert!(plugged_in(true, &asked));
        asked.set(true);
        assert!(!plugged_in(true, &asked));
        // Plugged in anew: asked again.
        assert!(!plugged_in(false, &asked));
        assert!(plugged_in(true, &asked));
        // A press with no key plugged in (the error after it is fine), then a plug-in: asked.
        asked.set(true);
        assert!(!plugged_in(false, &asked));
        assert!(plugged_in(true, &asked));
    }
}

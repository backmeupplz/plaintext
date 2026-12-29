//! The SSH agent (DESIGN "The SSH agent"): `ssh`, `git` and other programs of this user get signatures from the vaults'
//! SSH keys over a socket. Which keys there are, when to ask and every signature are the shared Rust's
//! (`plaintext_ffi::ssh_agent`), on threads of its own; here are its settings, the unlock and the questions it brings up.

use crate::l10n::{lookup, t, tf};
use crate::model::Model;
use crate::native::Question;
use crate::store::SshAgentSettings;
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::ssh_agent::{SshAgent, SshApproval, SshAsk, SshPrompts, SshSettings};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

thread_local! {
    static AGENT: RefCell<Option<Arc<SshAgent>>> = const { RefCell::new(None) };
    /// Why it isn't answering though it's on, as the settings show it.
    static PROBLEM: RefCell<Option<String>> = const { RefCell::new(None) };
    static APP: RefCell<Option<(Weak<Model>, glib::WeakRef<adw::ApplicationWindow>)>> = const { RefCell::new(None) };
    /// The window was in the tray when a request brought it up: it goes back there once answered.
    static FROM_TRAY: Cell<bool> = const { Cell::new(false) };
}

/// The socket: next to the browser extension's, in this user's runtime folder, or in Flatpak in the part of it the
/// host sees too, at the same path.
pub fn socket() -> std::io::Result<std::path::PathBuf> {
    if let (Some(id), Some(run)) = (std::env::var_os("FLATPAK_ID"), std::env::var_os("XDG_RUNTIME_DIR")) {
        return Ok(std::path::Path::new(&run).join("app").join(id).join("ssh-agent.sock"));
    }
    Ok(crate::store::runtime_dir()?.join("ssh-agent.sock"))
}

pub fn problem() -> Option<String> {
    PROBLEM.with(|p| p.borrow().clone())
}

/// At the app's start.
pub fn start(model: &Rc<Model>, window: &adw::ApplicationWindow) {
    APP.with(|a| a.replace(Some((Rc::downgrade(model), window.downgrade()))));
    apply(model);
}

/// The agent as the settings have it: listening or not, with these keys and this approval.
pub fn apply(model: &Model) {
    let s = model.settings.borrow().ssh_agent.clone();
    PROBLEM.with(|p| p.take());
    if !s.on {
        if let Some(a) = AGENT.with(|a| a.take()) {
            a.stop();
        }
        return;
    }
    if let Some(a) = AGENT.with(|a| a.borrow().clone()) {
        return a.set_settings(settings(&s));
    }
    let agent = SshAgent::new(model.core.clone(), settings(&s), Box::new(Prompts));
    match socket().map_err(|e| e.to_string()).and_then(|p| agent.clone().listen(p.to_string_lossy().into()).map_err(|e| e.to_string())) {
        Ok(()) => {
            AGENT.with(|a| a.replace(Some(agent)));
        }
        Err(e) => {
            PROBLEM.with(|p| p.replace(Some(tf("The SSH agent couldn't start: {why}", &[("why", &lookup(&e))]))));
        }
    }
}

fn settings(s: &SshAgentSettings) -> SshSettings {
    SshSettings { approval: approval(&s.approval), off: s.off.clone(), sig: s.sig.clone() }
}

pub fn approval(s: &str) -> SshApproval {
    match s {
        "once" => SshApproval::Once,
        "never" => SshApproval::Never,
        _ => SshApproval::Always,
    }
}

/// The agent's side of the app, on its own threads: each question goes to the window's thread, and waits.
struct Prompts;

impl SshPrompts for Prompts {
    fn unlock(&self) -> bool {
        on_main(|m, w| async move {
            if crate::native::app_unlocked(&m) {
                return true;
            }
            // Signed out of every account: nothing to unlock, and nothing to offer.
            if m.known().is_empty() {
                return false;
            }
            up(&w);
            if crate::native::unlocked(&m, &w).await.is_err() {
                // The person may still be at it: the window stays.
                FROM_TRAY.set(false);
                return false;
            }
            // The signature it was unlocked for may ask next: the window stays up for that.
            glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                if !crate::native::asking() {
                    down(&m, &w);
                }
            });
            true
        })
    }

    fn allow(&self, ask: SshAsk) -> bool {
        on_main(|m, w| async move {
            if !crate::native::app_unlocked(&m) {
                return false;
            }
            up(&w);
            let detail = if ask.forwarded { t("A server you're connected to is asking, through agent forwarding. Allow it only if you just started something there that needs this key.") } else { "" };
            let ok = crate::native::allowed(&m, &w, &Question { message: &question(&ask), detail, ..Default::default() }, m.epoch(), || false).await.is_ok();
            down(&m, &w);
            ok
        })
    }
}

fn question(a: &SshAsk) -> String {
    let vars: &[(&str, &dyn std::fmt::Display)] = &[("program", &a.program), ("key", &a.key), ("user", &a.user.as_deref().unwrap_or_default())];
    // The system doesn't always say which program it is (in Flatpak, say).
    let named = !a.program.is_empty();
    match (&a.user, a.namespace.as_deref()) {
        (Some(_), _) if !named => tf("Sign in as {user} with your SSH key “{key}”?", vars),
        (_, Some("git")) if !named => tf("Sign a Git commit or tag with your SSH key “{key}”?", vars),
        _ if !named => tf("Use your SSH key “{key}”?", vars),
        (Some(_), _) => tf("Let {program} sign in as {user} with your SSH key “{key}”?", vars),
        (_, Some("git")) => tf("Let {program} sign a Git commit or tag with your SSH key “{key}”?", vars),
        _ => tf("Let {program} use your SSH key “{key}”?", vars),
    }
}

fn up(w: &glib::WeakRef<adw::ApplicationWindow>) {
    if crate::tray::background() && w.upgrade().is_some_and(|w| !w.is_visible()) {
        FROM_TRAY.set(true);
    }
}

fn down(m: &Model, w: &glib::WeakRef<adw::ApplicationWindow>) {
    if FROM_TRAY.replace(false) {
        crate::native::back_to_tray(m, w);
    }
}

/// `f`'s answer from the window's thread; false when the app closes meanwhile.
fn on_main<F: Future<Output = bool> + 'static>(f: impl FnOnce(Rc<Model>, glib::WeakRef<adw::ApplicationWindow>) -> F + Send + 'static) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    glib::MainContext::default().invoke(move || {
        let Some((m, w)) = APP.with(|a| a.borrow().as_ref().and_then(|(m, w)| Some((m.upgrade()?, w.clone())))) else { return };
        glib::spawn_future_local(async move {
            let _ = tx.send(f(m, w).await);
        });
    });
    rx.recv().unwrap_or(false)
}

// ----- Settings -----

const APPROVALS: [&str; 3] = ["", "once", "never"];

/// Settings → SSH agent: on or off, when it asks, how to point ssh at it, and the keys.
pub fn group(model: &Rc<Model>) -> adw::PreferencesGroup {
    let g = crate::settings::group(t("SSH agent"));
    g.set_description(Some(t("ssh, git and other programs can sign in with the SSH keys in your vaults. The private keys never leave Plaintext.")));
    let on = adw::SwitchRow::new();
    on.set_title(t("Use Plaintext as the SSH agent"));
    on.set_active(model.settings.borrow().ssh_agent.on);
    g.add(&on);
    let ask = crate::ui::combo_row();
    ask.set_title(t("Ask before a key is used"));
    ask.set_subtitle(t("What a server you're connected to asks for, through agent forwarding, always asks."));
    ask.set_model(Some(&gtk::StringList::new(&[t("Every time"), t("Once per key, until Plaintext locks"), t("Never ask")])));
    ask.set_selected(APPROVALS.iter().position(|a| *a == model.settings.borrow().ssh_agent.approval).unwrap_or(0) as u32);
    g.add(&ask);
    let keys = adw::ExpanderRow::new();
    keys.set_title(t("Keys"));
    g.add(&keys);
    let setup = adw::ExpanderRow::new();
    setup.set_title(t("Set up ssh and git"));
    if let Ok(path) = socket() {
        let path = path.to_string_lossy();
        setup.add_row(&line_row(model, t("In ~/.ssh/config, for ssh and git:"), &format!("Host *\n    IdentityAgent \"{path}\"")));
        setup.add_row(&line_row(model, t("In ~/.bashrc or ~/.zshrc, for signing Git commits and other programs:"), &format!("export SSH_AUTH_SOCK=\"{path}\"")));
    }
    g.add(&setup);

    let show: Rc<dyn Fn()> = {
        let (m, on, ask, keys, setup) = (model.clone(), on.downgrade(), ask.downgrade(), keys.downgrade(), setup.downgrade());
        Rc::new(move || {
            let (Some(on), Some(ask), Some(keys), Some(setup)) = (on.upgrade(), ask.upgrade(), keys.upgrade(), setup.upgrade()) else { return };
            on.set_subtitle(&glib::markup_escape_text(&problem().unwrap_or_default()));
            let active = m.settings.borrow().ssh_agent.on;
            if !active {
                ask.set_selected(0);
            }
            [ask.upcast_ref::<gtk::Widget>(), keys.upcast_ref(), setup.upcast_ref()].iter().for_each(|w| w.set_visible(active));
        })
    };
    show();
    let (m, s) = (model.clone(), show.clone());
    on.connect_active_notify(move |r| {
        // Either way back to asking every time: a "never" kept while it's off is one another program could turn on.
        let off = std::mem::take(&mut m.settings.borrow_mut().ssh_agent.off);
        m.settings.borrow_mut().ssh_agent = SshAgentSettings { on: r.is_active(), off, ..Default::default() };
        m.save_settings();
        apply(&m);
        s();
    });
    let m = model.clone();
    ask.connect_selected_notify(move |r| {
        let approval = APPROVALS[r.selected() as usize].to_string();
        choose(&m, move |s| s.approval = approval);
    });
    fill_keys(model, &keys);
    g
}

/// A change to what's signed: when to ask, or which keys.
fn choose(model: &Rc<Model>, change: impl FnOnce(&mut SshAgentSettings)) {
    // Kept at once, so two quick changes don't lose one.
    let next = {
        let mut s = model.settings.borrow_mut();
        change(&mut s.ssh_agent);
        s.ssh_agent.clone()
    };
    // In force at once: until it's signed below, it asks every time.
    apply(model);
    let m = model.clone();
    glib::spawn_future_local(async move {
        let (approval, off) = (approval(&next.approval), next.off.clone());
        if let Ok(signed) = m.call(move |c| c.ssh_settings(approval, off)).await {
            let mut s = m.settings.borrow_mut();
            // Changed again meanwhile: that change signs its own.
            if s.ssh_agent.approval == next.approval && s.ssh_agent.off == next.off {
                (s.ssh_agent.off, s.ssh_agent.sig) = (signed.off, signed.sig);
            }
        }
        m.save_settings();
        apply(&m);
    });
}

/// A key per row: on or off, what it is, and its public half to copy.
fn fill_keys(model: &Rc<Model>, list: &adw::ExpanderRow) {
    let (m, list) = (model.clone(), list.downgrade());
    glib::spawn_future_local(async move {
        let keys = m.call(|c| c.ssh_keys()).await;
        let Some(list) = list.upgrade() else { return };
        let count: Rc<dyn Fn()> = {
            let (m, list) = (m.clone(), list.downgrade());
            let ids: Vec<String> = keys.iter().filter(|k| k.problem.is_none()).map(|k| k.fingerprint.clone()).collect();
            Rc::new(move || {
                let Some(list) = list.upgrade() else { return };
                let on = ids.iter().filter(|id| !m.settings.borrow().ssh_agent.off.contains(id)).count();
                list.set_subtitle(&if ids.is_empty() {
                    t("No SSH keys yet. Save one in an SSH Key item.").to_string()
                } else if on > 5 {
                    t("Servers often stop after about 6 keys. Turn off the ones you don't use on this computer.").to_string()
                } else {
                    tf("{on} of {all} on", &[("on", &on), ("all", &ids.len())])
                });
            })
        };
        count();
        for k in keys {
            let row = adw::ActionRow::new();
            row.set_use_markup(false);
            row.set_title(&k.title);
            row.set_subtitle(&k.problem.as_deref().map(lookup).unwrap_or_else(|| format!("{}\n{}", k.algorithm, k.fingerprint)));
            list.add_row(&row);
            if k.problem.is_some() {
                continue;
            }
            let copy = crate::ui::icon_button("edit-copy-symbolic", t("Copy public key"));
            copy.set_valign(gtk::Align::Center);
            let (m2, public) = (m.clone(), k.public_key.clone());
            copy.connect_clicked(move |_| m2.copy(&public, /* i18n */ "Public key", false));
            row.add_suffix(&copy);
            let on = gtk::Switch::new();
            on.set_valign(gtk::Align::Center);
            on.set_active(!m.settings.borrow().ssh_agent.off.contains(&k.fingerprint));
            on.update_property(&[gtk::accessible::Property::Label(&k.title)]);
            let (m2, id, count) = (m.clone(), k.fingerprint.clone(), count.clone());
            on.connect_active_notify(move |r| {
                let (id, on) = (id.clone(), r.is_active());
                choose(&m2, move |s| {
                    s.off.retain(|o| *o != id);
                    if !on {
                        s.off.push(id);
                    }
                });
                count();
            });
            row.add_suffix(&on);
        }
    });
}

/// What to put in a file, with a button that copies it.
fn line_row(model: &Rc<Model>, title: &str, text: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_use_markup(false);
    row.set_title(title);
    row.set_subtitle(text);
    row.set_subtitle_selectable(true);
    row.add_css_class("property");
    let copy = crate::ui::icon_button("edit-copy-symbolic", t("Copy"));
    copy.set_valign(gtk::Align::Center);
    let (m, text) = (model.clone(), text.to_string());
    copy.connect_clicked(move |_| m.copy(&text, /* i18n */ "Text", false));
    row.add_suffix(&copy);
    row
}

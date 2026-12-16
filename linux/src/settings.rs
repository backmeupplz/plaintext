//! Settings: accounts (each opens its own page: the plan, unlocking it, Add a device, the Emergency Kit, changing the
//! password, its devices, signing out), vaults (new, rename, leave), security (fingerprint, face, auto-lock,
//! clipboard), the list's order, import and export, and the share links' page. Sharing and agents are in the sidebar.

use crate::editor::{GenScope, generator};
use crate::fprint::{Outcome, Verify};
use crate::model::{ImportWatch, Model, NEW_VAULT, account_label, count, error_text, grouped, vault_key};
use crate::onboarding::{KeyFinish, fingerprint_missing, key_step, onboarding};
use crate::store::Known;
use crate::ui::{self, boxed_list, label, vbox};
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::{ImportFormat, ImportPart, ImportResult, ImportStage, ImportStep, PlaintextError, PlanInfo, Role};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use zeroize::Zeroizing;

const AUTO_LOCK: [(u32, &str); 6] = [(1, "After 1 minute"), (5, "After 5 minutes"), (10, "After 10 minutes"), (30, "After 30 minutes"), (60, "After 1 hour"), (0, "Only when locked or closed")];
const CLIPBOARD: [(u32, &str); 4] = [(30, "After 30 seconds"), (90, "After 90 seconds"), (180, "After 3 minutes"), (0, "Never")];

pub fn settings(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>) {
    let d = adw::PreferencesDialog::new();
    d.set_title("Settings");
    let page = adw::PreferencesPage::new();
    d.add(&page);

    let accounts = adw::PreferencesGroup::new();
    accounts.set_title("Accounts");
    let account_list = boxed_list();
    accounts.add(&account_list);
    page.add(&accounts);
    let vaults = adw::PreferencesGroup::new();
    vaults.set_title("Vaults");
    let vault_list = boxed_list();
    vaults.add(&vault_list);
    page.add(&vaults);
    let clients = adw::PreferencesGroup::new();
    clients.set_title("Browsers and the CLI");
    clients.set_description(Some(if crate::store::in_snap() {
        "The plaintext CLI in this snap can unlock through this app: run plaintext pair. Plaintext asks you each time it unlocks. Browsers can't reach an app inside a snap, so the Plaintext extension needs one of Plaintext's other Linux packages."
    } else {
        "The Plaintext extension in Chrome, Chromium, Brave, Edge, Vivaldi or Firefox can fill from your vaults through this app, and the plaintext CLI can unlock through it. Pair the extension in its settings, or run plaintext pair. Plaintext asks you each time one of them unlocks."
    }));
    let client_list = boxed_list();
    clients.add(&client_list);
    // Drawn again after what changes them here (an unlock, a sign-out, a new vault, a pairing).
    let refresh: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
    let r2 = Rc::downgrade(&refresh);
    let (m, dd, al, vl, cl) = (model.clone(), d.downgrade(), account_list.downgrade(), vault_list.downgrade(), client_list.downgrade());
    let shown = RefCell::new(String::new());
    *refresh.borrow_mut() = Some(Rc::new(move || {
        let (Some(d), Some(al), Some(vl), Some(cl), Some(again)) = (dd.upgrade(), al.upgrade(), vl.upgrade(), cl.upgrade(), r2.upgrade()) else { return };
        // Drawn again only when what the lists show changed, so a sync doesn't take the focus from a row.
        let key = format!(
            "{:?}{:?}{:?}{:?}",
            m.known().iter().map(|k| (&k.id, m.account(&k.id).map(|a| a.pending))).collect::<Vec<_>>(),
            // New vault, Rename and Leave are greyed out while they run.
            m.running.borrow().keys().filter(|k| k.starts_with("vault")).collect::<std::collections::BTreeSet<_>>(),
            m.vaults.borrow().iter().map(|v| (&v.account_id, &v.id, &v.name, v.item_count, v.role, v.members.len(), v.is_default, v.is_account)).collect::<Vec<_>>(),
            m.settings.borrow().paired.iter().map(|p| (&p.id, &p.name, p.added)).collect::<Vec<_>>()
        );
        if *shown.borrow() == key {
            return;
        }
        *shown.borrow_mut() = key;
        let again: Rc<dyn Fn()> = Rc::new(move || {
            let f = again.borrow().clone();
            if let Some(f) = f {
                f();
            }
        });
        fill_accounts(&d, &m, &al, &again);
        fill_vaults(&m, &vl, &again);
        fill_clients(&m, &cl);
    }));
    let f = refresh.borrow().clone();
    if let Some(f) = f {
        f();
    }
    // Kept as long as the dialog: the lists' rows only hold it weakly. Drawn again when the vaults change meanwhile.
    let r3 = Rc::downgrade(&refresh);
    model.hooks.borrow_mut().settings = Some(Box::new(move || {
        let f = r3.upgrade().and_then(|r| r.borrow().clone());
        if let Some(f) = f {
            f();
        }
    }));
    let (keep, m) = (refresh.clone(), model.clone());
    d.connect_closed(move |_| {
        drop(keep.take());
        m.hooks.borrow_mut().settings = None;
    });

    let security = adw::PreferencesGroup::new();
    security.set_title("Security");
    let finger = adw::SwitchRow::new();
    finger.set_title("Unlock with fingerprint");
    finger.set_active(model.settings.borrow().biometrics);
    finger.set_sensitive(false);
    security.add(&finger);
    {
        let (m, f) = (model.clone(), finger.clone());
        glib::spawn_future_local(async move {
            let s = m.check_fingerprint().await;
            match fingerprint_missing(&m, &s) {
                None => {
                    f.set_sensitive(true);
                    f.set_subtitle("Your session waits in your keyring until a finger you enrolled matches. Your password is never stored.");
                }
                Some(why) => f.set_subtitle(why),
            }
            f.connect_active_notify(move |f| m.biometrics_changed(f.is_active()));
        });
    }
    let face = adw::SwitchRow::new();
    face.set_title("Unlock with face");
    face.set_active(model.settings.borrow().face_unlock);
    face.set_sensitive(false);
    security.add(&face);
    {
        let (m, f) = (model.clone(), face.clone());
        glib::spawn_future_local(async move {
            let why = m.check_face().await;
            let why = why.or((!m.keys.has_secret_service()).then_some("This computer has no keyring (Secret Service, such as GNOME Keyring or KWallet) to keep your session in."));
            match why {
                None => {
                    f.set_sensitive(true);
                    f.set_subtitle("Your system asks who you are: Howdy looks for your face, and the same prompt also takes your computer's password. Your session waits in your keyring until then.");
                }
                // Still shown when on, so it can be turned off.
                Some(why) => {
                    f.set_sensitive(f.is_active());
                    f.set_subtitle(&format!("Uses Howdy. {why}"));
                }
            }
            let off = why.is_some();
            f.connect_active_notify(move |f| {
                m.face_changed(f.is_active());
                // Turned off where it can't work: it can't come back on until it can.
                if off && !f.is_active() {
                    f.set_sensitive(false);
                }
            });
        });
    }
    let lock = ui::combo_row();
    lock.set_title("Lock when idle");
    lock.set_subtitle("Plaintext also locks when you lock the screen.");
    lock.set_model(Some(&gtk::StringList::new(&AUTO_LOCK.map(|a| a.1))));
    let cur = model.settings.borrow().auto_lock_minutes;
    lock.set_selected(AUTO_LOCK.iter().position(|a| a.0 == cur).unwrap_or(2) as u32);
    let m = model.clone();
    lock.connect_selected_notify(move |r| {
        m.settings.borrow_mut().auto_lock_minutes = AUTO_LOCK[r.selected() as usize].0;
        m.save_settings();
    });
    security.add(&lock);
    let clip = ui::combo_row();
    clip.set_title("Clear copied secrets");
    clip.set_model(Some(&gtk::StringList::new(&CLIPBOARD.map(|a| a.1))));
    let cur = model.settings.borrow().clipboard_seconds;
    clip.set_selected(CLIPBOARD.iter().position(|a| a.0 == cur).unwrap_or(1) as u32);
    let m = model.clone();
    clip.connect_selected_notify(move |r| {
        m.settings.borrow_mut().clipboard_seconds = CLIPBOARD[r.selected() as usize].0;
        m.save_settings();
    });
    security.add(&clip);
    page.add(&security);
    page.add(&clients);

    page.add(&quick_group(model));

    let items = adw::PreferencesGroup::new();
    items.set_title("Items");
    let recent = adw::SwitchRow::new();
    recent.set_title("Most recently changed first");
    recent.set_active(model.settings.borrow().sort_recent);
    let m = model.clone();
    recent.connect_active_notify(move |r| {
        m.settings.borrow_mut().sort_recent = r.is_active();
        m.save_settings();
        m.reload();
    });
    items.add(&recent);
    let icons = adw::SwitchRow::new();
    icons.set_title("Website icons");
    icons.set_subtitle("Get each site's icon from the site. Those sites, and your network, can see which ones you have accounts with.");
    icons.set_active(model.settings.borrow().site_icons);
    let m = model.clone();
    icons.connect_active_notify(move |r| m.set_site_icons(r.is_active()));
    items.add(&icons);
    page.add(&items);

    let links = adw::PreferencesGroup::new();
    links.set_title("Share links");
    links.set_description(Some("If you host your own copy of the page that opens share links, put its address here."));
    let link_page = adw::EntryRow::new();
    link_page.set_title("Link page");
    link_page.add_css_class("monospace");
    let default_page = plaintext_ffi::default_link_page();
    let current = model.settings.borrow().link_page.clone();
    link_page.set_text(if current.is_empty() { &default_page } else { &current });
    let m = model.clone();
    link_page.connect_changed(move |e| {
        let v = e.text().trim().to_string();
        m.settings.borrow_mut().link_page = if v == default_page { String::new() } else { v };
        m.save_settings();
    });
    links.add(&link_page);
    page.add(&links);

    let data = adw::PreferencesGroup::new();
    data.set_title("Import and export");
    data.set_description(Some("Bring your items over from 1Password, Bitwarden, KeePass or a browser, or save them as a file another password manager can import."));
    for (title, f) in [("Import…", import_dialog as fn(&gtk::Widget, &Rc<Model>)), ("Export…", export_dialog)] {
        let row = adw::ActionRow::new();
        row.set_title(title);
        row.set_activatable(true);
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let m = model.clone();
        row.connect_activated(move |r| f(r.upcast_ref(), &m));
        data.add(&row);
    }
    page.add(&data);
    d.present(Some(parent));
}

/// What Settings says about the shortcut that opens Quick Access.
pub fn shortcut_text(s: &crate::shortcut::Status) -> String {
    use crate::shortcut::Status;
    match s {
        Status::Asking => "Asking your desktop for a shortcut…".into(),
        Status::Bound(t) if !t.is_empty() => format!("{t} in any app. Change it in your desktop's keyboard settings."),
        Status::Bound(_) => "Set its key in your desktop's keyboard settings, under Plaintext.".into(),
        Status::Unavailable => "Your desktop doesn't let apps add a shortcut. Bind a key to plaintext-desktop --quick-access in its keyboard settings.".into(),
    }
}

/// Quick Access (the tray's menu or a shortcut, quick.rs) and keeping Plaintext in the tray when its window closes.
fn quick_group(model: &Rc<Model>) -> adw::PreferencesGroup {
    let g = group("Quick Access");
    g.set_description(Some("A small search window over your unlocked vaults, to copy a username, password or one-time code into another app. It copies; it can't type into other apps on Linux."));
    let keep = adw::SwitchRow::new();
    keep.set_title("Keep running in the background");
    keep.set_subtitle(if crate::tray::shown() && crate::store::in_snap() {
        "When its window closes, Plaintext stays in the tray, for Quick Access."
    } else if crate::tray::shown() {
        "When its window closes, Plaintext stays in the tray, for Quick Access and the browser extension."
    } else {
        "Your panel shows no tray icons right now, so closing the window quits Plaintext. On GNOME, the AppIndicator extension adds a tray."
    });
    keep.set_active(model.settings.borrow().keep_running);
    let m = model.clone();
    keep.connect_active_notify(move |r| {
        m.settings.borrow_mut().keep_running = r.is_active();
        m.save_settings();
    });
    g.add(&keep);
    // Closing the window used to lock, which locked every paired browser too, though Plaintext was still in the tray to
    // answer them. Off (the default), closing only hides it, still unlocked: the idle time, a screen lock, sleep, Ctrl+L
    // and the tray's Lock still lock (main.rs, `connect_close_request`). It means nothing when closing quits, so it
    // follows the switch above.
    let lock = adw::SwitchRow::new();
    lock.set_title("Lock when the window closes");
    lock.set_subtitle(if crate::store::in_snap() {
        "Off, Plaintext stays unlocked in the tray until the idle time or a screen lock, so Quick Access opens without a prompt."
    } else {
        "Off, Plaintext stays unlocked in the tray until the idle time or a screen lock, so your browser keeps filling."
    });
    lock.set_active(model.settings.borrow().lock_on_close);
    keep.bind_property("active", &lock, "sensitive").sync_create().build();
    let m = model.clone();
    lock.connect_active_notify(move |r| {
        m.settings.borrow_mut().lock_on_close = r.is_active();
        m.save_settings();
    });
    g.add(&lock);
    let key = adw::ActionRow::new();
    key.set_title("Shortcut");
    key.set_subtitle(&shortcut_text(&crate::shortcut::status()));
    key.set_subtitle_selectable(true);
    g.add(&key);
    g
}

/// Each account: its page on activation, then Add account.
fn fill_accounts(d: &adw::PreferencesDialog, model: &Rc<Model>, list: &gtk::ListBox, refresh: &Rc<dyn Fn()>) {
    while let Some(c) = list.first_child() {
        list.remove(&c);
    }
    for k in model.known() {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(&k.username));
        let info = model.account(&k.id);
        let status = match &info {
            None => " · Locked",
            Some(a) if a.pending => " · Changes waiting to sync",
            Some(_) => "",
        };
        row.set_subtitle(&glib::markup_escape_text(&format!("{}{status}", k.host())));
        row.add_prefix(&gtk::Image::from_icon_name("avatar-default-symbolic"));
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        row.set_activatable(true);
        let (m, dd, r) = (model.clone(), d.downgrade(), refresh.clone());
        row.connect_activated(move |_| {
            if let Some(d) = dd.upgrade() {
                d.push_subpage(&account_page(&d, &m, &k, &r));
            }
        });
        list.append(&row);
    }
    let add = adw::ActionRow::new();
    add.set_title("Add account");
    add.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
    add.set_activatable(true);
    let m = model.clone();
    add.connect_activated(move |r| {
        let a = adw::Dialog::new();
        a.set_content_width(520);
        a.set_content_height(680);
        // Escape mustn't skip the Emergency Kit of an account already made: only before that, or when it's done.
        a.set_can_close(false);
        let m2 = m.clone();
        a.connect_close_attempt(move |a| {
            if !m2.setup_pending() {
                a.force_close();
            }
        });
        let a2 = a.downgrade();
        let close: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(a) = a2.upgrade() {
                a.force_close();
            }
        });
        a.set_child(Some(&onboarding(&m, true, false, Some(close))));
        a.present(Some(r));
    });
    list.append(&add);
}

/// The paired browsers and CLIs, each with Remove; hidden when there are none.
fn fill_clients(model: &Rc<Model>, list: &gtk::ListBox) {
    while let Some(c) = list.first_child() {
        list.remove(&c);
    }
    let paired = model.settings.borrow().paired.clone();
    list.set_visible(!paired.is_empty());
    for p in paired {
        let row = adw::ActionRow::new();
        // Named by the program itself: plain text.
        row.set_use_markup(false);
        row.set_title(&p.name);
        row.set_subtitle(&format!("Paired {}", day(p.added)));
        let remove = gtk::Button::with_label("Remove");
        remove.set_valign(gtk::Align::Center);
        remove.update_property(&[gtk::accessible::Property::Label(&format!("Remove {}", p.name))]);
        let m = model.clone();
        remove.connect_clicked(move |_| crate::native::remove(&m, &p.id));
        row.add_suffix(&remove);
        list.append(&row);
    }
}

fn vault_name(name: &str) -> &str {
    if name.is_empty() { "Untitled vault" } else { name }
}

/// Every open account's vaults: Rename for their owners, Leave (which deletes it when nobody else uses it, as the other
/// apps and the CLI say: the list here may not know who joined since the last sync) for all but the default vault,
/// where new items go; then New vault.
fn fill_vaults(model: &Rc<Model>, list: &gtk::ListBox, refresh: &Rc<dyn Fn()>) {
    while let Some(c) = list.first_child() {
        list.remove(&c);
    }
    let multi = model.accounts.borrow().len() > 1;
    for v in model.vaults.borrow().iter().filter(|v| v.role.is_some()) {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(vault_name(&v.name)));
        let role = match v.role {
            Some(Role::Owner) => "Owner",
            Some(Role::Writer) => "Can edit",
            _ => "Can view",
        };
        let mut sub = vec![count(v.item_count, "item", "items"), role.to_string()];
        if v.members.len() > 1 {
            sub.push(count(v.members.len() as u32, "member", "members"));
        }
        if multi && let Some(a) = model.account(&v.account_id) {
            sub.push(account_label(&a.server, &a.username));
        }
        row.set_subtitle(&glib::markup_escape_text(&sub.join(" · ")));
        if v.role == Some(Role::Owner) {
            let b = ui::icon_button("document-edit-symbolic", &format!("Rename {}", vault_name(&v.name)));
            b.set_valign(gtk::Align::Center);
            ui::busy_for(&b, model, &vault_key(&v.account_id, &v.id), "rename", "");
            let (m, v2, r) = (model.clone(), v.clone(), refresh.clone());
            b.connect_clicked(move |b| {
                let (m2, v3, r2) = (m.clone(), v2.clone(), r.clone());
                name_dialog(b, "Rename vault", "Save", &v2.name, None, move |_, name| {
                    let r3 = r2.clone();
                    m2.rename_vault(&v3.account_id, &v3.id, &name, move |_| r3());
                });
            });
            row.add_suffix(&b);
        }
        if !v.is_default && !v.is_account {
            let b = ui::icon_button("application-exit-symbolic", &format!("Leave {}", vault_name(&v.name)));
            b.set_valign(gtk::Align::Center);
            let (m, v2, r) = (model.clone(), v.clone(), refresh.clone());
            ui::busy_for(&b, model, &vault_key(&v.account_id, &v.id), "leave", "");
            b.connect_clicked(move |b| leave(b, &m, &v2.account_id, &v2.id, r.clone()));
            row.add_suffix(&b);
        }
        list.append(&row);
    }
    let add = adw::ActionRow::new();
    add.set_title("New vault");
    add.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
    add.set_activatable(true);
    add.set_sensitive(!model.accounts.borrow().is_empty() && !model.is_running(NEW_VAULT));
    let (m, r) = (model.clone(), refresh.clone());
    add.connect_activated(move |row| {
        let accounts: Vec<(String, String)> = m.accounts.borrow().iter().map(|a| (a.id.clone(), account_label(&a.server, &a.username))).collect();
        let (m2, r2) = (m.clone(), r.clone());
        name_dialog(row, "New vault", "Create", "", Some(accounts), move |account, name| {
            let r3 = r2.clone();
            m2.create_vault(&account, &name, move |_, _| r3());
        });
    });
    list.append(&add);
}

/// A name for a vault (and its account, when `accounts` lists more than one); `done` gets the account id and the name.
pub fn name_dialog(parent: &impl IsA<gtk::Widget>, title: &str, yes: &str, current: &str, accounts: Option<Vec<(String, String)>>, done: impl Fn(String, String) + 'static) {
    let d = adw::AlertDialog::new(Some(title), None);
    let list = boxed_list();
    let name = adw::EntryRow::new();
    name.set_title("Name");
    name.set_text(current);
    list.append(&name);
    let accounts = accounts.unwrap_or_default();
    let pick = ui::combo_row();
    if accounts.len() > 1 {
        pick.set_title("Account");
        pick.set_model(Some(&gtk::StringList::new(&accounts.iter().map(|a| a.1.as_str()).collect::<Vec<_>>())));
        list.append(&pick);
    }
    d.set_extra_child(Some(&list));
    d.add_response("cancel", "Cancel");
    d.add_response("yes", yes);
    d.set_response_appearance("yes", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("yes"));
    d.set_close_response("cancel");
    name.set_activates_default(true);
    d.set_response_enabled("yes", false);
    let (dd, current) = (d.downgrade(), current.trim().to_string());
    name.connect_changed(move |e| {
        if let Some(d) = dd.upgrade() {
            d.set_response_enabled("yes", !e.text().trim().is_empty() && e.text().trim() != current);
        }
    });
    let (n, p) = (name.clone(), pick.clone());
    d.connect_response(Some("yes"), move |_, _| {
        let account = accounts.get(p.selected() as usize).or(accounts.first()).map(|a| a.0.clone()).unwrap_or_default();
        done(account, n.text().trim().to_string());
    });
    d.present(Some(parent));
    name.grab_focus();
}

/// Ask what leaving would do, then confirm in the CLI's words. Also on the vault's page and on a sync problem naming
/// it (`parent` there is the banner).
pub fn leave(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>, account: &str, vault: &str, refresh: Rc<dyn Fn()>) {
    // The button is redrawn meanwhile (greyed out, below, or as the vault page's members load): the dialog goes on
    // the window then.
    let (m, a, v, r, p, root) = (model.clone(), account.to_string(), vault.to_string(), refresh, parent.upcast_ref::<gtk::Widget>().downgrade(), parent.root().map(|w| w.upcast::<gtk::Widget>().downgrade()));
    // Greys out its Leave and Rename buttons meanwhile (not the banner: another message may come up on it).
    let key = vault_key(account, vault);
    if !model.hold(&key, "leave") {
        return;
    }
    let e = model.epoch();
    glib::spawn_future_local(async move {
        let (a2, v2) = (a.clone(), v.clone());
        let c = m.call(move |c| c.leave_check(a2, v2)).await;
        m.release(&key);
        if m.epoch() != e {
            return;
        }
        let Some(p) = p.upgrade().filter(|p| p.root().is_some()).or_else(|| root.and_then(|w| w.upgrade())) else { return };
        let c = match c {
            Ok(c) => c,
            Err(x) => return m.show(&x),
        };
        // Left or gone meanwhile (a sync, or a Leave from elsewhere): nothing to ask about, as on Android.
        if m.vault(&a, &v).is_none() && !m.is_problem_vault(&a, &v) {
            return;
        }
        // None for a vault this device can't open: its id says which one (the banner that offered it is gone).
        let n = c.name.as_deref().map_or("this vault", vault_name).to_string();
        let mut text = if c.name.is_none() { format!("Vault {v}. ") } else { String::new() };
        text += "This takes you and your agents out of the vault. If nobody else uses it, it's deleted with everything in it.";
        if c.only_owner {
            text += " You're its only owner: the others keep it, but nobody can add people to it or replace its key any more.";
        }
        if c.may_delete {
            text += " It counts against your storage: if none of the others has room for it, it's deleted for everyone.";
        }
        if c.unsent {
            text += " Changes to it that haven't reached the server yet are lost.";
        }
        ui::confirm(&p, &format!("Leave {n}?"), &text, "Leave vault", move || {
            let r = r.clone();
            m.leave_vault(&a, &v, &n, move |_| r());
        });
    });
}

/// "Trial, until Dec 29, 2026" or "Personal, ended Dec 29, 2026".
fn plan_text(p: &PlanInfo) -> String {
    let mut c = p.name.chars();
    let name: String = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
    let Some(until) = p.until else { return name };
    format!("{name}, {} {}", if p.lapsed { "ended" } else { "until" }, day(until))
}

/// A row opening `url` (only an https:// one) in the browser: `title`, and "<prefix> <its host>" under it.
pub fn link_row(title: &str, prefix: &str, url: String) -> Option<adw::ActionRow> {
    let host = url.strip_prefix("https://")?.split(['/', '?', '#']).next().unwrap_or_default().to_string();
    let row = adw::ActionRow::new();
    row.set_title(title);
    row.set_subtitle(&glib::markup_escape_text(&format!("{prefix} {host}")));
    row.add_suffix(&gtk::Image::from_icon_name("adw-external-link-symbolic"));
    row.set_activatable(true);
    row.connect_activated(move |r| ui::open_url(r, &url));
    Some(row)
}

/// "Dec 29, 2026", from seconds since 1970.
pub fn day(seconds: u64) -> String {
    glib::DateTime::from_unix_local(seconds as i64).and_then(|d| d.format("%b %-d, %Y")).map(|s| s.to_string()).unwrap_or_default()
}

fn info_row(title: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(title);
    row.set_subtitle(&glib::markup_escape_text(value));
    row.set_subtitle_selectable(true);
    row.add_css_class("property");
    row
}

pub fn group(title: &str) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::new();
    g.set_title(title);
    g
}

/// One account's page, as Android's and Windows' account screens. Drawn again after an unlock, so a locked account
/// opens here with its password (and its security key, when it asks for one).
fn account_page(d: &adw::PreferencesDialog, model: &Rc<Model>, k: &Known, refresh: &Rc<dyn Fn()>) -> adw::NavigationPage {
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    let page = adw::NavigationPage::new(&tv, &k.username);
    let fill: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
    let f2 = Rc::downgrade(&fill);
    let (m, kk, tv2, dd, r) = (model.clone(), k.clone(), tv.downgrade(), d.downgrade(), refresh.clone());
    // A check or a code still up when the page goes: stopped and hidden with it.
    let verify: Rc<RefCell<Option<Verify>>> = Rc::default();
    let keying = Rc::new(std::cell::Cell::new(false));
    let (v2, k2) = (verify.clone(), keying.clone());
    *fill.borrow_mut() = Some(Rc::new(move || {
        let (Some(tv), Some(d), Some(f)) = (tv2.upgrade(), dd.upgrade(), f2.upgrade()) else { return };
        let again: Rc<dyn Fn()> = Rc::new(move || {
            let g = f.borrow().clone();
            if let Some(g) = g {
                g();
            }
        });
        let c = account_content(&d, &m, &kk, &r, &again, &v2, &k2);
        tv.set_content(Some(&c));
        // The old content (the password row after an unlock) took the focus with it, and Escape with that.
        if tv.root().is_some_and(|w| w.focus().is_none_or(|f| !f.is_ancestor(&tv))) {
            c.child_focus(gtk::DirectionType::TabForward);
        }
    }));
    let f = fill.borrow().clone();
    if let Some(f) = f {
        f();
    }
    let m = model.clone();
    let stop = Rc::new(move || {
        // A fingerprint check left running keeps the reader from everything else.
        if let Some(v) = verify.borrow_mut().take() {
            v.cancel();
        }
        // An unlock waiting for the security key ends here, or a later sign-in could finish it.
        if keying.take() {
            m.cancel_key_step();
        }
        drop(fill.take());
    });
    // Back to the list, or Settings closed (a lock, a sign-out, Escape), which doesn't hide the page first.
    let s2 = stop.clone();
    page.connect_hidden(move |_| s2());
    d.connect_closed(move |_| stop());
    page
}

fn account_content(
    d: &adw::PreferencesDialog,
    model: &Rc<Model>,
    k: &Known,
    refresh: &Rc<dyn Fn()>,
    again: &Rc<dyn Fn()>,
    verify: &Rc<RefCell<Option<Verify>>>,
    keying: &Rc<std::cell::Cell<bool>>,
) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::new();
    let info = model.account(&k.id);
    let who = group("Account");
    who.add(&info_row("Username", &k.username));
    who.add(&info_row("Server", &k.server));
    if let Some(a) = &info {
        who.add(&info_row("Your fingerprint", &a.fingerprint));
        if a.admin {
            who.set_description(Some("Server admin"));
        }
    }
    page.add(&who);

    if let Some(plan) = info.as_ref().and_then(|a| a.plan.clone()) {
        let g = group("Plan");
        g.add(&info_row("Plan", &plan_text(&plan)));
        if plan.lapsed {
            g.set_description(Some("This account is read-only until its plan is renewed. You can still read and export items and delete them for good, and new changes wait on this computer until then. If it stays read-only for 12 months with no sign-in, it may be deleted, along with the vaults nobody else uses."));
        }
        // Rust passes on only a Stripe page on Stripe's own host. Linux has no app store between us and paying.
        if let Some(row) = plan.checkout.and_then(|u| link_row("Subscribe", "Pay at", u)) {
            g.add(&row);
        }
        // Rust passes on only Stripe's portal or a store's subscriptions page.
        if let Some(row) = plan.manage.and_then(|u| link_row("Manage subscription", "At", u)) {
            g.add(&row);
        }
        page.add(&g);
    }

    if info.is_none() {
        page.add(&unlock_group(model, k, refresh, again, keying));
    } else {
        page.add(&crate::team::group(model, k, again));
        page.add(&device_group(model, k, verify));
        page.add(&crate::signin_keys::group_for(model, k));
        let g = group("Emergency Kit and password");
        let kit = adw::ActionRow::new();
        kit.set_title("Emergency Kit");
        kit.set_subtitle("Save it as PDF, print it or copy it as text");
        kit.set_activatable(true);
        kit.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let (m, kk) = (model.clone(), k.clone());
        kit.connect_activated(move |b| {
            // Only an open account's: whoever opened another one mustn't read this one's Secret Key.
            if m.locked.get() || m.account(&kk.id).is_none() {
                return;
            }
            match m.keys.secret_key(&kk.id) {
                Some(sk) => kit_dialog(b, &m, &sk, &kk.server, &kk.username),
                None => m.say("This computer lost its copy of the Secret Key. Sign in again with your Emergency Kit."),
            }
        });
        g.add(&kit);
        let change = adw::ActionRow::new();
        change.set_title("Change password");
        change.set_activatable(true);
        change.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let (m, kk) = (model.clone(), k.clone());
        let a = again.clone();
        change.connect_activated(move |b| change_password(b, &m, &kk, &a));
        g.add(&change);
        page.add(&g);
        page.add(&sessions_group(model, k));
    }

    let out = group("");
    let b = ui::button("Sign out of this account", &["destructive-action", "pill"]);
    b.set_halign(gtk::Align::Center);
    let (m, kk, dd) = (model.clone(), k.clone(), d.downgrade());
    b.connect_clicked(move |b| {
        let (m, id, dd) = (m.clone(), kk.id.clone(), dd.clone());
        ui::confirm(
            b,
            &format!("Sign out of {}?", kk.name()),
            "This computer forgets the account and its Secret Key. Signing in again needs your password and Emergency Kit.",
            "Sign out",
            move || {
                if let Some(dd) = dd.upgrade() {
                    dd.close();
                }
                m.sign_out(&id);
            },
        );
    });
    out.add(&b);
    // Only while it's open: deleting needs its session, and whoever opened another account mustn't delete this one.
    if info.is_some() {
        let del = ui::button("Delete account", &["flat", "error"]);
        del.set_halign(gtk::Align::Center);
        del.set_margin_top(6);
        let (m, kk, dd) = (model.clone(), k.clone(), d.downgrade());
        del.connect_clicked(move |b| {
            if m.locked.get() || m.account(&kk.id).is_none() {
                return;
            }
            if m.keys.secret_key(&kk.id).is_none() {
                return m.say("This computer lost its copy of the Secret Key. Sign in again with your Emergency Kit.");
            }
            delete_account(b, &m, &kk, dd.clone());
        });
        out.add(&del);
    }
    page.add(&out);
    page
}

/// What deleting an account says goes, in the CLI's words (UI.md "Deleting the account"); `billed` is its plan's
/// store, when it has a plan.
fn delete_text(name: &str, plan: Option<Option<&str>>) -> String {
    let mut t = format!(
        "This deletes {name} for good, with its agents, inbox and share links, and every vault nobody else uses. Vaults you share stay with the other members. Nobody can undo this or recover the data."
    );
    match plan {
        None => {}
        Some(Some("play")) => t.push_str("\n\nIts plan ends with it, but its Google Play subscription doesn't: cancel it first in Google Play, or it keeps renewing."),
        Some(Some("apple")) => t.push_str("\n\nIts plan ends with it, but its App Store subscription doesn't: cancel it first in the App Store, or it keeps renewing."),
        Some(_) => t.push_str("\n\nIts plan ends with it, and a subscription is cancelled right away. On Plaintext Cloud, the paid time it had left is refunded if you write to support@borodutch.com from the email address you paid with."),
    }
    t
}

const LIMITED_NOTE: &str = "A shared vault that counts against your storage is deleted for everyone if none of the others has room for it, unless you created it, still own it and this computer can open it: then your account can't be deleted until one of them has room or you remove them.";

pub type PasswordRun = Rc<dyn Fn(Zeroizing<String>) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>>>>>;

/// A dialog that asks for the account's password to confirm `yes`: `text`, then `extra` (shown or hidden by the
/// caller), the password, and the button. `run` gets the password; Ok closes the dialog, Err shows in it. It can't be
/// closed while `run` works, since whether it worked shows here.
#[allow(clippy::too_many_arguments)]
pub fn password_dialog(parent: &impl IsA<gtk::Widget>, title: &str, text: &str, extra: Option<&gtk::Widget>, yes: &str, doing: &'static str, destructive: bool, run: PasswordRun) -> adw::Dialog {
    let d = adw::Dialog::new();
    d.set_title(title);
    d.set_content_width(460);
    let body = vbox(12);
    body.append(&label(text, &[]));
    if let Some(e) = extra {
        body.append(e);
    }
    let list = boxed_list();
    let pw = adw::PasswordEntryRow::new();
    pw.set_title("Password");
    list.append(&pw);
    body.append(&list);
    body.append(&label("Enter this account's password to confirm.", &["muted", "caption"]));
    let error = ui::note("error");
    body.append(&error);
    let go = if destructive { ui::button(yes, &["destructive-action", "pill"]) } else { ui::pill(yes, true) };
    go.set_sensitive(false);
    body.append(&go);
    let g = go.downgrade();
    pw.connect_changed(move |e| {
        // Not while it runs.
        if let Some(g) = g.upgrade().filter(|g| !g.has_css_class("busy")) {
            g.set_sensitive(!e.text().is_empty());
        }
    });
    let g = go.downgrade();
    pw.connect_entry_activated(move |_| {
        if let Some(g) = g.upgrade().filter(|g| g.is_sensitive()) {
            g.emit_clicked();
        }
    });
    let busy = Rc::new(std::cell::Cell::new(false));
    d.set_can_close(false);
    let b2 = busy.clone();
    d.connect_close_attempt(move |d| {
        if !b2.get() {
            d.force_close();
        }
    });
    let (dd, pw_w) = (d.downgrade(), pw.downgrade());
    go.connect_clicked(move |b| {
        let Some(pw) = pw_w.upgrade() else { return };
        if pw.text().is_empty() || busy.get() {
            return;
        }
        busy.set(true);
        ui::busy(b, doing);
        ui::set_note(&error, None);
        let fut = run(Zeroizing::new(pw.text().to_string()));
        pw.set_text("");
        let (dd, error, b, busy, pw) = (dd.clone(), error.clone(), b.clone(), busy.clone(), pw.downgrade());
        glib::spawn_future_local(async move {
            let r = fut.await;
            busy.set(false);
            ui::unbusy(&b);
            // As the field says now: it was emptied, and may have been typed in since.
            b.set_sensitive(pw.upgrade().is_some_and(|p| !p.text().is_empty()));
            match r {
                Ok(()) => {
                    if let Some(d) = dd.upgrade() {
                        d.force_close();
                    }
                }
                Err(t) => ui::set_note(&error, Some(&t)),
            }
        });
    });
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&ui::page_body(&body, 460)));
    d.set_child(Some(&tv));
    d.present(Some(parent));
    pw.grab_focus();
    d
}

/// Delete the account on its server for good, as `plaintext account delete` does (DESIGN "Deleting an account"): the
/// password, then the server's refusal in the dialog, or the account forgotten here as a sign-out does.
fn delete_account(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>, k: &Known, settings: glib::WeakRef<adw::PreferencesDialog>) {
    let plan = model.account(&k.id).and_then(|a| a.plan);
    let limited = label(LIMITED_NOTE, &["muted", "caption"]);
    limited.set_visible(false);
    // Asked fresh, as the CLI does: a restored session guesses until its first sync.
    let (m, id, l) = (model.clone(), k.id.clone(), limited.downgrade());
    glib::spawn_future_local(async move {
        let limited = m.call(move |c| c.storage_limited(id)).await.unwrap_or(false);
        if let Some(l) = l.upgrade() {
            l.set_visible(limited);
        }
    });
    let (m, kk) = (model.clone(), k.clone());
    let run: PasswordRun = Rc::new(move |password| {
        let (m, kk, settings) = (m.clone(), kk.clone(), settings.clone());
        Box::pin(async move {
            let sk = m.keys.secret_key(&kk.id).ok_or("This computer lost its copy of the Secret Key. Sign in again with your Emergency Kit.")?.to_string();
            let e = m.epoch();
            let id = kk.id.clone();
            match m.call(move |c| c.delete_account(id, sk, password.to_string())).await {
                Ok(()) => {
                    // Gone on the server, a lock meanwhile or not: forgotten here too.
                    if let Some(s) = settings.upgrade() {
                        s.close();
                    }
                    m.deleted(&kk.id);
                    m.toast(&format!("Deleted {}", kk.name()));
                    Ok(())
                }
                Err(x) if m.epoch() == e => Err(error_text(&x)),
                Err(_) => Ok(()),
            }
        })
    });
    let text = delete_text(&k.name(), plan.as_ref().map(|p| p.billed.as_deref()));
    password_dialog(parent, "Delete account", &text, Some(limited.upcast_ref()), "Delete account", "Deleting", true, run);
}

/// A locked account: its password, then its security key when it asks for one.
fn unlock_group(model: &Rc<Model>, k: &Known, refresh: &Rc<dyn Fn()>, again: &Rc<dyn Fn()>, keying: &Rc<std::cell::Cell<bool>>) -> adw::PreferencesGroup {
    let g = group("Locked");
    let list = boxed_list();
    let pw = adw::PasswordEntryRow::new();
    pw.set_title(&format!("Password for {}", k.username));
    let go = ui::button("Unlock", &["flat"]);
    go.set_valign(gtk::Align::Center);
    pw.add_suffix(&go);
    list.append(&pw);
    let slot = vbox(10);
    slot.append(&list);
    let error = ui::note("error");
    slot.append(&error);
    g.add(&slot);
    let unlock: Rc<dyn Fn()> = {
        let (m, kk, pw, error, list, slot, refresh, again, keying, go) =
            (model.clone(), k.clone(), pw.downgrade(), error.clone(), list.downgrade(), slot.downgrade(), refresh.clone(), again.clone(), keying.clone(), go.downgrade());
        Rc::new(move || {
            let (Some(pw), Some(list), Some(slot), Some(go)) = (pw.upgrade(), list.upgrade(), slot.upgrade(), go.upgrade()) else { return };
            if pw.text().is_empty() || !pw.is_sensitive() {
                return;
            }
            ui::set_note(&error, None);
            pw.set_sensitive(false);
            ui::busy(&go, "Unlocking");
            let password = Zeroizing::new(pw.text().to_string());
            let (m, kk, error, refresh, again, keying) = (m.clone(), kk.clone(), error.clone(), refresh.clone(), again.clone(), keying.clone());
            glib::spawn_future_local(async move {
                let r = m.unlock(&kk, password.to_string()).await;
                pw.set_sensitive(true);
                ui::unbusy(&go);
                pw.set_text("");
                match r {
                    Ok(()) => {
                        refresh();
                        again();
                    }
                    Err(PlaintextError::KeyNeeded) => {
                        list.set_visible(false);
                        keying.set(true);
                        let (m2, refresh2, again2, k2) = (m.clone(), refresh.clone(), again.clone(), keying.clone());
                        let finish: KeyFinish = Rc::new(move |how| {
                            let (m, refresh, again, keying) = (m2.clone(), refresh2.clone(), again2.clone(), k2.clone());
                            Box::pin(async move {
                                m.finish_unlock(how).await?;
                                keying.set(false);
                                refresh();
                                again();
                                Ok(())
                            })
                        });
                        let (again3, k3) = (again.clone(), keying.clone());
                        let cancel = Rc::new(move || {
                            k3.set(false);
                            again3()
                        });
                        slot.append(&key_step(&m, finish, cancel));
                    }
                    Err(e) => {
                        ui::set_note(&error, Some(&error_text(&e)));
                        pw.grab_focus();
                    }
                }
            });
        })
    };
    let u = unlock.clone();
    pw.connect_entry_activated(move |_| u());
    go.connect_clicked(move |_| unlock());
    ui::focus_when_shown(&g, &pw);
    g
}

/// Add a device: the sign-in code, after a fingerprint where there's a reader; it hides itself after a minute.
fn device_group(model: &Rc<Model>, k: &Known, verify: &Rc<RefCell<Option<Verify>>>) -> adw::PreferencesGroup {
    let g = group("Add a device");
    g.set_description(Some(
        "On the new device, choose Sign in, then Show a code to scan, and scan it here. Or show this computer's code for the new device to scan: choose Scan from another device there. That code holds your Secret Key, so only show it to your own devices.",
    ));
    let b = vbox(10);
    // Stacked: side by side they don't fit a narrow window.
    let buttons = vbox(10);
    let scan = ui::pill("Scan a code on the new device…", false);
    let show = ui::pill("Show the code", false);
    buttons.append(&scan);
    buttons.append(&show);
    buttons.set_halign(gtk::Align::Start);
    let status = label("", &["muted"]);
    status.set_visible(false);
    let code = gtk::DrawingArea::new();
    code.set_content_width(240);
    code.set_content_height(240);
    code.set_halign(gtk::Align::Start);
    code.set_visible(false);
    code.update_property(&[gtk::accessible::Property::Label("Sign-in code")]);
    let text: Rc<RefCell<Option<Zeroizing<String>>>> = Rc::default();
    let t2 = text.clone();
    code.set_draw_func(move |_, cr, w, _| {
        if let Some(t) = t2.borrow().as_ref() {
            crate::kit::draw_qr(cr, t, 0.0, 0.0, w as f64);
        }
    });
    let hide_row = ui::hbox(10);
    let hint = label("It hides itself in a minute.", &["muted", "caption"]);
    hint.set_hexpand(true);
    hint.set_xalign(0.0);
    hide_row.append(&hint);
    let hide = ui::button("Hide it now", &["flat"]);
    hide_row.append(&hide);
    hide_row.set_visible(false);
    b.append(&buttons);
    b.append(&status);
    b.append(&code);
    b.append(&hide_row);
    g.add(&b);
    let hide_now: Rc<dyn Fn()> = {
        let (text, code, hide_row, show) = (text.clone(), code.downgrade(), hide_row.downgrade(), show.downgrade());
        Rc::new(move || {
            text.borrow_mut().take();
            if let (Some(c), Some(h), Some(s)) = (code.upgrade(), hide_row.upgrade(), show.upgrade()) {
                // Hide it now from the keyboard, or the minute ran out while its button had the focus: the focus moves
                // to Show. Not when it's somewhere else, such as a dialog opened over Settings.
                let had = h.root().and_then(|r| r.focus()).is_some_and(|f| f.is_ancestor(&h));
                c.set_visible(false);
                h.set_visible(false);
                s.set_visible(true);
                if had {
                    s.grab_focus();
                }
            }
        })
    };
    let h = hide_now.clone();
    hide.connect_clicked(move |_| h());
    let shown = Rc::new(std::cell::Cell::new(0u32));
    let reveal: Rc<dyn Fn()> = {
        let (m, kk, text, code, hide_row, show, status, shown, hide_now) = (model.clone(), k.clone(), text.clone(), code.downgrade(), hide_row.downgrade(), show.downgrade(), status.downgrade(), shown.clone(), hide_now.clone());
        Rc::new(move || {
            let (Some(code), Some(hide_row), Some(show), Some(status)) = (code.upgrade(), hide_row.upgrade(), show.upgrade(), status.upgrade()) else { return };
            if m.locked.get() || m.account(&kk.id).is_none() {
                return;
            }
            let Some(sk) = m.keys.secret_key(&kk.id) else {
                return m.say("This computer lost its copy of the Secret Key. Sign in again with your Emergency Kit.");
            };
            match m.core.add_device_code(kk.id.clone(), sk.to_string()) {
                Ok(c) => *text.borrow_mut() = Some(Zeroizing::new(c)),
                Err(e) => return m.show(&e),
            }
            status.set_visible(false);
            show.set_visible(false);
            code.set_visible(true);
            code.queue_draw();
            hide_row.set_visible(true);
            // The button that had the focus is gone.
            hide_row.last_child().inspect(|h| {
                h.grab_focus();
            });
            let n = shown.get() + 1;
            shown.set(n);
            let (shown, hide_now) = (shown.clone(), hide_now.clone());
            glib::timeout_add_seconds_local_once(60, move || {
                if shown.get() == n {
                    hide_now();
                }
            });
        })
    };
    // Whoever sits at an unlocked Plaintext mustn't hand the Secret Key out on their own: a finger first where there's
    // a reader, as for the kit's code. `then` runs once it matched (or right away without a reader).
    // Bumped by each check and by Scan: a check that was replaced (cancelled, or answering late) does nothing.
    let current = Rc::new(std::cell::Cell::new(0u32));
    let gate: Rc<dyn Fn(&gtk::Widget, String, Rc<dyn Fn()>)> = {
        let (m, verify, status, current) = (model.clone(), verify.clone(), status.downgrade(), current.clone());
        Rc::new(move |b, prompt, then| {
            let n = current.get() + 1;
            current.set(n);
            // A check still waiting for the other purpose (Show the code, an earlier device) stops: a touch meant for
            // this one mustn't answer that one. The next check waits for the reader to be let go.
            if let Some(v) = verify.borrow_mut().take().filter(Verify::running) {
                v.cancel();
            }
            let (m, verify, status, b, current) = (m.clone(), verify.clone(), status.clone(), b.downgrade(), current.clone());
            glib::spawn_future_local(async move {
                // Not looked at yet, or fprintd didn't answer last time: ask now.
                if m.fingerprint.get().is_none() {
                    if let Some(s) = status.upgrade() {
                        s.set_visible(true);
                        s.set_text("Checking the fingerprint reader…");
                    }
                    m.check_fingerprint().await;
                }
                if let Some(s) = status.upgrade() {
                    s.set_visible(false);
                }
                // Settings closed, the app locked or Scan chosen meanwhile: a check started now would hold the reader with
                // nothing to stop it.
                if m.locked.get() || !b.upgrade().is_some_and(|b| b.is_mapped()) || current.get() != n {
                    return;
                }
                let Some(status) = status.upgrade() else { return };
                // Only a definite no reader (or no finger) opens it without one: fprintd not answering keeps it gated.
                if m.fingerprint.get() == Some(false) {
                    return then();
                }
                status.set_visible(true);
                status.set_text(&prompt);
                let (s1, s2, m2, c1, c2) = (status.clone(), status.clone(), m.clone(), current.clone(), current.clone());
                let started = Verify::start(
                    move |t| {
                        if c1.get() == n {
                            s1.set_text(t)
                        }
                    },
                    move |o| match o {
                        _ if c2.get() != n => {}
                        Outcome::Matched => {
                            s2.set_visible(false);
                            then()
                        }
                        Outcome::Failed(t) => {
                            s2.set_text(&format!("{} Try again, or type the Secret Key from your Emergency Kit on the new device.", crate::fprint::reason(&t)));
                            // Gone, the reader stops gating it (an error from fprintd doesn't count as gone).
                            glib::spawn_future_local(async move {
                                m2.check_fingerprint().await;
                            });
                        }
                        Outcome::Cancelled => s2.set_visible(false),
                    },
                );
                // The slot is the account page's, shared by every account's group: a check another one left running
                // stops, or it would hold the reader and answer this prompt's touch.
                if let Some(old) = verify.borrow_mut().replace(started).filter(Verify::running) {
                    old.cancel();
                }
            });
        })
    };
    let g2 = gate.clone();
    show.connect_clicked(move |b| g2(b.upcast_ref(), "Touch the fingerprint reader to show the code.".into(), reveal.clone()));
    let (m, kk, st, v) = (model.clone(), k.clone(), status.downgrade(), verify.clone());
    scan.connect_clicked(move |b| {
        current.set(current.get() + 1);
        if let Some(s) = st.upgrade() {
            s.set_visible(false);
        }
        // Show the code's check, if it's waiting: a touch while pasting mustn't bring the Secret Key's code up.
        if let Some(v) = v.borrow_mut().take().filter(Verify::running) {
            v.cancel();
        }
        scan_new_device(b, &m, &kk, gate.clone());
    });
    g
}

/// The other way round from Show the code: the new device shows a code (Sign in → Show a code to scan), pasted here or
/// read from a photo or screenshot of it. It names the device asking and where from; once confirmed and a finger
/// matched, the new device gets the username and Secret Key sealed to it, never a session, and still needs the password.
fn scan_new_device(parent: &gtk::Button, model: &Rc<Model>, k: &Known, gate: Rc<dyn Fn(&gtk::Widget, String, Rc<dyn Fn()>)>) {
    let d = adw::Dialog::new();
    d.set_title("Scan a code on the new device");
    d.set_content_width(460);
    let body = vbox(12);
    body.append(&label("On the new device, choose Sign in, then Show a code to scan. Copy that code here, or pick a screenshot or photo of it.", &["muted"]));
    let list = boxed_list();
    let pasted = adw::EntryRow::new();
    pasted.set_title("Paste the code");
    pasted.add_css_class("monospace");
    list.append(&pasted);
    body.append(&list);
    let image = ui::pill("Choose an image of the code…", false);
    body.append(&image);
    let error = ui::note("error");
    body.append(&error);
    let go = ui::pill("Use this code", true);
    body.append(&go);
    let busy = Rc::new(std::cell::Cell::new(false));
    let submit: Rc<dyn Fn(String)> = {
        let (m, kk, dd, error, go, busy, parent) = (model.clone(), k.clone(), d.downgrade(), error.clone(), go.downgrade(), busy.clone(), parent.downgrade());
        Rc::new(move |code: String| {
            let code = code.trim().to_string();
            if busy.get() || code.is_empty() {
                return;
            }
            if !plaintext_ffi::is_pairing_code(code.clone()) {
                return ui::set_note(&error, Some("That isn't a code from a new device's sign-in screen."));
            }
            busy.set(true);
            ui::set_note(&error, None);
            if let Some(g) = go.upgrade() {
                ui::busy(&g, "Checking");
            }
            let (m, kk, dd, error, go, busy, parent, gate) = (m.clone(), kk.clone(), dd.clone(), error.clone(), go.clone(), busy.clone(), parent.clone(), gate.clone());
            let e = m.epoch();
            glib::spawn_future_local(async move {
                let id = kk.id.clone();
                let r = m.call(move |c| c.pairing_request(id, code)).await;
                busy.set(false);
                if let Some(g) = go.upgrade() {
                    ui::unbusy(&g);
                }
                if m.epoch() != e {
                    return;
                }
                let ask = match r {
                    Ok(a) => a,
                    Err(x) => return ui::set_note(&error, Some(&error_text(&x))),
                };
                let Some(parent) = parent.upgrade() else { return };
                if let Some(d) = dd.upgrade() {
                    d.force_close();
                }
                confirm_new_device(&parent, &m, &kk, ask, gate);
            });
        })
    };
    let (s, p) = (submit.clone(), pasted.downgrade());
    go.connect_clicked(move |_| {
        if let Some(p) = p.upgrade() {
            s(p.text().to_string());
        }
    });
    let s = submit.clone();
    pasted.connect_entry_activated(move |e| s(e.text().to_string()));
    let (s, error) = (submit.clone(), error.clone());
    image.connect_clicked(move |b| {
        let (s, error) = (s.clone(), error.clone());
        crate::kit::choose_qr_image(b, move |code| match code {
            Some(code) => s(code),
            None => ui::set_note(&error, Some("There's no QR code in that image.")),
        });
    });
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&ui::page_body(&body, 460)));
    d.set_child(Some(&tv));
    d.present(Some(parent));
    pasted.grab_focus();
}

/// Who asks, said plainly, before the Secret Key goes anywhere.
fn confirm_new_device(parent: &gtk::Button, model: &Rc<Model>, k: &Known, ask: std::sync::Arc<plaintext_ffi::PairingAsk>, gate: Rc<dyn Fn(&gtk::Widget, String, Rc<dyn Fn()>)>) {
    let device = ask.device();
    let ip = ask.ip();
    let body = format!(
        "Only do this for a code on a screen in front of you. Someone who shows you a code, on a call say, is trying to get into your account. That device gets your username and Secret Key, and still needs your password.{}",
        if ip.is_empty() { String::new() } else { format!(" It asked from {ip}.") }
    );
    let (m, kk, p) = (model.clone(), k.clone(), parent.downgrade());
    ui::confirm(parent, &format!("Sign in {device} as {}?", k.name()), &body, "Sign it in", move || {
        let Some(p) = p.upgrade() else { return };
        let prompt = format!("Touch the fingerprint reader to sign in {device}.");
        let (m, kk, ask, device) = (m.clone(), kk.clone(), ask.clone(), device.clone());
        let then: Rc<dyn Fn()> = Rc::new(move || {
            if m.locked.get() || m.account(&kk.id).is_none() {
                return;
            }
            let Some(sk) = m.keys.secret_key(&kk.id) else {
                return m.say("This computer lost its copy of the Secret Key. Sign in again with your Emergency Kit.");
            };
            let (m, ask, device) = (m.clone(), ask.clone(), device.clone());
            let e = m.epoch();
            glib::spawn_future_local(async move {
                let sk = sk.to_string();
                let r = m.call(move |c| c.answer_pairing(ask, sk)).await;
                if m.epoch() != e {
                    return;
                }
                match r {
                    Ok(()) => m.toast(&format!("{device} is signing in: type your password there")),
                    Err(x) => m.show(&x),
                }
            });
        });
        gate(p.upcast_ref(), prompt.clone(), then);
    });
}

/// This account's devices, each but this computer's with Sign out. The list read last shows at once (UI.md: what's
/// known shows at once), and is read again behind it.
fn sessions_group(model: &Rc<Model>, k: &Known) -> adw::PreferencesGroup {
    let g = group("Devices");
    let list = boxed_list();
    g.add(&list);
    let fill: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
    let f2 = Rc::downgrade(&fill);
    // The latest read: an older one finishing after it doesn't bring back a device signed out since.
    let reads = Rc::new(Cell::new(0u32));
    let (m, id, l) = (model.clone(), k.id.clone(), list.downgrade());
    *fill.borrow_mut() = Some(Rc::new(move || {
        let (Some(l), Some(f)) = (l.upgrade(), f2.upgrade()) else { return };
        let read = reads.get() + 1;
        reads.set(read);
        // A device signed out (or Try again) from the keyboard: the focus comes back to the list, not nowhere.
        // (Disabling the clicked button may already have dropped it.) Not on the first fill, before the page is shown.
        let had = l.root().is_some_and(|r| r.focus().is_none_or(|w| w.is_ancestor(&l)));
        let known = m.cache.borrow().sessions.get(&id).cloned();
        match known {
            Some(s) => session_rows(&l, &m, &id, s, &f),
            None => {
                l.remove_all();
                // A device's row: its icon, name and since when, and Sign out.
                ui::skeleton_rows(&l, 3, Some(80));
                // The list's frame too, or a quick read would flash an empty one.
                ui::reveal_later(&l);
            }
        }
        let (m, id, l, reads) = (m.clone(), id.clone(), l.downgrade(), reads.clone());
        let e = m.epoch();
        glib::spawn_future_local(async move {
            let i2 = id.clone();
            let r = m.call(move |c| c.sessions(i2)).await;
            let Some(l) = l.upgrade() else { return };
            if m.epoch() != e || reads.get() != read || m.account(&id).is_none() {
                return;
            }
            let known = m.cache.borrow().sessions.get(&id).cloned();
            match r {
                // Drawn already, from what was kept: drawing it again would only lose the focus.
                Ok(s) if known.as_ref() == Some(&s) => {}
                Ok(s) => {
                    m.cache.borrow_mut().sessions.insert(id.clone(), s.clone());
                    session_rows(&l, &m, &id, s, &f);
                }
                // Reading them again failed: the ones read before stay.
                Err(_) if known.is_some() => {}
                Err(e) => {
                    l.remove_all();
                    l.set_opacity(1.0);
                    let row = adw::ActionRow::new();
                    row.set_title(&glib::markup_escape_text(&error_text(&e)));
                    let retry = ui::button("Try again", &["flat"]);
                    retry.set_valign(gtk::Align::Center);
                    let f = f.clone();
                    retry.connect_clicked(move |_| {
                        let g = f.borrow().clone();
                        if let Some(g) = g {
                            g();
                        }
                    });
                    row.add_suffix(&retry);
                    l.append(&row);
                }
            }
            if had {
                let l2 = l.clone();
                glib::idle_add_local_once(move || {
                    l2.child_focus(gtk::DirectionType::TabForward);
                });
            }
        });
    }));
    let f = fill.borrow().clone();
    if let Some(f) = f {
        f();
    }
    // Kept with the list: its rows hold it only weakly.
    let keep = RefCell::new(Some(fill));
    list.connect_destroy(move |_| drop(keep.take()));
    g
}

/// The devices in `l`, in place of what it showed.
fn session_rows(l: &gtk::ListBox, m: &Rc<Model>, id: &str, sessions: Vec<plaintext_ffi::SessionData>, f: &Rc<RefCell<Option<Rc<dyn Fn()>>>>) {
    l.remove_all();
    l.set_opacity(1.0);
    // This computer's earlier sessions too (the one fingerprint or face unlock keeps, say): signing one out
    // would quietly turn that off.
    let ours = m.settings.borrow().session_ids.get(id).cloned().unwrap_or_default();
    for s in sessions {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(&s.device));
        let here = s.current || ours.contains(&s.id);
        row.set_subtitle(&if s.current { "This computer".to_string() } else if here { "This computer, for unlocking without your password".to_string() } else { format!("Since {}", day(s.created)) });
        row.add_prefix(&gtk::Image::from_icon_name(if here { "computer-symbolic" } else { "phone-symbolic" }));
        if !here {
            let out = ui::button("Sign out", &["flat", "error"]);
            out.set_valign(gtk::Align::Center);
            out.update_property(&[gtk::accessible::Property::Label(&format!("Sign out {}", s.device))]);
            let (m, id, sid, f) = (m.clone(), id.to_string(), s.id.clone(), f.clone());
            out.connect_clicked(move |b| {
                ui::busy(b, "Signing out");
                let (m, id, sid, f, b) = (m.clone(), id.clone(), sid.clone(), f.clone(), b.downgrade());
                let e = m.epoch();
                glib::spawn_future_local(async move {
                    let (i2, s2) = (id.clone(), sid.clone());
                    let r = m.call(move |c| c.end_session(i2, s2)).await;
                    if m.epoch() != e {
                        return;
                    }
                    match r {
                        Ok(()) => {
                            // Gone at once, not only once the list is read again.
                            if let Some(l) = m.cache.borrow_mut().sessions.get_mut(&id) {
                                l.retain(|x| x.id != sid);
                            }
                            let g = f.borrow().clone();
                            if let Some(g) = g {
                                g();
                            }
                        }
                        Err(x) => {
                            if let Some(b) = b.upgrade() {
                                ui::unbusy(&b);
                            }
                            m.show(&x);
                        }
                    }
                });
            });
            row.add_suffix(&out);
        }
        l.append(&row);
    }
}

/// Change the account's password: the current one, then a new one as strong as signup asks.
fn change_password(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>, k: &Known, again: &Rc<dyn Fn()>) {
    let d = adw::Dialog::new();
    d.set_title("Change password");
    d.set_content_width(460);
    let body = vbox(12);
    body.append(&label(&k.name(), &["muted"]));
    let list = boxed_list();
    let old = adw::PasswordEntryRow::new();
    old.set_title("Current password");
    list.append(&old);
    let new = adw::PasswordEntryRow::new();
    new.set_title("New password");
    let wand = ui::icon_button("pt-wand-symbolic", "Generate a password");
    new.add_suffix(&wand);
    list.append(&new);
    body.append(&list);
    let (meter, update_meter) = ui::strength_meter();
    body.append(&meter);
    body.append(&label("Your other devices sign in again with the new password. Your Secret Key stays the same.", &["muted", "caption"]));
    let error = ui::note("error");
    body.append(&error);
    let go = ui::pill("Change password", true);
    go.set_sensitive(false);
    body.append(&go);
    let g = go.downgrade();
    new.connect_entry_activated(move |_| {
        if let Some(g) = g.upgrade().filter(|g| g.is_sensitive()) {
            g.emit_clicked();
        }
    });
    let ready = {
        let (old, new, go) = (old.downgrade(), new.downgrade(), go.downgrade());
        move || {
            // Not while it changes it.
            if let (Some(o), Some(n), Some(g)) = (old.upgrade(), new.upgrade(), go.upgrade().filter(|g| !g.has_css_class("busy"))) {
                g.set_sensitive(!o.text().is_empty() && plaintext_ffi::password_strength(n.text().to_string()).level >= 1);
            }
        }
    };
    let r = ready.clone();
    old.connect_changed(move |_| r());
    let r = ready.clone();
    new.connect_changed(move |e| {
        update_meter(&e.text());
        r();
    });
    let (m, nw) = (model.clone(), new.downgrade());
    wand.connect_clicked(move |b| {
        let nw = nw.clone();
        generator(b, &m, GenScope::Account, move |p| {
            if let Some(n) = nw.upgrade() {
                n.set_text(&p);
            }
        });
    });
    // Not closed while it runs: its error would have nowhere to show.
    let busy = Rc::new(std::cell::Cell::new(false));
    d.set_can_close(false);
    let b2 = busy.clone();
    d.connect_close_attempt(move |d| {
        if !b2.get() {
            d.force_close();
        }
    });
    let (m, kk, dd, ow, nw, again, rd) = (model.clone(), k.clone(), d.downgrade(), old.downgrade(), new.downgrade(), again.clone(), ready.clone());
    go.connect_clicked(move |b| {
        let (Some(old), Some(new)) = (ow.upgrade(), nw.upgrade()) else { return };
        let Some(sk) = m.keys.secret_key(&kk.id) else {
            return ui::set_note(&error, Some("This computer lost its copy of the Secret Key. Sign in again with your Emergency Kit."));
        };
        busy.set(true);
        ui::busy(b, "Changing");
        ui::set_note(&error, None);
        let (o, n) = (Zeroizing::new(old.text().to_string()), Zeroizing::new(new.text().to_string()));
        let (m, id, dd, error, b, busy, again, who, rd) = (m.clone(), kk.id.clone(), dd.clone(), error.clone(), b.clone(), busy.clone(), again.clone(), kk.name(), rd.clone());
        let e = m.epoch();
        glib::spawn_future_local(async move {
            let sk = sk.to_string();
            let r = m.call(move |c| c.change_password(id, sk, o.to_string(), n.to_string())).await;
            busy.set(false);
            ui::unbusy(&b);
            // The fields may have changed meanwhile.
            rd();
            if m.epoch() != e {
                // Done on the server all the same: said on the lock screen, where the new one is needed next.
                if r.is_ok() {
                    m.warn(&format!("The password for {who} changed just before Plaintext locked. Unlock with the new one."));
                }
                return;
            }
            match r {
                Ok(()) => {
                    if let Some(d) = dd.upgrade() {
                        d.force_close();
                    }
                    // The server signed the other devices out.
                    again();
                    m.toast("Password changed");
                    // The login signup saved isn't edited along with it.
                    m.warn("If your Account vault has a login for this Plaintext account, update its password there too.");
                }
                Err(x) => ui::set_note(&error, Some(&error_text(&x))),
            }
        });
    });
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&ui::page_body(&body, 460)));
    d.set_child(Some(&tv));
    d.present(Some(parent));
    old.grab_focus();
}

const FORMATS: [(ImportFormat, &str); 4] = [
    (ImportFormat::OnePux, "1Password (.1pux)"),
    (ImportFormat::Bitwarden, "Bitwarden (.json)"),
    (ImportFormat::Csv, "CSV (KeePass, browsers)"),
    (ImportFormat::Cxf, "Credential Exchange (.json)"),
];

/// The account the Account row picks (the only one when there's no row).
fn import_account(accounts: &[(String, String)], row: &adw::ComboRow) -> String {
    accounts.get(row.selected() as usize).or(accounts.first()).map(|a| a.0.clone()).unwrap_or_default()
}

/// A source vault that gets a vault of its own name: not "Personal" or unnamed ones, which go to the default vault.
fn named_part(p: &ImportPart) -> bool {
    !p.name.is_empty() && !p.name.eq_ignore_ascii_case("personal")
}

/// "300 items, 4 attachments (24.0 MB)".
fn part_counts(items: u64, attachments: u64, bytes: u64) -> String {
    let mut s = count(items, "item", "items");
    if attachments > 0 {
        s += &format!(", {} ({})", count(attachments, "attachment", "attachments"), glib::format_size(bytes));
    }
    s
}

/// The vaults an import into vaults of the same names makes, each once (as the import does). Personal and unnamed
/// parts go to the default vault, even when this device can't name it.
fn new_vaults(parts: &[ImportPart]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for p in parts.iter().filter(|p| p.vault.is_none() && named_part(p)) {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(&p.name)) {
            names.push(p.name.clone());
        }
    }
    names
}

/// "Work", "Work and Family", "Work, Family and Shared".
fn and_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The Import button's words: what pressing it does.
fn import_button(new: usize, into: Option<&str>) -> String {
    match (into, new) {
        (Some(name), _) => format!("Import into {name}"),
        (None, 0) => "Import".into(),
        (None, 1) => "Create 1 vault and import".into(),
        (None, n) => format!("Create {n} vaults and import"),
    }
}

/// How far an import is, 0 to 1. Each stage with anything to do gets a share of the bar (the uploads and the pushes,
/// the slow parts, the most), filled as its count goes. `vaults`, `attachments`: whether it makes any, has any.
fn import_fraction(s: &ImportStep, vaults: bool, attachments: bool) -> f64 {
    let weights = [if vaults { 1.0 } else { 0.0 }, 1.0, if attachments { 6.0 } else { 0.0 }, 3.0];
    let i = s.stage as usize;
    let part = match s.stage {
        ImportStage::Attachments if s.bytes_total > 0 => s.bytes as f64 / s.bytes_total as f64,
        _ if s.total == 0 => 1.0,
        _ => s.done as f64 / s.total as f64,
    };
    (weights[..i].iter().sum::<f64>() + weights[i] * part.min(1.0)) / weights.iter().sum::<f64>()
}

/// "Saving items 412 of 1,252", "Uploading attachments 3 of 17 (24.0 MB of 130.0 MB)", "Syncing Work…".
fn import_status(s: &ImportStep) -> String {
    match s.stage {
        ImportStage::Vaults => "Making vaults…".into(),
        ImportStage::Items => format!("Saving items {} of {}", grouped(s.done), grouped(s.total)),
        ImportStage::Attachments => {
            format!("Uploading attachments {} of {} ({} of {})", grouped(s.done), grouped(s.total), glib::format_size(s.bytes), glib::format_size(s.bytes_total))
        }
        ImportStage::Sync if s.vault.is_empty() => "Syncing…".into(),
        ImportStage::Sync => format!("Syncing {}…", vault_name(&s.vault)),
    }
}

/// Where a part of the file goes: a vault we have, one the import makes, or the default vault when this device can't
/// name it (Personal and unnamed parts).
#[derive(Clone, Copy, PartialEq)]
enum To {
    Have,
    New,
    Default,
}

/// Where an import puts things, for its last step: (vault, items, attachments, bytes, where).
type Destinations = Vec<(String, u64, u64, u64, To)>;

/// Import, in one dialog: the format (and account), then the file; what's in it and where it goes, before anything is
/// written; a progress bar while it imports; and what it did.
pub fn import_dialog(parent: &gtk::Widget, model: &Rc<Model>) {
    let accounts: Vec<(String, String)> = model.accounts.borrow().iter().map(|a| (a.id.clone(), account_label(&a.server, &a.username))).collect();
    if accounts.is_empty() {
        return;
    }
    if model.importing.get() {
        return model.toast("Still importing the last file");
    }
    // Into starts on the vault Import was pressed from (the one the sidebar shows), when it takes items.
    let shown = match &*model.filter.borrow() {
        // Not behind a page (the Inbox, say): the sidebar shows that instead.
        crate::model::Filter::Vault(a, v) if model.page.get().is_none() => Some((a.clone(), v.clone())),
        _ => None,
    };
    let in_view = shown.clone().filter(|(a, v)| model.can_write(a, v));
    let view_only = shown.as_ref().filter(|_| in_view.is_none()).and_then(|(a, v)| model.vault(a, v).map(|v| (a.clone(), v.name)));
    let d = adw::Dialog::new();
    d.set_title("Import");
    d.set_content_width(460);
    let body = vbox(12);
    let list = boxed_list();
    let format = ui::combo_row();
    format.set_title("Format");
    format.set_model(Some(&gtk::StringList::new(&FORMATS.map(|f| f.1))));
    list.append(&format);
    let account = ui::combo_row();
    if accounts.len() > 1 {
        account.set_title("Account");
        account.set_model(Some(&gtk::StringList::new(&accounts.iter().map(|a| a.1.as_str()).collect::<Vec<_>>())));
        // The account of the vault in view, even one only viewed.
        if let Some(i) = shown.as_ref().and_then(|(a, _)| accounts.iter().position(|x| &x.0 == a)) {
            account.set_selected(i as u32);
        }
    }
    // In the list even with one account, hidden: the handlers below reach it weakly, so only the list keeps it alive
    // (without it, Choose file… found it gone and did nothing).
    account.set_visible(accounts.len() > 1);
    list.append(&account);
    body.append(&list);
    body.append(&label("Plaintext reads the file first and shows what's in it before importing anything. From KeePass or KeePassXC, export a CSV file.", &["muted", "caption"]));
    body.append(&label("Export unencrypted from your old password manager, import here, then delete the export file.", &["warning-note"]));
    let error = ui::note("error");
    body.append(&error);
    let go = ui::pill("Choose file…", true);
    body.append(&go);
    let page = vbox(0);
    page.append(&body);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&ui::page_body(&page, 460)));
    let (m, dd, pagew, format, account, error) = (model.clone(), d.downgrade(), page.downgrade(), format.downgrade(), account.downgrade(), error.downgrade());
    go.connect_clicked(move |b| {
        let (Some(format), Some(account)) = (format.upgrade(), account.upgrade()) else { return };
        let f = FORMATS[format.selected() as usize % FORMATS.len()].0;
        let a = import_account(&accounts, &account);
        let start = in_view.clone().filter(|(x, _)| *x == a).map(|(_, v)| v);
        let view_only = view_only.clone().filter(|(x, _)| *x == a).map(|(_, n)| n);
        let win = b.root().and_downcast::<gtk::Window>();
        let epoch = m.epoch();
        let (m, b, dd, pagew, error) = (m.clone(), b.downgrade(), dd.clone(), pagew.clone(), error.clone());
        gtk::FileDialog::new().open(win.as_ref(), gtk::gio::Cancellable::NONE, move |r| {
            // Not after a lock meanwhile.
            let Some(path) = r.ok().and_then(|f| f.path()).filter(|_| m.epoch() == epoch && !m.locked.get()) else { return };
            let (Some(b), Some(error)) = (b.upgrade(), error.upgrade()) else { return };
            ui::busy(&b, "Reading");
            ui::set_note(&error, None);
            glib::spawn_future_local(async move {
                let r = m.import_preview(a.clone(), f, path.clone()).await;
                let (Some(d), Some(page)) = (dd.upgrade(), pagew.upgrade()) else { return };
                if m.epoch() != epoch || m.locked.get() {
                    return;
                }
                match r {
                    Err(e) => {
                        ui::unbusy(&b);
                        ui::set_note(&error, Some(&e));
                    }
                    Ok(parts) => import_summary(&d, &page, &m, a, f, path, parts, start, view_only),
                }
            });
        });
    });
    d.set_child(Some(&tv));
    d.present(Some(parent));
}

/// The file's vaults, with their counts and where each goes, before anything is written. A file with vaults besides
/// Personal starts on making the ones that are missing; any file can go into one vault instead, starting on the vault
/// in view (`start`), else the default one.
#[allow(clippy::too_many_arguments)]
fn import_summary(d: &adw::Dialog, page: &gtk::Box, m: &Rc<Model>, account: String, format: ImportFormat, path: std::path::PathBuf, parts: Vec<ImportPart>, start: Option<String>, view_only: Option<String>) {
    let vaults = m.writable(&account);
    let body = vbox(12);
    let (items, files, bytes) = parts.iter().fold((0, 0, 0), |(i, f, b), p| (i + p.items as u64, f + p.attachments as u64, b + p.bytes));
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    body.append(&label(&format!("{} in {file}", part_counts(items, files, bytes)), &["heading"]));
    let named = parts.iter().any(named_part);
    let new = new_vaults(&parts);
    let first = start.as_ref().and_then(|s| vaults.iter().position(|v| &v.id == s)).or_else(|| vaults.iter().position(|v| v.is_default)).unwrap_or(0);
    let into = ui::combo_row();
    into.set_model(Some(&gtk::StringList::new(&vaults.iter().map(|v| vault_name(&v.name)).collect::<Vec<_>>())));
    into.set_selected(first as u32);
    let same = gtk::CheckButton::new();
    let rows: Vec<adw::ActionRow> = parts
        .iter()
        .map(|p| {
            let row = adw::ActionRow::new();
            row.set_use_markup(false);
            row.set_title(if p.name.is_empty() { "Without a vault" } else { &p.name });
            row
        })
        .collect();
    if named {
        let list = boxed_list();
        rows.iter().for_each(|r| list.append(r));
        body.append(&list);
        body.append(&label("Where it goes", &["heading"]));
        let choice = boxed_list();
        let a = adw::ActionRow::new();
        a.set_use_markup(false);
        a.set_title("Vaults with the same names");
        if !new.is_empty() {
            a.set_subtitle(&format!("Makes {}", and_list(&new)));
        }
        same.set_active(true);
        a.add_prefix(&same);
        a.set_activatable_widget(Some(&same));
        let other = gtk::CheckButton::new();
        other.set_group(Some(&same));
        into.add_prefix(&other);
        into.set_title("Put everything into");
        choice.append(&a);
        choice.append(&into);
        body.append(&choice);
        // Picking a vault picks that choice too.
        let other = other.downgrade();
        into.connect_selected_notify(move |_| {
            if let Some(o) = other.upgrade() {
                o.set_active(true);
            }
        });
    } else {
        into.set_title("Into");
        let list = boxed_list();
        list.append(&into);
        body.append(&list);
        if let Some(name) = view_only {
            body.append(&label(&format!("You can only view {}, so Into starts on {}.", vault_name(&name), vaults.get(first).map_or("your default vault", |v| vault_name(&v.name))), &["muted", "caption"]));
        }
    }
    let go = ui::pill("", true);
    go.set_sensitive(!vaults.is_empty());
    body.append(&go);
    let name_of = {
        let (m, account) = (m.clone(), account.clone());
        move |id: &str| m.vault(&account, id).map_or_else(|| "your vault".to_string(), |v| vault_name(&v.name).to_string())
    };
    // The chosen vault, when everything goes into one.
    let chosen = {
        let (vaults, same, into) = (vaults.clone(), same.downgrade(), into.downgrade());
        move || {
            let into = into.upgrade()?;
            // `same` is only on screen (and alive) for a file with vaults.
            if named && same.upgrade()?.is_active() {
                return None;
            }
            vaults.get(into.selected() as usize).cloned()
        }
    };
    // Where each part goes now, as (vault, which kind).
    let dest = {
        let chosen = chosen.clone();
        move |p: &ImportPart| match (chosen(), &p.vault) {
            (Some(v), _) => (vault_name(&v.name).to_string(), To::Have),
            (None, Some(id)) => (name_of(id), To::Have),
            (None, None) if !named_part(p) => ("Your default vault".to_string(), To::Default),
            (None, None) => (p.name.clone(), To::New),
        }
    };
    let refresh: Rc<dyn Fn()> = {
        let (rows, parts, go, chosen, dest) = (rows.iter().map(|r| r.downgrade()).collect::<Vec<_>>(), parts.clone(), go.downgrade(), chosen.clone(), dest.clone());
        let new = new.len();
        Rc::new(move || {
            for (row, p) in rows.iter().zip(&parts) {
                let (Some(row), (to, made)) = (row.upgrade(), dest(p)) else { continue };
                let to = match made {
                    To::New => format!("new vault {to}"),
                    To::Default => "your default vault".into(),
                    To::Have => format!("your vault {to}"),
                };
                row.set_subtitle(&format!("{} → {to}", part_counts(p.items as u64, p.attachments as u64, p.bytes)));
            }
            if let Some(go) = go.upgrade() {
                let to = chosen();
                go.set_label(&import_button(if to.is_some() { 0 } else { new }, to.as_ref().map(|v| vault_name(&v.name))));
            }
        })
    };
    refresh();
    let r = refresh.clone();
    same.connect_active_notify(move |_| r());
    let r = refresh.clone();
    into.connect_selected_notify(move |_| r());
    let (m, dd, pagew) = (m.clone(), d.downgrade(), page.downgrade());
    go.connect_clicked(move |_| {
        let (Some(d), Some(page)) = (dd.upgrade(), pagew.upgrade()) else { return };
        if m.importing.get() {
            return m.toast("Still importing the last file");
        }
        let to = chosen();
        let mut out: Destinations = Vec::new();
        for p in &parts {
            let (name, made) = dest(p);
            match out.iter_mut().find(|o| o.0.eq_ignore_ascii_case(&name) && o.4 == made) {
                Some(o) => (o.1, o.2, o.3) = (o.1 + p.items as u64, o.2 + p.attachments as u64, o.3 + p.bytes),
                None => out.push((name, p.items as u64, p.attachments as u64, p.bytes, made)),
            }
        }
        let makes = to.is_none() && !new.is_empty();
        import_run(&d, &page, &m, account.clone(), format, path.clone(), to.map(|v| v.id), out, makes, files > 0);
    });
    show_step(page, &body);
}

/// The import itself: a bar and what it's doing until it's done, then what it did. Closing the dialog meanwhile asks
/// whether to stop; a stop comes after the item it's on, and what it imported by then stays and is said.
#[allow(clippy::too_many_arguments)]
fn import_run(d: &adw::Dialog, page: &gtk::Box, m: &Rc<Model>, account: String, format: ImportFormat, path: std::path::PathBuf, vault: Option<String>, out: Destinations, makes: bool, attachments: bool) {
    let body = vbox(12);
    let status = label(if makes { "Making vaults…" } else { "Importing…" }, &["heading"]);
    let bar = gtk::ProgressBar::new();
    body.append(&status);
    body.append(&bar);
    body.append(&label("Keep Plaintext open until it's done.", &["muted", "caption"]));
    show_step(page, &body);
    d.set_can_close(false);
    let watch = ImportWatch::default();
    let asking: Rc<RefCell<Option<adw::AlertDialog>>> = Rc::default();
    {
        let (watch, asking, status) = (watch.clone(), asking.clone(), status.downgrade());
        d.connect_close_attempt(move |d| {
            // Stopping already (here, or from the Still importing question): it ends after the item it's on.
            if watch.stop.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            let a = adw::AlertDialog::new(
                Some("Stop importing?"),
                Some("It stops after the item it's on. What it imported by then stays in your vaults, so importing this file again would add those items twice."),
            );
            a.add_response("keep", "Keep importing");
            a.add_response("stop", "Stop");
            a.set_response_appearance("stop", adw::ResponseAppearance::Destructive);
            a.set_default_response(Some("keep"));
            a.set_close_response("keep");
            let (watch, status) = (watch.clone(), status.clone());
            a.connect_response(Some("stop"), move |_, _| {
                watch.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                if let Some(s) = status.upgrade() {
                    s.set_text("Stopping after this item…");
                }
            });
            // Answered, it's gone: nothing to close at the end.
            let gone = asking.clone();
            a.connect_closed(move |_| {
                gone.borrow_mut().take();
            });
            a.present(Some(d));
            *asking.borrow_mut() = Some(a);
        });
    }
    // The bar follows the import ten times a second, while it runs.
    let running = Rc::new(Cell::new(true));
    {
        let (watch, running, bar, status) = (watch.clone(), running.clone(), bar.downgrade(), status.downgrade());
        glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
            let (true, Some(bar), Some(status)) = (running.get(), bar.upgrade(), status.upgrade()) else { return glib::ControlFlow::Break };
            if let Some(s) = watch.step.lock().expect("lock").clone() {
                bar.set_fraction(import_fraction(&s, makes, attachments));
                status.set_text(&if watch.stop.load(std::sync::atomic::Ordering::Relaxed) { "Stopping after this item…".into() } else { import_status(&s) });
            }
            glib::ControlFlow::Continue
        });
    }
    let (dd, pagew) = (d.downgrade(), page.downgrade());
    m.import(account, format, path, vault, watch, move |r| {
        running.set(false);
        // Taken first: closing it runs its closed handler, which takes it too.
        let a = asking.borrow_mut().take();
        if let Some(a) = a {
            a.force_close();
        }
        let (Some(d), Some(page)) = (dd.upgrade(), pagew.upgrade()) else { return false };
        d.set_can_close(true);
        import_report(&d, &page, r, &out);
        true
    });
}

/// One step of the Import dialog in place of the last.
fn show_step(page: &gtk::Box, body: &gtk::Box) {
    while let Some(c) = page.first_child() {
        page.remove(&c);
    }
    page.append(body);
    // A dialog is sized once, to its first step: each later one sets its own height, as tall as it is at full width.
    if let Some(d) = page.ancestor(adw::Dialog::static_type()).and_downcast::<adw::Dialog>()
        && let Some(c) = d.child()
    {
        d.set_content_height(c.measure(gtk::Orientation::Vertical, d.content_width()).1);
    }
}

/// What an import did: what went where (unless it stopped), and what it left out.
fn import_report(d: &adw::Dialog, page: &gtk::Box, r: Result<&ImportResult, String>, out: &Destinations) {
    let body = vbox(12);
    match &r {
        Ok(r) if r.stopped => {
            let total: u64 = out.iter().map(|o| o.1).sum();
            body.append(&label(&format!("Stopped after {} of {}", grouped(r.items), count(total, "item", "items")), &["title-3"]));
            let made: Vec<String> = out.iter().filter(|o| o.4 == To::New).map(|o| o.0.clone()).collect();
            let vaults = match made.len() {
                0 => String::new(),
                1 => format!(" It made the vault {}.", made[0]),
                _ => format!(" It made the vaults {}.", and_list(&made)),
            };
            let text = if r.items == 0 {
                format!("Nothing was imported.{vaults} You can import this file again.")
            } else {
                format!("They're in your vaults.{vaults} Importing this file again would add them twice: add what's missing by hand, or delete what was imported and import it again.")
            };
            body.append(&label(&text, &[]));
        }
        Ok(r) => {
            body.append(&label(&format!("Imported {}", count(r.items, "item", "items")), &["title-3"]));
            let list = boxed_list();
            for (name, items, files, bytes, made) in out {
                let row = adw::ActionRow::new();
                row.set_use_markup(false);
                row.set_title(name);
                // After a failed upload the warning below says which attachments are missing, so no counts of them here.
                let what = if r.skipped > 0 { count(*items, "item", "items") } else { part_counts(*items, *files, *bytes) };
                row.set_subtitle(&format!("{what}{}", if *made == To::New { " · new vault" } else { "" }));
                list.append(&row);
            }
            body.append(&list);
        }
        Err(e) => {
            body.append(&label("Couldn't import", &["title-3"]));
            body.append(&label(e, &[]));
        }
    }
    if let Some(w) = r.ok().and_then(|r| r.warning.as_deref()) {
        body.append(&label(w, &["warning-note"]));
    }
    let done = ui::pill("Done", true);
    let dd = d.downgrade();
    done.connect_clicked(move |_| {
        if let Some(d) = dd.upgrade() {
            d.close();
        }
    });
    body.append(&done);
    show_step(page, &body);
}

/// Export: every vault or one, as unencrypted Bitwarden JSON, like `plaintext export`.
pub fn export_dialog(parent: &gtk::Widget, model: &Rc<Model>) {
    if model.accounts.borrow().is_empty() {
        return;
    }
    let multi = model.accounts.borrow().len() > 1;
    let vaults: Vec<(String, String, String)> = model
        .vaults
        .borrow()
        .iter()
        .filter(|v| v.role.is_some())
        .map(|v| {
            let who = if multi { model.account(&v.account_id).map(|a| format!(" ({})", a.username)).unwrap_or_default() } else { String::new() };
            (v.account_id.clone(), v.id.clone(), format!("{}{who}", vault_name(&v.name)))
        })
        .collect();
    let d = adw::Dialog::new();
    d.set_title("Export");
    d.set_content_width(460);
    let body = vbox(12);
    let list = boxed_list();
    let choice = ui::combo_row();
    choice.set_title("Export");
    let names: Vec<&str> = std::iter::once("Every vault").chain(vaults.iter().map(|v| v.2.as_str())).collect();
    choice.set_model(Some(&gtk::StringList::new(&names)));
    list.append(&choice);
    body.append(&list);
    body.append(&label("A Bitwarden JSON file, which most password managers can import. It leaves out attachments, passkeys, tags, password history, earlier versions and vault names. Archived items come out like the rest, and cards, identities and other kinds become logins that keep their fields but not their section headings.", &["muted", "caption"]));
    body.append(&label("The file isn't encrypted: anyone who opens it can read every password in it. Import it where you need it, then delete it.", &["warning-note"]));
    let locked: Vec<String> = model.locked_accounts().iter().map(Known::name).collect();
    if !locked.is_empty() {
        let note = label(&format!("Locked accounts aren't in it: {}. Unlock them first to include them.", locked.join(", ")), &["muted", "caption"]);
        let n2 = note.downgrade();
        choice.connect_selected_notify(move |c| {
            if let Some(n) = n2.upgrade() {
                n.set_visible(c.selected() == 0);
            }
        });
        body.append(&note);
    }
    let error = ui::note("error");
    body.append(&error);
    let go = ui::pill("Save file…", true);
    body.append(&go);
    let (m, dd) = (model.clone(), d.downgrade());
    go.connect_clicked(move |b| {
        let (account, vault) = match vaults.get((choice.selected() as usize).wrapping_sub(1)) {
            Some(v) => (Some(v.0.clone()), Some(v.1.clone())),
            None => (None, None),
        };
        let win = b.root().and_downcast::<gtk::Window>();
        ui::busy(b, "Exporting");
        ui::set_note(&error, None);
        let (m, dd, b, error) = (m.clone(), dd.clone(), b.clone(), error.clone());
        let epoch = m.epoch();
        glib::spawn_future_local(async move {
            // Made before the Save dialog opens, so a failure never leaves a file.
            let r = m.export(account, vault).await;
            ui::unbusy(&b);
            if m.epoch() != epoch {
                return;
            }
            let bytes = match r {
                Ok(b) => b,
                Err(e) => return ui::set_note(&error, Some(&error_text(&e))),
            };
            if let Some(d) = dd.upgrade() {
                d.close();
            }
            let fd = gtk::FileDialog::new();
            fd.set_initial_name(Some("Plaintext export.json"));
            let m = m.clone();
            fd.save(win.as_ref(), gtk::gio::Cancellable::NONE, move |r| {
                // Not after a lock meanwhile.
                let Some(path) = r.ok().and_then(|f| f.path()).filter(|_| m.epoch() == epoch && !m.locked.get()) else { return };
                match crate::store::write_owner_only(&path, &bytes) {
                    Ok(()) => m.toast("Exported"),
                    Err(_) => m.say("Couldn't save the file there. Try another place."),
                }
            });
        });
    });
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&ui::page_body(&body, 460)));
    d.set_child(Some(&tv));
    d.present(Some(parent));
}

/// The Emergency Kit again: save as PDF, print, or copy as text.
pub fn kit_dialog(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>, sk: &str, server: &str, username: &str) {
    let d = adw::Dialog::new();
    d.set_title("Emergency Kit");
    d.set_content_width(460);
    let body = vbox(14);
    body.append(&label("Your Secret Key and your password together open your account. Keep this kit somewhere safe.", &["muted"]));
    body.append(&label(sk, &["code", "monospace", "secret-key"]));
    let save = ui::pill("Save as PDF", false);
    let print = ui::pill("Print", false);
    let copy = ui::pill("Copy as text", false);
    body.append(&save);
    body.append(&print);
    body.append(&copy);
    let (m, s, sv, u) = (model.clone(), sk.to_string(), server.to_string(), username.to_string());
    save.connect_clicked(move |b| {
        let epoch = m.epoch();
        let fd = gtk::FileDialog::new();
        fd.set_initial_name(Some(&format!("Plaintext Emergency Kit - {u}.pdf")));
        let win = b.root().and_downcast::<gtk::Window>();
        let (m, s, sv, u) = (m.clone(), s.clone(), sv.clone(), u.clone());
        fd.save(win.as_ref(), gtk::gio::Cancellable::NONE, move |r| {
            // Not after a lock meanwhile.
            let Some(path) = r.ok().and_then(|f| f.path()).filter(|_| m.epoch() == epoch && !m.locked.get()) else { return };
            if crate::kit::save(&path, &s, &sv, &u) {
                m.toast("Emergency Kit saved")
            } else {
                m.say("Couldn't save the Emergency Kit there. Try another place.")
            }
        });
    });
    let (s, sv, u) = (sk.to_string(), server.to_string(), username.to_string());
    print.connect_clicked(move |b| {
        if let Some(win) = b.root().and_downcast::<gtk::Window>() {
            crate::kit::print(&win, &s, &sv, &u);
        }
    });
    let (m, s, sv, u) = (model.clone(), sk.to_string(), server.to_string(), username.to_string());
    copy.connect_clicked(move |_| m.copy(&crate::kit::text(&s, &sv, &u), "Emergency Kit", true));
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&ui::page_body(&body, 460)));
    d.set_child(Some(&tv));
    d.present(Some(parent));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_summary_words_and_bar() {
        let part = |name: &str, vault: Option<&str>| ImportPart { name: name.into(), items: 1, attachments: 0, bytes: 0, vault: vault.map(String::from) };
        let parts = [part("Personal", Some("p")), part("Work", None), part("work", None), part("Family", Some("f")), part("Shared", None)];
        assert_eq!(new_vaults(&parts), ["Work", "Shared"], "each new vault once, as the import makes it");
        assert!(new_vaults(&[part("", None), part("personal", None)]).is_empty(), "the default vault, even unnamed here");
        assert!(named_part(&parts[1]) && !named_part(&parts[0]) && !named_part(&part("", None)));
        assert_eq!(and_list(&["Work".into(), "Family".into(), "Shared".into()]), "Work, Family and Shared");
        assert_eq!(import_button(2, None), "Create 2 vaults and import");
        assert_eq!(import_button(0, None), "Import");
        assert_eq!(import_button(2, Some("Family")), "Import into Family");
        assert_eq!(part_counts(1252, 17, 0), "1,252 items, 17 attachments (0 bytes)");

        // The bar only goes forward through the stages, and is full at the end.
        let step = |stage, done, total, bytes| ImportStep { stage, done, total, bytes, bytes_total: 100, vault: String::new() };
        let steps = [
            step(ImportStage::Vaults, 0, 2, 0),
            step(ImportStage::Vaults, 2, 2, 0),
            step(ImportStage::Items, 5, 10, 0),
            step(ImportStage::Attachments, 1, 3, 40),
            step(ImportStage::Attachments, 3, 3, 100),
            step(ImportStage::Sync, 1, 2, 0),
            step(ImportStage::Sync, 2, 2, 0),
        ];
        let bar: Vec<f64> = steps.iter().map(|s| import_fraction(s, true, true)).collect();
        assert!(bar.is_sorted() && bar[0] == 0.0 && bar[6] == 1.0, "{bar:?}");
        assert_eq!(import_fraction(&step(ImportStage::Sync, 2, 2, 0), false, false), 1.0);
        assert_eq!(import_status(&steps[2]), "Saving items 5 of 10");
        assert_eq!(import_status(&ImportStep { vault: "Work".into(), ..steps[5].clone() }), "Syncing Work…");
    }
}

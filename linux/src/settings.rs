//! Settings: accounts (each opens its own page: the plan, unlocking it, Add a device, the Emergency Kit, changing the
//! password, its devices, signing out), vaults (new, rename, leave), security (fingerprint, face, auto-lock,
//! clipboard), the list's order, import and export, and the share links' page. Sharing and agents are in the sidebar.

use crate::editor::{GenScope, generator};
use crate::fprint::{Outcome, Verify};
use crate::model::{Model, NEW_VAULT, account_label, count, error_text, vault_key};
use crate::onboarding::{KeyFinish, fingerprint_missing, key_step, onboarding};
use crate::store::Known;
use crate::ui::{self, boxed_list, label, vbox};
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::{ImportFormat, PlaintextError, PlanInfo, Role};
use std::cell::RefCell;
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
    clients.set_description(Some(
        "The Plaintext extension in Chrome, Chromium, Brave, Edge, Vivaldi or Firefox can fill from your vaults through this app, and the plaintext CLI can unlock through it. Pair the extension in its settings, or run plaintext pair. Plaintext asks you each time one of them unlocks.",
    ));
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
            m.running.borrow().iter().filter(|k| k.starts_with("vault")).collect::<std::collections::BTreeSet<_>>(),
            m.vaults.borrow().iter().map(|v| (&v.account_id, &v.id, &v.name, v.item_count, v.role, v.members.len(), v.is_default)).collect::<Vec<_>>(),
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
    let lock = adw::ComboRow::new();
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
    let clip = adw::ComboRow::new();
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
            b.set_sensitive(!model.is_running(&vault_key(&v.account_id, &v.id)));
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
        if !v.is_default {
            let b = ui::icon_button("application-exit-symbolic", &format!("Leave {}", vault_name(&v.name)));
            b.set_valign(gtk::Align::Center);
            let (m, v2, r) = (model.clone(), v.clone(), refresh.clone());
            b.set_sensitive(!model.is_running(&vault_key(&v.account_id, &v.id)));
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
            m2.create_vault(&account, &name, move |_| r3());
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
    let pick = adw::ComboRow::new();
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
    if !model.hold(&key) {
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

/// "Dec 29, 2026", from seconds since 1970.
fn day(seconds: u64) -> String {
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

fn group(title: &str) -> adw::PreferencesGroup {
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
        if let Some(url) = plan.checkout.filter(|u| u.starts_with("https://")) {
            let host = url.trim_start_matches("https://").split(['/', '?', '#']).next().unwrap_or_default().to_string();
            let row = adw::ActionRow::new();
            row.set_title("Subscribe");
            row.set_subtitle(&glib::markup_escape_text(&format!("Pay at {host}")));
            row.add_suffix(&gtk::Image::from_icon_name("adw-external-link-symbolic"));
            row.set_activatable(true);
            row.connect_activated(move |r| ui::open_url(r, &url));
            g.add(&row);
        }
        // Rust passes on only Stripe's portal or a store's subscriptions page.
        if let Some(url) = plan.manage {
            let host = url.trim_start_matches("https://").split(['/', '?', '#']).next().unwrap_or_default().to_string();
            let row = adw::ActionRow::new();
            row.set_title("Manage subscription");
            row.set_subtitle(&glib::markup_escape_text(&format!("At {host}")));
            row.add_suffix(&gtk::Image::from_icon_name("adw-external-link-symbolic"));
            row.set_activatable(true);
            row.connect_activated(move |r| ui::open_url(r, &url));
            g.add(&row);
        }
        page.add(&g);
    }

    if info.is_none() {
        page.add(&unlock_group(model, k, refresh, again, keying));
    } else {
        page.add(&device_group(model, k, verify));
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
    page.add(&out);
    page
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
        let (m, kk, pw, error, list, slot, refresh, again, keying) = (model.clone(), k.clone(), pw.downgrade(), error.clone(), list.downgrade(), slot.downgrade(), refresh.clone(), again.clone(), keying.clone());
        Rc::new(move || {
            let (Some(pw), Some(list), Some(slot)) = (pw.upgrade(), list.upgrade(), slot.upgrade()) else { return };
            if pw.text().is_empty() || !pw.is_sensitive() {
                return;
            }
            ui::set_note(&error, None);
            pw.set_sensitive(false);
            let password = Zeroizing::new(pw.text().to_string());
            let (m, kk, error, refresh, again, keying) = (m.clone(), kk.clone(), error.clone(), refresh.clone(), again.clone(), keying.clone());
            glib::spawn_future_local(async move {
                let r = m.unlock(&kk, password.to_string()).await;
                pw.set_sensitive(true);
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
                        let finish: KeyFinish = Rc::new(move |code| {
                            let (m, refresh, again, keying) = (m2.clone(), refresh2.clone(), again2.clone(), k2.clone());
                            Box::pin(async move {
                                m.finish_unlock(code).await?;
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
    g.set_description(Some("On the new device, choose Sign in, then Scan from another device. This code holds your Secret Key, so only show it to your own devices."));
    let b = vbox(10);
    let show = ui::pill("Show the code", false);
    show.set_halign(gtk::Align::Start);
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
    b.append(&show);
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
    let (m, verify, status) = (model.clone(), verify.clone(), status.downgrade());
    let asking = Rc::new(std::cell::Cell::new(false));
    show.connect_clicked(move |b| {
        if asking.get() || verify.borrow().as_ref().is_some_and(Verify::running) {
            return;
        }
        asking.set(true);
        let (m, verify, status, reveal, asking, b) = (m.clone(), verify.clone(), status.clone(), reveal.clone(), asking.clone(), b.downgrade());
        glib::spawn_future_local(async move {
            // Not looked at yet, or fprintd didn't answer last time: ask now.
            if m.fingerprint.get().is_none() {
                if let Some(s) = status.upgrade() {
                    s.set_visible(true);
                    s.set_text("Checking the fingerprint reader…");
                }
                m.check_fingerprint().await;
            }
            asking.set(false);
            if let Some(s) = status.upgrade() {
                s.set_visible(false);
            }
            // Settings closed or the app locked meanwhile: a check started now would hold the reader with nothing to stop it.
            if m.locked.get() || !b.upgrade().is_some_and(|b| b.is_mapped()) {
                return;
            }
            let Some(status) = status.upgrade() else { return };
            // Only a definite no reader (or no finger) opens it without one: fprintd not answering keeps it gated.
            if m.fingerprint.get() == Some(false) {
                return reveal();
            }
            status.set_visible(true);
            status.set_text("Touch the fingerprint reader to show the code.");
            let (s1, s2, m2) = (status.clone(), status.clone(), m.clone());
            *verify.borrow_mut() = Some(Verify::start(
                move |t| s1.set_text(t),
                move |o| match o {
                    Outcome::Matched => reveal(),
                    Outcome::Failed(t) => {
                        s2.set_text(&format!("{} Try again, or type the Secret Key from your Emergency Kit on the new device.", crate::fprint::reason(&t)));
                        // Gone, the reader stops gating it (an error from fprintd doesn't count as gone).
                        glib::spawn_future_local(async move {
                            m2.check_fingerprint().await;
                        });
                    }
                    Outcome::Cancelled => s2.set_visible(false),
                },
            ));
        });
    });
    g
}

/// This account's devices, each but this computer's with Sign out.
fn sessions_group(model: &Rc<Model>, k: &Known) -> adw::PreferencesGroup {
    let g = group("Devices");
    let list = boxed_list();
    g.add(&list);
    let fill: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
    let f2 = Rc::downgrade(&fill);
    let (m, id, l) = (model.clone(), k.id.clone(), list.downgrade());
    *fill.borrow_mut() = Some(Rc::new(move || {
        let (Some(l), Some(f)) = (l.upgrade(), f2.upgrade()) else { return };
        // A device signed out (or Try again) from the keyboard: the focus comes back to the list, not nowhere.
        // (Disabling the clicked button may already have dropped it.) Not on the first fill, before the page is shown.
        let had = l.root().is_some_and(|r| r.focus().is_none_or(|w| w.is_ancestor(&l)));
        while let Some(c) = l.first_child() {
            l.remove(&c);
        }
        let spinner = gtk::Spinner::new();
        spinner.set_spinning(true);
        spinner.set_margin_top(12);
        spinner.set_margin_bottom(12);
        l.append(&spinner);
        let (m, id, l) = (m.clone(), id.clone(), l.downgrade());
        let e = m.epoch();
        glib::spawn_future_local(async move {
            let i2 = id.clone();
            let r = m.call(move |c| c.sessions(i2)).await;
            let Some(l) = l.upgrade() else { return };
            if m.epoch() != e {
                return;
            }
            while let Some(c) = l.first_child() {
                l.remove(&c);
            }
            if had {
                let l2 = l.clone();
                glib::idle_add_local_once(move || {
                    l2.child_focus(gtk::DirectionType::TabForward);
                });
            }
            let sessions = match r {
                Ok(s) => s,
                Err(e) => {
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
                    return;
                }
            };
            // This computer's earlier sessions too (the one fingerprint or face unlock keeps, say): signing one out
            // would quietly turn that off.
            let ours = m.settings.borrow().session_ids.get(&id).cloned().unwrap_or_default();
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
                    let (m, id, sid, f) = (m.clone(), id.clone(), s.id.clone(), f.clone());
                    out.connect_clicked(move |b| {
                        b.set_sensitive(false);
                        let (m, id, sid, f, b) = (m.clone(), id.clone(), sid.clone(), f.clone(), b.downgrade());
                        let e = m.epoch();
                        glib::spawn_future_local(async move {
                            let r = m.call(move |c| c.end_session(id, sid)).await;
                            if m.epoch() != e {
                                return;
                            }
                            match r {
                                Ok(()) => {
                                    let g = f.borrow().clone();
                                    if let Some(g) = g {
                                        g();
                                    }
                                }
                                Err(x) => {
                                    if let Some(b) = b.upgrade() {
                                        b.set_sensitive(true);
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
            if let (Some(o), Some(n), Some(g)) = (old.upgrade(), new.upgrade(), go.upgrade()) {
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
    let (m, kk, dd, ow, nw, again) = (model.clone(), k.clone(), d.downgrade(), old.downgrade(), new.downgrade(), again.clone());
    go.connect_clicked(move |b| {
        let (Some(old), Some(new)) = (ow.upgrade(), nw.upgrade()) else { return };
        let Some(sk) = m.keys.secret_key(&kk.id) else {
            return ui::set_note(&error, Some("This computer lost its copy of the Secret Key. Sign in again with your Emergency Kit."));
        };
        busy.set(true);
        ui::set_busy(b, true, "Change password");
        ui::set_note(&error, None);
        let (o, n) = (Zeroizing::new(old.text().to_string()), Zeroizing::new(new.text().to_string()));
        let (m, id, dd, error, b, busy, again, who) = (m.clone(), kk.id.clone(), dd.clone(), error.clone(), b.clone(), busy.clone(), again.clone(), kk.name());
        let e = m.epoch();
        glib::spawn_future_local(async move {
            let sk = sk.to_string();
            let r = m.call(move |c| c.change_password(id, sk, o.to_string(), n.to_string())).await;
            busy.set(false);
            ui::set_busy(&b, false, "Change password");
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
                    m.warn("If your Personal vault has a login for this Plaintext account, update its password there too.");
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

const FORMATS: [(ImportFormat, &str); 3] = [
    (ImportFormat::OnePux, "1Password (.1pux)"),
    (ImportFormat::Bitwarden, "Bitwarden (.json)"),
    (ImportFormat::Csv, "CSV (KeePass, browsers)"),
];

/// Import: the format and account, then the file.
pub fn import_dialog(parent: &gtk::Widget, model: &Rc<Model>) {
    let accounts: Vec<(String, String)> = model.accounts.borrow().iter().map(|a| (a.id.clone(), account_label(&a.server, &a.username))).collect();
    if accounts.is_empty() {
        return;
    }
    if model.importing.get() {
        return model.toast("Still importing the last file");
    }
    let d = adw::Dialog::new();
    d.set_title("Import");
    d.set_content_width(460);
    let body = vbox(12);
    let list = boxed_list();
    let format = adw::ComboRow::new();
    format.set_title("Format");
    format.set_model(Some(&gtk::StringList::new(&FORMATS.map(|f| f.1))));
    list.append(&format);
    let account = adw::ComboRow::new();
    if accounts.len() > 1 {
        account.set_title("Account");
        account.set_model(Some(&gtk::StringList::new(&accounts.iter().map(|a| a.1.as_str()).collect::<Vec<_>>())));
        list.append(&account);
    }
    body.append(&list);
    body.append(&label("Items go into vaults with the same names as in your old password manager. From KeePass or KeePassXC, export a CSV file.", &["muted", "caption"]));
    body.append(&label("Export unencrypted from your old password manager, import here, then delete the export file.", &["warning-note"]));
    let go = ui::pill("Choose file…", true);
    body.append(&go);
    let (m, dd) = (model.clone(), d.downgrade());
    go.connect_clicked(move |b| {
        let f = FORMATS[format.selected() as usize].0;
        let a = accounts.get(account.selected() as usize).or(accounts.first()).map(|a| a.0.clone()).unwrap_or_default();
        let win = b.root().and_downcast::<gtk::Window>();
        if let Some(d) = dd.upgrade() {
            d.close();
        }
        let epoch = m.epoch();
        let m = m.clone();
        gtk::FileDialog::new().open(win.as_ref(), gtk::gio::Cancellable::NONE, move |r| {
            // Not after a lock meanwhile.
            let Some(path) = r.ok().and_then(|f| f.path()).filter(|_| m.epoch() == epoch && !m.locked.get()) else { return };
            m.import(a, f, path);
        });
    });
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&ui::page_body(&body, 460)));
    d.set_child(Some(&tv));
    d.present(Some(parent));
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
    let choice = adw::ComboRow::new();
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
        ui::set_busy(b, true, "Save file…");
        ui::set_note(&error, None);
        let (m, dd, b, error) = (m.clone(), dd.clone(), b.clone(), error.clone());
        let epoch = m.epoch();
        glib::spawn_future_local(async move {
            // Made before the Save dialog opens, so a failure never leaves a file.
            let r = m.export(account, vault).await;
            ui::set_busy(&b, false, "Save file…");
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

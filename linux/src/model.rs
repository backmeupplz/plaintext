//! The app's state, one per process. Rust's `PlaintextApp` holds the keys and the vaults; this keeps what GTK shows,
//! re-read after every change, and the lock, unlock and sign-in rules the Android app's `Model` follows.

use crate::fprint;
use crate::l10n::{t, tf};
use crate::location::{Fix, Look, Position};
use crate::store::{Keychain, Known, Settings};
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use plaintext_ffi::{AccountInfo, AgentApproval, AgentInfo, AuditData, DuplicateGroup, Finding, ImportFormat, ImportListener, ImportPart, ImportResult, ImportStep, InboxEntry, ItemData, ItemKey, ItemLink, ItemSummary, LoginResult, MemberInfo, NoticeInfo, PeoplePage, PlaintextApp, PlaintextError, ReusedGroup, Role, SessionData, SigninKeysData, UnlockData, VaultInfo, WatchItem};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// The sentence to show: written in Rust, so every app says the same.
pub fn error_text(e: &PlaintextError) -> String {
    crate::l10n::lookup(&e.to_string())
}

/// Points at one item of one account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemRef {
    pub account: String,
    pub vault: String,
    pub item: String,
}

impl ItemRef {
    pub fn of(s: &ItemSummary) -> ItemRef {
        ItemRef { account: s.account_id.clone(), vault: s.vault_id.clone(), item: s.id.clone() }
    }

    pub fn key(&self) -> String {
        format!("{}/{}/{}", self.account, self.vault, self.item)
    }

    /// What `act_key` runs under for a change to the item itself (restoring, deleting for good, moving, a version
    /// brought back): its pane's buttons show it (`ui::busy_for`), and one runs at a time.
    pub fn busy_key(&self) -> String {
        format!("item/{}", self.key())
    }

    /// As the core's batch calls take it (`move_items`, `trash_items`).
    pub fn triple(&self) -> (String, String, String) {
        (self.account.clone(), self.vault.clone(), self.item.clone())
    }
}

/// What `running` holds while a sync asked for by hand runs (`sync_all`).
pub const SYNC: &str = "sync";

/// What the banner's button offers for the vault its sync problem names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Offer {
    /// *Leave…*: a vault this device can't open or that counts against your storage.
    Leave,
    /// *Review…*: this device's changes to it that can't be sent, to drop.
    Unsent,
}

/// What the item list shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    All,
    Favorites,
    /// What's near this computer (DESIGN "Locations and Nearby").
    Nearby,
    Archive,
    Trash,
    Watchtower,
    Vault(String, String),
    /// One kind of item (`login`, `card`…), or one tag, outside Archive.
    Kind(String),
    Tag(String),
}

/// *Nearby*'s position and how asking for it stands, only while its list is the one shown.
#[derive(Default)]
pub struct Near {
    pub finding: Fix,
    pub here: Option<Position>,
    /// How far away its items are, in meters, by `ItemRef::key`.
    pub meters: HashMap<String, f64>,
    look: Look,
}

/// The sidebar's pages that aren't item lists: they take the list and detail panes' place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Inbox,
    Sharing,
    /// The People of `Model::people_account`.
    People,
    Agents,
}

/// What the window shows: first run, the lock screen or the vaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Screen {
    Onboarding,
    Locked,
    Main,
}

/// An account's agents, and the ones it has verified (one it makes is pinned then, on any of its devices). Only these
/// are given vaults: the server alone could list a stranger as yours.
pub type AgentsRead = Result<(Vec<AgentInfo>, HashSet<String>), String>;

/// What pages last read from the server in this session, shown at once when they open again while they read it again
/// behind it (UI.md: what's known shows at once). A lock drops it all, signing out that account's.
#[derive(Default)]
pub struct Cache {
    pub agents: HashMap<String, AgentsRead>,
    /// Each account's agents reads, numbered as they start, and the newest one that has landed: an older one finishing
    /// after it doesn't overwrite what it read. Kept through signing out, so a read from before can't pass for a new one.
    agent_reads: HashMap<String, (u32, u32)>,
    pub sessions: HashMap<String, Vec<SessionData>>,
    pub signin_keys: HashMap<String, SigninKeysData>,
    /// By `account/vault`: its members and, for its owners, its activity.
    pub members: HashMap<String, (Vec<MemberInfo>, Vec<AuditData>)>,
    pub people: HashMap<String, Rc<PeoplePage>>,
}

/// How the window hears about changes.
#[derive(Default)]
pub struct Hooks {
    /// The screen changed (locked, unlocked, onboarding over).
    pub screen: Option<Box<dyn Fn()>>,
    /// Lists changed: redraw them.
    pub data: Option<Box<dyn Fn()>>,
    /// The same for Settings, while it's open.
    pub settings: Option<Box<dyn Fn()>>,
    /// A short confirmation, with an Undo action maybe.
    pub toast: Option<Box<dyn Fn(&str, Option<Box<dyn Fn()>>)>>,
    /// An error or warning at the top until dismissed; None hides it.
    /// The banner's text, and what its button offers for the vault it names (`banner_offer`).
    pub banner: Option<Box<dyn Fn(Option<&str>, Option<Offer>)>>,
    /// A notice from an account's server to show once (`Model::show_notice`).
    pub notice: Option<Box<dyn Fn(&AccountInfo, &NoticeInfo)>>,
    /// Show an item in the list that has it (an item link's, or one related to the item shown).
    pub show_item: Option<Rc<dyn Fn(&ItemSummary)>>,
    /// Show one of Watchtower's lists: a finding's, or the breached passwords'.
    pub show_finding: Option<Rc<dyn Fn(Option<Finding>)>>,
    /// A one-time code's link was opened: ask which login it goes in.
    pub add_code: Option<Rc<dyn Fn(&str)>>,
    /// What quitting now would lose may have changed (`guard_exit` in main.rs).
    pub at_risk: Option<Box<dyn Fn()>>,
    /// An item's value was copied from the main window, and *Minimize after copying* is on.
    pub copied: Option<Box<dyn Fn()>>,
}

/// What folds in the sidebar: the kinds, an account's rows (by id) and the tags.
#[derive(Clone, PartialEq, Debug)]
pub enum Fold {
    Categories,
    Account(String),
    Tags,
}

pub struct Model {
    pub core: Arc<PlaintextApp>,
    pub keys: Arc<Keychain>,
    pub settings: RefCell<Settings>,
    pub hooks: RefCell<Hooks>,
    /// What was just folded or opened: the keyboard stays on it as the sidebar is drawn again.
    pub folded: RefCell<Option<Fold>>,

    pub locked: Cell<bool>,
    pub unlocking: Cell<bool>,
    /// `arm_pin` is at it.
    arming: Cell<bool>,
    /// First run, between signup (or sign-in) and the end of onboarding: `known` is no longer empty.
    pub onboarding: Cell<bool>,
    /// An account added while unlocked whose onboarding hasn't finished: what `abandon_setup` stores if it never does.
    pending: RefCell<Option<(String, Option<UnlockData>)>>,
    /// Bumped by every lock that does something; an unlock or signup that sees it change gives up.
    epoch: Cell<u64>,
    /// Unlocks in flight: a lock must still go through while one runs.
    opening: Cell<u32>,
    /// Signups and sign-ins in flight: quitting waits for them, or a new account's Secret Key could be lost.
    pub adding: Cell<u32>,
    /// The signup whose Emergency Kit step is on screen (sign-ins have none).
    pub kit_step: RefCell<Option<String>>,
    /// Sign-outs waiting for the server: quitting waits for them (`busy`).
    signing_out: Cell<u32>,
    /// Edits being saved on this device, after their editor closed: quitting waits for them too (`busy`).
    pub saving: Cell<u32>,
    /// An item link opened from anywhere (DESIGN "Related items and item links"), until an unlock and a closed editor let
    /// it show its item. Or a one-time code's (DESIGN "One-time code links"), which holds a secret: never logged.
    pub link: RefCell<Option<String>>,
    /// A sync is looking for `link`'s item.
    pub finding: Cell<bool>,
    /// The editor on screen, if any: a link asks it to close first.
    pub editor: RefCell<gtk::glib::WeakRef<adw::Dialog>>,
    /// A lock came while a first-run signup was in flight: `add_account` finishes it, and no other add starts meanwhile.
    lock_waiting: Cell<bool>,
    /// The window is closed and waits, hidden, for `busy` to end; a lock meanwhile would end the session it waits
    /// for on a thread the exit cuts short, so it's left to the close.
    pub closing: Cell<bool>,
    /// The lock screen's owner check (a fingerprint) passed and no lock has happened since.
    pub owner_checked: Cell<bool>,
    /// A sign-in waiting for the account's security key: the server's approval page.
    pub key_page: RefCell<Option<String>>,
    after_key: RefCell<Option<Rc<dyn Fn(&Rc<Model>, LoginResult)>>>,

    pub accounts: RefCell<Vec<AccountInfo>>,
    pub vaults: RefCell<Vec<VaultInfo>>,
    pub items: RefCell<Vec<ItemSummary>>,
    /// The kinds and tags the items outside Archive have, with how many of each, for the sidebar; and how many items
    /// there are in all.
    pub kinds: RefCell<Vec<(String, u32, String)>>,
    pub tags: RefCell<Vec<(String, u32)>>,
    pub total: Cell<usize>,
    /// An item has a location Nearby could find it by: without one, the sidebar doesn't offer Nearby.
    pub has_places: Cell<bool>,
    pub near: RefCell<Near>,
    pub watch: RefCell<Vec<WatchItem>>,
    /// Items with a Watchtower finding dismissed, which would show otherwise (`findings` are the dismissed ones).
    pub dismissed: RefCell<Vec<WatchItem>>,
    /// Items that look like copies of each other, a group in one vault each.
    pub duplicates: RefCell<Vec<DuplicateGroup>>,
    /// The passwords more than one item has, each with its items.
    pub reused: RefCell<Vec<ReusedGroup>>,
    /// The list of breached sites is here, so `watch` knows of them.
    pub sites_known: Cell<bool>,
    /// Watchtower's breach check: how many breaches each item's password was seen in (`ItemRef::key`), when > 0.
    pub breached: RefCell<HashMap<String, u64>>,
    pub breach_checking: Cell<bool>,
    /// `breached` is a finished check's (none found is a result too).
    pub breach_checked: Cell<bool>,
    pub breach_error: RefCell<Option<String>>,
    /// The passwords the last check started on (`password_items`): an import, a sync or another account unlocked
    /// changes it, and the check is out of date.
    breach_items: Cell<u64>,
    /// `breached` keys whose items were listed at the last reload: `live_breaches` without a pass over every item.
    live_breached: RefCell<Vec<String>>,
    /// Bumped by a lock or a new check: a check still running stops.
    breach_run: Arc<AtomicU64>,
    /// How far the running check is: the passwords it has checked, of how many.
    pub breach_progress: Arc<[AtomicU64; 2]>,
    /// Counts looked up since the last lock, by the password's SHA-256, so checking again after an edit asks only
    /// about the new password.
    breach_seen: Arc<Mutex<HashMap<[u8; 32], u64>>>,
    /// Watchtower's Change is keeping a new password: a second click waits for it.
    changing: Cell<bool>,
    /// An import is on its way to the server: importing the file again would add its items twice.
    pub importing: Cell<bool>,
    /// The running import's progress and stop switch.
    import_watch: RefCell<Option<ImportWatch>>,
    pub filter: RefCell<Filter>,
    pub query: RefCell<String>,
    pub selected: RefCell<Option<ItemRef>>,
    /// Two or more items selected in the list (Ctrl+click, Shift+click, Ctrl+A), in list order; `selected` is None then.
    pub picked: RefCell<Vec<ItemRef>>,
    /// The Inbox, Vaults and sharing, an account's People or Agents in place of the item list, or None.
    pub page: Cell<Option<Page>>,
    /// The vault (account, id) whose people Vaults and sharing opens on next.
    pub people_of: RefCell<Option<(String, String)>>,
    /// Whose People the sidebar opened (`Page::People`).
    pub people_account: RefCell<String>,
    /// Each unlocked account's Inbox, newest first, as the last sync read it.
    pub inbox: RefCell<HashMap<String, Vec<InboxEntry>>>,
    /// Each unlocked account's agents' sessions waiting to be let into a vault (DESIGN "Agents"), oldest first.
    pub approvals: RefCell<HashMap<String, Vec<AgentApproval>>>,
    /// When `poll_approvals` last asked.
    approvals_read: Cell<Option<std::time::Instant>>,
    pub cache: RefCell<Cache>,
    /// Inbox entries saved or dismissed since the last sync started: gone from the server, so the sync running
    /// meanwhile can't bring them back.
    dropped_inbox: RefCell<HashSet<String>>,
    /// Work in flight by key (`act_key`): a second click can't start it again, and pages show it as busy. With which
    /// of the controls it covers started it (only that one says what it's doing: `ui::busy_for`), and when.
    pub running: RefCell<HashMap<String, (String, std::time::Instant)>>,
    /// The earlier version the item pane shows in place of the item (History): the item and when that version was
    /// saved, which stays the same as later saves shift the versions' places.
    pub open_version: RefCell<Option<(ItemRef, u64)>>,
    /// A History row was just clicked: the version's page takes the keyboard when it's first drawn.
    pub version_opened: Cell<bool>,
    /// The version just closed: its History row takes the keyboard, so the page comes back where it was.
    pub closed_version: RefCell<Option<(ItemRef, u64)>>,
    /// Bumped on every reload, so views reading Rust directly (item detail) re-read too.
    pub version: Cell<u64>,

    pub syncing: Cell<bool>,
    sync_again: Cell<bool>,
    /// When the last sync of every account got through.
    synced: Cell<Option<std::time::Instant>>,
    /// How many sync problems the banner has shown (`show_problems`).
    problem_turn: Cell<usize>,
    /// `now()`: counts the time asleep too.
    last_touch: Cell<Duration>,
    banner_text: RefCell<Option<String>>,
    /// The sync problem the banner shows as (text, account, vault, offer) when it names a vault to leave or a vault
    /// whose unsent changes to review.
    leave_offer: RefCell<Option<(String, String, String, Offer)>>,
    /// The Inbox's count the launcher was last told (`badge`).
    badged: Cell<usize>,
    /// Said on the banner after the next unlock: what a lock cut short (an agent made, its key never shown).
    after_unlock: RefCell<Vec<String>>,
    /// Server notices shown since the last unlock, as "account/notice": one the server didn't
    /// hear dismissed (offline, say) doesn't come back until then. A lock clears it, so one it closed unread comes back.
    notices_shown: RefCell<std::collections::HashSet<String>>,
    /// The banner as `warn` last set it: sync problems wait while it's up.
    warned: RefCell<Option<String>>,
    /// The fingerprint reader as last checked.
    pub fingerprint: Cell<Option<bool>>,
    /// Face unlock (Howdy through polkit) as last checked.
    pub face: Cell<Option<bool>>,
    clipboard: RefCell<Option<Rc<crate::clip::Copied>>>,
}

impl Model {
    pub fn new() -> Rc<Model> {
        let dir = crate::store::data_dir();
        let settings = Settings::load();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700));
        let device = glib::host_name().to_string();
        let device = if device.is_empty() || device == "localhost" { "Linux".to_string() } else { device };
        let keys = Arc::new(Keychain::new());
        keys.warm();
        Rc::new(Model {
            core: Arc::new({
                let core = PlaintextApp::new(dir.to_string_lossy().into_owned(), device);
                core.set_site_icons(settings.site_icons);
                plaintext_ffi::set_new_logins_exact(settings.new_exact);
                core
            }),
            keys,
            settings: RefCell::new(settings),
            hooks: RefCell::default(),
            folded: RefCell::default(),
            locked: Cell::new(true),
            unlocking: Cell::new(false),
            arming: Cell::new(false),
            onboarding: Cell::new(false),
            pending: RefCell::default(),
            epoch: Cell::new(0),
            opening: Cell::new(0),
            adding: Cell::new(0),
            kit_step: RefCell::default(),
            signing_out: Cell::new(0),
            saving: Cell::new(0),
            link: RefCell::default(),
            finding: Cell::default(),
            editor: RefCell::default(),
            lock_waiting: Cell::new(false),
            closing: Cell::new(false),
            owner_checked: Cell::new(false),
            key_page: RefCell::default(),
            after_key: RefCell::default(),
            accounts: RefCell::default(),
            vaults: RefCell::default(),
            items: RefCell::default(),
            kinds: RefCell::default(),
            tags: RefCell::default(),
            total: Cell::new(0),
            has_places: Cell::new(false),
            near: RefCell::default(),
            watch: RefCell::default(),
            dismissed: RefCell::default(),
            duplicates: RefCell::default(),
            reused: RefCell::default(),
            sites_known: Cell::new(false),
            breached: RefCell::default(),
            breach_checking: Cell::new(false),
            breach_checked: Cell::new(false),
            breach_error: RefCell::default(),
            breach_items: Cell::new(0),
            live_breached: RefCell::default(),
            breach_run: Arc::default(),
            breach_progress: Arc::default(),
            breach_seen: Arc::default(),
            changing: Cell::new(false),
            importing: Cell::new(false),
            import_watch: RefCell::default(),
            filter: RefCell::new(Filter::All),
            query: RefCell::default(),
            selected: RefCell::default(),
            picked: RefCell::default(),
            page: Cell::new(None),
            people_of: RefCell::default(),
            people_account: RefCell::default(),
            inbox: RefCell::default(),
            approvals: RefCell::default(),
            approvals_read: Cell::new(None),
            cache: RefCell::default(),
            dropped_inbox: RefCell::default(),
            running: RefCell::default(),
            open_version: RefCell::new(None),
            closed_version: RefCell::new(None),
            version_opened: Cell::new(false),
            version: Cell::new(0),
            syncing: Cell::new(false),
            sync_again: Cell::new(false),
            synced: Cell::new(None),
            problem_turn: Cell::new(0),
            last_touch: Cell::new(now()),
            banner_text: RefCell::default(),
            leave_offer: RefCell::default(),
            // Sent once at the start too: a count a crash left on the dock goes.
            badged: Cell::new(usize::MAX),
            after_unlock: RefCell::default(),
            notices_shown: RefCell::default(),
            warned: RefCell::default(),
            fingerprint: Cell::new(None),
            face: Cell::new(None),
            clipboard: RefCell::default(),
        })
    }

    /// Run a blocking Rust call off the main thread.
    pub async fn call<T: Send + 'static>(&self, work: impl FnOnce(&PlaintextApp) -> T + Send + 'static) -> T {
        let core = self.core.clone();
        match gtk::gio::spawn_blocking(move || work(&core)).await {
            Ok(v) => v,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }

    pub fn screen(&self) -> Screen {
        if self.known().is_empty() || self.onboarding.get() {
            Screen::Onboarding
        } else if self.locked.get() {
            Screen::Locked
        } else {
            Screen::Main
        }
    }

    fn screen_changed(&self) {
        if let Some(f) = &self.hooks.borrow().screen {
            f();
        }
    }

    pub fn toast(&self, text: &str) {
        if let Some(f) = &self.hooks.borrow().toast {
            f(text, None);
        }
    }

    pub fn toast_undo(&self, text: &str, undo: impl Fn() + 'static) {
        if let Some(f) = &self.hooks.borrow().toast {
            f(text, Some(Box::new(undo)));
        }
    }

    fn set_banner(&self, text: Option<String>) {
        *self.banner_text.borrow_mut() = text.clone();
        let offer = self.banner_offer().map(|o| o.2);
        if let Some(f) = &self.hooks.borrow().banner {
            f(text.as_deref(), offer);
        }
    }

    pub fn banner_text(&self) -> Option<String> {
        self.banner_text.borrow().clone()
    }

    /// The vault (account, id) the banner's sync problem names, and what its button offers for it.
    pub fn banner_offer(&self) -> Option<(String, String, Offer)> {
        let o = self.leave_offer.borrow();
        let (t, a, v, what) = o.as_ref()?;
        (self.banner_text.borrow().as_deref() == Some(t.as_str())).then(|| (a.clone(), v.clone(), *what))
    }


    /// Said now if unlocked again already, or else after the next unlock (not over the lock screen).
    pub fn after_unlock(&self, text: String) {
        if self.locked.get() {
            self.after_unlock.borrow_mut().push(text);
        } else {
            self.warn(&text);
        }
    }

    /// An error or note on the banner, after a warning still up.
    pub fn say(&self, text: &str) {
        let t = after_warning(self.banner_text.borrow().as_deref(), self.warned.borrow().as_deref(), text);
        self.set_banner(Some(t));
    }

    /// A warning the person must see: sync problems wait until it's dismissed.
    pub fn warn(&self, text: &str) {
        self.say(text);
        *self.warned.borrow_mut() = self.banner_text.borrow().clone();
    }

    fn warning_up(&self) -> bool {
        warning_up(self.banner_text.borrow().as_deref(), self.warned.borrow().as_deref())
    }

    pub fn show(&self, e: &PlaintextError) {
        // Work a lock cut short: the lock screen says nothing about it.
        if matches!(e, PlaintextError::Locked) && self.locked.get() {
            return;
        }
        self.say(&error_text(e));
    }

    pub fn dismiss_banner(&self) {
        let held = self.warning_up();
        self.set_banner(None);
        if held {
            self.show_problems();
        }
    }

    /// Copy one of an item's values with a copy button, menu or shortcut: with *Minimize after copying* on, the window
    /// then goes, so the person can paste at once.
    pub fn copy_value(&self, text: &str, what: &str, sensitive: bool) {
        self.copy(text, what, sensitive);
        if self.settings.borrow().minimize_after_copy
            && let Some(f) = &self.hooks.borrow().copied
        {
            f();
        }
    }

    /// Copy with a press on the field itself, or anything else (a code, a key, a link), or from Quick Access, which closes
    /// by itself.
    pub fn copy(&self, text: &str, what: &str, sensitive: bool) {
        let seconds = if sensitive { self.settings.borrow().clipboard_seconds } else { 0 };
        *self.clipboard.borrow_mut() = Some(crate::clip::copy(text, seconds, sensitive));
        self.toast(&tf("{label} copied", &[("label", &crate::l10n::lookup(what))]));
    }

    /// *Copy item link*: nothing secret, so it's copied like any text and stays.
    pub fn copy_link(&self, r: &ItemRef) {
        let Ok(link) = plaintext_ffi::item_link(r.vault.clone(), r.item.clone()) else { return };
        crate::clip::copy(&link, 0, false);
        self.toast(t("Link copied. It opens this item only for people who already have its vault."));
    }

    /// Clear what Plaintext put on the clipboard, if it's still there.
    pub fn clear_clipboard(&self) {
        let c = self.clipboard.borrow().clone();
        if c.is_some_and(|c| c.clear()) {
            self.clipboard.take();
        }
    }

    /// The window has the focus: a copy cleared while it didn't is handed back now.
    pub fn clipboard_focus(&self) {
        if self.clipboard.borrow().as_ref().is_some_and(|c| c.cleared()) {
            self.clear_clipboard();
        }
    }

    // ----- Accounts -----

    pub fn known(&self) -> Vec<Known> {
        self.settings.borrow().accounts.clone()
    }

    pub fn known_one(&self, id: &str) -> Option<Known> {
        self.settings.borrow().accounts.iter().find(|k| k.id == id).cloned()
    }

    pub fn account(&self, id: &str) -> Option<AccountInfo> {
        self.accounts.borrow().iter().find(|a| a.id == id).cloned()
    }

    pub fn locked_accounts(&self) -> Vec<Known> {
        let open = self.accounts.borrow();
        self.known().into_iter().filter(|k| !open.iter().any(|a| a.id == k.id)).collect()
    }

    pub fn save_settings(&self) {
        self.settings.borrow().save();
    }

    fn store_known(&self, v: Vec<Known>) {
        self.settings.borrow_mut().accounts = v;
        self.save_settings();
    }

    /// Fingerprint unlock can work here: sessions have somewhere to live and a finger is enrolled.
    pub fn fingerprint_ready(&self) -> bool {
        self.keys.has_secret_service() && self.fingerprint.get() == Some(true)
    }

    /// Face unlock can work here: sessions have somewhere to live, and Howdy and polkit's action are set up.
    pub fn face_ready(&self) -> bool {
        self.keys.has_secret_service() && self.face.get() == Some(true)
    }

    /// Sessions are kept for fingerprint or face unlock (so a lock mustn't end them on the server).
    /// Not yet looked at (startup): whatever sessions are there.
    pub fn sessions_stored(&self) -> bool {
        let (finger, face) = {
            let s = self.settings.borrow();
            (s.biometrics, s.face_unlock)
        };
        let on = |wanted: bool, ready: Option<bool>| wanted && ready.unwrap_or_else(|| self.any_session());
        self.keys.has_secret_service() && (on(finger, self.fingerprint.get()) || on(face, self.face.get()))
    }

    /// Something opens these sessions after a lock without the password: the keyring's, or the PIN's in memory.
    fn keeps_sessions(&self) -> bool {
        self.sessions_stored() || self.core.pin_armed()
    }

    pub fn pin_on(&self) -> bool {
        !self.settings.borrow().pin.is_empty()
    }

    /// Changes with every lock.
    pub fn epoch(&self) -> u64 {
        self.epoch.get()
    }

    /// An unlock or a sign-out still waiting for the server: quitting now would leave its session open there. Or an
    /// edit not yet saved on this device, which quitting would lose.
    pub fn busy(&self) -> bool {
        self.opening.get() > 0 || self.signing_out.get() > 0 || self.saving.get() > 0
    }

    /// An added account whose onboarding hasn't finished yet.
    pub fn setup_pending(&self) -> bool {
        self.pending.borrow().is_some()
    }

    pub fn setup_account(&self) -> Option<String> {
        self.pending.borrow().as_ref().map(|p| p.0.clone())
    }

    /// Look at the reader again (it may have been plugged in, or a finger enrolled, since). fprintd not answering
    /// changes nothing (it may be restarting): that's no sign the reader is gone.
    pub async fn check_fingerprint(&self) -> fprint::Status {
        let s = fprint::status().await;
        if s != fprint::Status::NoAnswer {
            self.fingerprint.set(Some(s == fprint::Status::Ready));
        }
        s
    }

    /// Look at Howdy and polkit again: the reason face unlock can't work, or None. polkit not answering changes
    /// nothing (it may be restarting): turning face unlock off here would end the stored sessions.
    pub async fn check_face(&self) -> Option<&'static str> {
        let why = crate::face::missing().await;
        if why != Some(crate::face::NO_ANSWER) {
            self.face.set(Some(why.is_none()));
        }
        why
    }

    pub fn any_session(&self) -> bool {
        self.known().iter().any(|k| self.keys.has_session(&k.id))
    }

    /// Right after signup or sign-in, before the Emergency Kit is on screen: keep the account and its Secret Key.
    pub fn remember(&self, info: &AccountInfo, secret_key: &str, unlock: Option<&UnlockData>) {
        let k = Known { id: info.id.clone(), server: info.server.clone(), username: info.username.clone() };
        if self.known().is_empty() {
            self.onboarding.set(true);
        }
        *self.pending.borrow_mut() = Some((info.id.clone(), unlock.cloned()));
        // Same name on the same server: an old account of a reset server is gone.
        let known = self.known();
        for old in known.iter().filter(|o| o.id != k.id && o.name() == k.name()) {
            self.keys.forget(&old.id);
        }
        let mut next: Vec<Known> = known.into_iter().filter(|o| o.id != k.id && o.name() != k.name()).collect();
        next.push(k.clone());
        self.store_known(next);
        if let Err(e) = self.keys.save_secret_key(&info.id, secret_key) {
            eprintln!("plaintext: couldn't store a Secret Key: {e}");
            self.warn(&tf("This computer couldn't store the Secret Key of {name}, so it's kept only until you quit Plaintext. Save its Emergency Kit: you'll need it to sign in here again.", &[("name", &k.name())]));
        }
        if let Some(u) = unlock {
            self.record_session(&info.id, &plaintext_ffi::session_id(u.token.clone()));
        }
    }

    /// First run, unlocked, or the owner's check on the lock screen with no lock since.
    pub fn may_add(&self) -> bool {
        !self.lock_waiting.get() && (self.known().is_empty() || self.onboarding.get() || !self.locked.get() || self.owner_checked.get())
    }

    /// Signup or sign-in that keeps the account (and its Secret Key) even if a lock happens meanwhile.
    pub async fn add_account<T: Send + 'static>(
        self: &Rc<Self>,
        work: impl FnOnce(&PlaintextApp) -> Result<T, PlaintextError> + Send + 'static,
        parts: impl FnOnce(&T) -> (AccountInfo, String, Option<UnlockData>),
    ) -> Result<T, PlaintextError> {
        if !self.may_add() {
            return Err(PlaintextError::Invalid { message: /* i18n */ "Plaintext locked. Unlock it first, then add the account.".into() });
        }
        let e = self.epoch.get();
        self.adding.set(self.adding.get() + 1);
        // Guarded from the start: a signup can finish before a timer looks.
        if let Some(f) = &self.hooks.borrow().at_risk {
            f();
        }
        let r = self.call(work).await;
        self.adding.set(self.adding.get() - 1);
        if self.adding.get() == 0 {
            self.lock_waiting.set(false);
        }
        // Locked meanwhile: a security-key step the sign-in asks for mustn't start behind the lock either.
        if matches!(r, Err(PlaintextError::KeyNeeded)) && self.epoch.get() != e && self.locked.get() {
            self.cancel_key_step();
            return Err(PlaintextError::Locked);
        }
        let r = r?;
        let (info, sk, u) = parts(&r);
        self.remember(&info, &sk, u.as_ref());
        if self.epoch.get() != e {
            self.abandon_setup();
            if self.locked.get() {
                self.core.lock(!self.keeps_sessions());
                // A first run's signup: `remember` started onboarding again, but the lock screen shows, not the kit.
                if self.onboarding.replace(false) {
                    self.screen_changed();
                }
                // The caller mustn't go on to the kit (its Secret Key) while the lock screen is still queued.
                return Err(PlaintextError::Locked);
            } else {
                self.reload();
            }
        }
        Ok(r)
    }

    /// Onboarding is done: store what unlocks the account and open it. False when a lock meanwhile closed the screen.
    pub fn added(self: &Rc<Self>, info: &AccountInfo, unlock: Option<UnlockData>, secret_key: &str) -> bool {
        let e = self.epoch.get();
        self.remember(info, secret_key, unlock.as_ref());
        if !self.may_add() {
            self.abandon_setup();
            return false;
        }
        *self.pending.borrow_mut() = None;
        if let Some(u) = &unlock {
            self.save_session(&info.id, u);
        }
        if self.epoch.get() != e {
            self.onboarding.set(false);
            return false;
        }
        self.owner_checked.set(false);
        self.onboarding.set(false);
        if unlock.is_some() {
            self.unlocked();
        } else {
            self.screen_changed();
        }
        true
    }

    /// An added account's onboarding ended early (a lock on the kit step, say): keep its session as onboarding would.
    pub fn abandon_setup(self: &Rc<Self>) {
        let Some((id, u)) = self.pending.borrow_mut().take() else { return };
        if let Some(u) = u {
            self.save_session(&id, &u);
        }
        if let Some(k) = self.known_one(&id) {
            // Its Secret Key only in memory: the kit is the only copy left once Plaintext quits.
            self.warn(&if self.keys.secret_key_unstored(&id) {
                tf("{name} was added. Save its Emergency Kit from Settings → Accounts before you quit Plaintext.", &[("name", &k.name())])
            } else {
                tf("{name} was added. Save its Emergency Kit from Settings → Accounts.", &[("name", &k.name())])
            });
        }
    }

    /// Keep `u` for fingerprint or face unlock (or forget the stored one, with both off).
    fn save_session(self: &Rc<Self>, id: &str, u: &UnlockData) {
        // The PIN's copy holds the session this one replaces.
        self.core.disarm_pin();
        self.arm_pin();
        self.end_replaced(id, &plaintext_ffi::session_id(u.token.clone()));
        if !self.sessions_stored() || self.known_one(id).is_none() {
            self.keys.forget_session(id);
            return;
        }
        if let Err(e) = self.keys.save_session(id, u) {
            eprintln!("plaintext: couldn't store a session for fingerprint or face unlock: {e}");
            self.keys.forget_session(id);
            self.warn(t("This computer couldn't set up unlocking without your password, so use it for now. Try turning fingerprint or face unlock off and on again in Settings."));
        }
    }

    /// A new session ends the ones it replaces, which nothing could sign out otherwise.
    fn end_replaced(self: &Rc<Self>, account: &str, new: &str) {
        let old = self.record_session(account, new);
        if old.is_empty() {
            return;
        }
        let this = self.clone();
        let (account, new) = (account.to_string(), new.to_string());
        glib::spawn_future_local(async move {
            let mut left = vec![];
            for sid in old {
                let (a, s) = (account.clone(), sid.clone());
                if this.call(move |c| c.end_own_session(a, s)).await.is_err() {
                    left.push(sid);
                }
            }
            // Not after a sign-out meanwhile, nor over a newer session's list.
            if this.known_one(&account).is_none() || this.settings.borrow().session_ids.get(&account).and_then(|l| l.last()) != Some(&new) {
                return;
            }
            left.push(new);
            this.settings.borrow_mut().session_ids.insert(account, left);
            this.save_settings();
        });
    }

    /// Keeps `new` as the account's newest session; returns the earlier ones.
    fn record_session(&self, account: &str, new: &str) -> Vec<String> {
        let mut s = self.settings.borrow_mut();
        let ids = s.session_ids.entry(account.to_string()).or_default();
        // ponytail: the 20 newest; older ones lapse with the server's 30-day session expiry.
        let mut old: Vec<String> = ids.iter().filter(|i| *i != new).cloned().collect();
        let skip = old.len().saturating_sub(20);
        old.drain(..skip);
        *ids = old.clone();
        ids.push(new.to_string());
        drop(s);
        self.save_settings();
        old
    }

    /// The fingerprint setting changed.
    pub fn biometrics_changed(self: &Rc<Self>, on: bool) {
        self.settings.borrow_mut().biometrics = on;
        self.unlock_changed();
    }

    /// The face setting changed.
    pub fn face_changed(self: &Rc<Self>, on: bool) {
        self.settings.borrow_mut().face_unlock = on;
        self.unlock_changed();
    }

    /// Store every open account's session while fingerprint or face unlock is on, or forget them all.
    fn unlock_changed(self: &Rc<Self>) {
        self.save_settings();
        if self.sessions_stored() {
            let ids: Vec<String> = self.accounts.borrow().iter().map(|a| a.id.clone()).collect();
            for id in ids {
                if let Ok(u) = self.core.unlock_data(id.clone()) {
                    self.save_session(&id, &u);
                }
            }
        } else {
            for k in self.known() {
                self.keys.forget_session(&k.id);
            }
        }
    }

    /// Turn *Unlock with a PIN* on: the PIN opens the accounts open now.
    pub async fn set_pin(self: &Rc<Self>, pin: zeroize::Zeroizing<String>) -> Result<(), PlaintextError> {
        self.core.disarm_pin();
        let kept = self.call(move |c| c.set_pin(pin.to_string())).await?;
        // Not for an account signed out of meanwhile.
        self.settings.borrow_mut().pin = kept.into_iter().filter(|(id, _)| self.known_one(id).is_some()).collect();
        self.save_settings();
        self.arm_pin();
        Ok(())
    }

    pub fn clear_pin(&self) {
        self.settings.borrow_mut().pin.clear();
        self.save_settings();
        self.core.disarm_pin();
    }

    /// With *Unlock with a PIN* on, seal what's open for it again, off the window's thread: after an unlock with the
    /// password, a new session, or an account added or gone.
    fn arm_pin(self: &Rc<Self>) {
        if !self.pin_on() || self.arming.replace(true) {
            return;
        }
        let this = self.clone();
        glib::spawn_future_local(async move {
            loop {
                let kept = this.settings.borrow().pin.clone();
                let open = this.core.accounts();
                if kept.is_empty() || open.is_empty() || (this.core.pin_armed() && open.iter().all(|a| kept.contains_key(&a.id))) {
                    break;
                }
                let k = kept.clone();
                // None: none of the open accounts knows the PIN (one that does is still locked).
                let Ok(Some(all)) = this.call(move |c| Ok::<_, PlaintextError>(c.arm_pin(k))).await else { break };
                // Not over a PIN changed or turned off meanwhile.
                if this.settings.borrow().pin == kept {
                    this.settings.borrow_mut().pin.extend(all.into_iter().filter(|(id, _)| this.known_one(id).is_some()));
                    this.save_settings();
                }
            }
            this.arming.set(false);
        });
    }

    /// Open every account the PIN has a session of. Err: the tries left before only the password works.
    pub async fn unlock_with_pin(self: &Rc<Self>, pin: zeroize::Zeroizing<String>) -> Result<(), u32> {
        if !self.locked.get() || self.unlocking.get() {
            return Ok(());
        }
        let e = self.epoch.get();
        self.unlocking.set(true);
        self.opening.set(self.opening.get() + 1);
        let r = self.call(move |c| Ok::<_, PlaintextError>(c.open_with_pin(pin.to_string()))).await;
        self.unlocking.set(false);
        self.opening.set(self.opening.get() - 1);
        let Ok(r) = r else { return Ok(()) };
        match r.sessions {
            Some(s) if self.epoch.get() == e => self.open_sessions(Some(s)),
            Some(_) => {}
            None => return Err(r.left),
        }
        Ok(())
    }

    /// The PIN, typed while the app is open. Err: the tries left; after the last the PIN opens nothing until the next
    /// unlock with the password, as on the lock screen.
    pub async fn check_pin(&self, pin: zeroize::Zeroizing<String>) -> Result<(), u32> {
        let r = self.call(move |c| c.open_with_pin(pin.to_string())).await;
        if r.sessions.is_some() { Ok(()) } else { Err(r.left) }
    }

    /// The password of any account open here: a finger opens them all alike.
    pub async fn check_password(&self, password: zeroize::Zeroizing<String>) -> Result<(), PlaintextError> {
        let ids: Vec<String> = self.accounts.borrow().iter().map(|a| a.id.clone()).collect();
        let mut why = PlaintextError::WrongPassword;
        for id in ids {
            let Some(sk) = self.keys.secret_key(&id) else { continue };
            let pw = password.clone();
            match self.call(move |c| c.check_password(id, sk.to_string(), pw.to_string())).await {
                Ok(()) => return Ok(()),
                Err(PlaintextError::WrongPassword) => {}
                Err(e) => why = e,
            }
        }
        Err(why)
    }

    /// After a fingerprint matched or the face check passed: open every account with a stored session.
    pub fn unlock_with_stored_sessions(self: &Rc<Self>) {
        self.open_sessions(None);
    }

    /// Open every account `pinned` (what the PIN opened) or the keyring has a session of.
    fn open_sessions(self: &Rc<Self>, pinned: Option<Vec<UnlockData>>) {
        if !self.locked.get() || self.unlocking.get() {
            return;
        }
        self.unlocking.set(true);
        self.opening.set(self.opening.get() + 1);
        let e = self.epoch.get();
        let this = self.clone();
        glib::spawn_future_local(async move {
            let known = this.known();
            let newest: Vec<Option<String>> = known.iter().map(|k| this.settings.borrow().session_ids.get(&k.id).and_then(|l| l.last().cloned())).collect();
            let mut errors = vec![];
            let mut any = false;
            for (k, newest) in known.iter().zip(newest) {
                if this.epoch.get() != e {
                    break;
                }
                let u = match &pinned {
                    Some(l) => l.iter().find(|u| u.account_id.iter().map(|b| format!("{b:02x}")).collect::<String>() == k.id).cloned(),
                    None => {
                        // A Secret Service read: off the window's thread (`Keychain`).
                        let (keys, id) = (this.keys.clone(), k.id.clone());
                        gtk::gio::spawn_blocking(move || keys.session(&id)).await.ok().flatten()
                    }
                };
                let Some(u) = u else { continue };
                any = true;
                if this.account(&k.id).is_some() {
                    continue;
                }
                let (server, uu) = (k.server.clone(), u.clone());
                // From this computer's copies: the sync after the unlock checks the session with the server.
                match this.call(move |c| c.resume_local(server, uu)).await {
                    Ok(_) => {}
                    Err(PlaintextError::SignedOut) => {
                        this.keys.forget_session(&k.id);
                        this.core.disarm_pin();
                        errors.push(tf("{name} was signed out. Enter its password to sign in again.", &[("name", &k.name())]));
                    }
                    Err(x) => errors.push(error_text(&x)),
                }
                if this.core.accounts().iter().any(|a| a.id == k.id) && this.settings.borrow().session_ids.get(&k.id).and_then(|l| l.last().cloned()) == newest {
                    this.end_replaced(&k.id, &plaintext_ffi::session_id(u.token.clone()));
                }
            }
            this.unlocking.set(false);
            this.opening.set(this.opening.get() - 1);
            if !any && this.epoch.get() == e {
                this.say(t("Unlocking without your password had to be set up again. Enter your password once to turn it back on."));
                this.screen_changed();
                return;
            }
            // Locked again while opening, and still locked: stay that way.
            if this.epoch.get() != e && this.locked.get() {
                this.core.lock(!this.keeps_sessions());
                return;
            }
            this.reload();
            if !this.accounts.borrow().is_empty() {
                this.unlocked();
            } else {
                this.screen_changed();
            }
            if let Some(first) = errors.first() {
                this.say(first);
            }
        });
    }

    /// Unlock one account with its password; the Secret Key is kept on this computer.
    pub async fn unlock(self: &Rc<Self>, k: &Known, password: String) -> Result<(), PlaintextError> {
        // Both before the Secret Service read below: a lock while it runs moves the epoch only with `opening` up
        // (`lock`), and then `unlocked_with` keeps the app locked.
        let e = self.epoch.get();
        self.opening.set(self.opening.get() + 1);
        // A Secret Service read: off the window's thread (`Keychain`).
        let (keys, id) = (self.keys.clone(), k.id.clone());
        let Some(sk) = gtk::gio::spawn_blocking(move || keys.secret_key(&id)).await.ok().flatten() else {
            self.opening.set(self.opening.get() - 1);
            return Err(PlaintextError::Invalid { message: /* i18n */ "This device lost its copy of the Secret Key. Sign in again with your Emergency Kit.".into() });
        };
        // Kept only in memory since storing it failed (a lock on the kit step, say): try again.
        if self.keys.secret_key_unstored(&k.id) {
            let _ = self.keys.save_secret_key(&k.id, &sk);
        }
        let (server, sk) = (k.server.clone(), sk.to_string());
        let r = self.call(move |c| c.login(server, sk, password)).await;
        self.opening.set(self.opening.get() - 1);
        match r {
            Ok(r) => {
                self.unlocked_with(&k.id, r, e);
                Ok(())
            }
            Err(PlaintextError::KeyNeeded) => {
                *self.key_page.borrow_mut() = self.core.pending_key_page();
                let id = k.id.clone();
                *self.after_key.borrow_mut() = Some(Rc::new(move |m: &Rc<Model>, r| m.unlocked_with(&id, r, e)));
                Err(PlaintextError::KeyNeeded)
            }
            Err(x) => Err(x),
        }
    }

    fn unlocked_with(self: &Rc<Self>, id: &str, r: LoginResult, e: u64) {
        self.save_session(id, &r.unlock);
        if self.epoch.get() != e && self.locked.get() {
            self.core.lock(!self.keeps_sessions());
            return;
        }
        self.unlocked();
    }

    /// Finish an unlock that needed the security key: with its answer, once the approval page has one, or with a
    /// recovery code.
    pub async fn finish_unlock(self: &Rc<Self>, how: crate::onboarding::Finish) -> Result<(), PlaintextError> {
        // This sign-in's own follow-up, taken before the server answers: a cancel meanwhile (leaving Settings, say) still
        // opens the account with its session, a lock meanwhile closes it again (`unlocked_with`), and another account's
        // unlock waiting for its key by then is left alone.
        let after = self.after_key.borrow().clone();
        self.opening.set(self.opening.get() + 1);
        let r = self.call(how).await;
        self.opening.set(self.opening.get() - 1);
        let r = r?;
        let current = self.after_key.borrow().as_ref().zip(after.as_ref()).is_some_and(|(a, b)| Rc::ptr_eq(a, b));
        if current {
            *self.key_page.borrow_mut() = None;
            *self.after_key.borrow_mut() = None;
        }
        match after {
            Some(f) => f(self, r),
            None => {
                self.save_session(&r.account.id, &r.unlock);
                if self.locked.get() {
                    self.core.lock(!self.keeps_sessions());
                }
            }
        }
        Ok(())
    }

    pub fn cancel_key_step(&self) {
        self.core.cancel_login();
        *self.key_page.borrow_mut() = None;
        *self.after_key.borrow_mut() = None;
    }

    fn unlocked(self: &Rc<Self>) {
        let was = self.screen();
        self.locked.set(false);
        self.touch();
        self.reload();
        self.arm_pin();
        if self.screen() != was {
            self.screen_changed();
        }
        for t in self.after_unlock.take() {
            self.warn(&t);
        }
        self.sync_all(false);
    }

    /// Show an item wherever it is, Archive and Recently Deleted included.
    pub fn show_item(&self, s: &ItemSummary) {
        // Not borrowed while it runs: it closes Settings, which drops its own hook.
        let f = self.hooks.borrow().show_item.clone();
        if let Some(f) = f {
            f(s);
        }
    }

    /// Go to a list in Watchtower: a finding's, or the breached passwords'.
    pub fn show_finding(&self, f: Option<Finding>) {
        let show = self.hooks.borrow().show_finding.clone();
        if let Some(show) = show {
            show(f);
        }
    }

    /// An item link was opened: any page or program can do that, so all it does is show the item, after the unlock when
    /// locked. Or a one-time code's, which asks for the login it goes in and is saved only by the editor.
    pub fn open_link(self: &Rc<Self>, link: String) {
        let code = plaintext_ffi::code_setup(link.clone()).is_some();
        // An authenticator's export (otpauth-migration:) too.
        if !code && link.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("otpauth")) {
            return self.say(t("That isn't a one-time code setup."));
        }
        if !code && matches!(self.core.open_item_link(link.clone()), ItemLink::Invalid) {
            return self.say(t("That isn’t a link to an item in Plaintext."));
        }
        *self.link.borrow_mut() = Some(link);
        self.follow_link();
    }

    /// Show `link`'s item, or the logins its code can go in, once the vaults are open. An open editor is asked to close
    /// first, once there's something to show, and calls this once it has.
    pub fn follow_link(self: &Rc<Self>) {
        if self.screen() != Screen::Main || self.finding.get() {
            return;
        }
        let Some(link) = self.link.borrow().clone() else { return };
        let closing = || {
            let editor = self.editor.borrow().upgrade();
            editor.inspect(|d| _ = adw::prelude::AdwDialogExt::close(d)).is_some()
        };
        if plaintext_ffi::code_setup(link.clone()).is_some() {
            if closing() {
                return;
            }
            self.link.take();
            let f = self.hooks.borrow().add_code.clone();
            return f.into_iter().for_each(|f| f(&link));
        }
        if let ItemLink::Found { item } = self.core.open_item_link(link.clone()) {
            if closing() {
                return;
            }
            self.link.take();
            return self.show_item(&item);
        }
        // It may be newer than what this computer has.
        self.finding.set(true);
        self.sync_all(false);
        let this = self.clone();
        glib::spawn_future_local(async move {
            while this.syncing.get() {
                glib::timeout_future(Duration::from_millis(100)).await;
            }
            this.finding.set(false);
            // Locked meanwhile: after the unlock.
            if this.screen() != Screen::Main {
                return;
            }
            // Another link opened meanwhile is looked for in turn.
            if this.link.borrow().as_ref() == Some(&link) && !matches!(this.core.open_item_link(link), ItemLink::Found { .. }) {
                this.link.take();
                return this.say(t("That link’s item isn’t in your vaults here. It may have been deleted or moved, or its vault isn’t shared with you."));
            }
            this.follow_link();
        });
    }

    /// Any key press or pointer move counts as activity for auto-lock.
    pub fn touch(&self) {
        self.last_touch.set(now());
    }

    /// Called every few seconds: lock after the idle time.
    pub fn idle_check(self: &Rc<Self>) {
        let minutes = self.settings.borrow().auto_lock_minutes;
        if minutes > 0 && (!self.locked.get() || self.owner_checked.get() || self.onboarding.get()) && now().saturating_sub(self.last_touch.get()) > Duration::from_secs(minutes as u64 * 60) {
            self.lock();
        }
    }

    pub fn lock(self: &Rc<Self>) {
        self.lock_and(false);
    }

    /// `keep_copy`: *Minimize after copying* hid the window to paste what was just copied, so it stays until its time is up.
    pub fn lock_and(self: &Rc<Self>, keep_copy: bool) {
        if self.closing.get() {
            return;
        }
        // Before the return below: already locked by a lock that kept the copy, any other lock clears it.
        if !keep_copy {
            self.clear_clipboard();
        }
        self.cancel_key_step();
        let owner = self.owner_checked.replace(false);
        // First run: the new account is open (though not in `accounts` before onboarding ends) and its Secret Key on
        // screen. Off to the lock screen, as any other lock.
        let setup = self.onboarding.replace(false);
        if self.locked.get() && self.accounts.borrow().is_empty() && self.opening.get() == 0 && !owner && !setup {
            // A first run's signup in flight: nothing is open yet, and `add_account` sends it to the lock screen once
            // the server answers (redrawing onboarding now would let a second signup start meanwhile).
            if self.adding.get() > 0 {
                self.epoch.set(self.epoch.get() + 1);
                self.lock_waiting.set(true);
            }
            return;
        }
        self.epoch.set(self.epoch.get() + 1);
        // A login still typing would go on into whatever has the focus now, such as the screen locker.
        crate::autotype::stop();
        self.abandon_setup();
        // Without a stored session the next unlock signs in again, so end these.
        self.core.lock(!self.keeps_sessions());
        self.clear_screen();
        self.screen_changed();
    }

    /// What a lock leaves: nothing open, nothing shown.
    fn clear_screen(&self) {
        self.accounts.borrow_mut().clear();
        self.items.borrow_mut().clear();
        self.vaults.borrow_mut().clear();
        self.watch.borrow_mut().clear();
        self.dismissed.borrow_mut().clear();
        self.duplicates.borrow_mut().clear();
        self.reused.borrow_mut().clear();
        self.sites_known.set(false);
        self.reset_breaches();
        // After the run counter moved on, so a lookup finishing now can't put its count back.
        self.forget_breach_lookups();
        *self.selected.borrow_mut() = None;
        *self.open_version.borrow_mut() = None;
        *self.closed_version.borrow_mut() = None;
        self.picked.borrow_mut().clear();
        *self.filter.borrow_mut() = Filter::All;
        self.forget_position();
        self.page.set(None);
        self.inbox.borrow_mut().clear();
        withdraw(self.approvals.take().into_values().flatten());
        *self.cache.borrow_mut() = Cache::default();
        self.query.borrow_mut().clear();
        crate::files::wipe(None);
        crate::icons::clear();
        self.notices_shown.borrow_mut().clear();
        self.locked.set(true);
        self.badge();
    }

    /// Sign out of one account.
    pub fn sign_out(self: &Rc<Self>, id: &str) {
        let Some(k) = self.known_one(id) else { return };
        let replaced = self.settings.borrow_mut().session_ids.remove(id).unwrap_or_default();
        // A locked account's session is ended with its stored copy; it never leaves this call.
        let stored = if self.account(id).is_none() { self.keys.session(id).map(token_only) } else { None };
        // Forgotten here first: the server may take a while, and the app may be closed meanwhile.
        self.forget(id);
        let this = self.clone();
        let (id, server) = (id.to_string(), k.server.clone());
        self.signing_out.set(self.signing_out.get() + 1);
        glib::spawn_future_local(async move {
            this.call(move |c| c.sign_out(id, server, stored, replaced)).await;
            this.signing_out.set(this.signing_out.get() - 1);
            if this.locked.get() {
                return;
            }
            this.reload();
            this.arm_pin();
            if !this.known().is_empty() && this.accounts.borrow().is_empty() {
                this.lock();
            }
        });
    }

    /// What signing out forgets on this computer: the account's keys, its place in the list, its Inbox and opened files.
    fn forget(&self, id: &str) {
        self.keys.forget(id);
        // Its session is in the PIN's copy too; what stays open is sealed again (`arm_pin`) once it's gone.
        self.settings.borrow_mut().pin.remove(id);
        self.settings.borrow_mut().accounts_folded.retain(|a| a != id);
        self.core.disarm_pin();
        self.store_known(self.known().into_iter().filter(|o| o.id != id).collect());
        self.inbox.borrow_mut().remove(id);
        withdraw(self.approvals.borrow_mut().remove(id).into_iter().flatten());
        {
            let mut c = self.cache.borrow_mut();
            c.agents.remove(id);
            c.sessions.remove(id);
            c.signin_keys.remove(id);
            c.people.remove(id);
            c.members.retain(|k, _| !k.starts_with(&format!("{id}/")));
        }
        crate::files::wipe(Some(id));
        if self.known().is_empty() {
            self.epoch.set(self.epoch.get() + 1);
            self.clear_clipboard();
            self.clear_screen();
            self.screen_changed();
        }
    }

    /// The server deleted the account (`delete_account`, which already dropped Rust's copies and ended its sessions):
    /// forget it here as signing out does, with nothing left to tell the server.
    pub fn deleted(self: &Rc<Self>, id: &str) {
        if self.known_one(id).is_none() {
            return;
        }
        // Saved by `forget`.
        self.settings.borrow_mut().session_ids.remove(id);
        self.forget(id);
        if self.locked.get() || self.known().is_empty() {
            return;
        }
        self.reload();
        self.arm_pin();
        if self.accounts.borrow().is_empty() {
            self.lock();
        }
    }

    // ----- Data -----

    /// Re-read lists from Rust's in-memory copies: cheap, no network.
    pub fn reload(&self) {
        // Nothing points at an account signed out of (its vaults stay listed until the server answered).
        let gone = |a: &str| self.known_one(a).is_none();
        *self.accounts.borrow_mut() = self.core.accounts();
        *self.vaults.borrow_mut() = self.core.vaults();
        // A vault left or an account signed out of: back to every item.
        if matches!(&*self.filter.borrow(), Filter::Vault(a, v) if gone(a) || self.vault(a, v).is_none()) {
            *self.filter.borrow_mut() = Filter::All;
        }
        if self.selected.borrow().as_ref().is_some_and(|r| gone(&r.account)) {
            *self.selected.borrow_mut() = None;
        }
        self.picked.borrow_mut().retain(|r| !gone(&r.account));
        let last = self.settings.borrow().last_item.split('/').next().map(str::to_string);
        if last.is_some_and(|a| !a.is_empty() && gone(&a)) {
            self.settings.borrow_mut().last_item.clear();
        }
        let found = self.core.watchtower();
        *self.watch.borrow_mut() = found.items;
        *self.dismissed.borrow_mut() = found.dismissed;
        *self.duplicates.borrow_mut() = found.duplicates;
        *self.reused.borrow_mut() = found.reused;
        self.sites_known.set(found.sites_known);
        // One pass over every item: the sidebar's kinds and tags, and the breach check.
        let every = self.core.items(None, None, String::new(), false);
        let (kinds, tags) = kinds_and_tags(&every);
        self.total.set(every.len());
        // The last item of a kind or with a tag gone: back to every item.
        if matches!(&*self.filter.borrow(), Filter::Kind(k) if !kinds.iter().any(|(x, ..)| x == k)) || matches!(&*self.filter.borrow(), Filter::Tag(t) if !tags.iter().any(|(x, _)| x == t)) {
            *self.filter.borrow_mut() = Filter::All;
        }
        // The last item with a location Nearby could find it by.
        self.has_places.set(every.iter().any(|i| i.placed));
        if !self.has_places.get() && *self.filter.borrow() == Filter::Nearby {
            *self.filter.borrow_mut() = Filter::All;
        }
        *self.kinds.borrow_mut() = kinds;
        *self.tags.borrow_mut() = tags;
        let breached = !self.breached.borrow().is_empty();
        // Items came or changed since the breach check: it no longer counts as finished (Watchtower checks again).
        if self.breach_checked.get() && password_hash(&every) != self.breach_items.get() {
            self.breach_checked.set(false);
        }
        *self.live_breached.borrow_mut() = if breached {
            let b = self.breached.borrow();
            every.iter().map(|i| ItemRef::of(i).key()).filter(|k| b.contains_key(k)).collect()
        } else {
            Vec::new()
        };
        self.requery();
    }

    /// `search`, for items that may have changed too: the item shown is drawn again.
    pub fn requery(&self) {
        self.version.set(self.version.get() + 1);
        self.search();
    }

    /// Whether the sidebar shows what's under it.
    pub fn unfolded(&self, f: &Fold) -> bool {
        let s = self.settings.borrow();
        match f {
            Fold::Categories => s.categories_open,
            Fold::Account(id) => !s.accounts_folded.contains(id),
            Fold::Tags => !s.tags_folded,
        }
    }

    /// The sidebar's Categories, an account or Tags: show or hide the rows under it, kept across launches.
    pub fn toggle_fold(&self, f: Fold) {
        let open = self.unfolded(&f);
        {
            let mut s = self.settings.borrow_mut();
            match &f {
                Fold::Categories => s.categories_open = !open,
                Fold::Account(id) if open => s.accounts_folded.push(id.clone()),
                Fold::Account(id) => s.accounts_folded.retain(|a| a != id),
                Fold::Tags => s.tags_folded = open,
            }
        }
        self.save_settings();
        *self.folded.borrow_mut() = Some(f);
        self.redraw();
    }

    /// Re-read the list alone, for the search typed: a search key changes nothing else `reload` reads, and reading it all
    /// again (every item twice, Watchtower twice) took 15 to 25 ms a key with 1,400 items. The items haven't changed, so
    /// the one shown stays as drawn while it's still the top match.
    pub fn search(&self) {
        let q = self.query.borrow().clone();
        let filter = self.filter.borrow().clone();
        if filter != Filter::Nearby {
            self.forget_position();
        }
        let all = |archived: bool| self.core.items(None, None, q.clone(), archived);
        let mut list = match &filter {
            Filter::Vault(a, v) => self.core.items(Some(a.clone()), Some(v.clone()), q.clone(), false),
            Filter::Archive => all(true),
            Filter::Trash => self.core.trashed_items(q.clone()),
            Filter::Favorites => all(false).into_iter().filter(|i| i.favorite).collect(),
            Filter::Nearby => {
                let here = self.near.borrow().here;
                let found = here.map(|p| self.core.nearby(p.lat, p.lon, p.accuracy, q.clone())).unwrap_or_default();
                self.near.borrow_mut().meters = found.iter().map(|n| (ItemRef::of(&n.item).key(), n.meters)).collect();
                found.into_iter().map(|n| n.item).collect()
            }
            Filter::Watchtower => {
                let (watch, dismissed, breached) = (self.watch.borrow(), self.dismissed.borrow(), self.breached.borrow());
                let flagged: HashSet<(&str, &str, &str)> = watch.iter().chain(dismissed.iter()).map(|w| (w.account_id.as_str(), w.vault_id.as_str(), w.id.as_str())).collect();
                all(false)
                    .into_iter()
                    .filter(|i| breached.contains_key(&ItemRef::of(i).key()) || flagged.contains(&(i.account_id.as_str(), i.vault_id.as_str(), i.id.as_str())))
                    .collect()
            }
            Filter::All => all(false),
            Filter::Kind(k) => all(false).into_iter().filter(|i| &i.kind == k).collect(),
            Filter::Tag(t) => all(false).into_iter().filter(|i| i.tags.contains(t)).collect(),
        };
        if self.settings.borrow().sort_recent && filter != Filter::Trash && filter != Filter::Nearby {
            list.sort_by_key(|i| std::cmp::Reverse(i.updated));
        }
        *self.items.borrow_mut() = list;
        self.redraw();
    }

    /// Find where this computer is, once, while Nearby is what the window shows. What was near last time stays until
    /// there's an answer.
    pub fn look_nearby(self: &Rc<Self>) {
        if self.locked.get() || self.page.get().is_some() || *self.filter.borrow() != Filter::Nearby {
            return;
        }
        let look = Look::default();
        {
            let mut near = self.near.borrow_mut();
            near.look.take();
            near.look = look.clone();
            near.finding = Fix::Looking;
        }
        self.redraw();
        let this = self.clone();
        glib::spawn_future_local(async move {
            // Another look, another list or a lock since: nothing is asked, and an answer is nobody's.
            let current = || Rc::ptr_eq(&this.near.borrow().look, &look);
            if !current() {
                return;
            }
            let found = crate::location::where_am_i(look.clone()).await;
            if !current() {
                return;
            }
            {
                let mut near = this.near.borrow_mut();
                near.here = found.ok();
                near.finding = found.err().unwrap_or(Fix::Found);
            }
            this.requery();
        });
    }

    /// Nearby's list closed: where this computer was goes with it.
    pub fn forget_position(&self) {
        let near = self.near.take();
        near.look.take();
    }

    /// Sync every open account; `asked` (a refresh by hand) also says when the server can't be reached, and shows it's
    /// syncing until it's done (`SYNC`: a bar under the search, the Inbox's button).
    pub fn sync_all(self: &Rc<Self>, asked: bool) {
        if self.locked.get() {
            return;
        }
        if asked {
            self.hold(SYNC, "asked");
        }
        if self.syncing.get() {
            self.sync_again.set(true);
            return;
        }
        self.syncing.set(true);
        self.sync_again.set(false);
        let e = self.epoch.get();
        let ids: Vec<String> = self.accounts.borrow().iter().map(|a| a.id.clone()).collect();
        // Saved or dismissed before now: what this sync reads is without them.
        self.dropped_inbox.borrow_mut().clear();
        let this = self.clone();
        glib::spawn_future_local(async move {
            let results = this
                .call(move |c| {
                    ids.into_iter()
                        .map(|id| {
                            let r = c.sync(id.clone());
                            // Not read: the Inbox keeps what it had.
                            let inbox = if r.is_ok() { c.inbox(id.clone()).ok().map(|l| (l, c.approvals(id.clone()).ok())) } else { None };
                            (id, r, inbox)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            this.syncing.set(false);
            // One asked for meanwhile runs next, and shows it until it's done.
            if !this.sync_again.get() {
                this.release(SYNC);
            }
            let mut first: Option<String> = None;
            let fresh = this.epoch.get() == e && !this.locked.get();
            if fresh && results.iter().all(|(_, r, _)| r.is_ok()) {
                this.synced.set(Some(std::time::Instant::now()));
            }
            for (id, r, inbox) in results {
                if let Some((entries, approvals)) = inbox.filter(|_| fresh && this.known_one(&id).is_some()) {
                    // A copy: `set_approvals` redraws.
                    let dropped = this.dropped_inbox.borrow().clone();
                    this.inbox.borrow_mut().insert(id.clone(), entries.into_iter().filter(|x| !dropped.contains(&x.id)).collect());
                    if let Some(l) = approvals {
                        this.set_approvals(&id, l.into_iter().filter(|x| !dropped.contains(&x.id)).collect());
                    }
                }
                match r {
                    Ok(()) | Err(PlaintextError::Locked) => {}
                    Err(PlaintextError::Network { .. }) if !asked => {}
                    Err(PlaintextError::SignedOut) => {
                        // The server ended this session: drop it here too (the password signs in again). Not after a
                        // lock meanwhile: an unlock since may have opened the account again (its own sync finds this),
                        // or a password unlock stored a new session.
                        if this.epoch.get() == e {
                            this.core.forget(id.clone());
                            this.keys.forget_session(&id);
                            this.core.disarm_pin();
                            this.arm_pin();
                        }
                        this.inbox.borrow_mut().remove(&id);
                        withdraw(this.approvals.borrow_mut().remove(&id).into_iter().flatten());
                        // Named: a fingerprint or face unlock opens every account before this sync finds which one was
                        // signed out.
                        first.get_or_insert_with(|| match this.known_one(&id) {
                            Some(k) => tf("{name} was signed out. Enter its password to sign in again.", &[("name", &k.name())]),
                            None => error_text(&PlaintextError::SignedOut),
                        });
                    }
                    Err(x) => {
                        first.get_or_insert_with(|| error_text(&x));
                    }
                }
            }
            if this.locked.get() {
                return;
            }
            if this.epoch.get() != e {
                // Locked and unlocked again meanwhile: the newer unlock's sync may have been turned away.
                if this.sync_again.get() {
                    this.sync_all(false);
                }
                return;
            }
            this.reload();
            if this.accounts.borrow().is_empty() {
                this.lock();
            }
            // Agents opens at once: each account's are read after its first sync, and again when the page opens.
            let ids: Vec<String> = this
                .accounts
                .borrow()
                .iter()
                .map(|a| a.id.clone())
                .filter(|id| {
                    let c = this.cache.borrow();
                    !c.agents.contains_key(id) && c.agent_reads.get(id).is_none_or(|(started, landed)| started == landed)
                })
                .collect();
            for id in ids {
                this.load_agents(&id);
            }
            match first {
                Some(x) => this.say(&x),
                None => this.show_problems(),
            }
            this.show_notice();
            if this.sync_again.get() {
                this.sync_all(false);
            }
        });
    }

    /// Read an account's agents into `cache` again, then redraw. A read that fails keeps the agents an earlier one read.
    pub fn load_agents(self: &Rc<Self>, account: &str) {
        let read = {
            let mut c = self.cache.borrow_mut();
            let n = c.agent_reads.entry(account.to_string()).or_default();
            n.0 += 1;
            n.0
        };
        let (this, a, e) = (self.clone(), account.to_string(), self.epoch.get());
        glib::spawn_future_local(async move {
            let a2 = a.clone();
            let r = this
                .call(move |c| {
                    let l = c.agents(a2.clone())?;
                    let verified = l.iter().filter(|x| c.is_verified(a2.clone(), x.name.clone())).map(|x| x.name.clone()).collect();
                    Ok::<_, PlaintextError>((l, verified))
                })
                .await;
            if this.epoch.get() != e || this.locked.get() {
                return;
            }
            {
                let mut c = this.cache.borrow_mut();
                let Some(n) = c.agent_reads.get_mut(&a).filter(|n| n.1 < read) else { return };
                n.1 = read;
                // Signed out of meanwhile: landed, so adding it again reads it again, but not kept.
                if this.account(&a).is_none() {
                    return;
                }
                if r.is_err() && matches!(c.agents.get(&a), Some(Ok(_))) {
                    return;
                }
                c.agents.insert(a, r.map_err(|e| error_text(&e)));
            }
            // Only the Agents page shows them; redrawing the lists for nothing would cost a full refill.
            if this.page.get() == Some(Page::Agents) {
                this.redraw();
            }
        });
    }

    /// The window came to the front: sync, unless a sync got through in the last minute (switching windows, for a
    /// screenshot say, shouldn't hold up what comes next).
    pub fn sync_on_focus(self: &Rc<Self>) {
        if !self.synced.get().is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            self.sync_all(false);
        }
    }

    /// The first account's server notice (a change to its terms, say) not shown in this run.
    fn show_notice(&self) {
        let next = self.accounts.borrow().iter().find_map(|a| a.notice.clone().filter(|n| !self.notices_shown.borrow().contains(&format!("{}/{}", a.id, n.id))).map(|n| (a.clone(), n)));
        if let (Some((a, n)), Some(f)) = (next, &self.hooks.borrow().notice) {
            self.notices_shown.borrow_mut().insert(format!("{}/{}", a.id, n.id));
            f(&a, &n);
        }
    }

    /// The person has read the server's notice: no device shows it again.
    pub fn dismiss_notice(self: &Rc<Self>, account: String, id: String) {
        let this = self.clone();
        glib::spawn_future_local(async move {
            if let Err(e) = this.call(move |c| c.dismiss_notice(account, id)).await {
                this.show(&e);
            }
        });
    }

    /// What the sync couldn't do (a vault that didn't verify, a damaged copy, a vault to leave).
    pub fn show_problems(&self) {
        self.drop_stale_leave();
        if self.warning_up() {
            return;
        }
        // A problem names a vault to leave or one whose unsent changes to review, never both.
        let (all, offers): (Vec<String>, Vec<Option<(String, String, Offer)>>) = self
            .accounts
            .borrow()
            .iter()
            .flat_map(|a| {
                a.problems.iter().zip(a.problem_vaults.iter().zip(&a.problem_unsent)).map(|(p, (l, u))| {
                    let offer = l.clone().map(|v| (v, Offer::Leave)).or_else(|| u.clone().map(|v| (v, Offer::Unsent)));
                    (p.clone(), offer.map(|(v, o)| (a.id.clone(), v, o)))
                })
            })
            .unzip();
        let i = self.problem_turn.get() % all.len().max(1);
        if let Some(p) = next_problem(&all, &self.problem_turn) {
            *self.leave_offer.borrow_mut() = offers[i].clone().map(|(a, v, o)| (p.clone(), a, v, o));
            self.say(&p);
        }
    }

    /// The sync problem about this vault's unsent changes, as the banner words it, while there is one.
    pub fn unsent_problem(&self, account: &str, vault: &str) -> Option<String> {
        let accounts = self.accounts.borrow();
        let a = accounts.iter().find(|a| a.id == account)?;
        a.problems.iter().zip(&a.problem_unsent).find(|(_, u)| u.as_deref() == Some(vault)).map(|(p, _)| p.clone())
    }

    /// A sync problem names this vault (one this device may not be able to open).
    pub fn is_problem_vault(&self, account: &str, vault: &str) -> bool {
        self.accounts.borrow().iter().any(|x| x.id == account && x.problem_vaults.iter().flatten().any(|p| p == vault))
    }

    /// A banner offering to leave a vault that's no longer a problem (left, here or elsewhere) goes, and so does one
    /// offering to review changes that were sent after all or dropped.
    pub fn drop_stale_leave(&self) {
        let Some((a, v, what)) = self.banner_offer() else { return };
        let still = match what {
            Offer::Leave => self.is_problem_vault(&a, &v),
            Offer::Unsent => self.unsent_problem(&a, &v).is_some(),
        };
        if !still {
            self.leave_offer.borrow_mut().take();
            self.set_banner(None);
        }
    }

    pub fn vault(&self, account: &str, id: &str) -> Option<VaultInfo> {
        self.vaults.borrow().iter().find(|v| v.account_id == account && v.id == id).cloned()
    }

    pub fn can_write(&self, account: &str, vault: &str) -> bool {
        self.vault(account, vault).is_some_and(|v| matches!(v.role, Some(Role::Writer | Role::Owner)))
    }

    /// Where a new item goes: the selected vault if writable, else the default vault of its (or the first) account.
    pub fn new_item_target(&self) -> Option<(String, String)> {
        let filter = self.filter.borrow().clone();
        if let Filter::Vault(a, v) = &filter
            && self.can_write(a, v)
        {
            return Some((a.clone(), v.clone()));
        }
        let acct = match &filter {
            Filter::Vault(a, _) => a.clone(),
            _ => self.accounts.borrow().first()?.id.clone(),
        };
        let v = self.vaults.borrow().iter().find(|v| v.account_id == acct && v.is_default).map(|v| v.id.clone())?;
        Some((acct, v))
    }

    /// Run a change, then reload; its error goes on the banner.
    pub fn act<T: Send + 'static>(
        self: &Rc<Self>,
        work: impl FnOnce(&PlaintextApp) -> Result<T, PlaintextError> + Send + 'static,
        then: impl FnOnce(&Rc<Model>, T) + 'static,
    ) {
        let this = self.clone();
        let e = self.epoch.get();
        glib::spawn_future_local(async move {
            let r = this.call(work).await;
            // Locked meanwhile: nothing shows over the lock screen.
            if this.epoch.get() != e {
                return;
            }
            this.reload();
            match r {
                Ok(v) => then(&this, v),
                Err(x) => this.show(&x),
            }
        });
    }

    /// `act`, at most one at a time per `key`; pages show it as busy meanwhile (`is_running`).
    pub fn act_key<T: Send + 'static>(
        self: &Rc<Self>,
        key: &str,
        what: &str,
        work: impl FnOnce(&PlaintextApp) -> Result<T, PlaintextError> + Send + 'static,
        then: impl FnOnce(&Rc<Model>, T) + 'static,
    ) {
        if !self.start(key, what) {
            return;
        }
        self.redraw();
        let (this, e, key) = (self.clone(), self.epoch.get(), key.to_string());
        glib::spawn_future_local(async move {
            let r = this.call(work).await;
            this.running.borrow_mut().remove(&key);
            if this.epoch.get() != e {
                // Unlocked again meanwhile: the new page drew it busy.
                this.redraw();
                return;
            }
            this.reload();
            match r {
                Ok(v) => then(&this, v),
                Err(x) => this.show(&x),
            }
        });
    }

    /// Mark `key` running, started by `what`, unless it already is.
    pub fn start(&self, key: &str, what: &str) -> bool {
        let mut r = self.running.borrow_mut();
        if r.contains_key(key) {
            return false;
        }
        r.insert(key.to_string(), (what.to_string(), std::time::Instant::now()));
        true
    }

    /// Mark `key` running (pages grey out what it covers) for work that isn't an `act_key`; false if it already is.
    pub fn hold(&self, key: &str, what: &str) -> bool {
        let new = self.start(key, what);
        if new {
            self.redraw();
        }
        new
    }

    pub fn release(&self, key: &str) {
        if self.running.borrow_mut().remove(key).is_some() {
            self.redraw();
        }
    }

    pub fn is_running(&self, key: &str) -> bool {
        self.running.borrow().contains_key(key)
    }

    /// Redraw without reading Rust again.
    pub fn changed(&self) {
        self.badge();
        if let Some(f) = &self.hooks.borrow().data {
            f();
        }
    }

    /// The Inbox's count on the app's icon in the dock or taskbar (UI.md "Inbox"), while unlocked.
    pub fn badge(&self) {
        let n = if self.locked.get() { 0 } else { self.inbox_count() };
        if self.badged.replace(n) != n {
            crate::tray::badge(n);
        }
    }

    /// Rename a tag (or take it off, `to` None) on every item that has it, in every account and vault you can edit:
    /// the sidebar's Tags (UI.md "Home").
    pub fn retag(self: &Rc<Self>, from: &str, to: Option<&str>) {
        if !self.start("retag", "retag") {
            return;
        }
        self.redraw();
        let (f, to) = (from.to_string(), to.map(|t| t.trim().to_string()));
        let (this, e, from, to2) = (self.clone(), self.epoch.get(), f.clone(), to.clone());
        glib::spawn_future_local(async move {
            let r = this.call(move |c| c.retag(f, to)).await;
            this.running.borrow_mut().remove("retag");
            if this.epoch.get() != e {
                return this.redraw();
            }
            // The list showing the tag follows it to its new name (not one picked meanwhile).
            if let (Ok(_), Some(to)) = (&r, &to2)
                && *this.filter.borrow() == Filter::Tag(from.clone())
            {
                *this.filter.borrow_mut() = Filter::Tag(to.clone());
            }
            this.reload();
            let r = match r {
                Ok(r) => r,
                Err(x) => return this.show(&x),
            };
            if r.items > 0 {
                this.toast(&match to2 {
                    Some(_) => tf("Renamed the tag on {n} items", &[("n", &r.items)]),
                    None => tf("Took the tag off {n} items", &[("n", &r.items)]),
                });
            }
            let names = |l: &[String]| l.iter().map(|v| crate::sharing::vault_name(v)).collect::<Vec<_>>().join(", ");
            // One banner for both, so neither hides the other.
            let mut said = vec![];
            if !r.failed.is_empty() {
                said.push(tf("The tag changed on this device, but {vaults} didn't take it yet. The next sync tries again.", &[("vaults", &names(&r.failed))]));
            }
            if !r.skipped.is_empty() {
                said.push(tf("You can only view {vaults}, so the items there keep the tag.", &[("vaults", &names(&r.skipped))]));
            }
            if !said.is_empty() {
                this.say(&said.join(" "));
            }
        });
    }

    /// The Inbox's badge: what can be acted on (an unreadable entry has no id), over the unlocked accounts.
    pub fn inbox_count(&self) -> usize {
        inbox_count(&self.inbox.borrow()) + self.approvals.borrow().values().map(Vec::len).sum::<usize>()
    }

    /// An agent's session waits for its owner while they may not have the window open (the app syncs on focus): read
    /// the requests every 30 seconds while unlocked, which is one small request per account.
    pub fn poll_approvals(self: &Rc<Self>) {
        if self.locked.get() || self.approvals_read.get().is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return;
        }
        self.approvals_read.set(Some(std::time::Instant::now()));
        let ids: Vec<String> = self.accounts.borrow().iter().map(|a| a.id.clone()).collect();
        let (this, e) = (self.clone(), self.epoch.get());
        glib::spawn_future_local(async move {
            let read = this.call(move |c| ids.into_iter().map(|id| (id.clone(), c.approvals(id).ok())).collect::<Vec<_>>()).await;
            if this.epoch.get() != e || this.locked.get() {
                return;
            }
            let dropped = this.dropped_inbox.borrow().clone();
            for (id, l) in read {
                if let Some(l) = l.filter(|_| this.known_one(&id).is_some()) {
                    this.set_approvals(&id, l.into_iter().filter(|x| !dropped.contains(&x.id)).collect());
                }
            }
        });
    }

    /// An account's waiting approvals as just read: a new one is also a desktop notification, one gone is withdrawn.
    fn set_approvals(&self, account: &str, now: Vec<AgentApproval>) {
        let was = self.approvals.borrow_mut().insert(account.to_string(), now.clone()).unwrap_or_default();
        if was == now {
            return;
        }
        if let Some(app) = gtk::gio::Application::default() {
            for a in now.iter().filter(|a| !was.iter().any(|w| w.id == a.id)) {
                let title = if a.vault_name.is_empty() { tf("{name} asks to open a vault", &[("name", &a.agent)]) } else { tf("{name} asks to open {vault}", &[("name", &a.agent), ("vault", &crate::sharing::vault_name(&a.vault_name))]) };
                let n = gtk::gio::Notification::new(&title);
                n.set_body(Some(t("Allow or turn down this session in Plaintext's Inbox.")));
                n.set_default_action("app.show-inbox");
                app.send_notification(Some(&format!("approval-{}", a.id)), &n);
            }
        }
        withdraw(was.into_iter().filter(|w| !now.iter().any(|a| a.id == w.id)));
        self.changed();
    }

    /// An approval answered here (`answered`), or found gone: off the Inbox now, not after the next read. One gone may
    /// come back, as the same request, while the agent still asks.
    pub fn drop_approval(&self, account: &str, id: &str, answered: bool) {
        if answered {
            self.dropped_inbox.borrow_mut().insert(id.to_string());
        }
        let left: Vec<AgentApproval> = self.approvals.borrow().get(account).map(|l| l.iter().filter(|x| x.id != id).cloned().collect()).unwrap_or_default();
        self.set_approvals(account, left);
    }

    /// Saved or dismissed: off the Inbox now, not after the next sync.
    pub fn drop_inbox(&self, account: &str, id: &str) {
        if let Some(l) = self.inbox.borrow_mut().get_mut(account) {
            l.retain(|x| x.id != id);
        }
        self.dropped_inbox.borrow_mut().insert(id.to_string());
        self.changed();
    }

    /// Vaults an account can share, or give an agent: ones it manages, never the Account vault (it holds the
    /// account's own login).
    pub fn shareable(&self, account: &str) -> Vec<VaultInfo> {
        self.vaults.borrow().iter().filter(|v| v.account_id == account && v.role == Some(Role::Owner) && !v.is_account).cloned().collect()
    }

    /// Vaults an account can add items to (an Inbox item saved there, say).
    pub fn writable(&self, account: &str) -> Vec<VaultInfo> {
        self.vaults.borrow().iter().filter(|v| v.account_id == account && matches!(v.role, Some(Role::Writer | Role::Owner))).cloned().collect()
    }

    pub fn set_flags(self: &Rc<Self>, r: &ItemRef, favorite: bool, archived: bool) {
        let r = r.clone();
        self.act(move |c| c.set_flags(r.account, r.vault, r.item, favorite, archived), |_, _| {});
    }

    /// Link another item of the same vault to this one, or take the link off.
    pub fn set_related(self: &Rc<Self>, r: &ItemRef, other: &str, on: bool) {
        let (r, other) = (r.clone(), other.to_string());
        self.act(move |c| c.set_related(r.account, r.vault, r.item, vec![other], on), |_, _| {});
    }

    /// Dismiss a Watchtower finding on an item (`ids`: a group of copies in its vault), on every device, with Undo on
    /// the toast; or show it again.
    pub fn dismiss_finding(self: &Rc<Self>, finding: Finding, r: &ItemRef, ids: Vec<String>, title: &str, dismissed: bool) {
        let (r2, rr, title) = (r.clone(), r.clone(), if title.is_empty() { t("Untitled").to_string() } else { title.to_string() });
        let ids2 = ids.clone();
        self.act(move |c| c.set_dismissed(r2.account, r2.vault, ids2, finding, dismissed), move |m, _| {
            if dismissed {
                let m2 = m.clone();
                let said = if finding == Finding::NoTwoFactor { tf("Stopped suggesting two-factor for {title}", &[("title", &title)]) } else { tf("Dismissed for {title}", &[("title", &title)]) };
                m.toast_undo(&said, move || m2.dismiss_finding(finding, &rr, ids.clone(), &title, false));
            }
        });
    }

    /// Why `refs` (the list's selection) can't be merged into one item, if they can't.
    pub fn merge_off(&self, refs: &[ItemRef]) -> Option<String> {
        if let Some(r) = refs.iter().find(|r| !self.can_write(&r.account, &r.vault)) {
            let vault = self.vaults.borrow().iter().find(|v| v.id == r.vault).map(|v| crate::sharing::vault_name(&v.name).to_string()).unwrap_or_default();
            return Some(tf("You can only view {vault}, so its items can’t be merged.", &[("vault", &vault)]));
        }
        let picked: HashSet<String> = refs.iter().map(ItemRef::key).collect();
        let items = self.items.borrow();
        let kinds: HashSet<&str> = items.iter().filter(|i| picked.contains(&ItemRef::of(i).key())).map(|i| i.kind.as_str()).collect();
        (kinds.len() > 1).then(|| t("Only items of the same type can be merged.").to_string())
    }

    /// Make one item of several (a group of copies, or the list's selection): `keep` gets everything the others have
    /// that it doesn't, and they go to Recently Deleted.
    pub fn merge(self: &Rc<Self>, keep: &ItemSummary, others: Vec<ItemSummary>) {
        let key = |i: &ItemSummary| ItemKey { account: i.account_id.clone(), vault: i.vault_id.clone(), id: i.id.clone() };
        let (k, os, kept) = (key(keep), others.iter().map(key).collect::<Vec<_>>(), ItemRef::of(keep));
        let title = if keep.title.is_empty() { t("Untitled").to_string() } else { keep.title.clone() };
        self.act_key("items-merge", "merge", move |c| c.merge_batch(k, os), move |m, results| {
            // The merged item is the one selected, unless something else was picked meanwhile.
            let ours = |r: &ItemRef| *r == kept || others.iter().any(|o| ItemRef::of(o) == *r);
            if m.picked.borrow().len() > 1 && m.picked.borrow().iter().all(ours) {
                m.picked.borrow_mut().clear();
                *m.selected.borrow_mut() = Some(kept.clone());
                m.changed();
            }
            let stayed: Vec<String> = others
                .iter()
                .zip(results)
                .filter_map(|(o, r)| Some(tf("{title}: {error}", &[("title", &if o.title.is_empty() { t("Untitled") } else { &o.title }), ("error", &crate::l10n::lookup(&r.error?))])))
                .collect();
            if stayed.is_empty() {
                m.toast(&tf("Merged into {title}", &[("title", &title)]));
            } else {
                m.say(&tf("Merged into {title}, but {n} items stayed where they were: {failures}", &[("title", &title), ("n", &stayed.len()), ("failures", &stayed.join("; "))]));
            }
        });
    }

    /// Deleting moves the item to Recently Deleted, with Undo on the toast instead of asking first.
    pub fn delete(self: &Rc<Self>, r: &ItemRef, title: &str) {
        let (r2, title) = (r.clone(), if title.is_empty() { t("Untitled").to_string() } else { title.to_string() });
        let rr = r.clone();
        self.act(move |c| c.trash_item(r2.account, r2.vault, r2.item), move |m, _| {
            if m.selected.borrow().as_ref() == Some(&rr) {
                *m.selected.borrow_mut() = None;
                m.reload();
            }
            let m2 = m.clone();
            m.toast_undo(&tf("Moved {title} to Recently Deleted", &[("title", &title)]), move || m2.restore(&rr));
        });
    }

    /// Delete several items at once (the list's selection), with one Undo for all of them: one pull and one push per
    /// vault, however many (`trash_items`). Once at a time: a second click while it runs does nothing.
    pub fn delete_many(self: &Rc<Self>, refs: Vec<ItemRef>) {
        let work: Vec<_> = refs.iter().map(ItemRef::triple).collect();
        self.act_key(
            "items-delete",
            "delete",
            move |c| Ok::<_, PlaintextError>(c.trash_items(work, true)),
            move |m, results| {
                m.picked.borrow_mut().clear();
                *m.selected.borrow_mut() = None;
                // Read again by `act_key` already: drawn without the selection.
                m.changed();
                let mut done = vec![];
                let mut error = None;
                for (r, res) in refs.iter().zip(results) {
                    match res {
                        Ok(()) => done.push(r.triple()),
                        Err(e) => error = error.or(Some(e)),
                    }
                }
                if let Some(e) = error {
                    m.say(&tf("{n} items couldn't be deleted: {error}", &[("n", &(refs.len() - done.len())), ("error", &error_text(&e))]));
                }
                if !done.is_empty() {
                    let (m2, n) = (m.clone(), done.len());
                    m.toast_undo(&tf("Moved {n} items to Recently Deleted", &[("n", &n)]), move || {
                        let back = done.clone();
                        // All in one go; the first failure goes on the banner.
                        m2.act(move |c| c.trash_items(back, false).into_iter().collect::<Result<Vec<()>, _>>().map(drop), |_, _| {});
                    });
                }
            },
        );
    }

    pub fn restore(self: &Rc<Self>, r: &ItemRef) {
        let r = r.clone();
        self.act_key(&r.busy_key(), "restore", move |c| c.restore_item(r.account, r.vault, r.item), |_, _| {});
    }

    pub fn delete_for_good(self: &Rc<Self>, r: &ItemRef) {
        let r2 = r.clone();
        self.act_key(&r.busy_key(), "purge", move |c| c.purge_item(r2.account, r2.vault, r2.item), |m, _| {
            *m.selected.borrow_mut() = None;
            m.reload();
        });
    }

    /// Copy one field of an item from the list or a shortcut.
    pub fn copy_field(&self, r: &ItemRef, which: &str) {
        self.copy_field_with(r, which, Self::copy_value);
    }

    /// The same from Quick Access (`copy`).
    pub fn copy_quick(&self, r: &ItemRef, which: &str) {
        self.copy_field_with(r, which, Self::copy);
    }

    fn copy_field_with(&self, r: &ItemRef, which: &str, copy: fn(&Self, &str, &str, bool)) {
        let Ok(d) = self.core.item(r.account.clone(), r.vault.clone(), r.item.clone()) else { return };
        self.copy_from(&d, which, copy);
    }

    /// The copy shortcuts: from what the item pane shows, an earlier version when one is open.
    pub fn copy_shown(&self, r: &ItemRef, which: &str) {
        let Ok(d) = self.core.item(r.account.clone(), r.vault.clone(), r.item.clone()) else { return };
        let at = self.open_version.borrow().as_ref().filter(|(v, _)| v == r).map(|(_, at)| *at);
        let i = at.and_then(|at| d.history.iter().position(|v| v.updated == at));
        match i {
            Some(i) => {
                if let Ok(v) = self.core.item_version(r.account.clone(), r.vault.clone(), r.item.clone(), i as u32) {
                    self.copy_from(&v, which, Self::copy_value);
                }
            }
            None => self.copy_from(&d, which, Self::copy_value),
        }
    }

    fn copy_from(&self, d: &plaintext_ffi::ItemData, which: &str, copy: fn(&Self, &str, &str, bool)) {
        match which {
            "username" if !d.username.is_empty() => copy(self, &d.username, t("Username"), false),
            "totp" => {
                if let Some(c) = plaintext_ffi::totp_code(d.totp.clone()) {
                    copy(self, &c.code, t("One-time code"), true);
                } else if !d.totp.is_empty() {
                    self.toast(t("That one-time code setting isn’t valid."));
                }
            }
            "password" if !d.password.is_empty() => copy(self, &d.password, t("Password"), true),
            _ => {}
        }
    }

    /// Redraw the lists and Settings without reading Rust again.
    pub fn redraw(&self) {
        self.badge();
        let h = self.hooks.borrow();
        for f in [&h.data, &h.settings].into_iter().flatten() {
            f();
        }
    }

    // ----- Watchtower -----

    /// Items Watchtower lists, for the sidebar.
    pub fn watch_count(&self) -> u32 {
        let watch = self.watch.borrow();
        let extra = self.live_breaches().iter().filter(|k| !watch.iter().any(|w| format!("{}/{}/{}", w.account_id, w.vault_id, w.id) == **k)).count();
        (watch.len() + extra) as u32
    }

    /// The breached items still listed: not deleted, archived, left or signed out of since the check (as of the last
    /// reload, which every change to the items is followed by).
    pub fn live_breaches(&self) -> Vec<String> {
        let b = self.breached.borrow();
        self.live_breached.borrow().iter().filter(|k| b.contains_key(*k)).cloned().collect()
    }

    fn forget_breach_lookups(&self) {
        self.breach_seen.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// Forget every breach count; a check still running stops.
    fn reset_breaches(&self) {
        self.breach_run.fetch_add(1, Ordering::SeqCst);
        self.breach_checking.set(false);
        self.breach_checked.set(false);
        *self.breach_error.borrow_mut() = None;
        self.breached.borrow_mut().clear();
    }

    /// Settings' "Website icons": off deletes the icons fetched so far and asks no site again.
    pub fn set_site_icons(self: &Rc<Self>, on: bool) {
        self.settings.borrow_mut().site_icons = on;
        self.save_settings();
        self.core.set_site_icons(on);
        crate::icons::clear();
        self.reload();
    }

    pub fn set_breach_check(self: &Rc<Self>, on: bool) {
        self.settings.borrow_mut().breach_check = on;
        self.save_settings();
        self.reset_breaches();
        self.forget_breach_lookups();
        if !on {
            self.core.forget_breached_sites();
        }
        self.reload();
        if on {
            self.check_breaches();
        }
    }

    /// Which items have a password, and when each last changed, as one number.
    fn password_items(&self) -> u64 {
        password_hash(&self.core.items(None, None, String::new(), false))
    }

    /// Watchtower is on screen: check for breaches if it's on and no check has finished since the last lock, edit or
    /// change to the items.
    pub fn breaches_wanted(self: &Rc<Self>) {
        if self.settings.borrow().breach_check && !self.breach_checked.get() && self.breach_error.borrow().is_none() {
            self.check_breaches();
        }
    }

    /// Ask Have I Been Pwned about every password: only the first 5 characters of each one's SHA-1 leave this computer.
    /// Its list of breached sites comes whole, once a day.
    pub fn check_breaches(self: &Rc<Self>) {
        if self.breach_checking.get() || self.locked.get() || !self.settings.borrow().breach_check {
            return;
        }
        let run = self.breach_run.fetch_add(1, Ordering::SeqCst) + 1;
        self.breach_items.set(self.password_items());
        self.breach_checking.set(true);
        self.breach_checked.set(false);
        *self.breach_error.borrow_mut() = None;
        for n in self.breach_progress.iter() {
            n.store(0, Ordering::SeqCst);
        }
        self.redraw();
        let (this, counter, seen, progress) = (self.clone(), self.breach_run.clone(), self.breach_seen.clone(), self.breach_progress.clone());
        glib::spawn_future_local(async move {
            let c2 = counter.clone();
            let r = this.call(move |c| breach_counts(c, &c2, run, &seen, &progress)).await;
            // Locked, turned off or started again meanwhile: whatever did that has reset the state already.
            if counter.load(Ordering::SeqCst) != run {
                return;
            }
            this.breach_checking.set(false);
            match r {
                Some(Ok((found, sites))) => {
                    *this.breached.borrow_mut() = found;
                    *this.breach_error.borrow_mut() = sites;
                    this.breach_checked.set(true);
                }
                Some(Err(e)) => *this.breach_error.borrow_mut() = Some(e),
                None => {}
            }
            this.reload();
        });
    }

    /// An item's password changed: its breach count is out of date, so Watchtower checks again.
    pub fn password_changed(self: &Rc<Self>, r: &ItemRef) {
        if !self.settings.borrow().breach_check {
            return;
        }
        let kept: HashMap<String, u64> = self.breached.borrow().iter().filter(|(k, _)| **k != r.key()).map(|(k, v)| (k.clone(), *v)).collect();
        self.reset_breaches();
        *self.breached.borrow_mut() = kept;
        // Not behind a sidebar page (Inbox, say): going back to Watchtower checks then.
        if *self.filter.borrow() == Filter::Watchtower && self.page.get().is_none() {
            self.check_breaches();
        }
    }

    /// Watchtower's Change: a new password goes into the item's history first (so leaving for the site, which can
    /// lock Plaintext, can't lose it), then `edit` opens the editor with it.
    pub fn change_item_password(self: &Rc<Self>, r: &ItemRef, edit: impl FnOnce(&Rc<Model>, ItemData) + 'static) {
        if self.changing.replace(true) {
            return;
        }
        let mut pw = zeroize::Zeroizing::new(crate::editor::generate_for(self, crate::editor::GenScope::Item, true));
        let (r2, rr, p2) = (r.clone(), r.clone(), pw.to_string());
        let (this, e) = (self.clone(), self.epoch.get());
        glib::spawn_future_local(async move {
            let r = this.call(move |c| c.keep_password(r2.account, r2.vault, r2.item, p2)).await;
            this.changing.set(false);
            if this.epoch.get() != e {
                return;
            }
            this.reload();
            match r {
                Ok(()) => {
                    if let Ok(mut d) = this.core.item(rr.account, rr.vault, rr.item) {
                        // The old password, now in the item's history: this copy goes.
                        drop(zeroize::Zeroizing::new(std::mem::replace(&mut d.password, std::mem::take(&mut *pw))));
                        edit(&this, d);
                    }
                }
                Err(x) => this.show(&x),
            }
        });
    }

    // ----- Vaults -----

    /// `then` gets the new vault's id.
    pub fn create_vault(self: &Rc<Self>, account: &str, name: &str, then: impl FnOnce(&Rc<Model>, &str) + 'static) {
        let (a, n) = (account.to_string(), name.trim().to_string());
        // A name dialog opened before the last one started still gets here: say why nothing happens.
        if self.is_running(NEW_VAULT) {
            return self.toast(t("Still creating the last vault. Try again in a moment."));
        }
        let (a2, n2) = (a.clone(), n.clone());
        self.act_key(NEW_VAULT, &format!("new/{a}"), move |c| c.create_vault(a2, n2), move |m, id| {
            *m.filter.borrow_mut() = Filter::Vault(a, id.clone());
            *m.selected.borrow_mut() = None;
            m.reload();
            m.toast(&tf("Created {name}", &[("name", &crate::sharing::vault_name(&n))]));
            then(m, &id);
        });
    }

    pub fn rename_vault(self: &Rc<Self>, account: &str, vault: &str, name: &str, then: impl FnOnce(&Rc<Model>) + 'static) {
        let key = vault_key(account, vault);
        if self.is_running(&key) {
            return self.toast(t("Still busy with this vault. Try again in a moment."));
        }
        let (a, v, n) = (account.to_string(), vault.to_string(), name.trim().to_string());
        self.act_key(&key, "rename", move |c| c.rename_vault(a, v, n), move |m, _| then(m));
    }

    /// Stop using a vault, with your agents. The server deletes it if nobody else uses it (`deletes`: so the check said).
    pub fn leave_vault(self: &Rc<Self>, account: &str, vault: &str, name: &str, deletes: bool, then: impl FnOnce(&Rc<Model>) + 'static) {
        let key = vault_key(account, vault);
        // A second confirm dialog (the vault page's and Settings', say) while the first leave or a rename runs.
        if self.is_running(&key) {
            return self.toast(t("Still busy with this vault. Try again in a moment."));
        }
        // Left already (that other dialog, or a sync): nothing to do.
        if self.vault(account, vault).is_none() && !self.is_problem_vault(account, vault) {
            return;
        }
        let (a, v, n) = (account.to_string(), vault.to_string(), name.to_string());
        let gone = (a.clone(), v.clone());
        self.act_key(&key, "leave", move |c| c.leave_vault(a, v), move |m, _| {
            // Its sync problem went with it: the others show, as on Android.
            m.drop_stale_leave();
            if m.banner_text.borrow().is_none() {
                m.show_problems();
            }
            if m.selected.borrow().as_ref().is_some_and(|r| (&r.account, &r.vault) == (&gone.0, &gone.1)) {
                *m.selected.borrow_mut() = None;
                m.reload();
            }
            let name = crate::sharing::vault_name(&n);
            m.toast(&if deletes { tf("Deleted {name}", &[("name", &name)]) } else { tf("Left {name}", &[("name", &name)]) });
            then(m);
        });
    }

    // ----- Import and export -----

    /// Getting started's import step is done.
    fn imported(&self) {
        if !self.settings.borrow().imported {
            self.settings.borrow_mut().imported = true;
            self.save_settings();
        }
    }

    /// What importing the file at `path` into `account` would do (`import_preview`), or what to say instead: a file
    /// that's too big, can't be read, or isn't that format.
    pub async fn import_preview(&self, account: String, format: ImportFormat, path: std::path::PathBuf) -> Result<Vec<ImportPart>, String> {
        match self.call(move |c| read_import(&path).map(|data| c.import_preview(account, format, data))).await {
            Ok(r) => r.map_err(|e| error_text(&e)),
            Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => Err(t("That file is over 1 GB, too big to be an export. Check that you picked the right one.").into()),
            Err(_) => Err(t("Couldn’t read that file. Check that you can open it, then try again.").into()),
        }
    }

    /// Import a 1Password, Bitwarden, CSV or Credential Exchange export into `account`: into `vault`, or with None into
    /// its vaults of the same names (Credential Exchange's into the default vault), telling `watch` how it goes (kept in
    /// `import_watch` meanwhile, so it can be stopped without the dialog). `done` gets its outcome (or what to say
    /// instead) unless a lock came first, and says whether it showed it (the Import dialog may be gone). A lock doesn't
    /// stop an import already sent, so it says what happened rather than dropping the result, since importing again
    /// adds the items twice.
    pub fn import(
        self: &Rc<Self>,
        account: String,
        format: ImportFormat,
        path: std::path::PathBuf,
        vault: Option<String>,
        watch: ImportWatch,
        done: impl FnOnce(Result<&ImportResult, String>) -> bool + 'static,
    ) {
        if self.importing.replace(true) {
            let text = t("Still importing the last file");
            if !done(Err(text.into())) {
                self.toast(text);
            }
            return;
        }
        *self.import_watch.borrow_mut() = Some(watch.clone());
        let e = self.epoch.get();
        let this = self.clone();
        glib::spawn_future_local(async move {
            let r = this.call(move |c| read_import(&path).map(|data| c.import_items_with_progress(account, format, data, vault, Box::new(watch)))).await;
            this.importing.set(false);
            this.import_watch.borrow_mut().take();
            let r = match r {
                Ok(r) => r,
                Err(_) if this.locked.get() => return,
                // The file changed since the summary read it (deleted, moved, grown).
                Err(e) => {
                    let text = if e.kind() == std::io::ErrorKind::FileTooLarge {
                        t("That file is over 1 GB, too big to be an export. Check that you picked the right one.")
                    } else {
                        t("Couldn’t read that file. Check that you can open it, then try again.")
                    };
                    if !done(Err(text.into())) {
                        this.say(text);
                    }
                    return;
                }
            };
            let locked = this.epoch.get() != e;
            if !this.locked.get() {
                this.reload();
            }
            if r.is_ok() {
                this.imported();
            }
            match r {
                Ok(r) if locked => {
                    // Said on the lock screen too, which names nothing from the vaults (the warning may name files).
                    // Two whole sentences, as the web app says it.
                    let imported = tf("Plaintext imported {n} items before it locked.", &[("n", &r.items)]);
                    this.warn(&if r.incomplete { format!("{imported} {}", t("Some of it may not have reached the server. Check your items before importing that file again, and keep the file until then.")) } else { imported })
                }
                Err(_) if locked => this.warn(t("Plaintext locked during the import, so some of it may be missing. Check your items before importing that file again, and keep the file until then.")),
                Ok(r) => {
                    if !done(Ok(&r)) {
                        this.toast(&tf("Imported {n} items.", &[("n", &r.items)]));
                        if let Some(w) = r.warning {
                            this.warn(&crate::l10n::lookup(&w));
                        }
                    }
                }
                Err(x) => {
                    if !done(Err(error_text(&x))) {
                        this.show(&x);
                    }
                }
            }
        });
    }

    /// Stop the running import after the item it's on (from the Still importing question, once its dialog is gone).
    pub fn stop_import(&self) {
        if let Some(w) = &*self.import_watch.borrow() {
            w.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Unencrypted Bitwarden JSON of one vault or every open one, made before the Save dialog opens.
    pub async fn export(&self, account: Option<String>, vault: Option<String>) -> Result<zeroize::Zeroizing<Vec<u8>>, PlaintextError> {
        self.call(move |c| c.export_items(account, vault)).await.map(zeroize::Zeroizing::new)
    }
}

/// "9,644,130", or as the app's language writes it ("9.644.130").
pub fn grouped(n: impl Into<u64>) -> String {
    crate::l10n::grouped(n.into())
}

/// An import's latest step, filled in on its thread for the Import dialog to show, and whether to stop it. Clones
/// share both.
#[derive(Default, Clone)]
pub struct ImportWatch {
    pub step: Arc<Mutex<Option<ImportStep>>>,
    pub stop: Arc<std::sync::atomic::AtomicBool>,
}

impl ImportListener for ImportWatch {
    fn progress(&self, step: ImportStep) -> bool {
        *self.step.lock().expect("lock") = Some(step);
        !self.stop.load(Ordering::Relaxed)
    }
}

/// Wipe an item read only to look at: its password, old passwords, notes, one-time code setup and fields.
pub fn scrub(mut d: ItemData) {
    use zeroize::Zeroize;
    d.password.zeroize();
    d.notes.zeroize();
    d.totp.zeroize();
    d.password_history.iter_mut().for_each(|p| p.password.zeroize());
    d.sections.iter_mut().flat_map(|s| &mut s.fields).for_each(|f| f.value.zeroize());
}

/// The kinds (in the kind picker's order) and tags (by name) `items` have, with how many of each, and the picture of
/// someone's own kind (`ItemSummary::icon`).
#[allow(clippy::type_complexity)]
fn kinds_and_tags(items: &[ItemSummary]) -> (Vec<(String, u32, String)>, Vec<(String, u32)>) {
    let order: Vec<String> = plaintext_ffi::item_kinds().into_iter().map(|k| k.id).collect();
    let mut kinds: Vec<(String, u32, String)> = vec![];
    let mut tags: std::collections::BTreeMap<String, u32> = Default::default();
    for i in items {
        let icon = if order.contains(&i.kind) { "" } else { &i.icon };
        match kinds.iter_mut().find(|(k, ..)| *k == i.kind) {
            Some((_, n, ico)) => {
                *n += 1;
                if ico.is_empty() {
                    *ico = icon.into();
                }
            }
            None => kinds.push((i.kind.clone(), 1, icon.into())),
        }
        for t in &i.tags {
            *tags.entry(t.clone()).or_default() += 1;
        }
    }
    kinds.sort_by_key(|(k, ..)| order.iter().position(|o| o == k).unwrap_or(usize::MAX));
    let mut tags: Vec<(String, u32)> = tags.into_iter().collect();
    tags.sort_by_cached_key(|(t, _)| t.to_lowercase());
    (kinds, tags)
}

/// Which of `items` have a password, and when each last changed, as one number, whatever order they come in.
fn password_hash(items: &[ItemSummary]) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault};
    let h = BuildHasherDefault::<std::hash::DefaultHasher>::default();
    items.iter().filter(|i| i.has_password).fold(0u64, |acc, i| acc.wrapping_add(h.hash_one((&i.account_id, &i.vault_id, &i.id, i.updated))))
}

/// The largest file Import reads: exports with attachments (1PUX) can be big, but not this big.
const MAX_IMPORT: u64 = 1 << 30;

/// An export to import, unless it's bigger than any export (a file picked by mistake, say).
fn read_import(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let f = std::fs::File::open(path)?;
    let too_big = || std::io::Error::from(std::io::ErrorKind::FileTooLarge);
    let len = f.metadata()?.len();
    if len > MAX_IMPORT {
        return Err(too_big());
    }
    // Room for all of it up front, so no unzeroized copy is left behind by growing. The size can be wrong (a pipe,
    // /proc): the read stops past the limit anyway.
    let mut data = zeroize::Zeroizing::new(Vec::with_capacity(len as usize));
    f.take(MAX_IMPORT + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_IMPORT {
        return Err(too_big());
    }
    Ok(std::mem::take(&mut *data))
}

/// `breach_counts`' counts, and why the list of breached sites didn't come, if it didn't.
type Counted = (HashMap<String, u64>, Option<String>);

/// How many breaches each item's password was seen in (those seen at all), asking only about passwords not in `seen`;
/// `None` when `run` was superseded (a lock, the check turned off, or a newer check). Stops at the first failed lookup:
/// offline, each of the rest would wait out its own timeout.
fn breach_counts(c: &PlaintextApp, now: &AtomicU64, run: u64, seen: &Mutex<HashMap<[u8; 32], u64>>, progress: &[AtomicU64; 2]) -> Option<Result<Counted, String>> {
    use sha2::{Digest, Sha256};
    let mut found = HashMap::new();
    let failed = |e: PlaintextError| match e {
        PlaintextError::Network { .. } => t("Couldn’t reach Have I Been Pwned, so the breach check didn’t finish. Check your connection and try again.").to_string(),
        e => error_text(&e),
    };
    let items = c.breach_items();
    progress[1].store(items.len() as u64, Ordering::SeqCst);
    for (done, s) in items.into_iter().enumerate() {
        if now.load(Ordering::SeqCst) != run {
            return None;
        }
        progress[0].store(done as u64 + 1, Ordering::SeqCst);
        let r = ItemRef::of(&s);
        // Signed out of meanwhile (a lock moves `run` on): the rest still counts.
        // Read now, not when listed: one that has become the account password meanwhile is skipped too.
        let Some(pw) = c.breach_password(r.account.clone(), r.vault.clone(), r.item.clone()) else { continue };
        let pw = zeroize::Zeroizing::new(pw);
        let hash: [u8; 32] = Sha256::digest(pw.as_bytes()).into();
        let known = seen.lock().unwrap_or_else(|e| e.into_inner()).get(&hash).copied();
        let n = match known {
            Some(n) => n,
            None => match plaintext_ffi::breach_count(pw.to_string()) {
                Ok(n) => {
                    // Checked under the lock a lock's clearing takes, after moving `run` on: nothing outlasts it.
                    let mut g = seen.lock().unwrap_or_else(|e| e.into_inner());
                    if now.load(Ordering::SeqCst) != run {
                        return None;
                    }
                    g.insert(hash, n);
                    n
                }
                Err(e) => return Some(Err(failed(e))),
            },
        };
        if n > 0 {
            found.insert(r.key(), n);
        }
    }
    if now.load(Ordering::SeqCst) != run {
        return None;
    }
    // Last, so the passwords are checked without it too.
    let sites = c.load_breached_sites().err().map(failed);
    Some(Ok((found, sites)))
}

/// Time since boot, the time asleep included (`Instant` stops while suspended; the wall clock can be set back).
fn now() -> Duration {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `t` is a valid timespec to write to; CLOCK_BOOTTIME exists on every Linux GTK 4 runs on.
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t) };
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

/// Only what ending a session needs.
fn token_only(mut u: UnlockData) -> UnlockData {
    use zeroize::Zeroize;
    u.account_key.zeroize();
    u.account_id.clear();
    u
}

/// `alex@vault.example.com`.
pub fn account_label(server: &str, username: &str) -> String {
    format!("{username}@{}", server.split_once("://").map_or(server, |(_, h)| h))
}

/// Take approvals' desktop notifications away: answered, gone, or their account locked or signed out.
fn withdraw(gone: impl IntoIterator<Item = AgentApproval>) {
    if let Some(app) = gtk::gio::Application::default() {
        for a in gone {
            app.withdraw_notification(&format!("approval-{}", a.id));
        }
    }
}

fn inbox_count(inbox: &HashMap<String, Vec<InboxEntry>>) -> usize {
    inbox.values().flatten().filter(|x| !x.id.is_empty()).count()
}

/// A day as the person's locale writes it, from Unix seconds (an expiry).
pub fn day_text(secs: u64) -> String {
    glib::DateTime::from_unix_local(secs as i64).and_then(|d| d.format("%x")).map(|s| s.to_string()).unwrap_or_default()
}

/// A date as the person's locale writes it.
pub fn date_text(ms: u64) -> String {
    glib::DateTime::from_unix_local((ms / 1000) as i64).and_then(|d| d.format("%x %H:%M")).map(|s| s.to_string()).unwrap_or_default()
}

/// How this system's LC_TIME writes 22 November 2033, which tells the core the format of its dates (`date_shown`,
/// `date_typed`). Not the app's language. Empty (so `YYYY-MM-DD`) when it has none, or one that didn't load: the C
/// locale's American order would be read as this person's.
pub fn date_sample() -> String {
    // SAFETY: only asks which locale is set; the name is read before anything could set another.
    let set = unsafe { libc::setlocale(libc::LC_TIME, std::ptr::null()) };
    let set = if set.is_null() { "C".into() } else { unsafe { std::ffi::CStr::from_ptr(set) }.to_string_lossy() };
    if matches!(set.split('.').next(), Some("C" | "POSIX")) {
        return String::new();
    }
    glib::DateTime::from_local(2033, 11, 22, 12, 0, 0.0).and_then(|d| d.format("%x")).map(|s| s.to_string()).unwrap_or_default()
}

/// The clipboard as GDK sees it.
pub fn clipboard() -> Option<gdk::Clipboard> {
    gdk::Display::default().map(|d| d.clipboard())
}

fn warning_up(banner: Option<&str>, warned: Option<&str>) -> bool {
    matches!((banner, warned), (Some(b), Some(w)) if b.starts_with(w))
}

/// Text said while a warning is up joins it instead of replacing it.
fn after_warning(banner: Option<&str>, warned: Option<&str>, text: &str) -> String {
    match warned {
        Some(w) if warning_up(banner, warned) => if w.contains(text) { w.to_string() } else { format!("{w} {text}") },
        _ => text.to_string(),
    }
}

/// `act_key` for New vault: one at a time.
pub const NEW_VAULT: &str = "vault-new";

/// `act_key` for renaming or leaving a vault.
pub fn vault_key(account: &str, vault: &str) -> String {
    format!("vault/{account}/{vault}")
}

/// The banner shows one problem at a time, each in turn: the same one every time would
/// hide the rest (another account's read-only notice behind a vault to leave, say).
fn next_problem(all: &[String], turn: &Cell<usize>) -> Option<String> {
    if all.is_empty() {
        return None;
    }
    let p = &all[turn.get() % all.len()];
    turn.set(turn.get() + 1);
    // The client's text can end with a CLI hint.
    let p = p.split(" (plaintext ").next().unwrap_or(p);
    let mut c = p.chars();
    Some(crate::l10n::lookup(&c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breach_staleness_ignores_order() {
        let item = |id: &str, updated| ItemSummary {
            placed: false,
            sign_in: String::new(),
            account_id: "acc".into(),
            vault_id: "v".into(),
            vault_name: String::new(),
            id: id.into(),
            kind: "login".into(),
            icon: String::new(),
            title: String::new(),
            subtitle: String::new(),
            favorite: false,
            archived: false,
            trashed: 0,
            has_username: false,
            has_password: true,
            has_totp: false,
            tags: vec![],
            updated,
            brand: String::new(),
            icon_host: String::new(),
        };
        let (a, b) = (item("a", 1), item("b", 2));
        assert_eq!(password_hash(&[a.clone(), b.clone()]), password_hash(&[b.clone(), a.clone()]));
        assert_ne!(password_hash(&[a.clone(), b]), password_hash(&[a, item("b", 3)]), "an edit counts");
    }

    #[test]
    fn kinds_in_picker_order_tags_by_name() {
        let item = |kind: &str, tags: &[&str]| ItemSummary {
            placed: false,
            sign_in: String::new(),
            account_id: "acc".into(),
            vault_id: "v".into(),
            vault_name: String::new(),
            id: String::new(),
            kind: kind.into(),
            icon: "plane".into(),
            title: String::new(),
            subtitle: String::new(),
            favorite: false,
            archived: false,
            trashed: 0,
            has_username: false,
            has_password: false,
            has_totp: false,
            tags: tags.iter().map(|t| t.to_string()).collect(),
            updated: 0,
            brand: String::new(),
            icon_host: String::new(),
        };
        let (kinds, tags) = kinds_and_tags(&[item("note", &["work"]), item("custom", &[]), item("login", &["b", "Work"]), item("note", &["work", "a"])]);
        assert_eq!(kinds, [("login".to_string(), 1, String::new()), ("note".into(), 2, "".into()), ("custom".into(), 1, "plane".into())]);
        assert_eq!(tags, [("a".to_string(), 1), ("b".into(), 1), ("Work".into(), 1), ("work".into(), 2)]);
    }

    #[test]
    fn import_stops_at_a_gigabyte() {
        let path = std::env::temp_dir().join(format!("plaintext-import-{}", std::process::id()));
        let f = std::fs::File::create(&path).unwrap();
        f.set_len(MAX_IMPORT + 1).unwrap();
        assert_eq!(read_import(&path).unwrap_err().kind(), std::io::ErrorKind::FileTooLarge);
        f.set_len(3).unwrap();
        assert_eq!(read_import(&path).unwrap(), [0, 0, 0]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn problems_take_turns() {
        let turn = Cell::new(0);
        let all = ["vault to leave (plaintext vault leave x)".to_string(), "read-only".to_string()];
        let shown: Vec<_> = (0..3).filter_map(|_| next_problem(&all, &turn)).collect();
        assert_eq!(shown, ["Vault to leave", "Read-only", "Vault to leave"]);
        assert_eq!(next_problem(&[], &turn), None);
    }

    #[test]
    fn inbox_badge_counts_what_can_be_acted_on() {
        let entry = |id: &str| InboxEntry { id: id.into(), from: "sam".into(), verified: true, from_agent_of_mine: false, content: plaintext_ffi::InboxContent::Request { text: "hi".into() }, expires: None };
        let mut inbox = HashMap::new();
        inbox.insert("a".to_string(), vec![entry("1"), entry("")]);
        inbox.insert("b".to_string(), vec![entry("2")]);
        // An unreadable entry has no id: nothing to save or dismiss.
        assert_eq!(inbox_count(&inbox), 2);
        assert_eq!(inbox_count(&HashMap::new()), 0);
    }

    #[test]
    fn counts() {
        assert_eq!(grouped(9_644_130u64), "9,644,130");
        assert_eq!(grouped(100u64), "100");
    }

    #[test]
    fn warnings_hold() {
        let w = Some("Save its Emergency Kit.");
        assert_eq!(after_warning(w, w, "Offline."), "Save its Emergency Kit. Offline.");
        assert_eq!(after_warning(w, w, "Save its Emergency Kit."), "Save its Emergency Kit.");
        assert!(warning_up(Some("Save its Emergency Kit. Offline."), w));
        // Dismissed: the next text replaces it.
        assert!(!warning_up(None, w));
        assert_eq!(after_warning(None, w, "Offline."), "Offline.");
    }
}


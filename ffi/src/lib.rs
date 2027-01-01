//! The native apps' bridge to Rust (UniFFI, for Swift and Kotlin). One
//! `PlaintextApp` object signs in, syncs through `plaintext-client`, keeps this
//! device's sealed state in a folder, and hands the app plain records. Crypto,
//! sync and sharing rules stay in Rust; the apps only draw screens.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use plaintext_client::plaintext_core::api::{AccountResponse, ApplePurchase, Changes, Contents, Hex, PlayPurchase, Policy, Role as CoreRole, app_account_token, manage_page, stripe_page};
use plaintext_client::plaintext_core::crypto::{SecretKey, derive};
use plaintext_client::plaintext_core::item::{Field, Item, Section};
use plaintext_client::plaintext_core::template::Template;
use plaintext_client::plaintext_core::{self as core, Account, Content, link, tools};
use plaintext_client::{Error as ClientError, Http, NewPasskey, Pending, Session, SignIn, Step, Transport, import, l10n, now, now_ms, ssh};
use zeroize::Zeroizing;

uniffi::setup_scaffolding!();

type S = Session<Http>;

// ---------- Errors ----------

#[derive(Debug, Clone, uniffi::Error)]
#[uniffi(flat_error)]
pub enum PlaintextError {
    /// The server couldn't be reached.
    Network { message: String },
    /// The server ended this device's session (signed out elsewhere, password
    /// changed, account disabled): sign in with the password again.
    SignedOut,
    /// The password and Secret Key don't open this account.
    WrongPassword,
    BadSecretKey,
    BadInvite,
    BadUsername,
    /// Someone's keys differ from the ones pinned for them.
    KeyChanged { username: String },
    /// The server served an older or different copy than this device has seen.
    Rollback,
    /// The server's vault doesn't match its signed manifest.
    ManifestMismatch,
    ReadOnly,
    Server { code: u16, message: String },
    NotFound { message: String },
    Invalid { message: String },
    /// Nobody is signed in on this device right now.
    Locked,
    /// The account needs its security key to sign in on this device: ask the key
    /// what `pending_key_request` says, then `finish_login_with_key`; or open
    /// `pending_key_page` in the browser, then `finish_login` (or a recovery code).
    KeyNeeded,
}

impl std::fmt::Display for PlaintextError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        use PlaintextError::*;
        match self {
            Network { .. } => f.write_str("Couldn't reach your server. Your items are still here, and changes sync when it's back."),
            SignedOut => f.write_str("This device was signed out. Enter your password to sign in again."),
            WrongPassword => f.write_str("That password didn't match. Check it and your Secret Key, then try again."),
            BadSecretKey => f.write_str("That Secret Key is mistyped. It starts with A1 and is on your Emergency Kit."),
            BadInvite => f.write_str("That invite code is mistyped. Ask for a new one."),
            BadUsername => f.write_str("Usernames are 2–32 lowercase letters, digits, dots, dashes or underscores."),
            KeyChanged { username } => write!(f, "{username}'s keys changed since you last saw them. Compare fingerprints with them before trusting them again."),
            Rollback => f.write_str("Your server sent an older copy of a vault than this device has seen, so nothing was changed. Contact whoever runs your server."),
            ManifestMismatch => f.write_str("Your server's copy of a vault doesn't match what its members signed, so nothing was changed. Contact whoever runs your server."),
            ReadOnly => f.write_str("You can only view this vault."),
            Server { message, .. } => write!(f, "The server said: {message}"),
            NotFound { message } => write!(f, "Couldn't find {message}."),
            Invalid { message } => f.write_str(&capitalize(message)),
            Locked => f.write_str("Plaintext is locked."),
            KeyNeeded => f.write_str("This account needs your security key to sign in on this device."),
        }
    }
}

impl std::error::Error for PlaintextError {}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    let mut out: String = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

impl From<core::Error> for PlaintextError {
    fn from(e: core::Error) -> Self {
        use core::Error as E;
        match e {
            E::KeyChanged(username) => PlaintextError::KeyChanged { username },
            E::Rollback => PlaintextError::Rollback,
            E::ManifestMismatch => PlaintextError::ManifestMismatch,
            // Wrong-password paths map it themselves (`password_error`).
            E::Tampered => PlaintextError::Invalid { message: "this data didn't check out: it was damaged or changed on its way".into() },
            E::BadSecretKey => PlaintextError::BadSecretKey,
            E::BadInvite => PlaintextError::BadInvite,
            E::BadUsername => PlaintextError::BadUsername,
            E::ReadOnly => PlaintextError::ReadOnly,
            e => PlaintextError::Invalid { message: e.to_string() },
        }
    }
}

impl From<ClientError> for PlaintextError {
    fn from(e: ClientError) -> Self {
        match e {
            ClientError::Core(e) => e.into(),
            ClientError::Server(401, _) => PlaintextError::SignedOut,
            ClientError::Server(code, message) => PlaintextError::Server { code, message: server_message(&message) },
            ClientError::Network(message) => PlaintextError::Network { message },
            ClientError::NotFound(message) => PlaintextError::NotFound { message },
            ClientError::Refused(message) => PlaintextError::Invalid { message },
        }
    }
}

/// Signing in or changing the password: a refusal or a key that doesn't open
/// means the password (or Secret Key) is wrong.
fn password_error(e: ClientError) -> PlaintextError {
    match e {
        ClientError::Server(401, _) | ClientError::Core(core::Error::Tampered) => PlaintextError::WrongPassword,
        e => e.into(),
    }
}

/// Share links live only on the server: nothing about them waits for the next sync, as `Network` says of items.
fn online_only(e: ClientError) -> PlaintextError {
    match e {
        ClientError::Network(_) => PlaintextError::Invalid { message: "Couldn't reach your Plaintext server. Check your connection, then try again.".into() },
        e => e.into(),
    }
}

/// A damaged copy on this device (`Session::load_local`) is replaced on the next
/// save, as the CLI does: say so, but don't keep the account locked. Call after
/// the first sync, which clears `problems`.
fn local_warning(s: &mut S, loaded: Result<(), ClientError>) {
    // Only a copy that doesn't open: a failed upload of the merged keyring is retried by the next sync.
    if let Err(ClientError::Core(_)) = loaded {
        s.problems.push("this device's saved copy couldn't be read, so it was replaced with the server's".into());
    }
}

/// The server's error text, without JSON wrapping.
fn server_message(raw: &str) -> String {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(String::from))
        .unwrap_or_else(|| raw.trim().to_string())
}

impl From<import::ImportError> for PlaintextError {
    fn from(e: import::ImportError) -> Self {
        PlaintextError::Invalid { message: e.to_string() }
    }
}

impl From<std::io::Error> for PlaintextError {
    fn from(e: std::io::Error) -> Self {
        PlaintextError::Invalid { message: format!("couldn't save on this device: {e}") }
    }
}

type Res<T> = Result<T, PlaintextError>;

fn team_member(s: &S, m: core::api::TeamMember) -> TeamMemberInfo {
    let is_me = m.username == s.username();
    TeamMemberInfo { verified: is_me || s.is_verified(&m.username), is_me, last_active: (m.last_active > 0).then_some(m.last_active / 1000), joined: m.joined, covered: m.covered, username: m.username }
}

fn team_state(s: &S, v: core::api::TeamView) -> TeamState {
    let team = v.team.map(|t| TeamInfo {
        id: t.id.to_string(),
        is_owner: t.owner == s.username(),
        members: t.members.into_iter().map(|m| team_member(s, m)).collect(),
        name: t.name,
        owner: t.owner,
        seats: t.seats,
        asked: t.asked,
        until: t.until,
        paid: t.paid,
        bought: t.bought,
        invited: t.invited,
        checkout: t.checkout,
        manage: t.manage,
    });
    let invites = v.invites.into_iter().map(|i| TeamInviteInfo { team: i.team.to_string(), name: i.name, owner: i.owner }).collect();
    TeamState { team, invites }
}

fn picks(list: Vec<VaultPick>) -> Res<Vec<(Hex, core::api::Role)>> {
    list.into_iter().map(|g| Ok((hex_id(&g.vault)?, g.role.into()))).collect()
}

fn user_data(p: plaintext_client::Person) -> UserData {
    UserData { username: p.username, is_agent: p.is_agent, owner: p.owner, admin: p.admin, disabled: p.disabled, verified: p.verified }
}

fn hex_id(s: &str) -> Res<Hex> {
    s.parse().map_err(|_| PlaintextError::NotFound { message: "that item".into() })
}

// ---------- Records ----------

/// What the keychain keeps to unlock without the password (behind biometrics), or a PIN seals in memory (`set_pin`).
#[derive(uniffi::Record, Clone, serde::Serialize, serde::Deserialize)]
pub struct UnlockData {
    pub token: String,
    pub account_id: Vec<u8>,
    pub account_key: Vec<u8>,
}

/// What a PIN opened (`open_with_pin`): the sessions, or the tries left.
#[derive(uniffi::Record)]
pub struct PinAnswer {
    pub sessions: Option<Vec<UnlockData>>,
    pub left: u32,
}

#[derive(uniffi::Record)]
pub struct SignupResult {
    pub account: AccountInfo,
    /// Show once, on the Emergency Kit.
    pub secret_key: String,
    /// None when the account was made but signing in right after failed: keep
    /// the account and its Secret Key, show the kit, then sign in with the
    /// password (`warning` says so). `account` is then not open.
    pub unlock: Option<UnlockData>,
    /// The server showed keys for whoever sent the invite that don't match the
    /// invite: show it next to the Emergency Kit.
    pub warning: Option<String>,
}

/// What an import saved. Its items are on this device even with a warning.
#[derive(uniffi::Record)]
pub struct ImportResult {
    pub items: u32,
    /// A push or an upload failed: what went wrong, and that importing the
    /// file again would add the items twice. Or what it left out.
    pub warning: Option<String>,
    /// Something isn't on the server or was left out, so the file is worth keeping. False when the warning is only
    /// about links between items.
    pub incomplete: bool,
    /// The listener stopped it before the end: `items` are what it saved (and sent).
    pub stopped: bool,
    /// Attachments left out after an upload failed (the warning names them).
    pub skipped: u32,
}

/// One source vault in a file to import (`import_preview`).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ImportPart {
    /// Its name in the file, or empty (items without a vault).
    pub name: String,
    /// The items it keeps (not ones nesting deeper than Plaintext keeps).
    pub items: u32,
    pub attachments: u32,
    /// The attachments' size in bytes.
    pub bytes: u64,
    /// Where `import_items` with no `vault` puts it: one of the account's vaults,
    /// or None for a new vault named `name`. "Personal" and unnamed parts go to
    /// the default vault: None on one of those means this device can't name it
    /// (the server isn't listing it), not a new vault.
    pub vault: Option<String>,
}

/// What an import is doing, in this order.
#[derive(uniffi::Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum ImportStage {
    /// Making the vaults it needs.
    Vaults,
    /// Saving the items without attachments (quick: only on this device).
    Items,
    /// Uploading attachments, saving each item once its own are up.
    Attachments,
    /// Sending each vault to the server.
    Sync,
}

/// Where an import stands: `done` of `total` in `stage` (vaults, items, attachments, vaults).
#[derive(uniffi::Record, Clone, PartialEq, Debug)]
pub struct ImportStep {
    pub stage: ImportStage,
    pub done: u32,
    pub total: u32,
    /// Attachments: how many bytes of them are uploaded, of `bytes_total`.
    pub bytes: u64,
    pub bytes_total: u64,
    /// Vaults and Sync: the vault being made or synced (empty once Sync is done).
    pub vault: String,
}

/// Told how an import goes (`import_items_with_progress`): each vault it makes or
/// syncs, and the items and attachments at most about ten a second, on the import's thread
/// while it holds the account: hand the step to the UI thread and return, without
/// calling back into this `PlaintextApp` (that waits for the import), and don't throw.
#[uniffi::export(callback_interface)]
pub trait ImportListener: Send + Sync {
    /// False stops the import before its next item; what it saved still syncs.
    fn progress(&self, step: ImportStep) -> bool;
}

#[derive(uniffi::Record)]
pub struct LoginResult {
    pub account: AccountInfo,
    pub unlock: UnlockData,
}

/// What a server allows before anyone signs in (`GET /v1/info`).
#[derive(uniffi::Record, Debug, PartialEq)]
pub struct ServerInfo {
    pub version: String,
    /// Anyone may sign up; otherwise an invite is needed.
    pub open: bool,
    /// The server has no accounts yet: the first one needs the setup code.
    pub setup: bool,
    /// The server has no accounts yet: the next signup needs no invite and becomes the admin.
    pub first: bool,
}

/// What `retag` did: how many items it changed, the vaults with the tag it left alone (ones you can only view), and
/// the ones it couldn't change (the server refused, say), which a later try may.
#[derive(uniffi::Record, Debug, PartialEq)]
pub struct Retagged {
    pub items: u32,
    pub skipped: Vec<String>,
    pub failed: Vec<String>,
}

/// One signed-in account. `id` names it in every call that acts as someone.
#[derive(uniffi::Record, Clone, Debug)]
pub struct AccountInfo {
    pub id: String,
    pub server: String,
    pub username: String,
    pub admin: bool,
    pub fingerprint: String,
    /// Edits made offline that haven't reached the server yet.
    pub pending: bool,
    /// What the last sync couldn't do: vaults that didn't verify (kept as last
    /// verified) and invite conflicts. Show them; the other vaults synced.
    pub problems: Vec<String>,
    /// For each problem, the vault it offers to leave (one that counts against
    /// your storage or doesn't verify), as sync decided: never one of your own.
    pub problem_vaults: Vec<Option<String>>,
    /// For each problem, the vault whose unsent changes it says can't be sent
    /// (you may only read it now, or it isn't shared with you any more):
    /// `unsent_changes` shows them, `discard_changes` drops them.
    pub problem_unsent: Vec<Option<String>>,
    /// Its plan on a hosted server (DESIGN "Plans"); `None` on servers without
    /// plans and for accounts that have none, which show nothing about plans.
    pub plan: Option<PlanInfo>,
    /// A notice from the account's server, such as a change to its terms, until
    /// the person dismisses it (`dismiss_notice`) on any device. Show it once, as
    /// from the server: plain text, with a button opening `url` if there is one.
    pub notice: Option<NoticeInfo>,
}

/// A notice from the server's operator, as of the last sync: its text has no
/// control or direction-changing characters, and its link is `https://`.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct NoticeInfo {
    /// What `dismiss_notice` takes.
    pub id: String,
    pub text: String,
    pub url: Option<String>,
}

/// An account's plan, as of its last sync.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct PlanInfo {
    /// "trial", "personal", or whatever the server's admin named it.
    pub name: String,
    /// When it ends or ended, in seconds since 1970 (`None`: never).
    pub until: Option<u64>,
    /// It has ended, so the account is read-only until it's renewed: reading,
    /// exporting and deleting items for good still work, and new changes wait on this device.
    /// Read-only for 12 months with no sign-in, it may be deleted (DESIGN "Plans").
    pub lapsed: bool,
    /// Where to pay for a plan, naming this account (only during a trial or once
    /// the plan has lapsed). Offer it only where the app store allows linking out.
    pub checkout: Option<String>,
    /// Where its subscription was bought: "stripe", "play" or "apple" (`None`: nobody
    /// pays for it). Sell no second one.
    pub billed: Option<String>,
    /// Where to manage (cancel, change) that subscription: Stripe's customer
    /// portal, or Google Play's or the App Store's subscriptions page. Offer
    /// Stripe's only where the app store allows linking out.
    pub manage: Option<String>,
    /// The Google Play subscription products this account may buy now (empty:
    /// none, or its server doesn't sell through Google Play), with `buyer` as the
    /// `obfuscatedAccountId`; hand the purchase to `buy_play`.
    pub play: Vec<String>,
    /// The App Store's, as for `play`, with `app_account_token` as the
    /// `appAccountToken`; hand the transaction to `buy_apple`.
    pub apple: Vec<String>,
    /// The account's id on its server, in hex.
    pub buyer: String,
    /// The account's id written as a UUID.
    pub app_account_token: String,
}

/// This device's changes to a vault that haven't reached the server, to show
/// before `discard_changes` drops them.
#[derive(uniffi::Record, Debug, PartialEq)]
pub struct UnsentChanges {
    /// The vault's name, or its id if it has none.
    pub name: String,
    /// It isn't shared with you any more: this device has the only copy of
    /// these changes, and the apps can't show its items.
    pub unlisted: bool,
    /// Titles of the items added or edited here ("(untitled)" for none).
    pub changed: Vec<String>,
    /// How many items were deleted here.
    pub deleted: u32,
    /// The vault's name, description or templates changed here.
    pub renamed: bool,
}

#[derive(uniffi::Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Reader,
    Writer,
    Owner,
}

impl From<CoreRole> for Role {
    fn from(r: CoreRole) -> Self {
        match r {
            CoreRole::Reader => Role::Reader,
            CoreRole::Writer => Role::Writer,
            CoreRole::Owner => Role::Owner,
        }
    }
}

impl From<Role> for CoreRole {
    fn from(r: Role) -> Self {
        match r {
            Role::Reader => CoreRole::Reader,
            Role::Writer => CoreRole::Writer,
            Role::Owner => CoreRole::Owner,
        }
    }
}

#[derive(uniffi::Record, Clone)]
pub struct VaultInfo {
    pub account_id: String,
    pub id: String,
    pub name: String,
    pub item_count: u32,
    /// None when access expired.
    pub role: Option<Role>,
    pub members: Vec<String>,
    /// The members whose access hasn't expired.
    pub with_access: Vec<String>,
    /// Goes up with every change to who has access, their roles and expiry.
    pub roster_version: u64,
    /// Made by this account (the only kind new items go to by default).
    pub own: bool,
    pub is_default: bool,
    /// Made by this account, or shared only with people it verified (`Session::trusted_vault`), not one a stranger
    /// shared: nobody is asked before being added to a vault. Only in such a vault does a save prompt update a
    /// login (one a stranger put there could be bait for the password), and only its items' websites are asked
    /// for their icons (`ItemSummary::icon_host`; a stranger's item could name a host of theirs to learn this
    /// device's address and when it's in use).
    pub trusted: bool,
    /// The Account vault, which holds this account's own login: it's never shared.
    pub is_account: bool,
    /// The item templates people made in it, by name (DESIGN "Item templates").
    pub templates: Vec<TemplateData>,
}

/// An item template someone made (`plaintext_core::template`): *New item* offers it next to the built-in kinds. Its
/// names are as they were typed, so an app never translates them.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct TemplateData {
    pub id: String,
    pub name: String,
    /// The kind its items are, a built-in one or one known by an id, or "" for one of their own, called what the template
    /// is called.
    pub kind: String,
    /// One of `template_icons`, or "" (or one newer than this app) for the kind's own.
    pub icon: String,
    /// Its fields, with no values.
    pub sections: Vec<SectionData>,
}

/// What leaving a vault would do, to say before it happens.
#[derive(uniffi::Record)]
pub struct LeaveCheck {
    /// None for a vault this device can't open.
    pub name: Option<String>,
    /// Who else can still use it, by username. With nobody, leaving deletes it. None when this device can't open it,
    /// so it can't tell.
    pub others: Option<Vec<String>>,
    /// The others keep it, but nobody can add people or replace its key any more.
    pub only_owner: bool,
    /// Changes to it that haven't reached the server yet, which are lost.
    pub unsent: bool,
    /// It counts against this account, which didn't create it or whose device
    /// can't open it: if none of the others has room for it, it's deleted
    /// for everyone.
    pub may_delete: bool,
    /// It holds this account's own login (password and Secret Key), as the Account vault does.
    pub own_login: bool,
}

#[derive(uniffi::Record, Clone)]
pub struct MemberInfo {
    pub username: String,
    pub role: Role,
    pub expires: Option<u64>,
    pub verified: bool,
    pub fingerprint: String,
    pub is_me: bool,
}

/// A server's teams for one account (DESIGN "Teams"), in `PeoplePage`.
#[derive(uniffi::Record, Debug, PartialEq)]
pub struct TeamState {
    /// The account's team, if it's in one.
    pub team: Option<TeamInfo>,
    /// Teams inviting the account: `join_team` or `decline_team`.
    pub invites: Vec<TeamInviteInfo>,
}

/// A team as the account sees it. `members`, `invited` and `checkout` are only
/// ever there for its owner (`is_owner`); members see the name, the owner and how
/// long it pays, and `manage` if they bought its subscription (a former owner,
/// whose leaving cancels it). `name` is plain text from the server.
#[derive(uniffi::Record, Debug, PartialEq)]
pub struct TeamInfo {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub is_owner: bool,
    /// Members it has paid for, the owner's seat included (0 before it pays).
    pub seats: u32,
    /// Seats the owner asked for: what `checkout` sells.
    pub asked: u32,
    /// How far its payments reach, in seconds since 1970 (`None`: it has never paid).
    pub until: Option<u64>,
    /// It pays now.
    pub paid: bool,
    /// The account bought its subscription: a seat change charges or credits its
    /// card (anyone else's changes only `asked`), and leaving cancels it.
    pub bought: bool,
    pub members: Vec<TeamMemberInfo>,
    /// Usernames invited and not joined yet (`team_uninvite` takes one back).
    pub invited: Vec<String>,
    /// Where to pay for `asked` seats (a Stripe Checkout Session). Offer it, and
    /// seat changes once it pays, only where `PlanInfo::checkout` may be offered.
    pub checkout: Option<String>,
    /// Stripe's customer portal for its subscription, for whoever bought it, owner
    /// or not; offered under the same rule.
    pub manage: Option<String>,
}

#[derive(uniffi::Record, Debug, Clone, PartialEq)]
pub struct TeamMemberInfo {
    pub username: String,
    /// When they joined, in seconds since 1970.
    pub joined: u64,
    /// Their last sign-in, in seconds since 1970 (`None`: never).
    pub last_active: Option<u64>,
    /// The team pays for them (they're within its seats).
    pub covered: bool,
    /// Verified on this device (yourself always).
    pub verified: bool,
    pub is_me: bool,
}

/// An account's People page (UI.md "People"), as `people_page` gives it.
#[derive(uniffi::Record, Debug, PartialEq)]
pub struct PeoplePage {
    /// Everyone but the account itself, by group in the page's order, then by name. Agents only for the server's admin.
    pub people: Vec<PersonRow>,
    /// The invite links it made that nobody has used yet, the oldest first.
    pub links: Vec<OpenLink>,
    /// The account is its server's admin: it may disable, enable and delete everyone here.
    pub admin: bool,
    /// The account's team and the teams inviting it; `None` when its server has no teams, which hides that part.
    pub teams: Option<TeamState>,
    /// Whether it may make invite links (admins; anyone on open servers).
    pub link: bool,
    pub seat: Seat,
    /// The team's seats with one more: what `add_person` and `add_by_link` take to buy it.
    pub next_seats: u32,
}

/// An invite link the account made that nobody has used yet.
#[derive(uniffi::Record, Debug, Clone, PartialEq)]
pub struct OpenLink {
    /// What `take_back_invite` takes.
    pub id: String,
    /// The link, to send again; `None` when another device made it since this one last synced.
    pub link: Option<String>,
    /// Seconds since 1970.
    pub expires: u64,
    /// Whoever signs up with it is also invited to the account's team.
    pub team: bool,
    /// The names of the vaults they get.
    pub vaults: Vec<String>,
}

/// Whether the team the account owns has room for one more.
#[derive(uniffi::Enum, Debug, Clone, Copy, PartialEq)]
pub enum Seat {
    /// It owns no team.
    NoTeam,
    /// The team never paid, so it can't invite anyone yet.
    Unpaid,
    Free,
    /// None free, and one more can be bought at once, where `TeamInfo::checkout` may be offered; elsewhere it's `Full`.
    Buy,
    /// None free, and none can be bought at once.
    Full,
}

#[derive(uniffi::Enum, Debug, Clone, Copy, PartialEq)]
pub enum PersonGroup {
    Team,
    Invited,
    Other,
    Disabled,
}

#[derive(uniffi::Record, Debug, Clone, PartialEq)]
pub struct PersonRow {
    pub username: String,
    pub group: PersonGroup,
    pub verified: bool,
    pub is_agent: bool,
    /// An agent's human.
    pub owner: Option<String>,
    pub admin: bool,
    pub disabled: bool,
    /// In the account's team, which it owns.
    pub member: Option<TeamMemberInfo>,
    /// The vaults they're in (`role` set) and those the account could share with them (`role` empty), by name.
    pub vaults: Vec<PersonVault>,
}

#[derive(uniffi::Record, Debug, Clone, PartialEq)]
pub struct PersonVault {
    pub id: String,
    pub name: String,
    pub role: Option<Role>,
    pub expires: Option<u64>,
    /// The account may change it.
    pub manage: bool,
}

/// A vault picked for someone, and what they may do in it.
#[derive(uniffi::Record, Debug, Clone, PartialEq)]
pub struct VaultPick {
    pub vault: String,
    pub role: Role,
}

/// A team inviting the account: its name (plain text from the server) and owner.
#[derive(uniffi::Record, Debug, PartialEq)]
pub struct TeamInviteInfo {
    /// What `join_team` and `decline_team` take.
    pub team: String,
    pub name: String,
    pub owner: String,
}

#[derive(uniffi::Record, Clone)]
pub struct ItemSummary {
    pub account_id: String,
    pub vault_id: String,
    pub vault_name: String,
    pub id: String,
    pub kind: String,
    /// `ItemData::icon`.
    #[uniffi(default = "")]
    pub icon: String,
    pub title: String,
    /// Username, a card's network and last four, or the start of a note.
    pub subtitle: String,
    pub favorite: bool,
    /// For an item in Recently Deleted, whether restoring puts it in Archive.
    pub archived: bool,
    /// When it went to Recently Deleted (Unix ms), or 0.
    pub trashed: u64,
    pub has_username: bool,
    pub has_password: bool,
    pub has_totp: bool,
    pub tags: Vec<String>,
    /// Unix milliseconds.
    pub updated: u64,
    /// The built-in logo it shows (`brand_tile`), or "".
    pub brand: String,
    /// Where its website icon comes from (`site_icon`), or "": no website to ask, or a vault a stranger shared
    /// (`VaultInfo::trusted`).
    pub icon_host: String,
    /// It has a location with coordinates, so `nearby` can find it. Offer *Nearby* once an item in a list has.
    #[uniffi(default = false)]
    pub placed: bool,
    /// Who signs in to this login (`core::signin`: "Google"), or "".
    #[uniffi(default = "")]
    pub sign_in: String,
}

/// An item near a position (`nearby`), and how far it is.
#[derive(uniffi::Record, Clone)]
pub struct NearbyItem {
    pub item: ItemSummary,
    pub meters: f64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FieldData {
    pub label: String,
    /// `text`, `concealed`, `url`, `email`, `phone`, `date`, `month_year`, `otp`,
    /// `address`, `location`, `menu`, `card_number`, `card_type`, `ssh_key`, `boolean`, `sign_in`.
    pub kind: String,
    pub value: String,
    /// Unknown properties from newer apps, kept as they were. Pass back unchanged.
    pub extra_json: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SectionData {
    pub title: String,
    pub fields: Vec<FieldData>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FileData {
    pub id: String,
    pub name: String,
    pub size: u64,
}

/// A passkey saved in an item, as the item's view lists it.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct PasskeyData {
    /// What `remove_passkey` takes.
    pub credential_id: Vec<u8>,
    /// The site it signs in to.
    pub rp_id: String,
    pub user_name: String,
    /// When it was made (Unix ms), or 0 when an import didn't say.
    pub created: u64,
}

/// An item's passkeys, and how many a Bitwarden or Credential Exchange import kept but couldn't read.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ItemPasskeys {
    pub passkeys: Vec<PasskeyData>,
    pub unreadable: u32,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct OldPasswordData {
    pub password: String,
    pub changed: u64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct VersionData {
    pub title: String,
    /// When this version was saved (Unix ms).
    pub updated: u64,
}

/// One save in an item's history (`item_history`), newest first.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct HistoryEntry {
    /// When it was saved (Unix ms).
    pub updated: u64,
    /// What it changed, one line each ("Password changed", "Renamed from “Bank”",
    /// "Created"). Names what changed, never a secret's value.
    pub changes: Vec<String>,
    /// Its index in `ItemData.history`, for `item_version` and `restore_version`;
    /// None for the item as it is now.
    pub version: Option<u32>,
}

/// An item as the app edits it. Saving goes through `put_item`, which applies
/// these fields onto the stored item, so anything the app doesn't know about
/// (passkeys, newer fields, attachment keys) survives.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ItemData {
    pub kind: String,
    /// The picture of the template it was made from (`template_icons`), or "" for its kind's own.
    pub icon: String,
    pub title: String,
    pub username: String,
    pub password: String,
    pub urls: Vec<String>,
    /// Fill only on the websites' hosts and the subdomains under them, not the rest of their sites
    /// (on in `item_template`).
    pub exact_host: bool,
    pub totp: String,
    pub notes: String,
    /// Show the notes hidden until revealed, like a concealed field.
    pub conceal_notes: bool,
    pub sections: Vec<SectionData>,
    pub tags: Vec<String>,
    pub favorite: bool,
    /// For an item in Recently Deleted, whether restoring puts it in Archive.
    pub archived: bool,
    /// When it went to Recently Deleted (Unix ms), or 0. Saving doesn't change
    /// it: use `trash_item` and `restore_item`.
    pub trashed: u64,
    /// Attachments to keep; add new ones with `attach_file`.
    pub files: Vec<FileData>,
    pub password_history: Vec<OldPasswordData>,
    /// Earlier versions, newest first (restore with `restore_version`).
    pub history: Vec<VersionData>,
    pub created: u64,
    pub updated: u64,
}

fn sections_data(sections: &[Section]) -> Vec<SectionData> {
    let field = |f: &Field| FieldData {
        label: f.label.clone(),
        kind: f.kind.clone(),
        value: f.value.clone(),
        extra_json: if f.extra.is_empty() { String::new() } else { serde_json::to_string(&f.extra).unwrap_or_default() },
    };
    sections.iter().map(|s| SectionData { title: s.title.clone(), fields: s.fields.iter().map(field).collect() }).collect()
}

fn template_data(id: String, t: &Template) -> TemplateData {
    TemplateData { id, name: t.name.clone(), kind: t.kind.clone(), icon: t.icon.clone(), sections: sections_data(&t.sections) }
}

fn template_of(t: TemplateData) -> Template {
    Template { name: t.name, kind: t.kind, icon: t.icon, sections: t.sections.into_iter().map(section).collect(), extra: Default::default() }
}

fn item_data(i: &Item) -> ItemData {
    let mut sections = i.sections.clone();
    core::signin::tidy(&mut sections);
    ItemData {
        kind: i.kind.clone(),
        icon: i.icon.clone(),
        title: i.title.clone(),
        username: i.username.clone(),
        password: i.password.clone(),
        urls: i.urls.clone(),
        exact_host: i.exact_host,
        totp: i.totp.clone(),
        notes: i.notes.clone(),
        conceal_notes: i.conceal_notes,
        sections: sections_data(&sections),
        tags: i.tags.clone(),
        favorite: i.favorite,
        archived: i.was_archived(),
        trashed: trashed(i),
        files: i.files.iter().map(|f| FileData { id: f.id.to_string(), name: core::item::safe_file_name(&f.name), size: f.size }).collect(),
        password_history: i.password_history.iter().map(|p| OldPasswordData { password: p.password.clone(), changed: p.changed }).collect(),
        history: i
            .history
            .iter()
            .map(|v| VersionData {
                title: v.get("title").and_then(|t| t.as_str()).unwrap_or_default().to_string(),
                updated: v.get("updated").and_then(|t| t.as_u64()).unwrap_or_default(),
            })
            .collect(),
        created: i.created,
        updated: i.updated,
    }
}

fn section(s: SectionData) -> Section {
    Section {
        title: s.title,
        fields: s.fields.into_iter().map(|f| Field { label: f.label, kind: f.kind, value: f.value, extra: serde_json::from_str(&f.extra_json).unwrap_or_default() }).collect(),
    }
}

/// `d` applied onto `base` (the stored item, or a new one): everything the
/// record doesn't carry is kept from `base`.
fn apply(base: &Item, d: ItemData) -> Item {
    let next = Item {
        kind: d.kind,
        icon: d.icon,
        title: d.title,
        username: d.username,
        password: d.password,
        urls: d.urls,
        exact_host: d.exact_host,
        totp: d.totp,
        notes: d.notes,
        conceal_notes: d.conceal_notes,
        sections: d.sections.into_iter().map(section).collect(),
        tags: d.tags,
        favorite: d.favorite,
        archived: d.archived,
        ..Default::default()
    };
    base.edited(next)
}


#[derive(uniffi::Record)]
pub struct KindInfo {
    pub id: String,
    pub name: String,
}

#[derive(uniffi::Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Finding {
    BreachedSite,
    Weak,
    Reused,
    Unsecured,
    Expiring,
    Duplicate,
    NoTwoFactor,
    PasskeyAvailable,
}

impl From<tools::Finding> for Finding {
    fn from(f: tools::Finding) -> Self {
        match f {
            tools::Finding::BreachedSite => Finding::BreachedSite,
            tools::Finding::Weak => Finding::Weak,
            tools::Finding::Reused => Finding::Reused,
            tools::Finding::Unsecured => Finding::Unsecured,
            tools::Finding::Expiring => Finding::Expiring,
            tools::Finding::Duplicate => Finding::Duplicate,
            tools::Finding::NoTwoFactor => Finding::NoTwoFactor,
            tools::Finding::PasskeyAvailable => Finding::PasskeyAvailable,
        }
    }
}

impl From<Finding> for tools::Finding {
    fn from(f: Finding) -> Self {
        match f {
            Finding::BreachedSite => tools::Finding::BreachedSite,
            Finding::Weak => tools::Finding::Weak,
            Finding::Reused => tools::Finding::Reused,
            Finding::Unsecured => tools::Finding::Unsecured,
            Finding::Expiring => tools::Finding::Expiring,
            Finding::Duplicate => tools::Finding::Duplicate,
            Finding::NoTwoFactor => tools::Finding::NoTwoFactor,
            Finding::PasskeyAvailable => tools::Finding::PasskeyAvailable,
        }
    }
}

#[derive(uniffi::Record, Clone)]
pub struct WatchItem {
    pub account_id: String,
    pub vault_id: String,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub findings: Vec<Finding>,
    /// For reused passwords: how many other items share it.
    pub reused_with: u32,
    /// For `Expiring`: the last day it's good, in Unix seconds (10:00 UTC, so it's that day in local time too), or 0.
    pub expires: u64,
    /// Whether that day is past.
    pub expired: bool,
    /// For `BreachedSite`: what the breach is called ("Adobe") and its day (like `expires`), or "" and 0.
    pub breach: String,
    pub breach_day: u64,
    /// For `Duplicate`: how many other items of its vault look like it (`Watch::duplicates` has them).
    pub copies: u32,
}

/// Items of one vault that look like copies of each other, the one to keep first (the one changed last).
#[derive(uniffi::Record, Clone)]
pub struct DuplicateGroup {
    pub account_id: String,
    pub vault_id: String,
    pub items: Vec<ItemSummary>,
    /// Two of them have different passwords, so whoever merges them should know which one stays.
    pub passwords_differ: bool,
}

/// Items that share one password.
#[derive(uniffi::Record, Clone)]
pub struct ReusedGroup {
    /// By title, in any account and vault.
    pub items: Vec<ItemSummary>,
    /// Those of them that are one login saved more than once, in whichever vaults, to offer *Merge…* for (the one changed
    /// last first); empty when there are none.
    pub same: Vec<ItemSummary>,
}

/// Items to merge into one (`merge_preview`), for *Which one do you want to keep?*
#[derive(uniffi::Record, Clone)]
pub struct MergePreview {
    /// The one changed last first.
    pub rows: Vec<MergeRow>,
    /// Two of them have different passwords, so whoever merges them should know which one stays.
    pub passwords_differ: bool,
}

/// One of the items to merge.
#[derive(uniffi::Record, Clone)]
pub struct MergeRow {
    pub item: ItemSummary,
    /// Who sees something new if this is the one kept: the people and agents, by username, who can open its vault and
    /// not that of one of the others. To say before merging.
    pub readers: Vec<String>,
}

/// What Watchtower found (`PlaintextApp::watchtower`).
#[derive(uniffi::Record, Clone, Default)]
pub struct Watch {
    /// Items with something to fix, by title.
    pub items: Vec<WatchItem>,
    /// Items with a finding dismissed (`set_dismissed`) that would show otherwise; their `findings` are those.
    pub dismissed: Vec<WatchItem>,
    pub duplicates: Vec<DuplicateGroup>,
    /// The reused passwords, each with its items.
    pub reused: Vec<ReusedGroup>,
    /// The list of breached sites is here (`load_breached_sites`): without it, there being no `BreachedSite` means nothing.
    pub sites_known: bool,
}

#[derive(uniffi::Record)]
pub struct TotpCode {
    pub code: String,
    /// Seconds until it changes.
    pub remaining: u64,
    pub period: u64,
    /// The code after this one (show it in the last seconds).
    pub next: String,
}

#[derive(uniffi::Enum, Clone, PartialEq, Debug)]
pub enum Recipe {
    Random { length: u32, digits: bool, symbols: bool },
    /// `number` puts a digit after one of the words.
    Memorable { words: u32, separator: String, capitalize: bool, number: bool },
    Pin { length: u32 },
    /// Two words and two digits, which about every site takes.
    Username,
}

#[derive(uniffi::Record)]
pub struct Strength {
    pub bits: f64,
    /// 0 weak, 1 fair, 2 good, 3 strong.
    pub level: u8,
}

#[derive(uniffi::Record)]
pub struct UserData {
    pub username: String,
    pub is_agent: bool,
    pub owner: Option<String>,
    pub admin: bool,
    pub disabled: bool,
    pub verified: bool,
}

#[derive(uniffi::Record, Clone)]
pub struct AgentAccess {
    pub vault_id: String,
    pub vault_name: String,
    pub role: Role,
    pub expires: Option<u64>,
    /// What it may do there (DESIGN "Agents").
    pub policy: AgentPolicy,
}

/// How much of an item's contents an agent's tools show it, least first.
#[derive(uniffi::Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum AgentContents {
    /// Titles, usernames, URLs, tags and field names.
    Names,
    /// Secrets go into commands, never shown.
    Use,
    See,
}

/// What an agent may change, least first.
#[derive(uniffi::Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum AgentChanges {
    None,
    Add,
    Edit,
    /// Edit, and move items to Recently Deleted.
    Delete,
}

/// An agent's access to one vault (`plaintext_core::api::Policy`).
#[derive(uniffi::Record, Clone, PartialEq, Debug)]
pub struct AgentPolicy {
    pub contents: AgentContents,
    pub changes: AgentChanges,
    /// Only items with one of these tags; none means every item.
    pub tags: Vec<String>,
    /// Ask me first: each new session of the agent waits for your approval in the Inbox before it gets this vault.
    #[uniffi(default = false)]
    pub ask: bool,
    /// Let it compare values: with names only, it sees a fingerprint of each value, so it can tell which items share
    /// one, never the value.
    #[uniffi(default = false)]
    pub compare: bool,
}

impl From<Policy> for AgentPolicy {
    fn from(p: Policy) -> Self {
        AgentPolicy {
            contents: match p.contents {
                Contents::Names => AgentContents::Names,
                Contents::Use => AgentContents::Use,
                Contents::See => AgentContents::See,
            },
            changes: match p.changes {
                Changes::None => AgentChanges::None,
                Changes::Add => AgentChanges::Add,
                Changes::Edit => AgentChanges::Edit,
                Changes::Delete => AgentChanges::Delete,
            },
            tags: p.tags,
            ask: p.ask,
            compare: p.compare,
        }
    }
}

impl From<AgentPolicy> for Policy {
    fn from(p: AgentPolicy) -> Self {
        Policy {
            contents: match p.contents {
                AgentContents::Names => Contents::Names,
                AgentContents::Use => Contents::Use,
                AgentContents::See => Contents::See,
            },
            changes: match p.changes {
                AgentChanges::None => Changes::None,
                AgentChanges::Add => Changes::Add,
                AgentChanges::Edit => Changes::Edit,
                AgentChanges::Delete => Changes::Delete,
            },
            tags: p.tags.iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect(),
            ask: p.ask,
            // Only with names only (`Policy::parse`): where it may use secrets it could compare a value it chose.
            compare: p.compare && matches!(p.contents, AgentContents::Names),
        }
    }
}

/// One of your agents' sessions waiting for you to let it into a vault (`approvals`).
#[derive(uniffi::Record, Clone, PartialEq, Debug)]
pub struct AgentApproval {
    pub id: String,
    pub agent: String,
    pub vault_id: String,
    /// Empty when this device hasn't opened the vault.
    pub vault_name: String,
    /// When it asked (Unix seconds).
    pub asked: u64,
    /// The session's code, which the agent shows where it waits.
    pub session: String,
}

/// One vault for a new agent, and what it may do there (`create_agent_with`).
#[derive(uniffi::Record, Clone)]
pub struct VaultGrant {
    pub vault_id: String,
    pub policy: AgentPolicy,
}

/// Something an agent did in a vault you own (`AgentInfo::activity`).
#[derive(uniffi::Record, Clone, PartialEq, Debug)]
pub struct AgentEvent {
    /// Orders events across vaults: `agent_activity`'s `before`.
    pub seq: u64,
    pub ts: u64,
    pub vault_name: String,
    /// In the apps' words, with the items' titles where this device has them ("saved “GitHub”"). English.
    pub action: String,
    /// The whole line, the agent's name first, in the language `set_language` named.
    pub text: String,
}

/// A page of an agent's activity (`agent_activity`): `more`, older events wait.
#[derive(uniffi::Record, Clone, PartialEq, Debug)]
pub struct AgentActivityPage {
    pub events: Vec<AgentEvent>,
    pub more: bool,
}

fn event(e: plaintext_client::AgentEvent) -> AgentEvent {
    let lang = language();
    let vault_name = if e.vault_missing { l10n::lookup(l10n::NO_VAULT, &lang) } else { e.vault_name };
    AgentEvent { seq: e.seq, ts: e.ts, vault_name, text: e.line.say(&lang), action: e.action }
}

static LANGUAGE: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

/// The language the app speaks, as i18n/ names it (`de`, `pt-BR`, `zh-Hant`), for the activity lines it gets from
/// here (`AuditData::text`, `AgentEvent::text`): English until it says.
#[uniffi::export]
pub fn set_language(code: String) {
    *LANGUAGE.write().unwrap_or_else(|e| e.into_inner()) = code;
}

fn language() -> String {
    LANGUAGE.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// A policy in the apps' words: "names only · edits and deletes".
#[uniffi::export]
pub fn pick_tag(typed: String, tag: String) -> String {
    tools::pick_tag(&typed, &tag)
}

#[uniffi::export]
pub fn agent_policy_summary(policy: AgentPolicy) -> String {
    Policy::from(policy).summary()
}

/// A new agent's key (show it once) and, when giving it the vault failed, why.
#[derive(uniffi::Record)]
pub struct NewAgentKey {
    pub key: String,
    pub warning: Option<String>,
}

#[derive(uniffi::Record, Clone)]
pub struct AgentInfo {
    pub name: String,
    pub disabled: bool,
    pub access: Vec<AgentAccess>,
    /// Latest audit entry by the agent in a vault you own (Unix seconds).
    pub last_active: Option<u64>,
    /// An organizer: it edits and never sees contents (`create_organizer`).
    pub organizer: bool,
    /// Its latest 20 entries in the audit logs of vaults you own, newest first; `more_activity`: older ones wait
    /// (`agent_activity`).
    pub activity: Vec<AgentEvent>,
    pub more_activity: bool,
    /// The child agents it made (DESIGN "Agents"), by name.
    pub children: Vec<ChildAgent>,
}

/// A child agent: one an agent made that reads only copies of a few of its items (DESIGN "Agents").
#[derive(uniffi::Record, Clone)]
pub struct ChildAgent {
    /// `PARENT.NAME`.
    pub name: String,
    /// The titles of the items it has.
    pub items: Vec<String>,
    pub level: AgentContents,
    /// Unix seconds.
    pub expires: Option<u64>,
    /// Its latest read (Unix seconds).
    pub last_active: Option<u64>,
    /// Each new session of it waits for the person in their Inbox, as its parent does where its copies come from.
    pub ask: bool,
}

#[derive(uniffi::Record, Clone)]
pub struct AuditData {
    pub ts: u64,
    pub username: String,
    /// What they did, in the apps' words ("saved 2 items"), to follow their name. English.
    pub action: String,
    /// The whole line, their name first, in the language `set_language` named.
    pub text: String,
}

#[derive(uniffi::Record, Clone, PartialEq)]
pub struct SessionData {
    pub id: String,
    pub device: String,
    pub created: u64,
    pub current: bool,
}

/// The account's security keys for signing in: any at all means a new device needs one.
#[derive(uniffi::Record, Clone, PartialEq)]
pub struct SigninKeysData {
    pub keys: Vec<SigninKeyData>,
    pub codes_left: u32,
    /// Sign-ins approved on the server's page are refused.
    pub direct_only: bool,
    /// This device may change the keys (add, remove, new codes, direct-only): the account has none yet,
    /// or the key itself or a recovery code let it in, not the approval page.
    pub let_in: bool,
}

#[derive(uniffi::Record, Clone, PartialEq)]
pub struct SigninKeyData {
    pub id: Vec<u8>,
    pub name: String,
    pub rp_id: String,
    pub added: u64,
}

/// CTAP authenticatorMakeCredential for a new sign-in key (`signin_key_request`).
#[derive(uniffi::Record)]
pub struct SigninKeyRequest {
    pub rp_id: String,
    pub user_id: Vec<u8>,
    pub user_name: String,
    pub client_data_hash: Vec<u8>,
}

/// CTAP authenticatorGetAssertion proving a new sign-in key (`signin_key_proof`);
/// handed back to `add_signin_key` as it is.
#[derive(uniffi::Record, Clone)]
pub struct SigninKeyProof {
    /// The new credential's authenticatorData, from makeCredential.
    pub registration: Vec<u8>,
    pub ts: u64,
    pub credential_id: Vec<u8>,
    pub client_data: Vec<u8>,
    pub client_data_hash: Vec<u8>,
}

/// What asking the security key itself for a sign-in takes (`pending_key_request`):
/// CTAP authenticatorGetAssertion with these, no PIN unless the key wants it for
/// every use, then `finish_login_with_key` with its answer.
#[derive(uniffi::Record)]
pub struct PendingKeyRequest {
    /// The server's host as typed: the relying party the account's keys were added for.
    pub rp_id: String,
    /// The account's credentials for that RP ID (allowCredentials).
    pub credential_ids: Vec<Vec<u8>>,
    /// clientDataJSON as a browser at the server's address makes it, and its SHA-256.
    pub client_data: Vec<u8>,
    pub client_data_hash: Vec<u8>,
    /// The account refuses the approval page: the key or a recovery code only.
    pub direct_only: bool,
}

/// The key's answer to a `SigninKeyProof`.
#[derive(uniffi::Record)]
pub struct SigninKeyAnswer {
    pub auth_data: Vec<u8>,
    pub signature: Vec<u8>,
}

// Records cross the FFI by value, so boxing the big variant buys nothing.
#[allow(clippy::large_enum_variant)]
#[derive(uniffi::Enum, Clone, PartialEq, Debug)]
pub enum InboxContent {
    Item { item: ItemData },
    Request { text: String },
    /// A team (`name`) whose owner (`InboxEntry::from`) invites the account: `join_team` or `decline_team` with the entry's id.
    TeamInvite { name: String },
    /// It failed verification or expired; show why.
    Unreadable { reason: String },
}

#[derive(uniffi::Record)]
pub struct InboxEntry {
    /// Empty for unreadable messages.
    pub id: String,
    pub from: String,
    /// Signed with the keys you verified for them. Nobody signs a team's invite, so its owner's name is the server's word:
    /// always false there, and the apps show no mark.
    pub verified: bool,
    pub from_agent_of_mine: bool,
    pub content: InboxContent,
    pub expires: Option<u64>,
}

#[derive(uniffi::Enum, Clone, Copy)]
pub enum ImportFormat {
    OnePux,
    Bitwarden,
    Csv,
    /// Credential Exchange (FIDO CXF 1.0) JSON, as another app hands it over
    /// through the OS: Android's `ImportCredentialsResponse.responseJson`, or
    /// Apple's `ASExportedCredentialData` encoded with dates as Unix seconds.
    Cxf,
}

/// The file's items, split into its vaults.
fn parse_import(format: ImportFormat, data: &[u8]) -> Result<Vec<import::Imported>, import::ImportError> {
    match format {
        ImportFormat::OnePux => import::Format::OnePux,
        ImportFormat::Bitwarden => import::Format::Bitwarden,
        ImportFormat::Csv => import::Format::Csv,
        ImportFormat::Cxf => import::Format::Cxf,
    }
    .parse(data)
}

#[derive(uniffi::Record, Debug, PartialEq)]
pub struct DeviceCode {
    pub server: String,
    pub username: String,
    pub secret_key: String,
}

#[derive(uniffi::Record, Debug, PartialEq)]
pub struct InviteLink {
    pub server: Option<String>,
    pub code: String,
}

// ---------- Shared formats (QR codes and links; Android must match) ----------

/// What the system's AutoFill keeps so it can offer a login, passkey or
/// one-time code before Plaintext opens: names only, never a password, key or
/// code.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct AutofillIdentity {
    pub account_id: String,
    pub vault_id: String,
    pub item_id: String,
    /// The site: a login's host, or a passkey's relying party.
    pub host: String,
    pub user: String,
    /// A passkey's credential id and user handle; empty for a login.
    pub credential_id: Vec<u8>,
    pub user_handle: Vec<u8>,
    /// The item's one-time code, not its password: `user` is then the label the
    /// suggestion shows (the username, or the title without one).
    pub one_time_code: bool,
}

/// One of the account's own share links (`links`).
#[derive(uniffi::Record)]
pub struct SharedLink {
    pub id: String,
    /// `None`: not known, as an app from before titles were kept made the link. Then `shows` is empty too.
    pub title: Option<String>,
    /// The labels of what it shows besides the title, shown as `share_parts`' are.
    pub shows: Vec<String>,
    /// The link itself, to copy again, when `title` is known.
    pub url: Option<String>,
    /// Seconds since 1970.
    pub expires: u64,
    /// `None`: no limit.
    pub views_left: Option<u32>,
}

/// One thing a share link can carry or leave out (`share_parts`).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SharePart {
    pub id: String,
    /// To translate by lookup, as an item's field labels; empty for a field without one.
    pub label: String,
    pub secret: bool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct PasskeyInfo {
    pub account_id: String,
    pub vault_id: String,
    pub item_id: String,
    pub title: String,
    pub rp_id: String,
    pub user_name: String,
    pub credential_id: Vec<u8>,
    pub user_handle: Vec<u8>,
}

/// One place a new passkey can go (`passkey_places`), which `passkey_register` takes as it was listed. Names are safe to
/// show as they are.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct PasskeyPlace {
    pub account: String,
    pub vault: String,
    pub vault_name: String,
    /// The login's id, or "" for a new login.
    pub item: String,
    /// The login's, or what the new one will have.
    pub title: String,
    pub username: String,
    /// The vault's other members, agents included: whoever will be able to use the passkey too, to name before saving.
    pub others: Vec<String>,
    /// Picked until the person picks another. Never a login in a vault anyone else is in. None is when a search doesn't
    /// find the one that was.
    pub picked: bool,
}

impl PlaintextApp {
    fn passkeys_where(&self, fits: impl Fn(&core::item::Passkey) -> bool) -> Vec<PasskeyInfo> {
        let rows = self.rows.read().expect("lock");
        rows.iter()
            .filter(|r| !r.item.archived)
            .flat_map(|r| r.item.passkeys.iter().filter(|p| fits(p)).map(move |p| (r, p)))
            .map(|(r, p)| PasskeyInfo {
                account_id: r.account.clone(),
                vault_id: r.vault.to_string(),
                item_id: r.id.to_string(),
                title: r.item.title.clone(),
                rp_id: p.rp_id.clone(),
                user_name: p.user_name.clone(),
                credential_id: p.credential_id.0.clone(),
                user_handle: p.user_handle.0.clone(),
            })
            .collect()
    }
}

impl From<plaintext_client::PasskeyPlace> for PasskeyPlace {
    fn from(p: plaintext_client::PasskeyPlace) -> Self {
        PasskeyPlace { account: p.account, vault: p.vault, vault_name: p.vault_name, item: p.item, title: p.title, username: p.username, others: p.others, picked: p.picked }
    }
}

/// A passkey sign-in, as the system hands it to the site.
#[derive(uniffi::Record)]
pub struct PasskeyAssertion {
    pub authenticator_data: Vec<u8>,
    pub signature: Vec<u8>,
    pub user_handle: Vec<u8>,
    /// The PRF output for each salt given; empty when none was, or the passkey has no PRF secret.
    pub prf: Vec<Vec<u8>>,
}

/// A new passkey, as the system hands it to the site.
#[derive(uniffi::Record)]
pub struct PasskeyRegistration {
    pub credential_id: Vec<u8>,
    pub attestation_object: Vec<u8>,
    /// The PRF output for each salt given. A new passkey always has a PRF secret.
    pub prf: Vec<Vec<u8>>,
}

/// The passkey's PRF output for each of `salts` (32 bytes each, as `webauthn_prf_salt` makes them): all of them, or none.
fn prf(p: &core::item::Passkey, salts: &[Vec<u8>]) -> Vec<Vec<u8>> {
    salts.iter().map(|s| Some(p.prf(s.as_slice().try_into().ok()?)?.to_vec())).collect::<Option<_>>().unwrap_or_default()
}

/// What a paired browser offers to save after a sign-in or sign-up (`save_offer`).
#[derive(uniffi::Record)]
pub struct SaveOffer {
    pub account: String,
    /// `new` or `update`.
    pub offer: String,
    /// The username to show: the saved login's, when it updates one.
    pub username: String,
    /// The name of the vault that login is in, when someone else is in it too (else ""): the confirm says where
    /// the password goes.
    pub vault: String,
}

/// What a browser extension fills into a page.
#[derive(uniffi::Record)]
pub struct LoginFill {
    pub username: String,
    pub password: String,
    /// The current one-time code, when the login has a valid `totp`.
    pub code: Option<String>,
}

/// The authenticatorData inside a WebAuthn attestation object, for `signin_key_proof`: Apple's
/// security-key API answers a new credential with the whole object, where CTAP gives the authenticatorData alone.
#[uniffi::export]
pub fn attestation_auth_data(attestation_object: Vec<u8>) -> Res<Vec<u8>> {
    let v: Option<ciborium::Value> = ciborium::from_reader(&attestation_object[..]).ok();
    v.and_then(|v| v.into_map().ok())
        .and_then(|m| m.into_iter().find(|(k, _)| k.as_text() == Some("authData")))
        .and_then(|(_, v)| v.into_bytes().ok())
        .ok_or(PlaintextError::Invalid { message: "the security key's answer is malformed".into() })
}

#[uniffi::export]
pub fn device_code(server: String, username: String, secret_key: String) -> String {
    plaintext_client::device_code(&server, &username, &secret_key)
}

#[uniffi::export]
pub fn parse_device_code(code: String) -> Option<DeviceCode> {
    let (server, username, secret_key) = plaintext_client::parse_device_code(&code)?;
    // The same address rules as typing it: no plain http:// to public hosts.
    let server = server_address(server).ok()?.url;
    Some(DeviceCode { server, username, secret_key })
}

/// A code a new device shows to be signed in from a signed-in one (`PlaintextApp::pairing_request`).
#[uniffi::export]
pub fn is_pairing_code(code: String) -> bool {
    plaintext_client::PairingCode::parse(&code).is_some()
}

/// An invite as a link or QR: `plaintext:invite:<code>:<server>`. A bare code
/// (or a server setup code) parses too, without a server.
#[uniffi::export]
pub fn invite_link(server: String, code: String) -> String {
    plaintext_client::invite_link(&server, &code)
}

#[uniffi::export]
pub fn parse_invite_link(link: String) -> Option<InviteLink> {
    let (server, code) = plaintext_client::parse_invite_link(&link)?;
    Some(InviteLink { server, code })
}

// ---------- Tools (no account needed) ----------

#[uniffi::export]
pub fn generate_password(recipe: Recipe) -> String {
    tools::generate(&match recipe {
        Recipe::Random { length, digits, symbols } => tools::Recipe::Random { length, digits, symbols },
        Recipe::Memorable { words, separator, capitalize, number } => tools::Recipe::Memorable { words, separator, capitalize, number },
        Recipe::Pin { length } => tools::Recipe::Pin { length },
        Recipe::Username => tools::Recipe::Username,
    })
}

/// Below 50 bits is what Watchtower calls weak.
#[uniffi::export]
pub fn password_strength(password: String) -> Strength {
    let bits = tools::strength_bits(&password);
    let level = match bits {
        b if b < 50.0 => 0,
        b if b < 70.0 => 1,
        b if b < 100.0 => 2,
        _ => 3,
    };
    Strength { bits, level }
}

/// The current one-time code for an `otpauth://` URI or base32 secret.
#[uniffi::export]
pub fn totp_code(spec: String) -> Option<TotpCode> {
    let t = now();
    let (code, remaining) = tools::totp(&spec, t)?;
    let (next, _) = tools::totp(&spec, t + remaining)?;
    // At time 0 the whole period remains: the period exactly as `totp` read it.
    let (_, period) = tools::totp(&spec, 0)?;
    Some(TotpCode { code, remaining, period, next })
}

/// Who a one-time code link is for (`code_setup`), each "" when it doesn't say.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct CodeSetup {
    /// The site: a new login's title.
    pub issuer: String,
    /// The username there.
    pub account: String,
}

/// An `otpauth://totp/…` link, opened from anywhere (DESIGN "One-time code links"): offer the logins it may belong to
/// (`PlaintextApp::code_logins`) and a new one, then open the editor with the link as its `totp`. None when it isn't one.
#[uniffi::export]
pub fn code_setup(link: String) -> Option<CodeSetup> {
    tools::code_setup(&link).map(|c| CodeSetup { issuer: c.issuer, account: c.account })
}

/// The Secret Key in its canonical form, or why it's wrong.
#[uniffi::export]
pub fn normalize_secret_key(secret_key: String) -> Res<String> {
    Ok(SecretKey::parse(&secret_key)?.encode())
}

/// The id of the account a Secret Key opens (it depends on the key alone, see
/// `account_id`), so an app can tell one it already has before any server sees the key.
#[uniffi::export]
pub fn secret_key_account(secret_key: String) -> Res<String> {
    Ok(hex::encode(core::crypto::account_id(&SecretKey::parse(&secret_key)?)))
}

#[uniffi::export]
pub fn valid_username(username: String) -> bool {
    core::identity::valid_username(&username)
}

/// The item kinds the app offers, in picker order.
#[uniffi::export]
pub fn item_kinds() -> Vec<KindInfo> {
    core::item::KINDS.iter().map(|(id, name, _)| KindInfo { id: (*id).into(), name: (*name).into() }).collect()
}

/// An item's sections as its page shows them: a payment card's Type says its number's network where nobody said another
/// (DESIGN "Payment cards"). Only to show: what an editor opens and saves is the item's own.
#[uniffi::export]
pub fn shown_sections(kind: String, sections: Vec<SectionData>) -> Vec<SectionData> {
    let own: Vec<Section> = sections.into_iter().map(section).collect();
    sections_data(&core::card::shown_sections(&kind, &own))
}

/// The sections of the item in an editor, after a field of type `card_number` changed there: the number's network goes
/// into a payment card's Type, unless that holds somebody's own word.
#[uniffi::export]
pub fn fill_card_type(kind: String, sections: Vec<SectionData>) -> Vec<SectionData> {
    let mut own: Vec<Section> = sections.into_iter().map(section).collect();
    core::card::fill_type(&kind, &mut own);
    sections_data(&own)
}

/// The sections of the item in an editor, as it opens and after *Add field* put an `address` in: a payment card's address
/// in its separate fields (street, apartment, city, state, postal code, country), what it says already read into them.
#[uniffi::export]
pub fn split_address(kind: String, sections: Vec<SectionData>) -> Vec<SectionData> {
    let mut own: Vec<Section> = sections.into_iter().map(section).collect();
    core::address::split(&kind, &mut own);
    sections_data(&own)
}

/// Who a field of type `sign_in` offers to pick: Google, Apple, GitHub and so on. Any other name can be typed.
#[uniffi::export]
pub fn sign_in_providers() -> Vec<String> {
    core::signin::PROVIDERS.iter().map(|p| (*p).into()).collect()
}

/// Where an item link leads (`PlaintextApp::open_item_link`).
#[allow(clippy::large_enum_variant)]
#[derive(uniffi::Enum)]
pub enum ItemLink {
    Found { item: ItemSummary },
    /// No unlocked account has it: deleted, moved, not shared with this person, or not synced yet.
    Unknown,
    /// Not an item link.
    Invalid,
}

/// *Copy item link*: an address that opens this item in Plaintext, for someone who already has its vault. It holds two
/// random ids and nothing else, so it's copied like any text, neither sensitive nor cleared.
#[uniffi::export]
pub fn item_link(vault: String, id: String) -> Res<String> {
    Ok(link::item_link(None, &hex_id(&vault)?, &hex_id(&id)?))
}

/// The id for a new item, made when its editor opens: see `add_item`.
#[uniffi::export]
pub fn new_item_id() -> String {
    core::new_item_id().to_string()
}

/// The id the server knows a session by (`SessionData.id`), from its token.
/// Keep it unprotected to end that session later with `end_own_session`.
#[uniffi::export]
pub fn session_id(token: String) -> String {
    hex::encode(&core::crypto::sha256(token.as_bytes())[..8])
}

/// Why `pin` can't unlock Plaintext, or None when it can.
#[uniffi::export]
pub fn pin_refused(pin: String) -> Option<String> {
    core::pin::refused(&pin).map(Into::into)
}

/// A new item of `kind` with its built-in fields (1Password's lists).
#[uniffi::export]
pub fn item_template(kind: String) -> ItemData {
    item_data(&core::item::template(&kind))
}

/// Settings' *New logins fill only on their subdomain* (on until the app says): what `item_template`, `item_from_template`
/// and `save_login` give a new login.
#[uniffi::export]
pub fn set_new_logins_exact(on: bool) {
    core::item::set_new_logins_exact(on);
}

/// A new item from someone's template, empty.
#[uniffi::export]
pub fn item_from_template(template: TemplateData) -> ItemData {
    item_data(&template_of(template).item())
}

/// *Save as template*: a new template with this item's fields, never what's in them, to change and save (`save_template`).
#[uniffi::export]
pub fn template_from_item(item: ItemData) -> TemplateData {
    template_data(new_item_id(), &Template::of(&apply(&Item::default(), item)))
}

/// The pictures a template can have, in picker order, with the English name of each.
#[uniffi::export]
pub fn template_icons() -> Vec<KindInfo> {
    core::template::ICONS.iter().map(|(id, name)| KindInfo { id: (*id).into(), name: (*name).into() }).collect()
}

/// What to call a kind that isn't built in (`core::template::own_kind`), as it is, never translated. None for a
/// built-in one (`item_kinds`).
#[uniffi::export]
pub fn own_kind(kind: String) -> Option<String> {
    core::template::own_kind(&kind)
}

/// Whether the item's page hides the value of a field of this kind until it's revealed, a card's number included (UI.md
/// "Item detail"). A one-time code's kind counts too: what's saved is its setup, and an app shows the code instead. Not
/// for the editor, which hides fewer: a card's number is typed in sight.
#[uniffi::export]
pub fn hidden_kind(kind: String) -> bool {
    core::item::SECRET_KINDS.contains(&kind.as_str())
}

/// How a `date` or `month_year` field's value shows, and starts in the editor: as the system writes dates, or as it is
/// when it isn't one (`core::dates`). Any other kind's comes back as it is. `sample` is how the system writes 22 November
/// 2033 as a short date.
#[uniffi::export]
pub fn date_shown(kind: String, value: String, sample: String) -> String {
    core::dates::show(&kind, &value, &sample)
}

/// What to keep for what was typed there: `YYYY-MM-DD` or `YYYY-MM`, or the text as it is when it isn't a date.
#[uniffi::export]
pub fn date_typed(kind: String, text: String, sample: String) -> String {
    core::dates::read(&kind, &text, &sample)
}

/// What to type there, such as `DD/MM/YYYY`. Empty for a kind that isn't a date's.
#[uniffi::export]
pub fn date_hint(kind: String, sample: String) -> String {
    core::dates::hint(&kind, &sample)
}

/// How a block of notes shows (`notes_blocks`): lines as typed, a heading, a list's item, or code as typed.
#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    Text,
    Heading,
    Item,
    Code,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct NoteBlock {
    pub kind: NoteKind,
    /// A heading's (1 to 6), or how deep a list's item is nested (from 0).
    pub level: u8,
    /// A list item's bullet or number.
    pub marker: String,
    pub spans: Vec<NoteSpan>,
}

/// A run of text in one style, to show as it is.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct NoteSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    /// The address a tap opens: `https`, `http` or `mailto`, and always in the text, here or right after.
    pub link: Option<String>,
}

/// An item's notes as the apps show them (`core::notes`, DESIGN "Notes"). Copying takes the notes themselves.
#[uniffi::export]
pub fn notes_blocks(notes: String) -> Vec<NoteBlock> {
    use core::notes::Kind;
    let kind = |k| match k {
        Kind::Text => NoteKind::Text,
        Kind::Heading => NoteKind::Heading,
        Kind::Item => NoteKind::Item,
        Kind::Code => NoteKind::Code,
    };
    let span = |s: core::notes::Span| NoteSpan { text: s.text, bold: s.bold, italic: s.italic, code: s.code, link: s.link };
    core::notes::parse(&notes).into_iter().map(|b| NoteBlock { kind: kind(b.kind), level: b.level, marker: b.marker, spans: b.spans.into_iter().map(span).collect() }).collect()
}

/// A Wi-Fi item's QR code (`core::wifi`, DESIGN "Wi-Fi codes").
#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum WifiCode {
    /// The code's text, with the password in it: show it only once asked.
    Code { text: String },
    /// The network signs people in one by one, which no code can hold: say so instead.
    Enterprise,
}

/// The code a phone's camera joins the item's network with; None when it's no Wi-Fi item, or has no network's name or
/// password yet.
#[uniffi::export]
pub fn wifi_code(item: ItemData) -> Option<WifiCode> {
    core::wifi::code(&apply(&Item::default(), item)).map(|c| match c {
        core::wifi::Code::Text(text) => WifiCode::Code { text },
        core::wifi::Code::Enterprise => WifiCode::Enterprise,
    })
}

// ---------- Locations (DESIGN "Locations and Nearby") ----------

/// A `location` field's value moved to a position: its address stays, and its coordinates are these.
#[uniffi::export]
pub fn location_moved(value: String, lat: f64, lon: f64) -> String {
    core::place::moved(&value, lat, lon)
}

/// A `location` field's value, taken apart.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct LocationParts {
    pub address: String,
    /// Latitude and longitude, both or neither. Without them it can't be in *Nearby*.
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

#[uniffi::export]
pub fn location_parts(value: String) -> LocationParts {
    let (address, at) = core::place::parse(&value);
    LocationParts { address: address.into(), lat: at.map(|a| a.0), lon: at.map(|a| a.1) }
}

/// The address that shows a `location` field on a map, for the app to open when asked: `maps` is `apple`, `android`,
/// `geo` (only with coordinates) or `osm` (`core::place::link`). None when it's empty.
#[uniffi::export]
pub fn location_link(value: String, maps: String) -> Option<String> {
    core::place::link(&value, &maps)
}

// ---------- SSH keys (DESIGN "SSH keys") ----------

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SshKeyKind {
    Ed25519,
    Rsa3072,
    Rsa4096,
}

/// What `ssh_import` made of a file.
#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum SshImport {
    /// The private key as an OpenSSH file without a passphrase, for `ssh_fill`.
    Key { private_key: String },
    /// Ask for the passphrase (again, when the one given was `wrong`).
    Passphrase { wrong: bool },
    /// Why it can't be used, in English (the app shows it through its lookup).
    Refused { why: String },
}

/// What an item shows of its SSH key beyond its own fields.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SshShown {
    /// Worked out from the private key, where the item doesn't have it.
    pub public_key: Option<String>,
    pub fingerprint: Option<String>,
    /// What to call the private key's file: `id_ed25519`.
    pub file_name: String,
}

/// A new private key as an OpenSSH file. RSA takes a second or more: call it off the main thread.
#[uniffi::export]
pub fn ssh_generate(kind: SshKeyKind) -> String {
    let key = ssh::generate(match kind {
        SshKeyKind::Ed25519 => ssh::Kind::Ed25519,
        SshKeyKind::Rsa3072 => ssh::Kind::Rsa3072,
        SshKeyKind::Rsa4096 => ssh::Kind::Rsa4096,
    });
    key.private().to_string()
}

/// A private key's file in any format, opened with its passphrase if it has one ("" until asked). A passphrase is made
/// slow to try: call it off the main thread.
#[uniffi::export]
pub fn ssh_import(text: String, passphrase: String) -> SshImport {
    let (text, passphrase) = (Zeroizing::new(text), Zeroizing::new(passphrase));
    match ssh::Key::import(&text, &passphrase) {
        Ok(k) => SshImport::Key { private_key: k.private().to_string() },
        Err(ssh::Refused::Passphrase) => SshImport::Passphrase { wrong: false },
        Err(ssh::Refused::WrongPassphrase) => SshImport::Passphrase { wrong: true },
        Err(ssh::Refused::Why(why)) => SshImport::Refused { why: why.into() },
    }
}

/// `item` with `private_key` (`ssh_generate`'s or `ssh_import`'s) in its field at `section`, `field`, and the public key
/// and fingerprint next to it. `was` is what that field held when the key was asked for: if the field moved meanwhile it's
/// found by that, and if it's gone or was changed the item comes back as it is.
#[uniffi::export]
pub fn ssh_fill(item: ItemData, section: u32, field: u32, was: String, private_key: String) -> ItemData {
    let (was, private_key) = (Zeroizing::new(was), Zeroizing::new(private_key));
    let mut it = sections_of(&item);
    if let Ok(key) = ssh::Key::parse(&private_key) {
        ssh::fill(&mut it, Some((section as usize, field as usize, &was)), &key);
    }
    ItemData { sections: item_data(&it).sections, ..item }
}

/// `SshShown`, for an item with a private key that can be read.
#[uniffi::export]
pub fn ssh_shown(item: ItemData) -> Option<SshShown> {
    let s = ssh::shown(&sections_of(&item))?;
    Some(SshShown { public_key: s.public, fingerprint: s.fingerprint, file_name: s.file_name.into() })
}

/// An item's private key as an OpenSSH file, without a passphrase.
#[uniffi::export]
pub fn ssh_file(item: ItemData) -> Option<String> {
    Some(ssh::Key::of(&sections_of(&item))?.ok()?.private().to_string())
}

/// An item with `d`'s kind and sections, just as they are (`apply` drops a section with nothing in it).
fn sections_of(d: &ItemData) -> Item {
    Item {
        kind: d.kind.clone(),
        sections: d.sections.iter().cloned().map(section).collect(),
        ..Default::default()
    }
}

// ---------- Servers ----------

/// The hosted server's address. One constant until the final one is decided.
pub const CLOUD: &str = core::feedback::CLOUD;

/// The largest file `attach_file` takes (the server's limit is on the sealed file, a little bigger).
#[uniffi::export]
pub fn max_attachment() -> u64 {
    core::MAX_ATTACHMENT as u64
}

#[uniffi::export]
pub fn cloud_server() -> String {
    CLOUD.into()
}

/// *Send feedback…* (UI.md "Feedback"): the `mailto:` link to open, and what to copy when nothing opens it.
#[derive(uniffi::Record, Debug)]
pub struct FeedbackMail {
    pub url: String,
    /// The same subject and body as the link, for mail intents that take them as extras (Android).
    pub subject: String,
    pub body: String,
    /// The address, subject and details, for the clipboard (a plain copy: it holds nothing secret).
    pub text: String,
}

/// `platform` as the subject names it (iPhone, iPad, Mac, Android, Windows, Linux); `device` the hardware model,
/// never the device's name; `servers` every saved account's server, of which only "Plaintext Cloud or not" is written.
#[uniffi::export]
pub fn feedback(platform: String, version: String, build: String, os: String, device: String, language: String, servers: Vec<String>) -> FeedbackMail {
    let f = core::feedback::feedback(&core::feedback::About { platform, version, build, os, device, language, servers });
    FeedbackMail { url: f.url, subject: f.subject, body: f.body, text: f.text }
}

/// The default share-link page (a setting: self-hosters can host their own copy).
#[uniffi::export]
pub fn default_link_page() -> String {
    plaintext_client::LINK_PAGE.into()
}

#[derive(uniffi::Record, Debug, PartialEq)]
pub struct ServerAddress {
    /// What to connect to and sign logins for: `https://host[:port]`.
    pub url: String,
    /// Plain `http://`, allowed on local and private networks only: warn that
    /// anyone on the network can see which server is used.
    pub insecure: bool,
}

/// Check and normalize an address the user typed (a domain, an IP or a
/// Tailscale name, with an optional port). No scheme means `https://`.
#[uniffi::export]
pub fn server_address(address: String) -> Res<ServerAddress> {
    let a = address.trim().trim_end_matches('/');
    let (scheme, rest) = match a.split_once("://") {
        Some((s, r)) => (s.to_lowercase(), r),
        None => ("https".into(), a),
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let bad = || PlaintextError::Invalid { message: "that isn't a server address. Type a domain, an IP address or a Tailscale name".into() };
    if host.is_empty() || host.contains(char::is_whitespace) || host.contains('@') || !matches!(scheme.as_str(), "http" | "https") {
        return Err(bad());
    }
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => host.rsplit_once(':').filter(|(_, p)| p.parse::<u16>().is_ok()).map_or(host, |(h, _)| h),
    }
    .to_lowercase();
    if name.is_empty() {
        return Err(bad());
    }
    let insecure = scheme == "http";
    if insecure && !local_host(&name) {
        return Err(PlaintextError::Invalid {
            message: "use https:// for this server. Plain http:// only works for localhost, private networks and .local or .ts.net names".into(),
        });
    }
    Ok(ServerAddress { url: format!("{scheme}://{}", host.to_lowercase()), insecure })
}

/// Localhost, private and Tailscale ranges, `.local` and `.ts.net`.
fn local_host(name: &str) -> bool {
    use std::net::IpAddr;
    match name.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            let [a, b, ..] = ip.octets();
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || (a == 100 && (64..128).contains(&b))
        }
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00 || (ip.segments()[0] & 0xffc0) == 0xfe80,
        Err(_) => name == "localhost" || name.ends_with(".localhost") || name.ends_with(".local") || name.ends_with(".ts.net"),
    }
}

/// What the server allows before signing up; doubles as the reachability check.
#[uniffi::export]
pub fn server_info(server: String) -> Res<ServerInfo> {
    match plaintext_client::server_info(&Http::new(&normalize_server(&server)?)) {
        Ok(i) => Ok(ServerInfo { version: i.version, open: i.open, setup: i.setup, first: i.first }),
        Err(ClientError::Network(message)) => Err(PlaintextError::Network { message }),
        Err(_) => Err(PlaintextError::NotFound { message: "a Plaintext server at that address".into() }),
    }
}

/// How many times a password appears in Have I Been Pwned. Only the first five
/// characters of its SHA-1 hash leave the device.
#[uniffi::export]
pub fn breach_count(password: String) -> Res<u64> {
    let password = Zeroizing::new(password);
    plaintext_client::breach_count(&Http::new(plaintext_client::BREACH_API), &password).map_err(breach_error)
}

/// Have I Been Pwned's refusal, never the vault server's (no signing out on its 401).
fn breach_error(e: ClientError) -> PlaintextError {
    match e {
        ClientError::Server(code, message) => PlaintextError::Server { code, message },
        e => e.into(),
    }
}

fn normalize_server(server: &str) -> Res<String> {
    Ok(server_address(server.into())?.url)
}

fn account_of(u: &UnlockData) -> Res<Account> {
    let id: [u8; 16] = u.account_id.as_slice().try_into().map_err(|_| PlaintextError::SignedOut)?;
    let key: [u8; 32] = u.account_key.as_slice().try_into().map_err(|_| PlaintextError::SignedOut)?;
    Ok(Account { id, account_key: Zeroizing::new(key) })
}

fn unlock_of(s: &S) -> UnlockData {
    UnlockData { token: s.token.clone(), account_id: s.account.id.to_vec(), account_key: s.account.account_key.to_vec() }
}

// ---------- The app ----------

struct Row {
    account: String,
    vault: Hex,
    vault_name: String,
    /// `VaultInfo::trusted`.
    trusted: bool,
    id: Hex,
    item: Item,
}

/// One unlocked account. Each has its own lock, so a slow server only holds up
/// calls for that account.
struct Acct {
    id: String,
    server: String,
    /// False for an account an extension opened (`open_local`): it never writes
    /// over the app's copies, which may be newer by now.
    saves: bool,
    session: Mutex<S>,
    info: RwLock<AccountInfo>,
    /// Who sees its items, for `merge_preview`.
    access: RwLock<plaintext_client::organize::Access>,
    /// Its fetched website icons (site_icons.rs), apart from `session` so a sync never holds them up.
    icons: Mutex<site_icons::Icons>,
    /// What opens its history of generated values, apart from `session` so a sync never holds that up.
    keys: Account,
    /// Calls waiting for `session`: a sync stops for them (`sync`).
    waiting: std::sync::atomic::AtomicUsize,
}

impl Acct {
    /// The session, for a call someone is waiting on: a sync holding it stops
    /// before its next vault and lets this go first (`PlaintextApp::sync`).
    fn lock(&self) -> std::sync::MutexGuard<'_, S> {
        self.waiting.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        self.waiting.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        s
    }

    fn busy(&self) -> bool {
        self.waiting.load(std::sync::atomic::Ordering::SeqCst) > 0
    }
}

/// Where `move_items` is, for its progress.
#[derive(uniffi::Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveStep {
    /// Pulling the vaults the items are in.
    Checking,
    /// Re-encrypting attachments for the new vault, one file at a time: `done` of `total`.
    Files { done: u64, total: u64 },
    /// Pushing the copies to the new vault.
    Copying,
    /// Deleting the originals.
    Removing,
}

/// Told each step of `move_batch` as it starts, on the move's thread: hand it to the UI thread and return, without
/// calling back into this `PlaintextApp` (that waits for the move), and don't throw.
#[uniffi::export(callback_interface)]
pub trait MoveListener: Send + Sync {
    fn step(&self, step: MoveStep);
}

/// One item, for the batch calls (`move_batch`, `trash_batch`).
#[derive(uniffi::Record, Clone, Debug)]
pub struct ItemKey {
    pub account: String,
    pub vault: String,
    pub id: String,
}

/// How one item of a batch call went: its new id (`move_batch`), or why it stayed, as the error's text (what a
/// `PlaintextError` says), with `locked` for a lock that cut it short.
#[derive(uniffi::Record, Debug, PartialEq)]
pub struct BatchResult {
    pub id: Option<String>,
    pub error: Option<String>,
    pub locked: bool,
}

impl BatchResult {
    fn of(r: Res<Option<String>>) -> Self {
        match r {
            Ok(id) => BatchResult { id, error: None, locked: false },
            Err(e) => BatchResult { id: None, locked: matches!(e, PlaintextError::Locked), error: Some(e.to_string()) },
        }
    }
}

/// One item of `move_items` on its way.
struct Moving {
    /// Its place in the list `move_items` got.
    at: usize,
    account: String,
    vid: Hex,
    iid: Hex,
    nid: Hex,
    item: Item,
    hash: String,
    /// Its record of the move (`finish_moves`): where, and what.
    mark: PathBuf,
    record: Vec<u8>,
    failed: Option<PlaintextError>,
}

/// Items (`(account, vault, item)`) by account and vault, each with its place in the list.
type Grouped = BTreeMap<String, BTreeMap<Hex, Vec<(usize, Hex)>>>;

/// `items` grouped by account and vault; the ones with ids that don't parse fail in `out`,
/// and so does an item listed again (moved one at a time, it would be gone by then; a
/// batch never needs one twice).
fn grouped<T>(items: &[(String, String, String)], out: &mut [Option<Res<T>>]) -> Grouped {
    let mut g = Grouped::new();
    for (at, (account, vault, id)) in items.iter().enumerate() {
        match (hex_id(vault), hex_id(id)) {
            (Ok(v), Ok(i)) if g.get(account).and_then(|x| x.get(&v)).is_some_and(|l| l.iter().any(|(_, x)| *x == i)) => out[at] = Some(Err(not_found("that item"))),
            (Ok(v), Ok(i)) => g.entry(account.clone()).or_default().entry(v).or_default().push((at, i)),
            (Err(e), _) | (_, Err(e)) => out[at] = Some(Err(e)),
        }
    }
    g
}

/// One account's part of `grouped`, as `(place, vault, item)`.
fn flat(vaults: &BTreeMap<Hex, Vec<(usize, Hex)>>) -> Vec<(usize, Hex, Hex)> {
    vaults.iter().flat_map(|(v, ids)| ids.iter().map(|(at, i)| (*at, *v, *i))).collect()
}

/// An error a change made on this device waits out: it goes with the next sync (`local_first`).
fn kept_here(r: Res<()>) -> Res<()> {
    match r {
        Err(PlaintextError::Network { .. }) => Ok(()),
        // Out of storage (507) is said, though the change waits here too.
        Err(PlaintextError::Server { code: 500..=506 | 508.., .. }) => Ok(()),
        r => r,
    }
}

/// An error a move's record waits out, to be finished later (`finish_moves`).
fn transient(e: &PlaintextError) -> bool {
    matches!(e, PlaintextError::Locked | PlaintextError::SignedOut | PlaintextError::Network { .. } | PlaintextError::Server { code: 500.., .. })
}

#[derive(uniffi::Object)]
pub struct PlaintextApp {
    dir: PathBuf,
    device: String,
    accounts: RwLock<Vec<Arc<Acct>>>,
    /// Copies of every account's items and vaults, so lists and search never
    /// wait on a sync.
    rows: RwLock<Vec<Row>>,
    vaults: RwLock<Vec<VaultInfo>>,
    /// A sign-in waiting for its security key (`KeyNeeded`), with its server.
    /// With how often its account had been signed out of when it started (`outs`).
    pending: Mutex<Option<(String, Pending<Http>, u64)>>,
    /// Moved (under `pending`'s lock) by each new or cancelled sign-in, so a
    /// failed finish puts back only a sign-in nothing replaced or cancelled.
    pending_gen: std::sync::atomic::AtomicU64,
    /// Website icons may be fetched (`set_site_icons`); off until the app says.
    site_icons: std::sync::atomic::AtomicBool,
    /// Moved by every `set_site_icons`, so a fetch that started before keeps nothing.
    icon_run: std::sync::atomic::AtomicU64,
    /// New items an extension couldn't save (`save_item`): the answer may have been lost, so trying again pulls first.
    unsaved: Mutex<BTreeSet<Hex>>,
    /// What a Save a lock came in on needs to be kept (`keep_locked`).
    locked: Mutex<LockedOut>,
    /// Counts the times it locked or signed out of an account: what the SSH agent was allowed "once" ends with the next
    /// one (ssh_agent.rs).
    locks: std::sync::atomic::AtomicU64,
    sites: Mutex<Sites>,
    pin: Mutex<PinLock>,
}

/// What *Unlock with a PIN* opens (core/src/pin.rs): in memory only.
#[derive(Default)]
struct PinLock {
    /// The open accounts' sessions, sealed under the PIN.
    sealed: Option<Vec<u8>>,
    /// Wrong PINs since something last unlocked.
    tries: u32,
    /// Moved by every lock and `disarm_pin`, so sessions sealed from before one are never kept after it.
    run: u64,
}

/// Have I Been Pwned's breached sites, while the breach check is on (`load_breached_sites`).
#[derive(Default)]
struct Sites {
    list: Arc<plaintext_client::plaintext_core::findings::SiteBreaches>,
    /// When it came, or None: not here.
    at: Option<std::time::Instant>,
    /// Moved each time the check is turned off, so a download running then keeps nothing.
    run: u64,
}

/// For a Save a lock came in on while it waited (`keep_locked`). Held while this device's copies are written
/// (`persist`, `keep_locked`, removed by `signed_out`), so one never lands over the other.
// ponytail: one for every account, so two accounts' copies are written one at a time; per account if that ever shows.
#[derive(Default)]
struct LockedOut {
    /// Account ids being unlocked from this device's copies, how many times at once (`Opening`).
    opening: BTreeMap<String, usize>,
    /// Sign-outs (and deletions) per account id (`outs`): a Save asked for before one isn't kept, and an unlock or
    /// sign-in started before one opens nothing (`start_with`).
    signed_out: BTreeMap<String, u64>,
    /// The last Save asked for of each item (`saves` counts them): an older one doesn't undo it.
    last_save: BTreeMap<Hex, u64>,
    saves: u64,
}

impl LockedOut {
    fn outs(&self, id: &str) -> u64 {
        self.signed_out.get(id).copied().unwrap_or(0)
    }
}

/// An unlock reading this device's copies of an account (`copies`), until it's open or failed: a Save a lock came in
/// on waits meanwhile (`keep_locked`).
struct Opening<'a> {
    app: &'a PlaintextApp,
    id: String,
    dir: PathBuf,
    /// `outs` when it started.
    outs: u64,
}

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        let mut locked = self.app.locked.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = locked.opening.get_mut(&self.id) {
            *n -= 1;
            if *n == 0 {
                locked.opening.remove(&self.id);
            }
        }
    }
}

/// A new device's open pairing mailbox (DESIGN "Signing in by showing a code"):
/// show `code` as a QR code, then call `wait` until it gives the sign-in.
#[derive(uniffi::Object)]
pub struct Pairing {
    inner: plaintext_client::Pairing<Http>,
    server: String,
}

#[uniffi::export]
impl Pairing {
    /// What the signed-in device scans.
    pub fn code(&self) -> String {
        self.inner.code.encode()
    }

    /// Blocks up to about 20 seconds: the server, username and Secret Key once a
    /// signed-in device answered (then ask for the password), or `None` to wait again.
    /// After five minutes the code expires and this fails: start a new one.
    pub fn wait(&self) -> Res<Option<DeviceCode>> {
        match self.inner.wait() {
            Ok(r) => Ok(r.map(|(username, secret_key)| DeviceCode { server: self.server.clone(), username, secret_key })),
            Err(ClientError::Server(404, _)) => Err(PlaintextError::Invalid { message: "this code expired: show a new one".into() }),
            // An earlier wait whose connection dropped (a network switch sends no FIN) still holds the code until its
            // 20 seconds end: wait on, a little later.
            Err(ClientError::Server(409, _)) => {
                std::thread::sleep(std::time::Duration::from_secs(2));
                Ok(None)
            }
            Err(ClientError::Core(_)) => Err(PlaintextError::Invalid { message: "the answer to this code didn't come from a device that scanned it: show a new one".into() }),
            Err(e) => Err(e.into()),
        }
    }
}

/// A scanned pairing code, checked (`PlaintextApp::pairing_request`): ask the person,
/// then `PlaintextApp::answer_pairing` with it.
#[derive(uniffi::Object)]
pub struct PairingAsk {
    account: String,
    req: plaintext_client::PairingRequest,
}

#[uniffi::export]
impl PairingAsk {
    /// The new device's name for itself.
    pub fn device(&self) -> String {
        self.req.device.clone()
    }

    /// The address it showed the code from, as the server saw it.
    pub fn ip(&self) -> String {
        self.req.ip.clone()
    }
}

fn not_found(what: &str) -> PlaintextError {
    PlaintextError::NotFound { message: what.into() }
}

fn writable(s: &S, vid: &Hex) -> Res<()> {
    match s.vaults.get(vid).ok_or_else(|| not_found("that vault"))?.role(s.username(), now()) {
        Some(r) if r >= CoreRole::Writer => Ok(()),
        _ => Err(PlaintextError::ReadOnly),
    }
}

/// `Session::put_new_async`.
fn put_new(s: &mut S, vid: &Hex, iid: Hex, it: Item) -> Res<()> {
    Ok(s.put_new(vid, iid, it)?)
}

/// What seals the records of moves still to finish (`move_item`).
fn move_ad(a: &Account) -> Vec<u8> {
    core::crypto::ad("pending-move", &[&a.id])
}

/// Delete moves' originals now, or not at all (`Session::delete_originals_async`;
/// `finish_moves` checks again instead).
fn delete_originals(s: &mut S, vid: &Hex, items: &[(Hex, String)]) -> (Result<(), ClientError>, Vec<Hex>) {
    #[cfg(test)]
    {
        if let Some(f) = tests::BEFORE_DELETE.take() {
            f(s);
        }
    }
    s.delete_originals(vid, items)
}

/// `Session::remove_moved`, with `delete_originals`' test hook.
fn remove_moved(s: &mut S, vid: &Hex, items: &[(Hex, String)]) -> Vec<Result<(), ClientError>> {
    #[cfg(test)]
    {
        if let Some(f) = tests::BEFORE_DELETE.take() {
            f(s);
        }
    }
    s.remove_moved(vid, items)
}

fn get_item(s: &S, vid: &Hex, iid: &Hex) -> Res<Item> {
    s.vaults.get(vid).and_then(|v| v.get(iid)).cloned().ok_or_else(|| not_found("that item"))
}

impl PlaintextApp {
    /// `create_agent` and `create_organizer`.
    fn new_agent(&self, account: String, name: String, vault: String, role: Role, organize: bool, expires: Option<u64>) -> Res<NewAgentKey> {
        let vid = hex_id(&vault)?;

        let name = name.trim().to_lowercase();
        let mut made = None;
        let r = self.with(&account, |s| {
            let (key, warning) = s.new_agent(&name, &vid, role.into(), organize, expires, |e| PlaintextError::from(e).to_string())?;
            made = Some(NewAgentKey { key, warning });
            Ok(())
        });
        // Past this point an error is only the save on this device.
        let Some(mut made) = made else { return Err(r.expect_err("no agent without an error")) };
        if let Err(e) = r {
            let w = format!("Saving it on this device failed ({e}).");
            made.warning = Some(match made.warning {
                Some(old) => format!("{old} {w}"),
                None => format!("{name} was made. {w}"),
            });
        }
        Ok(made)
    }

    /// `f` on one stored item.
    fn with_item<T>(&self, account: &str, vault: &str, id: &str, f: impl FnOnce(&Item) -> T) -> Res<T> {
        let rows = self.rows.read().expect("lock");
        rows.iter().find(|r| r.account == account && r.vault.to_string() == vault && r.id.to_string() == id).map(|r| f(&r.item)).ok_or_else(|| not_found("that item"))
    }
}

#[uniffi::export]
impl PlaintextApp {
    /// `dir` is the app's private folder for sealed vault snapshots; `device`
    /// names this device in the session list.
    #[uniffi::constructor]
    pub fn new(dir: String, device: String) -> Self {
        PlaintextApp { dir: dir.into(), device, accounts: RwLock::default(), rows: RwLock::default(), vaults: RwLock::default(), pending: Mutex::default(), pending_gen: Default::default(), site_icons: Default::default(), icon_run: Default::default(), unsaved: Mutex::default(), locked: Mutex::default(), locks: Default::default(), sites: Mutex::default(), pin: Mutex::default() }
    }

    // ----- Accounts -----

    /// Create an account. `invite` is an invite code or link, or the server's
    /// setup code for the first account. Show the Secret Key on the Emergency Kit.
    pub fn signup(&self, server: String, username: String, password: String, invite: Option<String>) -> Res<SignupResult> {
        let server = normalize_server(&server)?;
        let invite = invite.map(|c| parse_invite_link(c.clone()).map_or(c, |l| l.code)).filter(|c| !c.trim().is_empty());
        let password = Zeroizing::new(password);
        let (sk, s) = Session::signup(Http::new(&server), username.trim(), &password, invite.as_deref(), &self.device)?;
        // The account exists now: whatever fails from here, hand back the Secret
        // Key (the next sync retries what this one couldn't do).
        let mut s = match s {
            Ok(s) => s,
            Err(e) => match Session::login(Http::new(&server), &derive(&password, &sk), &self.device) {
                Ok(s) => s,
                Err(_) => {
                    let id = hex::encode(core::crypto::account_id(&sk));
                    let account = AccountInfo { id, server, username: username.trim().into(), admin: false, fingerprint: String::new(), pending: false, problems: vec![], problem_vaults: vec![], problem_unsent: vec![], plan: None, notice: None };
                    let mut warning = format!("Your account was created, but signing in failed ({}). Save your Emergency Kit, then sign in with your password.", PlaintextError::from(e));
                    // ponytail: the inviter check needs a session, so it's said rather than retried on the next sign-in.
                    if invite.as_deref().is_some_and(|c| c.contains('.')) {
                        warning.push_str(" Plaintext couldn't confirm who invited you either: compare fingerprints with them in person before you share anything.");
                    }
                    return Ok(SignupResult { account, secret_key: sk.encode(), unlock: None, warning: Some(warning) });
                }
            },
        };
        // Checked after the account exists, so a mismatch never costs the Secret Key.
        let warning = match invite.as_deref().filter(|c| c.contains('.')).map(|c| s.trust_inviter(c)) {
            Some(Err(e)) => Some(format!(
                "Plaintext couldn't confirm who invited you ({}). Someone may be listening in: compare fingerprints in person before you share anything with them.",
                PlaintextError::from(e)
            )),
            _ => None,
        };
        let _ = s.sync();
        let unlock = unlock_of(&s);
        let id = hex::encode(s.account.id);
        let outs = self.outs(&id);
        let account = self.start(s, server, outs).or_else(|_| Ok::<_, PlaintextError>(self.acct(&id)?.info.read().expect("lock").clone()))?;
        Ok(SignupResult { account, secret_key: sk.encode(), unlock: Some(unlock), warning })
    }

    /// Sign in with the password and Secret Key (a new device, another account,
    /// or after the server ended this device's session).
    /// If the account needs a security key and this device hasn't used one for
    /// it yet, this fails with `KeyNeeded`: see `pending_key_request`.
    pub fn login(&self, server: String, secret_key: String, password: String) -> Res<LoginResult> {
        let server = normalize_server(&server)?;
        let sk = SecretKey::parse(&secret_key)?;
        let password = Zeroizing::new(password);
        // Before the derivation, which is slow: a sign-out during it counts too.
        let outs = self.outs(&hex::encode(core::crypto::account_id(&sk)));
        let d = derive(&password, &sk);
        let trust = std::fs::read_to_string(self.trust_file(&server, &d.account_id)).ok();
        match Session::sign_in(Http::new(&server), &d, &self.device, trust.as_deref()).map_err(password_error)? {
            SignIn::Done(s) => self.logged_in(s, server, outs),
            SignIn::Key(p) => {
                let mut pending = self.pending.lock().expect("lock");
                *pending = Some((server, p, outs));
                self.pending_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Err(PlaintextError::KeyNeeded)
            }
        }
    }

    /// After `KeyNeeded`: what to ask the security key, which this device then
    /// talks to itself (USB, NFC, or the system's prompt), as the CLI does. Fails
    /// when none of the account's keys was added for this server's address.
    pub fn pending_key_request(&self) -> Res<PendingKeyRequest> {
        let pending = self.pending.lock().expect("lock");
        let (server, p, _) = pending.as_ref().ok_or(PlaintextError::Invalid { message: "this sign-in took too long. Start over".into() })?;
        let (rp_id, credential_ids) = (p.rp_id(), p.key_creds());
        if credential_ids.is_empty() {
            return Err(PlaintextError::Invalid { message: format!("none of this account's security keys was added for {rp_id}, the address this device signs in at, so a key can't answer here") });
        }
        let client_data = p.key_client_data(server);
        Ok(PendingKeyRequest { rp_id, credential_ids, client_data_hash: core::crypto::sha256(&client_data).to_vec(), client_data, direct_only: p.needed.direct_only })
    }

    /// Finish a sign-in that needed the security key with the key's answer to
    /// `pending_key_request`. This device isn't asked for the key again here. A
    /// refused answer (another account's key, a counter that went back) leaves
    /// the sign-in waiting, for the key again, the page or a recovery code.
    /// `client_data`: what the key signed when the system made it rather than
    /// `pending_key_request` (Apple's security-key API, which takes the challenge
    /// alone); the server checks its challenge and origin. None otherwise.
    pub fn finish_login_with_key(&self, credential_id: Vec<u8>, auth_data: Vec<u8>, signature: Vec<u8>, client_data: Option<Vec<u8>>) -> Res<LoginResult> {
        use core::api::{Assertion, B64};
        let client_data = {
            let pending = self.pending.lock().expect("lock");
            let (server, p, _) = pending.as_ref().ok_or(PlaintextError::Invalid { message: "this sign-in took too long. Start over".into() })?;
            client_data.unwrap_or_else(|| p.key_client_data(server))
        };
        self.finish(Some(Assertion { id: B64(credential_id), client_data: B64(client_data), auth_data: B64(auth_data), signature: B64(signature) }), None)
    }

    /// After `KeyNeeded`: the server's approval page, to open in the browser,
    /// which asks the security key (over NFC or USB) and tells the server. For
    /// when this device can't ask the key itself.
    pub fn pending_key_page(&self) -> Option<String> {
        self.pending.lock().expect("lock").as_ref().map(|(server, p, _)| format!("{server}{}", p.page()))
    }

    /// The waiting sign-in's account refuses the approval page: only a recovery
    /// code finishes it here.
    pub fn pending_direct_only(&self) -> bool {
        self.pending.lock().expect("lock").as_ref().is_some_and(|(_, p, _)| p.needed.direct_only)
    }

    /// Finish a sign-in that needed the security key, once the approval page
    /// has its answer (until then this fails, and can be tried again), or with a
    /// recovery code. A key's answer on the page is good for this sign-in only;
    /// after a recovery code this device isn't asked for the key again.
    pub fn finish_login(&self, recovery: Option<String>) -> Res<LoginResult> {
        self.finish(None, recovery.filter(|c| !c.trim().is_empty()))
    }

    /// Drop a sign-in waiting for its security key.
    pub fn cancel_login(&self) {
        let mut pending = self.pending.lock().expect("lock");
        pending.take();
        self.pending_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// Unlock an account with what the keychain released. Works offline from
    /// this device's sealed copies; `SignedOut` means the password is needed.
    pub fn resume(&self, server: String, unlock: UnlockData) -> Res<AccountInfo> {
        let outs = self.outs(&hex::encode(&unlock.account_id));
        self.resume_since(server, unlock, outs)
    }

    /// `resume` without waiting on the server, for a biometric unlock: opens from
    /// this device's sealed copies, as `resume` does while the server is down, and
    /// the app's next `sync` checks the session (`SignedOut` there means the
    /// password is needed) and finishes the moves a lock cut short. Without a copy
    /// that opens, it is `resume`.
    pub fn resume_local(&self, server: String, unlock: UnlockData) -> Res<AccountInfo> {
        let url = normalize_server(&server)?;
        let account = account_of(&unlock)?;
        let copies = self.copies(&account);
        match Session::offline(Http::new(&url), unlock.token.clone(), account, &copies.dir) {
            Ok(s) => self.start(s, url, copies.outs),
            Err(_) => self.resume_since(server, unlock, copies.outs),
        }
    }

    /// Forget every unlocked session. With `end_sessions` (nothing in the
    /// keychain can resume them), also end them on the server, in the background.
    pub fn lock(&self, end_sessions: bool) {
        let gone = std::mem::take(&mut *self.accounts.write().expect("lock"));
        self.locks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.site_icons.load(std::sync::atomic::Ordering::SeqCst) {
            site_icons::save_icons(&gone);
        }
        self.rows.write().expect("lock").clear();
        self.vaults.write().expect("lock").clear();
        {
            let mut p = self.pin.lock().unwrap_or_else(|e| e.into_inner());
            p.run += 1;
            // Sessions that end here open nothing later.
            if end_sessions {
                p.sealed = None;
            }
        }
        if end_sessions {
            std::thread::spawn(move || {
                for a in gone {
                    let _ = a.session.lock().unwrap_or_else(|e| e.into_inner()).logout();
                }
            });
        }
    }

    /// Drop one account from memory and keep this device's copies (they hold the
    /// rollback guard and pins): for when the server ended this device's session.
    pub fn forget(&self, account: String) {
        self.drop_account(&account);
    }

    // ----- Unlocking with a PIN (DESIGN "Unlocking with a PIN") -----

    /// Turn *Unlock with a PIN* on for the open accounts (`pin_refused` said yes): returns the PIN sealed for each, by its
    /// id, which the app keeps for `arm_pin`. Slow (the key's derivation).
    pub fn set_pin(&self, pin: String) -> Res<HashMap<String, String>> {
        let pin = Zeroizing::new(pin);
        if let Some(why) = core::pin::refused(&pin) {
            return Err(PlaintextError::Invalid { message: why.into() });
        }
        Ok(self.seal_for_pin(&pin))
    }

    /// After an unlock, or once a session changed: seal the open accounts' sessions under the PIN again. `kept`: what
    /// `set_pin` returned. Returns the PIN sealed for every open account (one added since had none), or None when none of
    /// the open ones has it. Slow, as `set_pin`.
    pub fn arm_pin(&self, kept: HashMap<String, String>) -> Option<HashMap<String, String>> {
        let accounts = self.accounts.read().expect("lock").clone();
        let pin = accounts.iter().find_map(|a| {
            let blob = hex::decode(kept.get(&a.id)?).ok()?;
            let s = a.session.lock().unwrap_or_else(|e| e.into_inner());
            core::pin::kept(&s.account.id, &s.account.account_key, &blob)
        })?;
        Some(self.seal_for_pin(&pin))
    }

    /// The PIN opens something here, so a lock needn't end the sessions.
    pub fn pin_armed(&self) -> bool {
        self.pin.lock().unwrap_or_else(|e| e.into_inner()).sealed.is_some()
    }

    /// Turned off, or a session it holds was replaced: the PIN opens nothing until `arm_pin`.
    pub fn disarm_pin(&self) {
        let mut p = self.pin.lock().unwrap_or_else(|e| e.into_inner());
        (p.sealed, p.run) = (None, p.run + 1);
    }

    /// The sessions `pin` opens, to resume as the keychain's (`resume_local`), or how many tries are left. At none the
    /// sealed sessions are gone, and only the password unlocks. Slow, as `set_pin`.
    pub fn open_with_pin(&self, pin: String) -> PinAnswer {
        let pin = Zeroizing::new(pin);
        // Counted before it's tried, so guesses made at once are no more than one after another.
        let sealed = {
            let mut p = self.pin.lock().unwrap_or_else(|e| e.into_inner());
            if p.tries >= core::pin::TRIES {
                p.sealed = None;
            }
            let Some(sealed) = p.sealed.clone() else { return PinAnswer { sessions: None, left: 0 } };
            p.tries += 1;
            sealed
        };
        let opened = core::pin::open(&pin, &sealed).ok().and_then(|raw| serde_json::from_slice::<Vec<UnlockData>>(&raw).ok());
        let mut p = self.pin.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(all) = opened {
            p.tries = 0;
            return PinAnswer { sessions: Some(all), left: core::pin::TRIES };
        }
        if p.tries >= core::pin::TRIES {
            p.sealed = None;
        }
        PinAnswer { sessions: None, left: core::pin::TRIES.saturating_sub(p.tries) }
    }

    /// What the keychain stores to resume an unlocked account.
    pub fn unlock_data(&self, account: String) -> Res<UnlockData> {
        let a = self.acct(&account)?;
        let s = a.session.lock().unwrap_or_else(|e| e.into_inner());
        Ok(unlock_of(&s))
    }

    /// Sign this device out of one account: end the session on the server (when
    /// reachable) and delete this device's copies. A locked account's session is
    /// ended with what the keychain kept for it (`stored`), when there is any.
    /// Ending it, unlike logging out, also revokes the trust that spares this device
    /// the security key at sign-in, so a copy of its trust file is no use. That trust is
    /// revoked by value too, since there may be no session left to end (DESIGN "Trusted devices").
    /// `replaced`: ids of this device's earlier sessions of the account that nothing ended yet
    /// (the apps' `endReplaced`), ended with the same token before it goes.
    pub fn sign_out(&self, account: String, server: String, stored: Option<UnlockData>, replaced: Vec<String>) {
        // Every local copy goes first, so a sign-out cut short while the server is slow leaves none.
        let open = self.signed_out(&account);
        let trust = hex::decode(&account).ok().and_then(|id| {
            let file = self.trust_file(&server, &id);
            let t = std::fs::read_to_string(&file).ok();
            let _ = std::fs::remove_file(file);
            t
        });
        let token = match open {
            Some(a) => Some(a.session.lock().unwrap_or_else(|e| e.into_inner()).token.clone()),
            None => stored.map(|u| u.token),
        };
        let h = Http::new(&server);
        // The session goes along for servers from before the revoke needed none.
        let mut reachable = true;
        if let Some(t) = trust
            && let Ok(body) = serde_json::to_vec(&serde_json::json!({ "trust": t }))
        {
            reachable = !matches!(h.send("POST", "/v1/account/trust/revoke", token.as_deref(), Some(body)), Err(ClientError::Network(_)));
        }
        // Ended by its id (DESIGN "Trusted devices"), not logged out nor `?keep_trust=1`,
        // so the trust it came with is revoked too. Not when the server just proved unreachable:
        // the apps drop the account only once this returns, so a second timeout would keep it longer.
        if reachable && let Some(t) = &token {
            let current = session_id(t.clone());
            for id in replaced.iter().filter(|id| **id != current && id.len() == 16 && hex::decode(id).is_ok()) {
                // Unreachable, or the token is dead already: the rest would fail the same way.
                if matches!(h.send("DELETE", &format!("/v1/sessions/{id}"), Some(t), None), Err(ClientError::Network(_)) | Ok((401, _))) {
                    return;
                }
            }
            let _ = h.send("DELETE", &format!("/v1/sessions/{current}"), Some(t), None);
        }
    }

    /// Every unlocked account, in the order they were unlocked.
    pub fn accounts(&self) -> Vec<AccountInfo> {
        self.accounts.read().expect("lock").iter().map(|a| a.info.read().expect("lock").clone()).collect()
    }

    pub fn is_unlocked(&self) -> bool {
        !self.accounts.read().expect("lock").is_empty()
    }

    /// Pull, verify, merge and push every vault of one account.
    /// Then finishes the moves a lock cut short (`finish_moves`, the app only).
    /// A call waiting on the account (a move, an edit) goes first: the sync stops
    /// before its next vault, then starts over once that call is done.
    pub fn sync(&self, account: String) -> Res<()> {
        let a = self.acct(&account)?;
        let mut yielded = false;
        loop {
            // After giving way, a quiet spell first: a batch (`move_items`) hands the
            // session from one step to the next within milliseconds.
            let mut quiet = std::time::Instant::now();
            while a.busy() || (yielded && quiet.elapsed() < std::time::Duration::from_millis(200)) {
                if a.busy() {
                    quiet = std::time::Instant::now();
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let mut s = a.session.lock().unwrap_or_else(|e| e.into_inner());
            let r = s.sync_until(|| a.busy());
            // As `with` does: whatever it got this far is kept.
            let saved = self.persist(&a, &s);
            drop(s);
            if let Err(PlaintextError::Locked) = saved {
                return Err(PlaintextError::Locked);
            }
            let through = r?;
            saved?;
            if through {
                break;
            }
            yielded = true;
        }
        self.finish_moves(&account);
        Ok(())
    }

    pub fn change_password(&self, account: String, secret_key: String, old_password: String, new_password: String) -> Res<()> {
        let sk = SecretKey::parse(&secret_key)?;
        let old = Zeroizing::new(old_password);
        self.with(&account, |s| s.change_password(&derive(&old, &sk), &sk, &new_password).map_err(password_error))
    }

    /// The person has read the account's notice (`AccountInfo::notice`): it isn't
    /// shown again, on this device or any other.
    pub fn dismiss_notice(&self, account: String, id: String) -> Res<()> {
        self.with(&account, |s| Ok(s.dismiss_notice(&id)?))
    }

    /// Hand the account's server a Google Play subscription bought for it
    /// (`PlanInfo::play`), by its `purchaseToken`, then sync (as best it can) to show
    /// the plan it pays for. The server acknowledges it; a purchase still pending succeeds and
    /// pays once Google Play says it's paid. Sending one again is fine.
    pub fn buy_play(&self, account: String, token: String) -> Res<()> {
        self.with(&account, |s| {
            s.call::<()>("POST", "/v1/billing/play", Some(&PlayPurchase { token }))?;
            // The server has it: a failed sync only shows the plan later.
            let _ = s.sync();
            Ok(())
        })
    }

    /// `buy_play` for the App Store: a transaction's `jwsRepresentation`. The server
    /// refusing it for good (not this account's, not one it sells) is `Invalid`, so the
    /// app may finish the transaction; anything else may work if it's sent again (a 409:
    /// the subscription still pays for another account, and moves here once it doesn't).
    pub fn buy_apple(&self, account: String, transaction: String) -> Res<()> {
        self.with(&account, |s| {
            s.call::<()>("POST", "/v1/billing/apple", Some(&ApplePurchase { transaction })).map_err(|e| match e {
                ClientError::Server(400 | 403 | 404, m) => PlaintextError::Invalid { message: server_message(&m) },
                e => e.into(),
            })?;
            let _ = s.sync();
            Ok(())
        })
    }

    /// Whether the account's server limits storage: then deleting the account
    /// deletes a shared vault it pays for when none of the others has room for it,
    /// or is refused over one it created (say so before `delete_account`). Asked
    /// fresh, as the CLI does: a restored session guesses `true` until its first sync.
    pub fn storage_limited(&self, account: String) -> Res<bool> {
        self.peek(&account, |s| Ok(s.call::<AccountResponse>("GET", "/v1/account", None::<&()>).map_or(s.limited(), |a| a.limited())))
    }

    /// Delete this account on its server for good (DESIGN "Deleting an account"),
    /// with its agents and every vault nobody else uses, then forget it on this
    /// device as `sign_out` does. The server ends its sessions and cancels its
    /// subscription itself. Needs the password again. A refusal (the only owner of
    /// a vault others use, the admin while others use the server, a vault nobody
    /// else has room for) is `Invalid`, saying why.
    pub fn delete_account(&self, account: String, secret_key: String, password: String) -> Res<()> {
        let sk = SecretKey::parse(&secret_key)?;
        let pw = Zeroizing::new(password);
        let a = self.acct(&account)?;
        let mut s = a.session.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(e) = s.delete_account(&derive(&pw, &sk)) {
            // What its sync pulled first is kept, as by any call.
            let _ = self.persist(&a, &s);
            return Err(match e {
                // A dead session fails the sync before it with a 401 of its own.
                ClientError::Server(401, m) if server_message(&m) == "re-enter your password" => PlaintextError::WrongPassword,
                // The deletion's own refusals (a sync's conflict is `Refused` already).
                ClientError::Server(409, m) => PlaintextError::Invalid { message: server_message(&m) },
                e => e.into(),
            });
        }
        // Not through `with`: a deleted account's copies aren't saved again.
        self.signed_out(&account);
        let _ = std::fs::remove_file(self.trust_file(&a.server, &s.account.id));
        Ok(())
    }

    /// Show a code a signed-in device scans to sign this one in, on `server`.
    pub fn start_pairing(&self, server: String) -> Res<Arc<Pairing>> {
        let server = normalize_server(&server)?;
        match plaintext_client::Pairing::start(Http::new(&server), &server, &self.device) {
            Ok(inner) => Ok(Arc::new(Pairing { inner, server })),
            Err(ClientError::Server(404 | 405, _)) => Err(PlaintextError::Invalid { message: "this server can't show a sign-in code yet: its operator needs to update it".into() }),
            Err(e) => Err(e.into()),
        }
    }

    /// A code a new device shows, scanned on this one: checked against the account's
    /// server and the mailbox's keys. Show who asks, then `answer_pairing`.
    pub fn pairing_request(&self, account: String, code: String) -> Res<Arc<PairingAsk>> {
        let req = self.peek(&account, |s| match s.pairing_request(&code) {
            Ok(r) => Ok(r),
            Err(ClientError::Server(404, _)) => Err(PlaintextError::Invalid { message: "that code expired or was already used: show a new one on the new device".into() }),
            Err(ClientError::Core(_)) => Err(PlaintextError::Invalid { message: "the server changed what that code asks for, so it wasn't used".into() }),
            Err(e) => Err(e.into()),
        })?;
        Ok(Arc::new(PairingAsk { account, req }))
    }

    /// Sign the new device in: it gets this account's username and Secret Key (never a
    /// session) and still needs the password. Ask for biometrics first, as the kit does.
    pub fn answer_pairing(&self, ask: Arc<PairingAsk>, secret_key: String) -> Res<()> {
        let sk = SecretKey::parse(&secret_key)?;
        self.peek(&ask.account, |s| match s.answer_pairing(&ask.req, &sk) {
            Err(ClientError::Server(404, _)) => Err(PlaintextError::Invalid { message: "that code expired or was already used: show a new one on the new device".into() }),
            r => Ok(r?),
        })
    }

    /// The QR another device scans to sign in (needs this account's Secret Key).
    pub fn add_device_code(&self, account: String, secret_key: String) -> Res<String> {
        let sk = SecretKey::parse(&secret_key)?;
        let a = self.acct(&account)?;
        let username = a.info.read().expect("lock").username.clone();
        Ok(device_code(a.server.clone(), username, sk.encode()))
    }

    /// What `discard_changes` would drop from a vault.
    pub fn unsent_changes(&self, account: String, vault: String) -> Res<UnsentChanges> {
        let id = hex_id(&vault)?;
        self.peek(&account, |s| {
            let (v, unlisted) = s.unsendable_changes(&id)?;
            Ok(UnsentChanges {
                name: if v.meta.name.is_empty() { vault } else { v.meta.name.clone() },
                unlisted,
                changed: v.changed().map(|(_, i)| if i.title.is_empty() { "(untitled)".into() } else { i.title.clone() }).collect(),
                deleted: v.deleted() as u32,
                renamed: v.meta_changed(),
            })
        })
    }

    /// Drop this device's changes to a vault that haven't reached the server (it
    /// is downloaded again), and the sync problem about them. Returns how many.
    pub fn discard_changes(&self, account: String, vault: String) -> Res<u32> {
        let id = hex_id(&vault)?;
        // Only if the server still says they can't be sent.
        self.with(&account, |s| Ok(s.discard_unsendable(&id)? as u32))
    }

    // ----- Vaults and items -----

    /// Every account's vaults: each account's default vault first, then by name.
    pub fn vaults(&self) -> Vec<VaultInfo> {
        self.vaults.read().expect("lock").clone()
    }

    pub fn create_vault(&self, account: String, name: String) -> Res<String> {
        self.with(&account, |s| Ok(s.create_vault(&name)?.to_string()))
    }

    pub fn rename_vault(&self, account: String, vault: String, name: String) -> Res<()> {
        let id = hex_id(&vault)?;
        self.with(&account, |s| Ok(s.rename_vault_to(&id, &name)?))
    }

    /// Save a template in a vault on this device, new or changed (told by its id), with no request: `push_vault` sends
    /// it. Refused, in words, when it can't be one (no name, a name the vault or a built-in kind has, too big).
    pub fn save_template(&self, account: String, vault: String, template: TemplateData) -> Res<()> {
        let (vid, id) = (hex_id(&vault)?, hex_id(&template.id)?);
        self.with(&account, |s| Ok(s.set_template_here(&vid, id, Some(template_of(template)))?))
    }

    /// Delete a template on this device, as `save_template`. The items made from it stay as they are.
    pub fn delete_template(&self, account: String, vault: String, id: String) -> Res<()> {
        let (vid, id) = (hex_id(&vault)?, hex_id(&id)?);
        self.with(&account, |s| Ok(s.set_template_here(&vid, id, None)?))
    }

    /// Items of one account and vault, or all of them, matching `query` (title,
    /// username, URLs, tags, notes and non-secret fields), favorites first, then
    /// by title. Never the ones in Recently Deleted (`trashed_items`).
    pub fn items(&self, account: Option<String>, vault: Option<String>, query: String, archived: bool) -> Vec<ItemSummary> {
        let rows = self.rows.read().expect("lock");
        let q = link::Query::new(&query);
        let mut out: Vec<ItemSummary> = rows
            .iter()
            .filter(|r| account.as_ref().is_none_or(|a| *a == r.account))
            .filter(|r| vault.as_ref().is_none_or(|v| *v == r.vault.to_string()))
            .filter(|r| !r.item.is_trashed() && r.item.archived == archived)
            .filter(|r| q.finds(&r.vault, &r.id, &r.item))
            .map(summary)
            .collect();
        out.sort_by_key(|i| (!i.favorite, i.title.to_lowercase()));
        out
    }

    /// *Nearby* (DESIGN "Locations and Nearby"): the items matching `query` whose location is within a kilometer of `lat`,
    /// `lon`, the closest first, not the archived ones. `accuracy` is how far off the position may be, in meters, which
    /// counts too. Worked out here, and the position is kept nowhere.
    pub fn nearby(&self, lat: f64, lon: f64, accuracy: f64, query: String) -> Vec<NearbyItem> {
        let rows = self.rows.read().expect("lock");
        let q = link::Query::new(&query);
        let mut out: Vec<NearbyItem> = rows
            .iter()
            .filter(|r| !r.item.is_trashed() && !r.item.archived && q.finds(&r.vault, &r.id, &r.item))
            .filter_map(|r| Some(NearbyItem { meters: core::place::near(&r.item, (lat, lon), accuracy)?, item: summary(r) }))
            .collect();
        out.sort_by(|a, b| a.meters.total_cmp(&b.meters));
        out
    }

    /// The items the breach check asks about: live, not archived, with a password, except those whose password is
    /// an unlocked account's own login's (`Session::own_passwords`): the account password guards everything, so not
    /// even 5 characters of its hash leave, for that login or any item that shares it.
    pub fn breach_items(&self) -> Vec<ItemSummary> {
        let accounts = self.accounts.read().expect("lock").clone();
        let mut own = BTreeSet::new();
        // Each account's own login kept in another account's vaults counts too (moved there, or saved by hand). Locks in
        // `persist`'s order: the session, then rows.
        for a in &accounts {
            let s = a.lock();
            own.extend(s.own_passwords());
            let rows = self.rows.read().expect("lock");
            own.extend(rows.iter().filter(|r| r.account != a.id && !r.item.password.is_empty() && s.is_own_login(&r.item)).map(|r| r.item.password.clone()));
        }
        let mut out = vec![];
        // Each account's rows read under its session (`persist` writes them under it), with its own passwords as they
        // are then: a sync or an unlock meanwhile can't bring in a password missing from `own`. (One of its logins
        // that reaches another account's vaults meanwhile is caught by `breach_password`.)
        for a in &accounts {
            let s = a.lock();
            own.extend(s.own_passwords());
            let rows = self.rows.read().expect("lock");
            let mine = rows.iter().filter(|r| r.account == a.id && !r.item.is_trashed() && !r.item.archived && !r.item.password.is_empty() && !own.contains(&r.item.password));
            out.extend(mine.map(summary));
        }
        out
    }

    /// The password the breach check sends (5 characters of its SHA-1) for one of `breach_items`, read now: none when
    /// the item is gone, deleted, archived or without a password, or its password is an unlocked account's own
    /// login's, wherever that login is kept (checked again: a sync or an edit since the list was made).
    pub fn breach_password(&self, account: String, vault: String, id: String) -> Option<String> {
        let (vid, iid) = (hex_id(&vault).ok()?, hex_id(&id).ok()?);
        let acct = self.acct(&account).ok()?;
        let it = get_item(&acct.lock(), &vid, &iid).ok()?;
        if it.is_trashed() || it.archived || it.password.is_empty() {
            return None;
        }
        let accounts = self.accounts.read().expect("lock").clone();
        let own = accounts.iter().any(|a| {
            let s = a.lock();
            let pw = &it.password;
            s.is_own_password(pw) || s.is_own_login(&it) || self.rows.read().expect("lock").iter().any(|r| r.account != a.id && r.item.password == *pw && s.is_own_login(&r.item))
        });
        // A lock or sign-out takes accounts off the list before it clears their rows: all still listed, the scans
        // above saw every row they needed.
        let live = self.accounts.read().expect("lock");
        let open = |a: &Arc<Acct>| live.iter().any(|x| Arc::ptr_eq(x, a));
        (!own && open(&acct) && accounts.iter().all(open)).then(|| it.password.clone())
    }

    /// Items in Recently Deleted matching `query`, the latest deleted first.
    /// Each sync of a vault you can write to deletes the ones kept 30 days for good.
    pub fn trashed_items(&self, query: String) -> Vec<ItemSummary> {
        let rows = self.rows.read().expect("lock");
        let q = query.trim();
        let mut out: Vec<ItemSummary> = rows.iter().filter(|r| r.item.is_trashed() && (q.is_empty() || r.item.matches(q))).map(summary).collect();
        out.sort_by_key(|i| std::cmp::Reverse(i.trashed));
        out
    }

    pub fn tags(&self) -> Vec<String> {
        let rows = self.rows.read().expect("lock");
        let mut t: Vec<String> = rows.iter().filter(|r| !r.item.is_trashed()).flat_map(|r| r.item.tags.iter().cloned()).collect();
        t.sort_by_key(|x| x.to_lowercase());
        t.dedup();
        t
    }

    /// The tags to offer under a field of tags separated by commas, for the last one in it (`tools::suggest_tags`): the
    /// ones in use on any live item, in every open account.
    pub fn suggest_tags(&self, typed: String) -> Vec<String> {
        let rows = self.rows.read().expect("lock");
        tools::suggest_tags(&typed, rows.iter().filter(|r| !r.item.is_trashed()).flat_map(|r| r.item.tags.iter().map(String::as_str)))
    }

    /// Rename the tag `from` to `to` (or take it off, `to` None) on every live item that has it, archived ones too, in
    /// every open account, as the sidebar's Tags show it: each item a new version (its earlier one in its history), one
    /// push per vault (`Session::retag`). Renaming onto a tag an item has already makes the two one. Vaults you can only
    /// view keep it and are named in `skipped`; a vault two of your accounts share changes once. Offline, each vault's
    /// change waits on this device, as an edit does. A vault whose change the server won't take doesn't stop the others:
    /// it's named in `failed`, and its change stays on this device for the next sync to try again.
    pub fn retag(&self, from: String, to: Option<String>) -> Res<Retagged> {
        // Refused before any vault changes, rather than once per vault.
        if let Some(t) = to.as_deref().map(str::trim) {
            if t.is_empty() || t.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
                return Err(PlaintextError::Invalid { message: "a tag is one line, and can’t be empty".into() });
            }
            if t == from {
                return Err(PlaintextError::Invalid { message: format!("the tag is already called {from:?}") });
            }
        }
        // Each vault with the tag, its name, the open accounts in it and how many of its items have it. A vault two of
        // your accounts share changes once, through one that can edit it.
        let vaults: BTreeMap<Hex, (String, Vec<String>, u32)> = {
            let rows = self.rows.read().expect("lock");
            let mut m: BTreeMap<Hex, (String, Vec<String>, u32)> = BTreeMap::new();
            for r in rows.iter().filter(|r| !r.item.is_trashed() && r.item.tags.contains(&from)) {
                let e = m.entry(r.vault).or_insert_with(|| (r.vault_name.clone(), vec![], 0));
                if !e.1.contains(&r.account) {
                    e.1.push(r.account.clone());
                }
                if e.1[0] == r.account {
                    e.2 += 1;
                }
            }
            m
        };
        let mut out = Retagged { items: 0, skipped: vec![], failed: vec![] };
        for (vault, (name, accounts, n)) in vaults {
            let mut r = Err(PlaintextError::ReadOnly);
            let mut by = None;
            for account in &accounts {
                by = Some(account);
                r = self.with(account, |s| {
                    writable(s, &vault)?;
                    // No item there has it any more (a sync since the rows were read): nothing left to change.
                    if !s.vaults.get(&vault).is_some_and(|v| v.items().any(|(_, it)| !it.is_trashed() && it.tags.contains(&from))) {
                        return Ok((vec![], vec![]));
                    }
                    Ok(s.retag(Some(&vault), &from, to.as_deref())?)
                });
                if !matches!(r, Err(PlaintextError::ReadOnly)) {
                    break;
                }
            }
            // The other accounts' copies of a shared vault catch up now, so the lists don't show the old tag there.
            if r.is_ok() {
                for other in accounts.iter().filter(|a| Some(*a) != by) {
                    let _ = self.with(other, |s| Ok(s.sync_vault(&vault)?));
                }
            }
            match r {
                Ok((changed, _)) => out.items += changed.iter().map(|c| c.1 as u32).sum::<u32>(),
                Err(PlaintextError::ReadOnly) => out.skipped.push(name),
                // Made here, sent with the next sync (`kept_here`).
                Err(PlaintextError::Network { .. } | PlaintextError::Server { code: 500..=506 | 508.., .. }) => out.items += n,
                // A lock or sign-out meanwhile ends it there.
                Err(e @ (PlaintextError::Locked | PlaintextError::SignedOut)) => return Err(e),
                Err(_) => out.failed.push(name),
            }
        }
        Ok(out)
    }

    pub fn item(&self, account: String, vault: String, id: String) -> Res<ItemData> {
        self.with_item(&account, &vault, &id, item_data)
    }

    /// Save an item (new when `id` is None) and push it. Editing keeps the
    /// previous version and password in the item's history. Offline, the edit
    /// is kept on this device and sent on the next sync. Returns the item id.
    pub fn put_item(&self, account: String, vault: String, id: Option<String>, item: ItemData) -> Res<String> {
        let iid = match &id {
            Some(i) => hex_id(i)?,
            None => core::new_item_id(),
        };
        self.save_item(&account, &vault, iid, id.is_none(), item, false)?;
        Ok(iid.to_string())
    }

    /// Save a new item under `id` (from `new_item_id`, made when its editor
    /// opens) and push it. A save the server refused (a conflict, out of storage)
    /// still leaves the item on this device: saving again with the same id edits
    /// that copy instead of making a second item. In an extension, which keeps nothing, saving again finds one whose
    /// answer got lost on the server and edits that (`save_item`).
    pub fn add_item(&self, account: String, vault: String, id: String, item: ItemData) -> Res<()> {
        self.save_item(&account, &vault, hex_id(&id)?, true, item, false)
    }

    /// `add_item` (`fresh`, an editor's new item) or `put_item` on this device only, with no request: the editor
    /// closes and the window shows it at once, and `push_vault` sends it (DESIGN "Saving an item"). Waits only for a
    /// sync's request already running (`Acct::lock`). Refused only where this device already knows it may not save.
    pub fn save_here(&self, account: String, vault: String, id: String, fresh: bool, item: ItemData) -> Res<()> {
        self.save_item(&account, &vault, hex_id(&id)?, fresh, item, true)
    }

    /// Sync one vault, sending what `save_here` kept: a pull, then a push. Offline it stays for the next sync.
    pub fn push_vault(&self, account: String, vault: String) -> Res<()> {
        let vid = hex_id(&vault)?;
        kept_here(self.with(&account, |s| Ok(s.sync_vault(&vid)?)))
    }

    /// Favorite or archive without making a new version.
    pub fn set_flags(&self, account: String, vault: String, id: String, favorite: bool, archived: bool) -> Res<()> {
        let (vid, iid) = (hex_id(&vault)?, hex_id(&id)?);
        self.local_first(&account, &vid, |s| {
            let mut it = get_item(s, &vid, &iid)?;
            it.favorite = favorite;
            it.set_archived(archived);
            Ok(s.put_item(&vid, iid, it)?)
        })
    }

    /// The items that belong with this one (DESIGN "Related items and item links"), linked from either end, by title:
    /// what its page lists, each opening on a tap. Archived ones too, but none in Recently Deleted.
    pub fn related_items(&self, account: String, vault: String, id: String) -> Vec<ItemSummary> {
        let (Ok(vid), Ok(iid)) = (hex_id(&vault), hex_id(&id)) else { return vec![] };
        let rows = self.rows.read().expect("lock");
        let mine: std::collections::BTreeMap<Hex, &Row> = rows.iter().filter(|r| r.account == account && r.vault == vid).map(|r| (r.id, r)).collect();
        plaintext_client::organize::related(&iid, mine.iter().map(|(id, r)| (*id, &r.item))).iter().map(|(id, _)| summary(mine[id])).collect()
    }

    /// Link items of the same vault to this one (`on`), or take the links off. Makes no new version, like a favorite.
    pub fn set_related(&self, account: String, vault: String, id: String, others: Vec<String>, on: bool) -> Res<()> {
        let (vid, iid) = (hex_id(&vault)?, hex_id(&id)?);
        let others = others.iter().map(|o| hex_id(o)).collect::<Res<Vec<_>>>()?;
        self.local_first(&account, &vid, |s| Ok(s.set_related(&vid, iid, &others, on)?))
    }

    /// Where an item link (`item_link`), opened from anywhere or pasted, leads: only to show the item, never to fill,
    /// reveal, copy or change anything, since any page or program can open one. Looks through every unlocked account,
    /// Archive and Recently Deleted too (`ItemSummary::trashed`). Unlock first when the app is locked, and on `Unknown`
    /// sync once and ask again before saying so: the item may be newer than this device's copy.
    pub fn open_item_link(&self, link: String) -> ItemLink {
        let Some((vid, iid)) = link::parse(&link) else { return ItemLink::Invalid };
        let rows = self.rows.read().expect("lock");
        let vaults = self.vaults.read().expect("lock");
        // A vault two of your accounts share opens as the one that may change it.
        let writes = |r: &Row| vaults.iter().any(|v| v.account_id == r.account && v.id == r.vault.to_string() && matches!(v.role, Some(Role::Writer | Role::Owner)));
        match rows.iter().filter(|r| r.vault == vid && r.id == iid).max_by_key(|r| writes(r)) {
            Some(r) => ItemLink::Found { item: summary(r) },
            None => ItemLink::Unknown,
        }
    }

    /// The logins a one-time code link (`code_setup`) can go in, of every vault the person may write to, or with a `query`
    /// those that match it: the likeliest first, 50 at most (past that, a search finds the one). In a vault a stranger
    /// shared they come last, since one planted there would hand its owner the code.
    pub fn code_logins(&self, link: String, query: String) -> Vec<ItemSummary> {
        let Some(setup) = tools::code_setup(&link) else { return vec![] };
        let q = link::Query::new(&query);
        let rows = self.rows.read().expect("lock");
        let vaults = self.vaults.read().expect("lock");
        let mut out = Vec::new();
        for v in vaults.iter().filter(|v| matches!(v.role, Some(Role::Writer | Role::Owner))) {
            let Ok(id) = v.id.parse::<Hex>() else { continue };
            let logins = rows.iter().filter(|r| r.account == v.account_id && r.vault == id && r.item.kind == "login" && !r.item.archived && !r.item.is_trashed());
            out.extend(logins.filter(|r| q.finds(&r.vault, &r.id, &r.item)).map(|r| ((!v.trusted, tools::code_fit(&r.item, &setup), v.members.len() > 1, r.item.title.to_lowercase()), r)));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out.into_iter().take(50).map(|(_, r)| summary(r)).collect()
    }

    /// Put `password` at the top of an item's password history and leave the
    /// current password as it is, in one save: Watchtower's Change keeps a new
    /// password safe before the website has it.
    pub fn keep_password(&self, account: String, vault: String, id: String, password: String) -> Res<()> {
        let (vid, iid) = (hex_id(&vault)?, hex_id(&id)?);
        self.local_first(&account, &vid, |s| {
            let mut it = get_item(s, &vid, &iid)?;
            it.keep_password(password, now_ms());
            Ok(s.put_item(&vid, iid, it)?)
        })
    }

    /// Every save the item keeps, newest first, with what each changed: the item
    /// as it is now, then its earlier versions.
    pub fn item_history(&self, account: String, vault: String, id: String) -> Res<Vec<HistoryEntry>> {
        self.with_item(&account, &vault, &id, |it| {
            let lines = it.history_lines().into_iter().enumerate();
            lines.map(|(i, (updated, changes))| HistoryEntry { updated, changes, version: i.checked_sub(1).map(|v| v as u32) }).collect()
        })
    }

    /// An earlier version's fields (index into `ItemData.history`), to show it as it was.
    pub fn item_version(&self, account: String, vault: String, id: String, index: u32) -> Res<ItemData> {
        self.with_item(&account, &vault, &id, |it| it.version(index as usize).map(|v| item_data(&v)))?.ok_or_else(|| not_found("that version"))
    }

    /// `item_version` for the version saved at `updated` (Unix ms, `VersionData.updated`), found in the same read:
    /// a sync between finding an index and reading it would show another version.
    pub fn item_version_at(&self, account: String, vault: String, id: String, updated: u64) -> Res<ItemData> {
        self.with_item(&account, &vault, &id, |it| {
            let i = it.history.iter().position(|v| v.get("updated").and_then(|u| u.as_u64()) == Some(updated))?;
            it.version(i).map(|v| item_data(&v))
        })?
        .ok_or_else(|| not_found("that version"))
    }

    /// Bring back an earlier version (index into `ItemData.history`); the
    /// current one goes into history in turn.
    pub fn restore_version(&self, account: String, vault: String, id: String, index: u32) -> Res<()> {
        let (vid, iid) = (hex_id(&vault)?, hex_id(&id)?);
        self.local_first(&account, &vid, |s| Ok(s.restore_version(&vid, iid, index as usize)?))
    }

    /// `restore_version` for the version saved at `updated` (Unix ms, `VersionData.updated`), found under the same
    /// lock that restores it: a sync between finding an index and restoring it would bring back the wrong one.
    pub fn restore_version_at(&self, account: String, vault: String, id: String, updated: u64) -> Res<()> {
        let (vid, iid) = (hex_id(&vault)?, hex_id(&id)?);
        self.local_first(&account, &vid, |s| {
            let it = get_item(s, &vid, &iid)?;
            let i = it.history.iter().position(|v| v.get("updated").and_then(|u| u.as_u64()) == Some(updated)).ok_or_else(|| not_found("that version"))?;
            Ok(s.restore_version(&vid, iid, i)?)
        })
    }

    /// Move to Recently Deleted, where it's kept for 30 days. Offline, it
    /// goes there on this device and the change is sent on the next sync.
    pub fn trash_item(&self, account: String, vault: String, id: String) -> Res<()> {
        self.trash_items(vec![(account, vault, id)], true).remove(0)
    }

    /// Bring back from Recently Deleted, to the list (or Archive) it was in.
    pub fn restore_item(&self, account: String, vault: String, id: String) -> Res<()> {
        self.trash_items(vec![(account, vault, id)], false).remove(0)
    }

    /// Delete for good an item in Recently Deleted. One restored meanwhile (on
    /// another device, and merged here since it was listed) stays, with an error.
    pub fn purge_item(&self, account: String, vault: String, id: String) -> Res<()> {
        let (vid, iid) = (hex_id(&vault)?, hex_id(&id)?);
        self.local_first(&account, &vid, |s| Ok(s.purge_item(&vid, iid)?))
    }

    /// Delete for good, now (also one in Recently Deleted).
    pub fn delete_item(&self, account: String, vault: String, id: String) -> Res<()> {
        let (vid, iid) = (hex_id(&vault)?, hex_id(&id)?);
        self.local_first(&account, &vid, |s| Ok(s.delete_item(&vid, iid)?))
    }

    /// Move to another vault, also one of another account (attachments are
    /// re-encrypted for it). Returns the new id. Once the new copy is on the
    /// server, a lock before the original is deleted leaves that delete to the
    /// next unlock or sync that reaches the server (`finish_moves`).
    pub fn move_item(&self, account: String, vault: String, id: String, to_account: String, to_vault: String) -> Res<String> {
        self.move_items(vec![(account, vault, id)], &to_account, &to_vault, &|_| {}).remove(0)
    }

    /// Right after `signup`, while the password is still at hand: save a login for
    /// the new account in its Account vault (username, password, server, the Secret
    /// Key in a concealed field), with `kit`, the Emergency Kit PDF, attached. Returns
    /// whether the kit got attached: a failed upload still saves the login. On an
    /// error nothing is saved, here or later, except `Locked`: a lock mid-save may
    /// come after the push, so it may be there. Signup has succeeded either way.
    pub fn save_account_login(&self, account: String, password: String, secret_key: String, kit: Option<Vec<u8>>) -> Res<bool> {
        let (password, secret_key, kit) = (Zeroizing::new(password), Zeroizing::new(secret_key), kit.map(Zeroizing::new));
        let server = self.acct(&account)?.info.read().expect("lock").server.clone();
        self.with(&account, |s| Ok(s.save_account_login(&server, &password, &secret_key, kit.as_deref().map(|k| k.as_slice()))?))
    }

    pub fn attach_file(&self, account: String, vault: String, id: String, name: String, data: Vec<u8>) -> Res<()> {
        let (vid, iid) = (hex_id(&vault)?, hex_id(&id)?);
        self.with(&account, |s| {
            writable(s, &vid)?;
            let mut it = get_item(s, &vid, &iid)?;
            it.files.push(s.upload_file(&vid, &name, &data)?);
            Ok(s.put_item(&vid, iid, it)?)
        })
    }

    /// Take an attachment off an item. The file itself stays on the server until a
    /// later sync collects it (another device may still bring the item back with it).
    pub fn remove_file(&self, account: String, vault: String, id: String, file: String) -> Res<()> {
        let (vid, iid) = (hex_id(&vault)?, hex_id(&id)?);
        self.local_first(&account, &vid, |s| {
            let mut it = get_item(s, &vid, &iid)?;
            it.files.retain(|f| f.id.to_string() != file);
            Ok(s.put_item(&vid, iid, it)?)
        })
    }

    pub fn item_passkeys(&self, account: String, vault: String, id: String) -> Res<ItemPasskeys> {
        let rows = self.rows.read().expect("lock");
        let r = rows.iter().find(|r| r.account == account && r.vault.to_string() == vault && r.id.to_string() == id).ok_or_else(|| not_found("that item"))?;
        Ok(ItemPasskeys {
            passkeys: r.item.passkeys.iter().map(|p| PasskeyData { credential_id: p.credential_id.0.clone(), rp_id: p.rp_id.clone(), user_name: p.user_name.clone(), created: p.created }).collect(),
            unreadable: r.item.unreadable_passkeys(),
        })
    }

    /// Delete a passkey from an item. Passkeys aren't versioned, so it's gone for
    /// good, and the site won't take it again.
    pub fn remove_passkey(&self, account: String, vault: String, id: String, credential_id: Vec<u8>) -> Res<()> {
        let (vid, iid) = (hex_id(&vault)?, hex_id(&id)?);
        self.local_first(&account, &vid, |s| Ok(s.remove_passkey(&vid, iid, &credential_id)?))
    }

    pub fn download_file(&self, account: String, vault: String, id: String, file: String) -> Res<Vec<u8>> {
        let (vid, iid) = (hex_id(&vault)?, hex_id(&id)?);
        let a = self.acct(&account)?;
        let s = a.lock();
        let it = get_item(&s, &vid, &iid)?;
        let f = it.files.iter().find(|f| f.id.to_string() == file).ok_or_else(|| not_found("that attachment"))?;
        Ok(s.download_file(&vid, f)?)
    }

    /// Local Watchtower checks over every account's vaults (archived items skipped), with the breached sites once
    /// `load_breached_sites` brought them.
    pub fn watchtower(&self) -> Watch {
        self.watch()
    }

    /// Download Have I Been Pwned's list of breached sites, for `watchtower`: once the person turned the breach check
    /// on. The whole list, the same request for everyone: which of the sites are theirs stays on the device. Kept in
    /// memory for a day; asked again sooner, it does nothing.
    pub fn load_breached_sites(&self) -> Res<()> {
        let run = {
            let s = self.sites.lock().expect("lock");
            if s.at.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(24 * 3600)) {
                return Ok(());
            }
            s.run
        };
        let list = plaintext_client::breached_sites(&Http::new(plaintext_client::SITES_API)).map_err(breach_error)?;
        let mut s = self.sites.lock().expect("lock");
        // Turned off meanwhile.
        if s.run == run {
            (s.list, s.at) = (Arc::new(list), Some(std::time::Instant::now()));
        }
        Ok(())
    }

    /// The breach check was turned off: `watchtower` says nothing of breached sites until it's on again.
    pub fn forget_breached_sites(&self) {
        let mut s = self.sites.lock().expect("lock");
        *s = Sites { run: s.run + 1, ..Default::default() };
    }

    /// Dismiss a Watchtower finding on items of one vault (all of a `DuplicateGroup`, else one), or show it again, on
    /// every device: it syncs with the item, without making a new version.
    pub fn set_dismissed(&self, account: String, vault: String, ids: Vec<String>, finding: Finding, dismissed: bool) -> Res<()> {
        let vid = hex_id(&vault)?;
        let ids = ids.iter().map(|i| hex_id(i)).collect::<Res<Vec<_>>>()?;
        let sites = self.sites.lock().expect("lock").list.clone();
        self.local_first(&account, &vid, |s| Ok(s.set_dismissed(&vid, &ids, finding.into(), dismissed, &sites)?))
    }

    /// Parse and save imported data into one account. Source vaults land in its
    /// own vaults of the same name (made if needed) unless `vault` is given.
    /// Every item is saved on this device before anything is pushed, so a failed
    /// push or upload comes back as a warning. Credential Exchange JSON given here is what another app handed over (a
    /// file goes through `import_items_with_progress`), so its items join the ones that are here (`import::joined`).
    pub fn import_items(&self, account: String, format: ImportFormat, data: Vec<u8>, vault: Option<String>) -> Res<ImportResult> {
        self.import_inner(account, format, data, vault, true, |_| true)
    }

    /// `import_items`, telling `listener` how it goes (see `ImportListener`).
    pub fn import_items_with_progress(&self, account: String, format: ImportFormat, data: Vec<u8>, vault: Option<String>, listener: Box<dyn ImportListener>) -> Res<ImportResult> {
        self.import_inner(account, format, data, vault, false, |p| {
            let n = |x: usize| u32::try_from(x).unwrap_or(u32::MAX);
            let stage = match p.stage {
                plaintext_client::ImportStage::Vaults => ImportStage::Vaults,
                plaintext_client::ImportStage::Items => ImportStage::Items,
                plaintext_client::ImportStage::Attachments => ImportStage::Attachments,
                plaintext_client::ImportStage::Sync => ImportStage::Sync,
            };
            listener.progress(ImportStep { stage, done: n(p.done), total: n(p.total), bytes: p.bytes, bytes_total: p.bytes_total, vault: p.vault.clone() })
        })
    }

    /// What importing this file would do, before anything is written: each
    /// vault in it, with its counts and where it goes (`ImportPart`).
    pub fn import_preview(&self, account: String, format: ImportFormat, data: Vec<u8>) -> Res<Vec<ImportPart>> {
        let data = Zeroizing::new(data);
        let imported = parse_import(format, &data)?;
        self.peek(&account, |s| {
            let n = |x: usize| u32::try_from(x).unwrap_or(u32::MAX);
            Ok(s.import_plan(&imported)
                .into_iter()
                .map(|p| ImportPart { name: p.name, items: n(p.items), attachments: n(p.attachments), bytes: p.bytes, vault: p.to.map(|v| v.to_string()) })
                .collect())
        })
    }

    /// One vault, one account's vaults or every open one (archived items too)
    /// as unencrypted Bitwarden JSON, like `plaintext export`. Refuses rather
    /// than write a file missing what was asked for (locked meanwhile, say). A
    /// vault shared with two open accounts is in it once.
    pub fn export_items(&self, account: Option<String>, vault: Option<String>) -> Res<Vec<u8>> {
        // Holding the account list keeps a concurrent `lock` from emptying the rows meanwhile.
        let accounts = self.accounts.read().expect("lock");
        if accounts.is_empty() || account.as_ref().is_some_and(|a| !accounts.iter().any(|x| x.id == *a)) {
            return Err(PlaintextError::Locked);
        }
        let rows = self.rows.read().expect("lock");
        if let Some(v) = &vault
            && !self.vaults.read().expect("lock").iter().any(|i| i.id == *v && account.as_ref().is_none_or(|a| *a == i.account_id))
        {
            return Err(not_found("that vault"));
        }
        let mut seen = std::collections::HashSet::new();
        let items: Vec<&Item> = rows
            .iter()
            .filter(|r| account.as_ref().is_none_or(|a| *a == r.account))
            .filter(|r| vault.as_ref().is_none_or(|v| *v == r.vault.to_string()))
            .filter(|r| !r.item.is_trashed() && seen.insert((r.vault, r.id)))
            .map(|r| &r.item)
            .collect();
        Ok(serde_json::to_vec_pretty(&import::to_bitwarden(&items)).expect("JSON"))
    }

    // ----- People and sharing (always within one account's server) -----

    pub fn members(&self, account: String, vault: String) -> Res<Vec<MemberInfo>> {
        let id = hex_id(&vault)?;
        self.peek(&account, |s| {
            Ok(s.members(&id)?
                .into_iter()
                .map(|m| MemberInfo { username: m.username, role: m.role.into(), expires: m.expires, verified: m.verified, fingerprint: m.fingerprint, is_me: m.is_me })
                .collect())
        })
    }

    /// Give someone access by exact username (pins their keys first if they're
    /// new to you). Lowering a role replaces the vault key, like removing them.
    pub fn share_vault(&self, account: String, vault: String, username: String, role: Role, expires: Option<u64>) -> Res<()> {
        let id = hex_id(&vault)?;
        let username = username.trim().to_lowercase();
        self.with(&account, |s| Ok(s.share_vault(&id, &username, role.into(), expires)?))
    }

    /// `share_vault` that only adds, without expiry: refused, changing nothing,
    /// when the vault's roster (synced first) already gives `username` access.
    /// The Inbox answers an agent's request with this, so a device that hasn't
    /// seen another one make the agent a writer can't lower it to a reader.
    pub fn add_member(&self, account: String, vault: String, username: String, role: Role) -> Res<()> {
        let id = hex_id(&vault)?;
        let username = username.trim().to_lowercase();
        self.with(&account, |s| Ok(s.add_member(&id, &username, role.into())?))
    }

    /// Remove someone and replace the vault key.
    pub fn revoke(&self, account: String, vault: String, username: String) -> Res<()> {
        let id = hex_id(&vault)?;
        self.with(&account, |s| Ok(s.revoke(&id, &username)?))
    }

    /// Ask before `leave_vault`. Asks the server who else uses the vault.
    pub fn leave_check(&self, account: String, vault: String) -> Res<LeaveCheck> {
        let id = hex_id(&vault)?;
        self.peek(&account, |s| {
            let c = s.leave_check(&id)?;
            Ok(LeaveCheck { name: c.name, others: c.others, only_owner: c.only_owner, unsent: c.unsent, may_delete: c.may_delete, own_login: c.own_login })
        })
    }

    /// Stop using a vault, with your agents, also one this device can't open
    /// (by its id from `AccountInfo::problem_vaults`). It's deleted if nobody else uses it.
    pub fn leave_vault(&self, account: String, vault: String) -> Res<()> {
        let id = hex_id(&vault)?;
        self.with(&account, |s| Ok(s.leave_vault(&id)?))
    }

    /// A vault's activity, newest first, as the server keeps it (the last 1000).
    pub fn audit(&self, account: String, vault: String) -> Res<Vec<AuditData>> {
        let id = hex_id(&vault)?;
        let lang = language();
        self.peek(&account, |s| {
            Ok(s.audit(&id)?
                .into_iter()
                .map(|e| {
                    let line = s.describe_line(&id, &e.username, &e.action, &e.items, &e.deleted);
                    AuditData { ts: e.ts, action: line.predicate(), text: line.say(&lang), username: e.username }
                })
                .collect())
        })
    }

    /// Everyone the account has to do with, for its People page (UI.md "People").
    pub fn people_page(&self, account: String) -> Res<PeoplePage> {
        let server = self.acct(&account)?.server.clone();
        self.peek(&account, |s| {
            let p = s.people_page()?;
            let name = |id: &Hex| s.vaults.get(id).map(|v| v.meta.name.clone());
            let link = |l: plaintext_client::OpenLink| OpenLink {
                id: l.id.to_string(),
                link: l.code.map(|c| invite_link(server.clone(), c)),
                expires: l.expires,
                team: l.team,
                vaults: l.vaults.iter().filter_map(|(id, _)| name(id)).collect(),
            };
            let row = |r: plaintext_client::PersonRow| PersonRow {
                group: match r.group() {
                    plaintext_client::PersonGroup::Team => PersonGroup::Team,
                    plaintext_client::PersonGroup::Invited => PersonGroup::Invited,
                    plaintext_client::PersonGroup::Other => PersonGroup::Other,
                    plaintext_client::PersonGroup::Disabled => PersonGroup::Disabled,
                },
                vaults: r
                    .vaults
                    .into_iter()
                    .map(|v| PersonVault {
                        id: v.vault.to_string(),
                        name: name(&v.vault).unwrap_or_default(),
                        role: v.role.map(Into::into),
                        expires: v.expires,
                        manage: v.manage,
                    })
                    .collect(),
                member: r.member.map(|m| team_member(s, m)),
                username: r.username,
                verified: r.verified,
                is_agent: r.is_agent,
                owner: r.owner,
                admin: r.admin,
                disabled: r.disabled,
            };
            Ok(PeoplePage {
                people: p.people.into_iter().map(row).collect(),
                links: p.links.into_iter().map(link).collect(),
                admin: p.admin,
                teams: p.teams.then(|| team_state(s, p.view)),
                link: p.link,
                seat: match p.seat {
                    plaintext_client::Seat::NoTeam => Seat::NoTeam,
                    plaintext_client::Seat::Unpaid => Seat::Unpaid,
                    plaintext_client::Seat::Free => Seat::Free,
                    plaintext_client::Seat::Buy => Seat::Buy,
                    plaintext_client::Seat::Full => Seat::Full,
                },
                next_seats: p.next_seats,
            })
        })
    }

    /// *Add people* by exact username: shares `vaults` with them, and with `team` also invites them to the account's
    /// team. `seats` (`PeoplePage::next_seats`) first raises the team to that many, which charges its card: pass it only
    /// when the person pressed a button that said so. Trying again after an error redoes nothing that worked.
    pub fn add_person(&self, account: String, username: String, team: bool, seats: Option<u32>, vaults: Vec<VaultPick>) -> Res<()> {
        let vaults = picks(vaults)?;
        self.with(&account, |s| Ok(s.add_person(&username, team, seats, &vaults)?))
    }

    /// *Add people* by link (admins; anyone on open servers): it carries the server and verifies both sides. Whoever
    /// signs up with it gets `vaults` once a device of the account syncs, and with `team` an invite to its team; `seats`
    /// as in `add_person`.
    pub fn add_by_link(&self, account: String, team: bool, seats: Option<u32>, vaults: Vec<VaultPick>) -> Res<String> {
        let server = self.acct(&account)?.server.clone();
        let vaults = picks(vaults)?;
        self.with(&account, |s| Ok(invite_link(server, s.add_by_link(team, seats, &vaults)?)))
    }

    /// Take back an invite link nobody has used (`OpenLink::id`): nobody can sign up with it any more.
    pub fn take_back_invite(&self, account: String, id: String) -> Res<()> {
        let id = hex_id(&id)?;
        self.with(&account, |s| Ok(s.take_back_invite(&id)?))
    }

    /// Who to offer by name for a vault: the people this account may browse, in its
    /// team and in its other vaults, who aren't in this one. Verified people first.
    pub fn people_to_add(&self, account: String, vault: String) -> Res<Vec<UserData>> {
        let id = hex_id(&vault)?;
        self.peek(&account, |s| Ok(s.people_to_add(&id)?.into_iter().map(user_data).collect()))
    }

    /// A user's fingerprint by exact username, pinning their keys on first sight.
    pub fn fingerprint(&self, account: String, username: String) -> Res<String> {
        self.with(&account, |s| Ok(s.person_fingerprint(&username)?))
    }

    pub fn is_verified(&self, account: String, username: String) -> bool {
        self.peek(&account, |s| Ok(s.is_verified(&username))).unwrap_or(false)
    }

    /// After comparing fingerprints in person.
    pub fn mark_verified(&self, account: String, username: String) -> Res<()> {
        self.with(&account, |s| Ok(s.mark_verified(&username)?))
    }

    /// The QR others scan to verify you.
    pub fn my_verify_code(&self, account: String) -> Res<String> {
        let info = self.acct(&account)?.info.read().expect("lock").clone();
        Ok(plaintext_client::verify_code(&info.username, &info.fingerprint))
    }

    /// Scanned someone's verify QR: if it matches the keys pinned for them, they're
    /// verified. Returns their username.
    pub fn verify_scanned(&self, account: String, code: String) -> Res<String> {
        if plaintext_client::parse_verify_code(&code).is_none() {
            return Err(PlaintextError::Invalid { message: "that isn't a Plaintext verification code".into() });
        }
        // Pins and verifies only keys that match the scan; a mismatch changes nothing.
        self.with(&account, |s| Ok(s.verify_scanned(&code)?))
    }

    /// Admins disable anyone; owners disable their agents.
    pub fn disable_user(&self, account: String, username: String) -> Res<()> {
        self.with(&account, |s| Ok(s.disable_user(&username)?))
    }

    /// The admin turns a disabled account back on, only that one: its agents stay off.
    pub fn enable_user(&self, account: String, username: String) -> Res<()> {
        self.with(&account, |s| Ok(s.enable_user(&username)?))
    }

    /// The admin deletes a disabled account for good (UI.md "People"). `secret_key` and `password` are the admin's own.
    pub fn delete_user(&self, account: String, username: String, secret_key: String, password: String) -> Res<()> {
        let sk = SecretKey::parse(&secret_key)?;
        let pw = Zeroizing::new(password);
        self.with(&account, |s| match s.delete_user(&username, &derive(&pw, &sk)) {
            Err(ClientError::Server(401, m)) if server_message(&m) == "re-enter your password" => Err(PlaintextError::WrongPassword),
            r => Ok(r?),
        })
    }

    // ----- Teams (DESIGN "Teams", UI.md "People") -----

    /// Make a team the account owns, for `seats` people, its own seat included.
    pub fn create_team(&self, account: String, name: String, seats: u32) -> Res<()> {
        self.peek(&account, |s| Ok(s.create_team(name.trim(), seats).map(|_| ())?))
    }

    /// Delete the team the account owns: its subscription is cancelled, and everyone keeps its cover for a while.
    pub fn delete_team(&self, account: String) -> Res<()> {
        self.peek(&account, |s| Ok(s.delete_team()?))
    }

    pub fn team_uninvite(&self, account: String, username: String) -> Res<()> {
        let username = username.trim().to_lowercase();
        self.with(&account, |s| Ok(s.team_uninvite(&username)?))
    }

    /// Join a team that invited the account (`TeamInviteInfo::team`); its plan comes from the team then.
    pub fn join_team(&self, account: String, team: String) -> Res<()> {
        let id = hex_id(&team)?;
        self.with(&account, |s| {
            s.join_team(&id)?;
            // The server has it: a failed sync only shows the plan later.
            let _ = s.sync();
            Ok(())
        })
    }

    pub fn decline_team(&self, account: String, team: String) -> Res<()> {
        let id = hex_id(&team)?;
        self.with(&account, |s| Ok(s.decline_team(&id)?))
    }

    /// Take someone out of the account's team. It leaves them in every vault:
    /// `team_vaults` names the ones to offer, and `revoke` takes them out.
    pub fn remove_team_member(&self, account: String, username: String) -> Res<()> {
        let username = username.trim().to_lowercase();
        self.with(&account, |s| Ok(s.remove_team_member(&username)?))
    }

    /// The vaults the account owns that list `username`, as this device last verified them.
    pub fn team_vaults(&self, account: String, username: String) -> Res<Vec<String>> {
        self.peek(&account, |s| Ok(s.team_vaults(&username).iter().map(Hex::to_string).collect()))
    }

    /// Leave the account's team (its owner hands it on or deletes it instead).
    pub fn leave_team(&self, account: String) -> Res<()> {
        self.with(&account, |s| Ok(s.leave_team()?))
    }

    /// Change the team's seats. Once it pays, Stripe charges or credits the
    /// difference at once: offer it only where `TeamInfo::checkout` may be offered.
    pub fn set_team_seats(&self, account: String, seats: u32) -> Res<()> {
        self.peek(&account, |s| Ok(s.set_team_seats(seats)?))
    }

    /// Hand the team to another member.
    pub fn set_team_owner(&self, account: String, username: String) -> Res<()> {
        let username = username.trim().to_lowercase();
        self.peek(&account, |s| Ok(s.set_team_owner(&username)?))
    }

    /// Send one item to someone's inbox, sealed to their key.
    pub fn send_item(&self, account: String, vault: String, id: String, to: String, expires: Option<u64>) -> Res<()> {
        let (vid, iid) = (hex_id(&vault)?, hex_id(&id)?);
        self.with(&account, |s| {
            get_item(s, &vid, &iid)?;
            Ok(s.send_item(&vid, &iid, &to, expires)?)
        })
    }

    /// What a link to an item can carry besides its title, for the person to pick from.
    pub fn share_parts(&self, account: String, vault: String, id: String) -> Vec<SharePart> {
        let rows = self.rows.read().expect("lock");
        let row = rows.iter().find(|r| r.account == account && r.vault.to_string() == vault && r.id.to_string() == id);
        row.map(|r| r.item.share_parts().into_iter().map(|p| SharePart { id: p.id, label: p.label, secret: p.secret }).collect()).unwrap_or_default()
    }

    /// A link anyone can open until it expires (`expires_in` seconds, up to 30
    /// days), optionally for one view only, with only `parts` of the item (ids
    /// from `share_parts`). `page` is the link page setting.
    #[allow(clippy::too_many_arguments)]
    pub fn create_link(&self, account: String, vault: String, id: String, parts: Vec<String>, page: String, expires_in: u64, one_view: bool) -> Res<String> {
        let (vid, iid) = (hex_id(&vault)?, hex_id(&id)?);
        let server = self.acct(&account)?.server.clone();
        self.with(&account, |s| {
            get_item(s, &vid, &iid)?;
            s.link_item(&page, &server, &vid, &iid, Some(&parts), expires_in, one_view).map_err(online_only)
        })
    }

    /// The links this account made that still open, newest first.
    pub fn links(&self, account: String) -> Res<Vec<SharedLink>> {
        self.peek(&account, |s| {
            Ok(s.links()
                .map_err(online_only)?
                .into_iter()
                .map(|l| {
                    let (title, shows, url) = l.note.map(|n| (Some(n.title), n.shows, Some(n.url))).unwrap_or_default();
                    SharedLink { id: l.id.to_string(), title, shows, url, expires: l.expires, views_left: l.views_left }
                })
                .collect())
        })
    }

    /// Stop one of this account's links from opening. Only when it returns: offline, the link still works.
    pub fn delete_link(&self, account: String, id: String) -> Res<()> {
        let id = hex_id(&id)?;
        self.peek(&account, |s| s.delete_link(&id).map_err(online_only))
    }

    /// The Inbox: the teams inviting the account, as of its last sync, then its messages, newest first.
    pub fn inbox(&self, account: String) -> Res<Vec<InboxEntry>> {
        self.with(&account, |s| {
            let messages = s.inbox_entries()?;
            let invite = |i: &core::api::TeamInvite| InboxEntry {
                id: i.team.to_string(),
                content: InboxContent::TeamInvite { name: i.name.clone() },
                from: i.owner.clone(),
                verified: false,
                from_agent_of_mine: false,
                expires: None,
            };
            Ok(s.team_invites
                .iter()
                .map(invite)
                .chain(messages.into_iter().map(|e| InboxEntry {
                    id: e.id.map(|i| i.to_string()).unwrap_or_default(),
                    content: match e.content {
                        Ok(Content::Item(i)) => InboxContent::Item { item: item_data(&i) },
                        Ok(Content::Request(text)) => InboxContent::Request { text },
                        Err(reason) => InboxContent::Unreadable { reason: capitalize(&reason) },
                    },
                    from: e.from,
                    verified: e.verified,
                    from_agent_of_mine: e.from_agent_of_mine,
                    expires: e.expires,
                }))
                .collect())
        })
    }

    /// Save a shared item from the inbox into a vault (the account's default one
    /// when None), then remove the message.
    pub fn save_from_inbox(&self, account: String, message: String, vault: Option<String>) -> Res<String> {
        let mid = hex_id(&message)?;
        let into = vault.as_deref().map(hex_id).transpose()?;
        self.with(&account, |s| Ok(s.save_message(&mid, into)?.to_string()))
    }

    pub fn dismiss_message(&self, account: String, message: String) -> Res<()> {
        let mid = hex_id(&message)?;
        self.with(&account, |s| Ok(s.delete_message(&mid)?))
    }

    // ----- Agents -----

    /// Make an agent with access to one vault. Returns its `ptk_…` key: show it
    /// once. The agent exists once it's made, so its key comes back even when
    /// sharing the vault with it or saving the change fails (the warning says so).
    pub fn create_agent(&self, account: String, name: String, vault: String, role: Role, expires: Option<u64>) -> Res<NewAgentKey> {
        self.new_agent(account, name, vault, role, false, expires)
    }

    /// An organizer agent with writer access to `vault`: it edits, moves, merges and deletes items through
    /// `plaintext mcp`, and its tools never show it contents (DESIGN "Agents").
    pub fn create_organizer(&self, account: String, name: String, vault: String, expires: Option<u64>) -> Res<NewAgentKey> {
        self.new_agent(account, name, vault, Role::Writer, true, expires)
    }

    /// Make an agent with access to each of `vaults` as its policy there says (DESIGN "Agents"), all until
    /// `expires`. Returns its `ptk_…` key, as `create_agent` does.
    pub fn create_agent_with(&self, account: String, name: String, vaults: Vec<VaultGrant>, expires: Option<u64>) -> Res<NewAgentKey> {
        let grants = vaults.into_iter().map(|g| Ok((hex_id(&g.vault_id)?, Policy::from(g.policy)))).collect::<Res<Vec<_>>>()?;
        let name = name.trim().to_lowercase();
        let mut made = None;
        let r = self.with(&account, |s| {
            let (key, warning) = s.new_agent_with(&name, &grants, false, expires, |e| PlaintextError::from(e).to_string())?;
            made = Some(NewAgentKey { key, warning });
            Ok(())
        });
        let Some(mut made) = made else { return Err(r.expect_err("no agent without an error")) };
        if let Err(e) = r {
            let w = format!("Saving it on this device failed ({e}).");
            made.warning = Some(match made.warning {
                Some(old) => format!("{old} {w}"),
                None => format!("{name} was made. {w}"),
            });
        }
        Ok(made)
    }

    /// Give one of your agents `vault`, or change what it may do there, until `expires`. Taking away its changes gives
    /// the vault a new key, as for a person.
    pub fn set_agent_access(&self, account: String, vault: String, name: String, policy: AgentPolicy, expires: Option<u64>) -> Res<()> {
        let id = hex_id(&vault)?;
        self.with(&account, |s| Ok(s.set_agent_access(&id, &name, policy.into(), expires)?))
    }

    /// The page of agent `name`'s activity in the vaults you own that comes before event `before` (its `seq`).
    pub fn agent_activity(&self, account: String, name: String, before: u64) -> Res<AgentActivityPage> {
        self.peek(&account, |s| {
            let (events, more) = s.agent_activity(&name, Some(before), 50)?;
            Ok(AgentActivityPage { events: events.into_iter().map(event).collect(), more })
        })
    }

    /// Delete agent `name`'s activity in the vaults you own (each vault's log says it was cleared).
    pub fn clear_agent_activity(&self, account: String, name: String) -> Res<()> {
        self.peek(&account, |s| Ok(s.clear_agent_activity(&name)?))
    }

    /// This account's agents, their access and last activity.
    pub fn agents(&self, account: String) -> Res<Vec<AgentInfo>> {
        self.peek(&account, |s| {
            Ok(s.agents()?
                .into_iter()
                .map(|a| AgentInfo {
                    name: a.name,
                    disabled: a.disabled,
                    access: a
                        .access
                        .into_iter()
                        .map(|x| AgentAccess { vault_id: x.vault.to_string(), vault_name: x.vault_name, role: x.role.into(), expires: x.expires, policy: x.policy.into() })
                        .collect(),
                    last_active: a.last_active,
                    organizer: a.organizer,
                    more_activity: a.more_activity,
                    activity: a.activity.into_iter().map(event).collect(),
                    children: a
                        .children
                        .into_iter()
                        .map(|c| ChildAgent {
                            name: c.name,
                            items: c.items,
                            level: AgentPolicy::from(Policy { contents: c.level, ..Policy::default() }).contents,
                            expires: c.expires,
                            last_active: c.last_active,
                            ask: c.ask,
                        })
                        .collect(),
                })
                .collect())
        })
    }

    /// Your agents' sessions waiting for you to let them into a vault that asks you first (DESIGN "Agents"), oldest
    /// first. Answer each with `answer_approval`.
    pub fn approvals(&self, account: String) -> Res<Vec<AgentApproval>> {
        self.peek(&account, |s| {
            Ok(s.approvals()?
                .into_iter()
                .map(|a| AgentApproval {
                    id: a.id.to_string(),
                    vault_name: s.vault_title(&a.vault).unwrap_or_default(),
                    vault_id: a.vault.to_string(),
                    agent: a.agent,
                    asked: a.asked,
                    session: a.session,
                })
                .collect())
        })
    }

    /// Let an agent's session into the vault it waits for (for up to 12 hours, while the session lasts), or turn
    /// it down for that session.
    pub fn answer_approval(&self, account: String, id: String, allow: bool) -> Res<()> {
        let id = hex_id(&id)?;
        self.peek(&account, |s| Ok(s.answer_approval(&id, allow)?))
    }

    /// Remove child agent `name` of one of the account's agents for good: its key stops working and its vault of
    /// copies is deleted (DESIGN "Agents").
    pub fn remove_child(&self, account: String, name: String) -> Res<()> {
        self.with(&account, |s| Ok(s.remove_child(&name)?))
    }

    // ----- Devices -----

    pub fn sessions(&self, account: String) -> Res<Vec<SessionData>> {
        self.peek(&account, |s| Ok(s.sessions()?.into_iter().map(|d| SessionData { id: d.id, device: d.device, created: d.created, current: d.current }).collect()))
    }

    pub fn end_session(&self, account: String, id: String) -> Res<()> {
        self.with(&account, |s| Ok(s.end_session(&id)?))
    }

    /// End an earlier session this device made for the account and can't log
    /// out any more (its token was replaced, or the app quit while it was open),
    /// by the id `session_id` gave. Unlike `end_session`, it keeps the trust
    /// that spares this device the security key at sign-in. An id the server
    /// no longer knows is fine; the account's current session is never ended.
    pub fn end_own_session(&self, account: String, id: String) -> Res<()> {
        self.peek(&account, |s| if id == session_id(s.token.clone()) { Ok(()) } else { Ok(s.end_own_session(&id)?) })
    }

    // ----- Security keys for signing in (DESIGN "Signing in with a security key") -----
    // The app asks the key itself over NFC or USB (CTAP), as the CLI does, so it
    // can name the server's host as the RP ID; these build what it signs. Signing
    // in with one: `pending_key_request` and `finish_login_with_key`.

    pub fn signin_keys(&self, account: String) -> Res<SigninKeysData> {
        self.peek(&account, |s| {
            let k = s.signin_keys()?;
            let keys = k.keys.into_iter().map(|k| SigninKeyData { id: k.id.0, name: k.name, rp_id: k.rp_id, added: k.added }).collect();
            Ok(SigninKeysData { keys, codes_left: k.codes_left, direct_only: k.direct_only, let_in: k.let_in })
        })
    }

    /// What making the new credential asks the key: the RP ID and the hash of a
    /// clientDataJSON as a browser on the server's address would make it.
    pub fn signin_key_request(&self, account: String) -> Res<SigninKeyRequest> {
        let a = self.acct(&account)?;
        let username = a.info.read().expect("lock").username.clone();
        let cd = core::crypto::client_data("webauthn.create", &core::crypto::random::<32>(), &core::crypto::origin(&a.server));
        let user_id = a.session.lock().unwrap_or_else(|e| e.into_inner()).account.id.to_vec();
        Ok(SigninKeyRequest { rp_id: key_rp_id(&a.server), user_id, user_name: username, client_data_hash: core::crypto::sha256(&cd).to_vec() })
    }

    /// What proving the new credential asks the key, once it's made
    /// (`registration` is its authenticatorData). Ask it right away: the server
    /// takes the proof for two minutes.
    pub fn signin_key_proof(&self, account: String, registration: Vec<u8>) -> Res<SigninKeyProof> {
        let a = self.acct(&account)?;
        let id = a.session.lock().unwrap_or_else(|e| e.into_inner()).account.id;
        let credential_id = cred_id(&registration).ok_or(PlaintextError::Invalid { message: "the security key's answer is malformed".into() })?;
        let ts = now_ms();
        let client_data = core::crypto::client_data("webauthn.get", &core::crypto::signin_key_add_challenge(&id, ts), &core::crypto::origin(&a.server));
        Ok(SigninKeyProof { registration, ts, credential_id, client_data_hash: core::crypto::sha256(&client_data).to_vec(), client_data })
    }

    /// Add the key: signed with the password, with its proof. Returns new recovery
    /// codes when it's the account's first. This device is trusted afterwards, as
    /// after signing in with the key.
    pub fn add_signin_key(&self, account: String, secret_key: String, password: String, name: String, proof: SigninKeyProof, answer: SigninKeyAnswer) -> Res<Vec<String>> {
        use core::api::{Assertion, B64, SigninKeyAction};
        let d = derive(&Zeroizing::new(password), &SecretKey::parse(&secret_key)?);
        let server = self.acct(&account)?.server.clone();
        // Nothing stored in the session changes, so nothing is saved: a failed save mustn't drop the codes.
        self.peek(&account, |s| {
            let file = self.trust_file(&server, &s.account.id);
            let trust = std::fs::read_to_string(&file).ok();
            let assertion = Assertion { id: B64(proof.credential_id), client_data: B64(proof.client_data), auth_data: B64(answer.auth_data), signature: B64(answer.signature) };
            let add = SigninKeyAction::Add { name, rp_id: key_rp_id(&server), registration: B64(proof.registration), proof: assertion, trust };
            let r = s.change_signin_keys(&d, proof.ts, &add).map_err(password_error)?;
            // Best effort, as after a sign-in: without it, the next sign-in here asks for the key.
            if let Some(t) = r.trust {
                let _ = std::fs::create_dir_all(file.parent().expect("in a folder")).and_then(|_| std::fs::write(&file, t));
            }
            Ok(r.codes)
        })
    }

    /// Stop `id` being needed to sign in (the last one: none is needed any more).
    pub fn remove_signin_key(&self, account: String, secret_key: String, password: String, id: Vec<u8>) -> Res<()> {
        self.change_signin_keys(&account, &secret_key, password, core::api::SigninKeyAction::Remove { id: core::api::B64(id) })?;
        Ok(())
    }

    /// New recovery codes, replacing the old ones (the account needs a key).
    pub fn new_recovery_codes(&self, account: String, secret_key: String, password: String) -> Res<Vec<String>> {
        self.change_signin_keys(&account, &secret_key, password, core::api::SigninKeyAction::Codes)
    }

    /// Refuse (`on`) or allow sign-ins approved on the server's page: when on, only
    /// a key asked by the device signing in (`finish_login_with_key`), or a
    /// recovery code, finishes one. Turning it on ends the sessions the key
    /// didn't let in. Only from a session the key or a recovery code let in.
    pub fn set_signin_direct_only(&self, account: String, secret_key: String, password: String, on: bool) -> Res<()> {
        self.change_signin_keys(&account, &secret_key, password, core::api::SigninKeyAction::DirectOnly { on })?;
        Ok(())
    }
}

impl PlaintextApp {
    /// A change to the sign-in keys, signed with the password. Nothing stored here
    /// changes, so nothing is saved: a failed save must never drop new recovery
    /// codes the server already made.
    fn change_signin_keys(&self, account: &str, secret_key: &str, password: String, action: core::api::SigninKeyAction) -> Res<Vec<String>> {
        let d = derive(&Zeroizing::new(password), &SecretKey::parse(secret_key)?);
        self.peek(account, |s| Ok(s.change_signin_keys(&d, now_ms(), &action).map_err(password_error)?.codes))
    }
}

/// The RP ID and origin a browser on the server's address would use (DESIGN "Signing in with a security key").
fn key_rp_id(server: &str) -> String {
    core::crypto::rp_id(&core::crypto::server_host(server))
}


/// The credential id in a new credential's authenticatorData.
fn cred_id(a: &[u8]) -> Option<Vec<u8>> {
    let n = u16::from_be_bytes([*a.get(53)?, *a.get(54)?]) as usize;
    a.get(55..55 + n).map(<[u8]>::to_vec)
}

/// `Item::trashed`, if it's in Recently Deleted (one an older app unarchived isn't).
fn trashed(i: &Item) -> u64 {
    if i.is_trashed() { i.trashed } else { 0 }
}

fn summary(r: &Row) -> ItemSummary {
    let i = &r.item;
    ItemSummary {
        account_id: r.account.clone(),
        vault_id: r.vault.to_string(),
        vault_name: r.vault_name.clone(),
        id: r.id.to_string(),
        kind: i.kind.clone(),
        icon: i.icon.clone(),
        title: i.title.clone(),
        subtitle: i.subtitle(),
        favorite: i.favorite,
        archived: i.was_archived(),
        trashed: trashed(i),
        has_username: !i.username.is_empty(),
        has_password: !i.password.is_empty(),
        has_totp: !i.totp.is_empty(),
        tags: i.tags.clone(),
        updated: i.updated,
        brand: site_icons::brand_of(i),
        icon_host: if r.trusted { site_icons::icon_host(&i.urls) } else { String::new() },
        placed: core::place::placed(i),
        sign_in: core::signin::provider(i),
    }
}

/// AutoFill, passkeys and the Safari extension. The extensions open accounts
/// with `open_local` from the folder they share with the app.
#[uniffi::export]
impl PlaintextApp {
    /// Open an account from this device's copies, without the network, and never
    /// write them: for the AutoFill and Safari extensions, which share the app's
    /// folder and may hold an older copy than the app has saved since. The
    /// extension then calls `sync` in the background, in memory, so what another
    /// extension run saved (a passkey, a sign count) shows up too, and a
    /// `SignedOut` there means it forgets the account. What an extension changes
    /// must reach the server (the app pulls it from there).
    ///
    /// That sync also sends the app's unsent changes, which the app sends again on
    /// its next sync: the server keeps one more, identical version of those items.
    pub fn open_local(&self, server: String, unlock: UnlockData) -> Res<AccountInfo> {
        let server = normalize_server(&server)?;
        let account = account_of(&unlock)?;
        let copies = self.copies(&account);
        let mut s = Session::offline(Http::new(&server), unlock.token, account, &copies.dir)?;
        s.keeps_nothing = true;
        self.start_with(s, server, false, copies.outs)
    }

    /// Every login with a password, every passkey and every one-time code saved
    /// for a site, for the system's AutoFill suggestions. Archived items are left out.
    pub fn autofill_identities(&self) -> Vec<AutofillIdentity> {
        let rows = self.rows.read().expect("lock");
        let mut out = Vec::new();
        for r in rows.iter().filter(|r| !r.item.archived) {
            let id = |host: String, user: &str, cred: &[u8], handle: &[u8], one_time_code: bool| AutofillIdentity {
                account_id: r.account.clone(),
                vault_id: r.vault.to_string(),
                item_id: r.id.to_string(),
                host,
                user: user.to_string(),
                credential_id: cred.to_vec(),
                user_handle: handle.to_vec(),
                one_time_code,
            };
            let mut hosts: Vec<String> = r.item.urls.iter().filter_map(|u| core::site::host(u)).collect();
            hosts.sort();
            hosts.dedup();
            if !r.item.password.is_empty() {
                out.extend(hosts.iter().map(|h| id(h.clone(), &r.item.username, &[], &[], false)));
            }
            if tools::totp(&r.item.totp, 0).is_some() {
                let label = if r.item.username.is_empty() { &r.item.title } else { &r.item.username };
                out.extend(hosts.iter().map(|h| id(h.clone(), label, &[], &[], true)));
            }
            out.extend(r.item.passkeys.iter().map(|p| id(p.rp_id.clone(), &p.user_name, &p.credential_id.0, &p.user_handle.0, false)));
        }
        out
    }

    /// Logins saved for `page` (a URL, or a bare domain as AutoFill names it),
    /// favorites first.
    pub fn logins_for(&self, page: String) -> Vec<ItemSummary> {
        let page = if page.contains("://") { page } else { format!("https://{page}") };
        let rows = self.rows.read().expect("lock");
        let mut out: Vec<ItemSummary> = rows.iter().filter(|r| !r.item.archived && r.item.matches_page(&page)).map(summary).collect();
        out.sort_by_key(|i| (!i.favorite, i.title.to_lowercase()));
        out
    }

    /// The username, password and current one-time code to fill into `page`,
    /// only when the item is saved for that site (the browser extension's rule).
    pub fn fill_login(&self, account: String, vault: String, id: String, page: String) -> Res<LoginFill> {
        let rows = self.rows.read().expect("lock");
        let r = rows.iter().find(|r| r.account == account && r.vault.to_string() == vault && r.id.to_string() == id && !r.item.archived).ok_or_else(|| not_found("that item"))?;
        if !r.item.matches_page(&page) {
            return Err(PlaintextError::Invalid { message: format!("{} isn't saved for this site", r.item.title) });
        }
        Ok(LoginFill { username: r.item.username.clone(), password: r.item.password.clone(), code: tools::totp(&r.item.totp, now()).map(|(c, _)| c) })
    }

    /// What a paired browser should offer for a login submitted (or a generated password filled) on `page`:
    /// none when it's saved already or there's nothing it could be; otherwise the account that has this login,
    /// or the first one, as the extension picks on its own.
    pub fn save_offer(&self, page: String, username: String, password: String) -> Option<SaveOffer> {
        let mut pick: Option<SaveOffer> = None;
        // Let go of before waiting on a session, whose call may need it to finish.
        let accounts = self.accounts.read().expect("lock").clone();
        for a in accounts {
            let s = a.lock();
            match s.save_offer(&page, &username, &password) {
                "known" => return None,
                "none" => continue,
                offer => {
                    if pick.is_none() || offer == "update" {
                        let shown = s.save_target(&page, &username).unwrap_or_else(|| username.clone());
                        pick = Some(SaveOffer { account: a.id.clone(), offer: offer.into(), username: shown, vault: s.save_vault(&page, &username).unwrap_or_default() });
                    }
                }
            }
        }
        pick
    }

    /// Save a login a paired browser or the system's AutoFill offered (`save_offer`): a new password for the login it
    /// updates, or a new login in the account's default vault. Offline, it's kept on this device and sent at the next
    /// sync; in an extension (`open_local`) it fails instead.
    ///
    /// There a save whose answer got lost (it reached the server, then the connection dropped) is taken back here and
    /// reported as failed: the vault it goes to is pulled first, so trying again finds it saved instead of adding a
    /// second login.
    pub fn save_login(&self, account: String, page: String, username: String, password: String) -> Res<()> {
        let password = Zeroizing::new(password);
        if !self.acct(&account)?.saves {
            let known = self.with(&account, |s| {
                let (vid, ..) = s.login_to_save(&page, &username, &password)?;
                s.pull(&vid)?;
                Ok(s.save_offer(&page, &username, &password) == "known")
            })?;
            if known {
                return Ok(());
            }
        }
        let found = self.acct(&account)?.lock().login_to_save(&page, &username, &password);
        let (vid, iid, item, _) = found?;
        self.local_first(&account, &vid, |s| Ok(s.put_item(&vid, iid, item)?))
    }

    /// Passkeys for the relying party `rp_id`.
    pub fn passkeys_for(&self, rp_id: String) -> Vec<PasskeyInfo> {
        self.passkeys_where(|p| p.rp_id == rp_id)
    }

    /// The passkeys the page at `page` could ask for: those of its site, whichever relying party it names. For a paired
    /// browser's list of logins, so it can offer them there.
    pub fn passkeys_on(&self, page: String) -> Vec<PasskeyInfo> {
        self.passkeys_where(|p| core::passkey::relying_party(&p.rp_id, &page).is_some())
    }

    /// Sign in to `rp_id` with a passkey: the request's clientDataJSON hashes to
    /// `client_data_hash`. Plaintext's own passkeys keep no sign count and sign
    /// from the copies lists use, so a sync in progress doesn't hold them up.
    /// One that keeps a count (some imported ones) counts on from the server's,
    /// pulled just now (an extension's copies may be behind what an earlier run
    /// pushed; an unsent edit there takes the higher count), and is saved with it; the sign-in fails if either
    /// can't reach the server, since the site may refuse a repeated count. In a
    /// vault we may only view, the count can't be saved, so it signs anyway.
    /// `prf_salts`: what the site wants PRF outputs for (`webauthn_prf_salts`), none to two.
    #[allow(clippy::too_many_arguments)]
    pub fn passkey_assert(&self, account: String, vault: String, item: String, rp_id: String, credential_id: Vec<u8>, client_data_hash: Vec<u8>, prf_salts: Vec<Vec<u8>>) -> Res<PasskeyAssertion> {
        let (vid, iid) = (hex_id(&vault)?, hex_id(&item)?);
        let find = |it: &Item| it.passkeys.iter().position(|p| p.credential_id.0 == credential_id && p.rp_id == rp_id).ok_or_else(|| not_found("that passkey"));
        let sign = |it: &mut Item| {
            let i = find(it)?;
            let (ad, sig) = core::passkey::assert(&mut it.passkeys[i], &client_data_hash).map_err(|_| PlaintextError::Invalid { message: "this passkey can't be read".into() })?;
            Ok::<_, PlaintextError>(PasskeyAssertion { authenticator_data: ad, signature: sig, user_handle: it.passkeys[i].user_handle.0.clone(), prf: prf(&it.passkeys[i], &prf_salts) })
        };
        let mut it = {
            let rows = self.rows.read().expect("lock");
            rows.iter().find(|r| r.account == account && r.vault == vid && r.id == iid).map(|r| r.item.clone()).ok_or_else(|| not_found("that item"))?
        };
        if it.passkeys[find(&it)?].counter == 0 {
            return sign(&mut it);
        }
        self.with(&account, |s| {
            s.pull(&vid)?;
            let mut it = get_item(s, &vid, &iid)?;
            let out = sign(&mut it)?;
            if writable(s, &vid).is_ok() {
                s.put_item(&vid, iid, it)?;
            }
            Ok(out)
        })
    }

    /// Where a new passkey for `rp_id` can go, to list in the prompt that asks to save it (DESIGN "Where it's saved"):
    /// this site's logins in every vault of every unlocked account the person may write to, or with a `query` every login
    /// that matches it, and a new login in each account's default vault. With no `query` one is `picked` (the first): start with it, and
    /// name its `others` before saving. Read from the copies lists use, so a sync in progress doesn't hold it up.
    pub fn passkey_places(&self, rp_id: String, rp_name: String, user_name: String, user_handle: Vec<u8>, query: String) -> Vec<PasskeyPlace> {
        let new = NewPasskey { rp_id: &rp_id, rp_name: &rp_name, user_handle: &user_handle, user_name: &user_name };
        let mut out = Vec::new();
        // Locks in the file's order (`persist`): accounts, then rows, then vaults.
        let accounts = self.accounts.read().expect("lock");
        let rows = self.rows.read().expect("lock");
        let vaults = self.vaults.read().expect("lock");
        for a in accounts.iter() {
            let me = a.info.read().expect("lock").username.clone();
            for v in vaults.iter().filter(|v| v.account_id == a.id && matches!(v.role, Some(Role::Writer | Role::Owner))) {
                let Ok(id) = v.id.parse::<Hex>() else { continue };
                let others = v.members.iter().filter(|m| **m != me).map(|m| core::api::safe_text(m, 100, false)).collect();
                let items = rows.iter().filter(|r| r.account == a.id && r.vault == id).map(|r| (&r.id, &r.item));
                out.extend(plaintext_client::passkey_places(&id, &v.name, others, v.is_default, items, &new, &query).into_iter().map(|p| plaintext_client::PasskeyPlace { account: a.id.clone(), ..p }));
            }
        }
        plaintext_client::order_passkey_places(out).into_iter().map(PasskeyPlace::from).collect()
    }

    /// Make a passkey for `rp_id` and save it in `place`, one of `passkey_places` as it was listed: next to what the
    /// login has, or in a new login. Refused when the login is gone, archived or read-only by now, or its vault has
    /// members `place.others` didn't name. It must reach the server, or nothing is saved. `prf_salts` as in
    /// `passkey_assert`.
    pub fn passkey_register(&self, place: PasskeyPlace, rp_id: String, rp_name: String, user_name: String, user_handle: Vec<u8>, prf_salts: Vec<Vec<u8>>) -> Res<PasskeyRegistration> {
        let vid = hex_id(&place.vault)?;
        let iid = if place.item.is_empty() { None } else { Some(hex_id(&place.item)?) };
        let mut p = core::passkey::new(&rp_id, &user_handle, &user_name, now_ms());
        if !rp_name.is_empty() {
            p.extra.insert("rp_name".into(), rp_name.clone().into());
        }
        let attestation_object = core::passkey::attestation(&p).map_err(|_| PlaintextError::Invalid { message: "Plaintext couldn't make a passkey".into() })?;
        let mut sent = false;
        let r = self.with(&place.account, |s| {
            let new = NewPasskey { rp_id: &rp_id, rp_name: &rp_name, user_handle: &user_handle, user_name: &user_name };
            // Edited from the server's latest copy, as `passkey_assert` does.
            match iid.zip(s.passkey_target(&new, &vid, iid.as_ref(), &place.others, place.picked)?) {
                Some((iid, old)) => {
                    // ponytail: the older passkey stays until it's deleted in the app;
                    // dropping it needs the site's excludedCredentials (iOS 18, macOS 15).
                    // Added without a new version, like a sign count: the app's sync then
                    // merges it into an edit it hasn't sent, with no conflict copy.
                    let mut it = old;
                    it.passkeys.push(p.clone());
                    #[cfg(test)]
                    {
                        if let Some(f) = tests::BEFORE_PUT.take() {
                            f(s);
                        }
                    }
                    let before = s.vaults.get(&vid).and_then(|v| core::Vault::restore(&s.account, vid, &v.snapshot(&s.account)).ok());
                    let (r, steps) = s.put_item_kept(&vid, iid, it);
                    r.map_err(|e| {
                        // Not sent: the item goes back as it was, so trying
                        // again doesn't add a second passkey the site never got, and what the
                        // put's pull verified stays (the rollback guard included). A push that
                        // arrived unanswered comes back with the next pull: that passkey in the
                        // item, and any conflict copy it carried. Not after a refusal, or in an
                        // extension (`keeps_nothing`), where the client already undid it.
                        if let (Some(mut b), Some(v)) = (before, s.vaults.get_mut(&vid))
                            && v.changed().any(|(i, x)| *i == iid && x.passkeys.iter().any(|q| q.credential_id == p.credential_id))
                            && !v.take_back(iid, &b)
                        {
                            // The put's pull merged a copy the server got just now (edited, or with
                            // another passkey), which only the server's blob can restore: do what the
                            // push did again, without the network, to the vault as it was before the
                            // put (its pulls merged, a push of the deletes queued here that landed), so
                            // the put goes and no stale edit or conflict copy stays queued. The conflict
                            // copies keep their ids: a push that carried them may have landed unanswered.
                            let redone = !steps.is_empty()
                                && steps.iter().all(|step| match step {
                                    Step::Pulled(r) => b.apply(r, &mut s.keyring, now()).is_ok(),
                                    // Not verified, as a pull is: only a push of what's queued here, made at this head.
                                    Step::Pushed(put) => {
                                        let ok = put.upserts.is_empty() && put.deletes.len() == b.deleted() && put.expected_counter == b.counter;
                                        if ok {
                                            b.pushed(put);
                                        }
                                        ok
                                    }
                                });
                            if redone && b.same_head(v) {
                                b.adopt_ids(v);
                                *v = b;
                            } else if let Some(mut x) = v.get(&iid).cloned() {
                                // ponytail: after a push part with items landed (a split push), the put's
                                // pull failed after its merge, or a 409's pull brought a newer roster (the
                                // replay of the put's pull then meets the keyring past it and reads as a
                                // rollback; a keyring copy from before would fix it), only this passkey goes,
                                // and the rest of the put still goes out with the next sync: a stale edit over
                                // theirs (kept as a conflict copy), or an identical version. A delete there is
                                // taken back.
                                x.passkeys.retain(|q| q.credential_id != p.credential_id);
                                v.put(iid, x);
                            }
                        }
                        e.into()
                    })
                }
                None => {
                    let it = Item { kind: "login".into(), title: new.title().into(), username: user_name.clone(), urls: vec![format!("https://{rp_id}")], passkeys: vec![p.clone()], created: now_ms(), updated: now_ms(), ..Item::default() };
                    put_new(s, &vid, core::new_item_id(), it)
                }
            }
            .inspect(|_| sent = true)
        });
        // The server has it, so the site hears of it even if this device couldn't keep its copy (a full disk): asked again,
        // it would get a second one. The next sync brings it.
        r.or_else(|e| if sent && !matches!(e, PlaintextError::Locked) { Ok(()) } else { Err(e) })?;
        let prf = prf(&p, &prf_salts);
        Ok(PasskeyRegistration { credential_id: p.credential_id.0, attestation_object, prf })
    }
}

impl PlaintextApp {
    /// Move items (`(account, vault, item)`, from any vaults and accounts) to one
    /// vault, also one of another account (attachments are re-encrypted for it):
    /// `move_item` for many, each step done for all of them at once (DESIGN
    /// "Moving and deleting many items"). Returns each one's new id, or why it
    /// stayed, in the order given. `progress` hears each step as it starts.
    pub fn move_items(&self, items: Vec<(String, String, String)>, to_account: &str, to_vault: &str, progress: &dyn Fn(MoveStep)) -> Vec<Res<String>> {
        let mut out: Vec<Option<Res<String>>> = vec![None; items.len()];
        let to = match hex_id(to_vault) {
            Ok(to) => to,
            Err(e) => return items.iter().map(|_| Err(e.clone())).collect(),
        };
        let groups = grouped(&items, &mut out);
        progress(MoveStep::Checking);
        let mut moving = Vec::new();
        for (account, vaults) in &groups {
            let list = flat(vaults);
            let r = self.with(account, |s| {
                let checked = s.moving(&list.iter().map(|(_, v, i)| (*v, *i)).collect::<Vec<_>>());
                Ok(list
                    .iter()
                    .zip(checked)
                    .map(|((at, vid, iid), m)| {
                        let m = m.map_err(PlaintextError::from).map(|(item, hash)| {
                            let nid = core::new_item_id();
                            let text = format!("{vid} {iid} {to_account} {to} {nid} {hash}");
                            let record = core::crypto::seal(&s.account.account_key, &move_ad(&s.account), text.as_bytes());
                            // Named after the target account too, so `finish_moves` skips other accounts' records unopened.
                            let mark = self.dir_for(&s.account).join("moves").join(format!("{to_account}-{iid}"));
                            Moving { at: *at, account: account.clone(), vid: *vid, iid: *iid, nid, item, hash, mark, record, failed: None }
                        });
                        (*at, m)
                    })
                    .collect::<Vec<_>>())
            });
            match r {
                Ok(ok) => {
                    for (at, m) in ok {
                        match m {
                            Ok(m) => moving.push(m),
                            Err(e) => out[at] = Some(Err(e)),
                        }
                    }
                }
                Err(e) => vaults.values().flatten().for_each(|(at, _)| out[*at] = Some(Err(e.clone()))),
            }
        }
        if let Err(e) = self.peek(to_account, |s| writable(s, &to)) {
            moving.iter().for_each(|m| out[m.at] = Some(Err(e.clone())));
            moving.clear();
        }
        // One file at a time, so a big batch never holds every attachment at once.
        let (total, mut done) = (moving.iter().map(|m| m.item.files.len()).sum::<usize>(), 0);
        for m in &mut moving {
            for f in std::mem::take(&mut m.item.files) {
                progress(MoveStep::Files { done: done as u64, total: total as u64 });
                done += 1;
                let r = self.peek(&m.account, |s| Ok(Zeroizing::new(s.download_file(&m.vid, &f)?))).and_then(|data| self.peek(to_account, |s| Ok(s.upload_file(&to, &f.name, &data)?)));
                match r {
                    Ok(f) => m.item.files.push(f),
                    Err(e) => {
                        m.failed = Some(e);
                        break;
                    }
                }
            }
        }
        for m in moving.iter().filter(|m| m.failed.is_some()) {
            out[m.at] = m.failed.clone().map(Err);
        }
        moving.retain(|m| m.failed.is_none());
        if moving.is_empty() {
            return out.into_iter().map(|r| r.unwrap_or(Err(not_found("that item")))).collect();
        }
        progress(MoveStep::Copying);
        plaintext_client::organize::carry_related(&mut moving.iter_mut().map(|m| (m.vid, m.iid, m.nid, &mut m.item)).collect::<Vec<_>>());
        let (mut landed, mut wrote) = (BTreeSet::new(), BTreeSet::new());
        let copies = moving.iter_mut().map(|m| (m.nid, std::mem::take(&mut m.item))).collect();
        let put = self.with(to_account, |s| {
            let (r, l) = s.put_new_many(&to, copies);
            landed.extend(l);
            // The new copies are on the server. Best effort: without its record, a lock
            // from here on leaves both copies of an item, as before. Held so a sign-out meanwhile removes them whole.
            let _kept = self.lockout();
            for m in moving.iter().filter(|m| landed.contains(&m.nid)) {
                // Not `create_dir_all`: an account folder `sign_out` removed stays gone.
                let _ = std::fs::create_dir(m.mark.parent().expect("in a folder"));
                if std::fs::write(&m.mark, &m.record).is_ok() {
                    wrote.insert(m.nid);
                }
            }
            Ok(r?)
        });
        // A copy that didn't land: its original stays where it is, and so does a copy
        // that did. Their originals are deleted below, even after a push that stopped partway.
        for m in moving.iter().filter(|m| !landed.contains(&m.nid)) {
            out[m.at] = Some(Err(put.clone().err().unwrap_or(PlaintextError::Server { code: 507, message: "not sent".into() })));
        }
        moving.retain(|m| landed.contains(&m.nid));
        #[cfg(test)]
        {
            if !moving.is_empty()
                && let Some(f) = tests::MID_MOVE.take()
            {
                f(self);
            }
        }
        progress(MoveStep::Removing);
        let mut by_account: BTreeMap<&str, BTreeMap<Hex, Vec<&Moving>>> = BTreeMap::new();
        for m in &moving {
            by_account.entry(&m.account).or_default().entry(m.vid).or_default().push(m);
        }
        for (account, vaults) in by_account {
            let r = self.with(account, |s| {
                let mut res = Vec::new();
                for (vid, ms) in &vaults {
                    // Offline, the deletes don't wait on this device, where they could go out
                    // later on a stale view: the records finish them (`finish_moves`).
                    let originals: Vec<(Hex, String)> = ms.iter().map(|m| (m.iid, m.hash.clone())).collect();
                    // Edited elsewhere since it was copied, an original stays, and so does its copy:
                    // moved as far as it goes, whatever the others' push did.
                    res.extend(ms.iter().zip(remove_moved(s, vid, &originals)).map(|(m, r)| (m.at, r.map_err(PlaintextError::from))));
                }
                Ok(res)
            });
            match r {
                Ok(res) => res.into_iter().for_each(|(at, r)| out[at] = Some(r.map(|()| String::new()))),
                Err(e) => vaults.values().flatten().for_each(|m| out[m.at] = Some(Err(e.clone()))),
            }
        }
        for m in &moving {
            let r = out[m.at].take().unwrap_or(Ok(String::new()));
            // Locked, offline or signed out: the record stays for `finish_moves`. Otherwise the
            // delete is done, or it failed with the account open and reachable, where both
            // copies stay as they are.
            if wrote.contains(&m.nid) && !r.as_ref().is_err_and(transient) {
                let _ = std::fs::remove_file(&m.mark);
            }
            out[m.at] = Some(r.map(|_| m.nid.to_string()));
        }
        out.into_iter().map(|r| r.unwrap_or(Err(not_found("that item")))).collect()
    }

    /// `trash_item` (`trashed`) or `restore_item` for many items (`(account,
    /// vault, item)`), from any vaults and accounts: one pull and one push per
    /// vault, and one persist per account. Returns each one's result, in the order given.
    pub fn trash_items(&self, items: Vec<(String, String, String)>, trashed: bool) -> Vec<Res<()>> {
        let mut out: Vec<Option<Res<()>>> = vec![None; items.len()];
        for (account, vaults) in grouped(&items, &mut out) {
            let list = flat(&vaults);
            match self.with(&account, |s| Ok(s.trash_items(&list.iter().map(|(_, v, i)| (*v, *i)).collect::<Vec<_>>(), trashed))) {
                Ok(res) => list.iter().zip(res).for_each(|((at, ..), r)| out[*at] = Some(kept_here(r.map_err(PlaintextError::from)))),
                Err(e) => list.iter().for_each(|(at, ..)| out[*at] = Some(kept_here(Err(e.clone())))),
            }
        }
        out.into_iter().map(|r| r.unwrap_or(Err(not_found("that item")))).collect()
    }

    /// `lock(true)` for an app about to exit (the Linux app's window closing): locked on return, with the logouts
    /// on a thread to wait for, since one left running would be cut short with the process.
    pub fn lock_for_exit(&self) -> std::thread::JoinHandle<()> {
        let gone = std::mem::take(&mut *self.accounts.write().expect("lock"));
        self.locks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.site_icons.load(std::sync::atomic::Ordering::SeqCst) {
            site_icons::save_icons(&gone);
        }
        self.rows.write().expect("lock").clear();
        self.vaults.write().expect("lock").clear();
        std::thread::spawn(move || {
            for a in gone {
                let _ = a.session.lock().unwrap_or_else(|e| e.into_inner()).logout();
            }
        })
    }

    fn logged_in(&self, mut s: S, server: String, outs: u64) -> Res<LoginResult> {
        let copies = self.copies(&s.account);
        let loaded = s.load_local(&copies.dir);
        // Signed in either way: what this sync couldn't do (a full account, a
        // server error) shows on the next one instead of locking the device out.
        let _ = s.sync_opened();
        local_warning(&mut s, loaded);
        let unlock = unlock_of(&s);
        let account = self.start(s, server, outs)?;
        Ok(LoginResult { account, unlock })
    }

    /// `finish_login` and `finish_login_with_key`: a trusted sign-in saves its trust.
    fn finish(&self, assertion: Option<core::api::Assertion>, code: Option<String>) -> Res<LoginResult> {
        let (started, taken) = {
            let mut pending = self.pending.lock().expect("lock");
            (self.pending_gen.load(std::sync::atomic::Ordering::SeqCst), pending.take())
        };
        let (server, mut p, outs) = taken.ok_or(PlaintextError::Invalid { message: "this sign-in took too long. Start over".into() })?;
        let r = match p.finish(assertion, code.as_deref()) {
            // The server finished but the account didn't load (the network): once more, without spending anything again.
            Err(ClientError::Network(_)) if p.signed_in() => p.finish(None, None),
            r => r,
        };
        match r {
            Ok((s, trust)) => {
                // Best effort: without it, the next sign-in here asks for the key again. A page approval earns none.
                let f = self.trust_file(&server, &s.account.id);
                if !trust.is_empty() {
                    // Not for an account signed out of meanwhile: under the lock signing out counts itself in, before
                    // it removes this file.
                    let l = self.lockout();
                    if l.outs(&hex::encode(s.account.id)) != outs {
                        drop(l);
                        return self.logged_in(s, server, outs);
                    }
                    let _ = std::fs::create_dir_all(f.parent().expect("in a folder")).and_then(|_| std::fs::write(&f, trust));
                }
                self.logged_in(s, server, outs)
            }
            Err(e) => {
                let err = match &e {
                    ClientError::Server(409, _) => {
                        PlaintextError::Invalid { message: "your security key hasn't approved this sign-in yet. Open the approval page, touch your key there, then continue".into() }
                    }
                    ClientError::Server(401, m) if m.contains("recovery code") => PlaintextError::Invalid { message: "that recovery code is wrong or already used".into() },
                    ClientError::Server(401, m) if m.contains("too long") => return Err(PlaintextError::Invalid { message: "this sign-in took too long. Start over".into() }),
                    // The key's answer refused: in the server's words, not "signed out".
                    ClientError::Server(401, m) if !p.signed_in() => PlaintextError::Invalid { message: server_message(m) },
                    _ => e.into(),
                };
                // Waiting again, unless it was cancelled or a newer sign-in started meanwhile.
                let mut pending = self.pending.lock().expect("lock");
                if self.pending_gen.load(std::sync::atomic::Ordering::SeqCst) == started {
                    *pending = Some((server, p, outs));
                }
                Err(err)
            }
        }
    }

    /// The token that spares this device an account's security key at sign-in
    /// (DESIGN "Signing in with a security key"), in the app's private folder.
    /// Named by server and account, so a look-alike address never gets the real server's.
    fn trust_file(&self, server: &str, id: &[u8]) -> PathBuf {
        let host = core::crypto::server_host(server);
        self.dir.join("trust").join(hex::encode(&core::crypto::sha256(&[host.as_bytes(), b"\0", id].concat())[..16]))
    }

    /// Seals every open account's session under `pin`, and `pin` under each one's key.
    fn seal_for_pin(&self, pin: &str) -> HashMap<String, String> {
        let run = self.pin.lock().unwrap_or_else(|e| e.into_inner()).run;
        let accounts = self.accounts.read().expect("lock").clone();
        let mut kept = HashMap::new();
        let sessions: Vec<UnlockData> = accounts
            .iter()
            .map(|a| {
                let s = a.session.lock().unwrap_or_else(|e| e.into_inner());
                kept.insert(a.id.clone(), hex::encode(core::pin::keep(&s.account.id, &s.account.account_key, pin)));
                unlock_of(&s)
            })
            .collect();
        if !sessions.is_empty() {
            let sealed = core::pin::seal(pin, &Zeroizing::new(serde_json::to_vec(&sessions).expect("plain data")));
            let mut p = self.pin.lock().unwrap_or_else(|e| e.into_inner());
            if p.run == run {
                (p.sealed, p.tries) = (Some(sealed), 0);
            }
        }
        kept
    }

    fn acct(&self, id: &str) -> Res<Arc<Acct>> {
        self.accounts.read().expect("lock").iter().find(|a| a.id == id).cloned().ok_or(PlaintextError::Locked)
    }

    fn dir_for(&self, a: &Account) -> PathBuf {
        self.dir.join("vaults").join(hex::encode(&a.id[..8]))
    }

    /// Finish the moves a lock cut short (`move_items`) that involve account `id`:
    /// its own records, and other accounts' records of moves into it. A record's
    /// original is deleted only once a pull just now shows it as it was and the
    /// new copy still there, and only by a push that lands now (`delete_originals`).
    /// Otherwise both copies stay, as before. A record stays while that can't be
    /// done (offline, a server error, the other account locked) and is tried again
    /// at the next unlock or sync. Each vault involved is pulled once, and its
    /// originals deleted in one push, however many records there are.
    fn finish_moves(&self, id: &str) {
        let all = self.accounts.read().expect("lock").clone();
        // Only the app finishes moves: an extension's session (`open_local`) can't
        // keep a delete it failed to push, and never writes the app's folder.
        for a in all.iter().filter(|a| a.saves) {
            // Most accounts have no records: no waiting on their session for nothing.
            let Ok(entries) = std::fs::read_dir(self.dir.join("vaults").join(&a.id[..16]).join("moves")) else { continue };
            // `<target account>-<item>`: only records that involve `id` are opened.
            let paths: Vec<PathBuf> = entries.flatten().filter(|f| a.id == id || f.file_name().to_string_lossy().starts_with(&format!("{id}-"))).map(|f| f.path()).collect();
            if !paths.is_empty() {
                for done in self.finish_records(a, &paths) {
                    let _ = std::fs::remove_file(done);
                }
            }
        }
    }

    /// The records of `finish_moves` (`paths`, all of account `a`) that are done with.
    fn finish_records<'p>(&self, a: &Arc<Acct>, paths: &'p [PathBuf]) -> Vec<&'p PathBuf> {
        fn session(x: &Acct) -> std::sync::MutexGuard<'_, S> {
            x.session.lock().unwrap_or_else(|e| e.into_inner())
        }
        struct Record<'p> {
            path: &'p PathBuf,
            vid: Hex,
            iid: Hex,
            to: Hex,
            nid: Hex,
            hash: String,
        }
        let mut done = Vec::new();
        // By target account, then target vault.
        let mut records: BTreeMap<String, BTreeMap<Hex, Vec<Record>>> = BTreeMap::new();
        {
            let s = session(a);
            for path in paths {
                let text = std::fs::read(path).ok().and_then(|b| core::crypto::open(&s.account.account_key, &move_ad(&s.account), &b).ok());
                let fields = text.as_deref().and_then(|t| std::str::from_utf8(t).ok()).map(|t| t.split(' ').map(String::from).collect::<Vec<_>>());
                // A record that doesn't open is no use, and goes.
                let parsed = fields.as_deref().and_then(|f| match f {
                    [vid, iid, acct, to, nid, hash] => Some((acct.clone(), Record { path, vid: vid.parse().ok()?, iid: iid.parse().ok()?, to: to.parse().ok()?, nid: nid.parse().ok()?, hash: hash.clone() })),
                    _ => None,
                });
                match parsed {
                    Some((acct, r)) => records.entry(acct).or_default().entry(r.to).or_default().push(r),
                    None => done.push(path),
                }
            }
        }
        // A pull that didn't reach the server (or a signed-out session) keeps the
        // record; one the server refused drops it (both copies stay), so no record
        // is tried forever.
        let pulled = |s: &mut S, v: &Hex| match s.pull(v) {
            Ok(()) => Some(true),
            Err(ClientError::Network(_) | ClientError::Server(401 | 500.., _)) => None,
            Err(_) => Some(false),
        };
        // The originals whose new copies are still there, by vault.
        let mut originals: BTreeMap<Hex, Vec<Record>> = BTreeMap::new();
        for (acct, by_vault) in records {
            let Some(target) = self.accounts.read().expect("lock").iter().find(|x| x.id == acct).cloned() else {
                // Kept while the target account is locked. Signed out of (`sign_out` removed
                // its folder), it never comes back: both copies stay.
                if acct.get(..16).is_some_and(|d| !self.dir.join("vaults").join(d).exists()) {
                    done.extend(by_vault.into_values().flatten().map(|r| r.path));
                }
                continue;
            };
            // The new copies, in their own account's session (never two sessions at once).
            let mut t = session(&target);
            for (to, rs) in by_vault {
                match pulled(&mut t, &to) {
                    None => {}
                    Some(ok) => {
                        let (there, gone): (Vec<_>, Vec<_>) = rs.into_iter().partition(|r| ok && t.vaults.get(&to).is_some_and(|v| v.get(&r.nid).is_some()));
                        done.extend(gone.into_iter().map(|r| r.path));
                        for r in there {
                            originals.entry(r.vid).or_default().push(r);
                        }
                    }
                }
            }
            if self.persist(&target, &t).is_err() {
                return vec![];
            }
        }
        if originals.is_empty() {
            return done;
        }
        let mut s = session(a);
        for (vid, rs) in originals {
            let items: Vec<(Hex, String)> = rs.iter().map(|r| (r.iid, r.hash.clone())).collect();
            // Taken back: tried again, checks and all, while the server can't be
            // reached; one that refused them leaves both copies.
            match delete_originals(&mut s, &vid, &items).0 {
                Err(ClientError::Network(_) | ClientError::Server(401 | 500.., _)) => {}
                _ => done.extend(rs.into_iter().map(|r| r.path)),
            }
        }
        if self.persist(a, &s).is_err() {
            return vec![];
        }
        done
    }

    fn drop_account(&self, id: &str) {
        let mut accounts = self.accounts.write().expect("lock");
        accounts.retain(|a| a.id != id);
        self.locks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.rows.write().expect("lock").retain(|r| r.account != id);
        self.vaults.write().expect("lock").retain(|v| v.account_id != id);
    }

    /// This device's copies of `account` (`dir`), for an unlock to read, held until it's open (`start_with`) or failed:
    /// a Save a lock came in on waits meanwhile (`keep_locked`), so it isn't written where this unlock already read.
    fn copies(&self, account: &Account) -> Opening<'_> {
        let id = hex::encode(account.id);
        let mut l = self.lockout();
        *l.opening.entry(id.clone()).or_default() += 1;
        Opening { app: self, outs: l.outs(&id), id, dir: self.dir_for(account) }
    }

    fn lockout(&self) -> std::sync::MutexGuard<'_, LockedOut> {
        self.locked.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Account `id` is signed out of or deleted: closed here, its copies gone. Returns it if it was open. A Save asked for
    /// before this isn't kept (`keep_locked`), nor can one being written bring the copies back, and an unlock or sign-in
    /// still running opens nothing (`start_with`).
    fn signed_out(&self, id: &str) -> Option<Arc<Acct>> {
        let mut l = self.lockout();
        *l.signed_out.entry(id.into()).or_default() += 1;
        let open = self.acct(id).ok();
        if open.is_some() {
            self.drop_account(id);
        }
        // `dir_for`, for a locked one too.
        if id.len() == 32 && hex::decode(id).is_ok() {
            let _ = std::fs::remove_dir_all(self.dir.join("vaults").join(&id[..16]));
        }
        open
    }

    /// How often account `id` has been signed out of, for an unlock or sign-in to read before it asks the server.
    fn outs(&self, id: &str) -> u64 {
        self.lockout().outs(id)
    }

    /// A Save of item `iid` asked for now: its number (`keep_locked`).
    fn asked(&self, iid: Hex) -> u64 {
        let mut l = self.lockout();
        l.saves += 1;
        let n = l.saves;
        l.last_save.insert(iid, n);
        n
    }

    /// Save `asked` of `iid` is over: if it's the last one asked for, nothing older waits for it (`keep_locked`).
    fn save_done(&self, iid: Hex, asked: (u64, u64)) {
        let mut l = self.lockout();
        if l.last_save.get(&iid) == Some(&asked.1) {
            l.last_save.remove(&iid);
        }
    }

    /// A Save a lock came in on while it waited for the session (`Acct::lock`, behind a sync's request) is kept all
    /// the same, as it would have been a moment earlier: a Save made before a lock is never lost. The locked session is
    /// never written (it may be older than what's here now); the edit is made again (`edit`; one already sent is put as
    /// it went, `save_item`) on what's here now: on the
    /// account if it's open again, otherwise on this device's copies (`edit`'s flag), opened with the locked session's
    /// keys (`keys`), to go out after the next unlock. While an unlock is reading those copies it waits until that's
    /// open or failed. Not after a sign-out of the account (`signed_out`), and not over a newer Save of the item made
    /// on this device (then it's done).
    fn keep_locked(&self, a: &Acct, iid: Hex, asked: (u64, u64), keys: (String, Account), mut edit: impl FnMut(&mut S, bool) -> Res<()>) -> Res<()> {
        let gone = |l: &LockedOut| {
            if l.outs(&a.id) != asked.0 {
                Some(Err(PlaintextError::Locked))
            } else if l.last_save.get(&iid) != Some(&asked.1) {
                Some(Ok(()))
            } else {
                None
            }
        };
        loop {
            let l = self.lockout();
            if let Some(r) = gone(&l) {
                return r;
            }
            if l.opening.contains_key(&a.id) {
                drop(l);
                std::thread::sleep(std::time::Duration::from_millis(20));
                continue;
            }
            if self.acct(&a.id).is_ok() {
                drop(l);
                let r = self.with(&a.id, |s| {
                    // Asked again with the session: a newer Save may have had it first.
                    let g = gone(&self.lockout());
                    g.unwrap_or_else(|| edit(s, false))
                });
                match r {
                    // Locked again meanwhile.
                    Err(PlaintextError::Locked) => continue,
                    r => return r,
                }
            }
            // Held while it's written: an unlock waits to read it (`copies`), a sign-out to remove it.
            let dir = self.dir_for(&keys.1);
            let mut s = Session::offline(Http::new(&a.server), keys.0, keys.1, &dir)?;
            edit(&mut s, true)?;
            s.save_local(&dir)?;
            return Ok(());
        }
    }

    /// `resume`, for an unlock that began when the account's `outs` was `outs`.
    fn resume_since(&self, server: String, unlock: UnlockData, outs: u64) -> Res<AccountInfo> {
        let server = normalize_server(&server)?;
        let account = account_of(&unlock)?;
        let copies = self.copies(&account);
        let (s, online) = match Session::resume(Http::new(&server), unlock.token.clone(), account) {
            Ok(mut s) => {
                let loaded = s.load_local(&copies.dir);
                let synced = s.sync_opened();
                local_warning(&mut s, loaded);
                match synced {
                    // Out of storage (507) isn't down: it opens with a warning, below.
                    Ok(()) => (s, true),
                    Err(ClientError::Network(_) | ClientError::Server(500..=506 | 508.., _)) => (s, false),
                    // Signed out: stays locked until the password signs in again.
                    Err(ClientError::Server(401, _)) => return Err(PlaintextError::SignedOut),
                    // Anything else (a rollback, a changed key) opens with a warning.
                    Err(e) => {
                        self.start(s, server, outs)?;
                        return Err(e.into());
                    }
                }
            }
            // Down (also behind a proxy answering 502/503): open from this device's copies.
            Err(ClientError::Network(_) | ClientError::Server(500.., _)) => {
                let account = account_of(&unlock)?;
                (Session::offline(Http::new(&server), unlock.token, account, &copies.dir)?, false)
            }
            Err(e) => return Err(e.into()),
        };
        let info = self.start(s, server, outs)?;
        drop(copies);
        // Offline, an unlock doesn't wait on the server: the next sync finishes them.
        if online {
            self.finish_moves(&info.id);
        }
        Ok(info)
    }

    fn start(&self, s: S, server: String, outs: u64) -> Res<AccountInfo> {
        self.start_with(s, server, true, outs)
    }

    /// Open the account `s` signed in to. `outs`: its `outs` from before that sign-in. Signed out of since, it stays
    /// closed and this session ends.
    fn start_with(&self, s: S, server: String, saves: bool, outs: u64) -> Res<AccountInfo> {
        let id = hex::encode(s.account.id);
        let info = AccountInfo { id: id.clone(), server: server.clone(), username: s.username().into(), admin: s.admin, fingerprint: s.me().fingerprint(), pending: false, problems: vec![], problem_vaults: vec![], problem_unsent: vec![], plan: None, notice: None };
        let icons = Mutex::new(site_icons::Icons::new(&s.account, self.dir_for(&s.account)));
        let keys = Account { id: s.account.id, account_key: s.account.account_key.clone() };
        if saves {
            // Reading it drops what's too old, from the disk too. The app's to do, not an extension's.
            let _held = self.lockout();
            let _ = plaintext_client::generated::list(&self.dir_for(&keys), &keys);
        }
        let a = Arc::new(Acct { id: id.clone(), server, saves, info: RwLock::new(info), access: Default::default(), session: Mutex::new(s), waiting: Default::default(), icons, keys });
        {
            // The lock signing out takes too: it comes first and is seen here, or finds the account open.
            let l = self.lockout();
            if l.outs(&id) != outs {
                drop(l);
                // As `sign_out` ends one, with the trust it came with. Not waited for.
                std::thread::spawn(move || {
                    let s = a.session.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = s.end_session(&session_id(s.token.clone()));
                });
                return Err(PlaintextError::Invalid { message: "this account was signed out meanwhile".into() });
            }
            let mut accounts = self.accounts.write().expect("lock");
            accounts.retain(|x| x.id != id);
            accounts.push(a.clone());
        }
        let s = a.session.lock().unwrap_or_else(|e| e.into_inner());
        match self.persist(&a, &s) {
            // Locked right away: still hand back what the caller needs (signup's
            // Secret Key); the app resumes it from the keychain data.
            Err(PlaintextError::Locked) => {}
            r => r?,
        }
        drop(s);
        let info = a.info.read().expect("lock").clone();
        Ok(info)
    }

    /// Save the sealed snapshots and refresh the copies lists read from.
    fn persist(&self, a: &Arc<Acct>, s: &S) -> Res<()> {
        #[cfg(test)]
        tests::PERSISTS.set(tests::PERSISTS.get() + 1);
        // A session that was locked or signed out meanwhile must not write over
        // newer snapshots (or bring back a folder `sign_out` removed).
        // Held while it writes, so a Save kept after a lock never lands under it (`keep_locked`).
        let kept = self.lockout();
        if !self.accounts.read().expect("lock").iter().any(|x| Arc::ptr_eq(x, a)) {
            return Err(PlaintextError::Locked);
        }
        let saved = if a.saves { s.save_local(&self.dir_for(&s.account)) } else { Ok(()) };
        drop(kept);
        let me = s.username().to_string();
        {
            let mut info = a.info.write().expect("lock");
            info.admin = s.admin;
            info.pending = s.vaults.values().any(|v| v.has_changes());
            info.problems = s.problems.iter().map(|p| p.text.clone()).collect();
            info.problem_vaults = s.problems.iter().map(|p| p.leave.map(|id| id.to_string())).collect();
            info.problem_unsent = s.problems.iter().map(|p| p.unsent.map(|id| id.to_string())).collect();
            info.notice = s.notice.as_ref().map(|n| NoticeInfo { id: n.id.clone(), text: n.text.clone(), url: n.url.clone() });
            info.plan = s.plan.as_ref().map(|p| PlanInfo { name: p.name.clone(), until: p.until, lapsed: s.lapsed, checkout: s.checkout.clone().filter(|u| stripe_page(u)), billed: s.billed.clone(), manage: s.manage.clone().filter(|u| manage_page(u)),
                play: s.play.clone(), apple: s.apple.clone(), buyer: hex::encode(s.account.id), app_account_token: app_account_token(&s.account.id),
            });
        }
        *a.access.write().expect("lock") = plaintext_client::organize::Access::of(s);
        // Made before taking the lists' locks, not as they're filled: copying every item (with its history) under
        // `rows`' write lock held up the app's reads of the list (`items`, on its window's thread) for as long.
        let rows: Vec<Row> = s
            .vaults
            .iter()
            .flat_map(|(vid, v)| {
                let trusted = s.trusted_vault(vid);
                v.items().map(move |(id, item)| Row { account: a.id.clone(), vault: *vid, vault_name: v.meta.name.clone(), trusted, id: *id, item: item.clone() })
            })
            .collect();
        let default = s.default_vault().ok();
        let vaults = s.vaults.iter().filter(|(_, v)| v.roster.is_some()).map(|(id, v)| VaultInfo {
            account_id: a.id.clone(),
            id: id.to_string(),
            name: v.meta.name.clone(),
            item_count: v.items().filter(|(_, i)| !i.archived).count() as u32,
            role: v.role(&me, now()).map(Role::from),
            members: v.roster.iter().flat_map(|r| &r.members).map(|m| m.username.clone()).collect(),
            with_access: v.roster.iter().flat_map(|r| &r.members).filter(|m| m.expires.is_none_or(|e| now() < e)).map(|m| m.username.clone()).collect(),
            roster_version: v.roster.as_ref().map_or(0, |r| r.version),
            own: v.creator == me,
            is_default: default == Some(*id),
            trusted: s.trusted_vault(id),
            is_account: s.is_my_account_vault(v),
            templates: core::template::list(&v.meta).iter().map(|(id, t)| template_data(id.to_string(), t)).collect(),
        }).collect::<Vec<_>>();
        // Holding the account list keeps a concurrent `lock` from being undone.
        let accounts = self.accounts.read().expect("lock");
        if let Some(pos) = accounts.iter().position(|x| Arc::ptr_eq(x, a)) {
            let mut r = self.rows.write().expect("lock");
            r.retain(|r| r.account != a.id);
            r.extend(rows);
            let mut vs = self.vaults.write().expect("lock");
            vs.retain(|v| v.account_id != a.id);
            vs.extend(vaults);
            let order = |id: &str| accounts.iter().position(|x| x.id == id).unwrap_or(pos);
            vs.sort_by_key(|v| (order(&v.account_id), !v.is_default, v.name.to_lowercase()));
        }
        Ok(saved?)
    }

    /// `import_items`, telling `progress` how it goes. `handed`: another app handed them over, unless it's a file's format.
    fn import_inner(&self, account: String, format: ImportFormat, data: Vec<u8>, vault: Option<String>, handed: bool, progress: impl FnMut(&plaintext_client::ImportProgress) -> bool) -> Res<ImportResult> {
        let data = Zeroizing::new(data);
        let cxf = matches!(format, ImportFormat::Cxf);
        let mut imported = parse_import(format, &data)?;
        imported.iter_mut().for_each(|v| v.handed = handed && cxf);
        let unread = import::unread(&imported);
        let into = vault.as_deref().map(hex_id).transpose()?;
        self.with(&account, |s| {
            let r = s.import_progress(imported, into, progress)?;
            let (items, stopped, skipped) = (r.items as u32, r.stopped, r.skipped.len() as u32);
            Ok(ImportResult { items, incomplete: r.incomplete(unread), warning: r.warning(unread, cxf, |e| PlaintextError::from(e).to_string()), stopped, skipped })
        })
    }

    /// Run `f` on one account's session, then persist whatever it changed (also
    /// on errors: a failed push still leaves verified pulls and local edits worth
    /// keeping).
    fn with<R>(&self, account: &str, f: impl FnOnce(&mut S) -> Res<R>) -> Res<R> {
        let a = self.acct(account)?;
        let mut s = a.lock();
        let r = f(&mut s);
        let saved = self.persist(&a, &s);
        // Locked meanwhile: nothing was kept, so this didn't happen (even offline).
        if let Err(PlaintextError::Locked) = saved {
            return Err(PlaintextError::Locked);
        }
        let r = r?;
        saved?;
        Ok(r)
    }

    /// Whether `password` is this open account's, before something only its owner may do. Asks the server for the key the
    /// password wraps, which nothing on this device keeps, and signs nobody in. For the Linux app, whose fingerprint
    /// reader has no system prompt with a password in it.
    pub fn check_password(&self, account: String, secret_key: String, password: String) -> Res<()> {
        let sk = SecretKey::parse(&secret_key)?;
        let d = derive(&Zeroizing::new(password), &sk);
        self.peek(&account, |s| {
            let r = s.call::<AccountResponse>("GET", "/v1/account", None::<&()>).map_err(online_only)?;
            let a = core::open_account(&s.account.id, &d.unlock_key, &r).map_err(|_| PlaintextError::WrongPassword)?;
            if a.account_key == s.account.account_key { Ok(()) } else { Err(PlaintextError::WrongPassword) }
        })
    }

    /// Run `f` on one account's session without saving anything: for reads.
    fn peek<R>(&self, account: &str, f: impl FnOnce(&S) -> Res<R>) -> Res<R> {
        let a = self.acct(account)?;
        let s = a.lock();
        f(&s)
    }

    /// `put_item`/`add_item`: a new item (`new`) is made under `iid`, or edits the copy
    /// an earlier refused save left on this device. With `here`, saved on this device only (`save_here`).
    ///
    /// In an extension (`open_local`) a new item that failed to save is pulled for when it's tried again: a try whose
    /// answer got lost left it on the server, not here (`keeps_nothing`), so the retry edits that copy, and is done if
    /// it changes nothing.
    fn save_item(&self, account: &str, vault: &str, iid: Hex, new: bool, item: ItemData, here: bool) -> Res<()> {
        let vid = hex_id(vault)?;
        // Read before it's found open, so a sign-out after that counts (`keep_locked`).
        let out = self.outs(account);
        let a = self.acct(account)?;
        // Only once it's found open: one refused at once (locked) doesn't count as newer.
        let asked = (out, self.asked(iid));
        let ext = new && !a.saves;
        let unsaved = || self.unsaved.lock().unwrap_or_else(|e| e.into_inner());
        let pull = ext && unsaved().contains(&iid);
        // `again`: made again after a lock (`keep_locked`), `Some(true)` on this device's copies (here, so).
        let edit = |s: &mut S, item: ItemData, again: Option<bool>| -> Res<()> {
            if pull {
                s.pull(&vid)?;
            }
            let next = match s.vaults.get(&vid).ok_or_else(|| not_found("that vault"))?.get(&iid) {
                Some(old) => {
                    let edited = apply(old, item);
                    // Tried again: the first try's push may be in already.
                    if (pull || again.is_some()) && (Item { history: old.history.clone(), ..edited.clone() }) == *old {
                        return Ok(());
                    }
                    let mut it = old.clone();
                    it.edit(edited, now_ms());
                    it
                }
                None if new => {
                    let mut it = apply(&Item::default(), item);
                    (it.created, it.updated) = (now_ms(), now_ms());
                    it
                }
                None => return Err(not_found("that item")),
            };
            if here || again == Some(true) { s.put_item_here(&vid, iid, next)? } else { s.put_item(&vid, iid, next)? }
            Ok(())
        };
        // The session's keys, to open this device's copies after a lock (`keep_locked`).
        let keys_of = |s: &S| (s.token.clone(), Account { id: s.account.id, account_key: s.account.account_key.clone() });
        let mut keys = None;
        // The item as this Save found it and as it went to the server, when it was sent (`put_item`) before the lock
        // refused keeping it.
        let mut sent = None;
        let r = match self.local_first(account, &vid, |s| {
            keys = Some(keys_of(s));
            let before = s.vaults.get(&vid).and_then(|v| v.get(&iid)).cloned();
            let r = edit(s, item.clone(), None);
            if !here && r.is_ok() {
                sent = s.vaults.get(&vid).and_then(|v| v.get(&iid)).cloned().map(|it| (before, it));
            }
            r
        }) {
            // An extension keeps nothing here, and the server has it.
            Err(PlaintextError::Locked) if sent.is_some() && !a.saves => Ok(()),
            // Locked while it waited (or just before it took the session).
            Err(PlaintextError::Locked) if a.saves => {
                let keys = keys.unwrap_or_else(|| keys_of(&a.lock()));
                self.keep_locked(&a, iid, asked, keys, |s, copies| {
                    // Sent: the server has it, so it isn't made again where that would come back as a conflict copy.
                    let now = sent.as_ref().and_then(|_| s.vaults.get(&vid)).map(|v| v.get(&iid).cloned());
                    match (&sent, now) {
                        // Still as this Save found it: put as it went, which the server's copy then matches, so an
                        // older change of it unsent here (or sent over it since by a sync here) doesn't win.
                        (Some((Some(before), it)), Some(Some(cur))) if cur == *before => {
                            // Refused here now (made a reader since): the server has it all the same.
                            let _ = s.put_item_here(&vid, iid, it.clone());
                            Ok(())
                        }
                        // A new item, not here: the next sync brings it. Put here with nothing to merge from, it would
                        // be sent over a change another device made to it meanwhile.
                        (Some((None, _)), Some(None)) => Ok(()),
                        // Its vault isn't here (any more).
                        (Some(_), None) => Ok(()),
                        // Changed since: made again on that, as an unsent Save is (nothing if it's already as it went, a
                        // conflict copy at worst, never lost).
                        _ => {
                            writable(s, &vid)?;
                            kept_here(edit(s, item.clone(), Some(copies)))
                        }
                    }
                })
            }
            r => r,
        };
        self.save_done(iid, asked);
        if ext {
            if r.is_err() { unsaved().insert(iid) } else { unsaved().remove(&iid) };
        }
        r
    }

    /// See `watchtower`.
    fn watch(&self) -> Watch {
        let (sites, sites_known) = {
            let s = self.sites.lock().expect("lock");
            (s.list.clone(), s.at.is_some())
        };
        let read_only: BTreeSet<(String, String)> = self.vaults.read().expect("lock").iter().filter(|v| !matches!(v.role, Some(Role::Writer | Role::Owner))).map(|v| (v.account_id.clone(), v.id.clone())).collect();
        let all = self.rows.read().expect("lock");
        let mut rows: Vec<&Row> = all.iter().collect();
        // A vault shared between two of your accounts counts once (`tools::watch`), as the first one's: the one that may
        // change it, for Change, Merge and Dismiss.
        if !read_only.is_empty() {
            rows.sort_by_cached_key(|r| read_only.contains(&(r.account.clone(), r.vault.to_string())));
        }
        let now = now_ms();
        let found = tools::watch(rows.into_iter().map(|r| (r, r.vault, r.id, &r.item)), tools::Now { ms: now, breaches: &sites });
        let day = |ms: u64| tools::on_the_day(ms) / 1000;
        let item = |f: &tools::Flagged<&Row>, findings: Vec<tools::Finding>| WatchItem {
            account_id: f.key.account.clone(),
            vault_id: f.vault.to_string(),
            id: f.id.to_string(),
            title: f.item.title.clone(),
            subtitle: f.item.subtitle(),
            findings: findings.into_iter().map(Finding::from).collect(),
            reused_with: f.reused_with,
            expires: f.expires.map(day).unwrap_or_default(),
            expired: f.expired(now),
            breach: f.breach.as_ref().map(|b| b.name.clone()).unwrap_or_default(),
            breach_day: f.breach.as_ref().map(|b| day(b.date)).unwrap_or_default(),
            copies: f.copy_count() as u32,
        };
        let duplicates = tools::duplicate_groups(&found).into_iter().map(|g| {
            let passwords: BTreeSet<&str> = g.iter().map(|f| f.item.password.as_str()).filter(|p| !p.is_empty()).collect();
            DuplicateGroup { account_id: g[0].key.account.clone(), vault_id: g[0].vault.to_string(), items: g.iter().map(|f| summary(f.key)).collect(), passwords_differ: passwords.len() > 1 }
        });
        // One an app doesn't offer to dismiss stays out of its list too.
        let off = |f: &tools::Flagged<&Row>| f.dismissed.iter().copied().filter(tools::Finding::dismissible).collect::<Vec<_>>();
        Watch {
            items: found.iter().filter(|f| !f.findings.is_empty()).map(|f| item(f, f.findings.clone())).collect(),
            dismissed: found.iter().map(|f| (f, off(f))).filter(|(_, o)| !o.is_empty()).map(|(f, o)| item(f, o)).collect(),
            duplicates: duplicates.collect(),
            reused: tools::reused_groups(&found).into_iter().map(|g| ReusedGroup { items: g.items.iter().map(|f| summary(f.key)).collect(), same: g.same.iter().map(|f| summary(f.key)).collect() }).collect(),
            sites_known,
        }
    }

    /// Like `with`, but a network failure isn't one: the change is saved on this
    /// device and goes out with the next sync. Not in an extension (`open_local`),
    /// which keeps nothing on the device: there it failed.
    /// Edits to a vault you can only view are refused: they'd never reach the server.
    fn local_first(&self, account: &str, vault: &Hex, f: impl FnOnce(&mut S) -> Res<()>) -> Res<()> {
        // An extension's session takes the change back itself (`keeps_nothing`).
        let saves = self.acct(account)?.saves;
        let r = self.with(account, |s| {
            writable(s, vault)?;
            f(s)
        });
        if saves { kept_here(r) } else { r }
    }
}

/// The batch calls for the apps that reach the core through UniFFI (the Windows app).
#[uniffi::export]
impl PlaintextApp {
    /// `move_items`, for UniFFI: each item's new id or why it stayed, in the order given.
    pub fn move_batch(&self, items: Vec<ItemKey>, to_account: String, to_vault: String, listener: Box<dyn MoveListener>) -> Vec<BatchResult> {
        let items = items.into_iter().map(|k| (k.account, k.vault, k.id)).collect();
        self.move_items(items, &to_account, &to_vault, &|s| listener.step(s)).into_iter().map(|r| BatchResult::of(r.map(Some))).collect()
    }

    /// `trash_items`, for UniFFI: each item's result, in the order given.
    pub fn trash_batch(&self, items: Vec<ItemKey>, trashed: bool) -> Vec<BatchResult> {
        let items = items.into_iter().map(|k| (k.account, k.vault, k.id)).collect();
        self.trash_items(items, trashed).into_iter().map(|r| BatchResult::of(r.map(|()| None))).collect()
    }

    /// What merging `items` would do, to ask which one to keep. Items that aren't here (any more) are left out.
    pub fn merge_preview(&self, items: Vec<ItemKey>) -> MergePreview {
        // Locks in the file's order: accounts, rows.
        let accounts = self.accounts.read().expect("lock").clone();
        let access: Vec<_> = accounts.iter().map(|a| a.access.read().expect("lock").clone()).collect();
        let rows = self.rows.read().expect("lock");
        let wanted: BTreeSet<(&str, &str, &str)> = items.iter().map(|k| (k.account.as_str(), k.vault.as_str(), k.id.as_str())).collect();
        let vaults: BTreeSet<Hex> = items.iter().filter_map(|k| hex_id(&k.vault).ok()).collect();
        // An item two accounts see (a vault they share) counts once.
        let mut seen = BTreeSet::new();
        let mut found: Vec<(usize, &Row)> = rows
            .iter()
            .filter(|r| vaults.contains(&r.vault) && wanted.contains(&(r.account.as_str(), r.vault.to_string().as_str(), r.id.to_string().as_str())) && seen.insert((r.vault, r.id)))
            .filter_map(|r| Some((accounts.iter().position(|a| a.id == r.account)?, r)))
            .collect();
        found.sort_by_key(|(_, r)| std::cmp::Reverse(r.item.updated));
        let readers = plaintext_client::organize::merge_readers(&access.iter().collect::<Vec<_>>(), &found.iter().map(|(a, r)| (*a, r.vault, r.id, &r.item)).collect::<Vec<_>>());
        let passwords: BTreeSet<&str> = found.iter().map(|(_, r)| r.item.password.as_str()).filter(|p| !p.is_empty()).collect();
        MergePreview { passwords_differ: passwords.len() > 1, rows: found.iter().zip(readers).map(|((_, r), readers)| MergeRow { item: summary(r), readers }).collect() }
    }

    /// Make one item of several of the same type, from any vaults and accounts: `keep`, with everything the `others` have
    /// that it doesn't, and they go to Recently Deleted (DESIGN "Merging"; the version before is in keep's history). In
    /// one vault, offline, it waits on this device for the next sync. Otherwise an error means the others all stayed
    /// where they were, and without one each of them has its own result: one with an error stayed where it was, once
    /// `keep` had all of it.
    pub fn merge_batch(&self, keep: ItemKey, others: Vec<ItemKey>) -> Res<Vec<BatchResult>> {
        let id = |k: &ItemKey| -> Res<(Hex, Hex)> { Ok((hex_id(&k.vault)?, hex_id(&k.id)?)) };
        let ((vid, iid), rest) = (id(&keep)?, others.iter().map(id).collect::<Res<Vec<_>>>()?);
        if rest.iter().all(|(v, _)| *v == vid) {
            let rest: Vec<_> = rest.iter().map(|(v, i)| (0, *v, *i)).collect();
            self.local_first(&keep.account, &vid, |s| Ok(plaintext_client::organize::merge_across(&mut [s], (0, vid, iid), &rest).map(drop)?))?;
            return Ok(others.iter().map(|_| BatchResult::of(Ok(None))).collect());
        }
        // The accounts' sessions held together, taken in the order of their ids: nothing else ever waits for one while
        // it holds another, so two merges can't wait for each other.
        let ids: Vec<&String> = std::iter::once(&keep).chain(&others).map(|k| &k.account).collect::<BTreeSet<_>>().into_iter().collect();
        let accts = ids.iter().map(|a| self.acct(a)).collect::<Res<Vec<_>>>()?;
        let mut held: Vec<_> = accts.iter().map(|a| a.lock()).collect();
        let at = |a: &String| ids.binary_search(&a).expect("listed");
        let rest: Vec<_> = others.iter().zip(&rest).map(|(k, (v, i))| (at(&k.account), *v, *i)).collect();
        let r = plaintext_client::organize::merge_across(&mut held.iter_mut().map(|s| &mut **s).collect::<Vec<_>>(), (at(&keep.account), vid, iid), &rest);
        let saved = accts.iter().zip(&held).map(|(a, s)| self.persist(a, s)).collect::<Vec<_>>();
        drop(held);
        let r = r.map_err(online_only)?;
        // Merged on the server, so a copy this device couldn't keep (a full disk) is no error: the next sync brings it.
        if saved.iter().any(|s| matches!(s, Err(PlaintextError::Locked))) {
            return Err(PlaintextError::Locked);
        }
        Ok(r.into_iter().map(|r| BatchResult::of(r.map(|()| None).map_err(online_only))).collect())
    }
}

pub mod webauthn;

mod fill;
mod generated;
pub use generated::{GeneratedValue, OwnName};
pub use fill::{ProfileField, ProfileFill};

#[cfg(feature = "ssh")]
pub mod ssh_agent;

mod site_icons;
pub use site_icons::{BrandLayer, BrandTile, brand_tile, item_brand, site_icon_host};
/// How the apps say an item's History lines in their languages.
pub use plaintext_client::changes::change_line;

/// One History line as `change_line` reads it, for the apps on uniffi: the English template to translate, and the
/// placeholder it takes with its value (`n` a count, `what` a field's label, anything else said as it is).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct HistoryChange {
    pub template: String,
    pub name: Option<String>,
    pub value: Option<String>,
}

/// `change_line` for the apps on uniffi; None for a line it doesn't know (a newer core's): show it as written.
#[uniffi::export]
pub fn history_change(line: String) -> Option<HistoryChange> {
    change_line(&line).map(|(template, v)| HistoryChange { template: template.into(), name: v.map(|v| v.0.into()), value: v.map(|v| v.1.into()) })
}

#[cfg(any(target_os = "macos", feature = "usb-key"))]
pub mod usb_key;
/// Elsewhere (iOS, Android, Windows) the apps reach keys their own way; the Linux app turns on `usb-key`.
#[cfg(not(any(target_os = "macos", feature = "usb-key")))]
mod usb_key {
    const NO: &str = "This device can't ask a USB security key itself.";
    pub fn sign_in(_: &str, _: &[Vec<u8>], _: &[u8], _: Option<&str>) -> Result<crate::UsbKeyAnswer, String> {
        Err(NO.into())
    }
    pub fn add(_: &str, _: &[Vec<u8>], _: Option<&str>) -> Result<Vec<u8>, String> {
        Err(NO.into())
    }
    pub fn answer(_: &str, _: &[u8], _: &[u8], _: Option<&str>) -> Result<(Vec<u8>, Vec<u8>), String> {
        Err(NO.into())
    }
    pub fn present() -> bool {
        false
    }
    pub fn wants_pin(_: &str) -> bool {
        false
    }
}

// The Mac app's USB security key (`usb_key`), for a server Apple's API can't name (DESIGN "What Apple allows"). Each
// blocks until the key is touched or times out: call off the main thread. `pin`: the key's own, when it has one (adding)
// or wants it for every use (signing in, after `usb_key::NEEDS_PIN`).

/// A USB key's answer to a waiting sign-in, for `finish_login_with_key`: the credential, authenticatorData and signature.
#[derive(uniffi::Record)]
pub struct UsbKeyAnswer {
    pub credential_id: Vec<u8>,
    pub auth_data: Vec<u8>,
    pub signature: Vec<u8>,
}

#[uniffi::export]
pub fn usb_key_sign_in(request: PendingKeyRequest, pin: Option<String>) -> Res<UsbKeyAnswer> {
    usb_key::sign_in(&request.rp_id, &request.credential_ids, &request.client_data, pin.as_deref().filter(|p| !p.is_empty())).map_err(|message| PlaintextError::Invalid { message })
}

/// A USB security key is plugged in (doesn't block).
#[uniffi::export]
pub fn usb_key_present() -> bool {
    usb_key::present()
}

/// A `usb_key_*` error that asks for the key's PIN: show the PIN field, then ask again with it.
#[uniffi::export]
pub fn usb_key_wants_pin(message: String) -> bool {
    usb_key::wants_pin(&message)
}

/// A new credential on the one USB key plugged in, for `signin_key_proof`: its authenticatorData.
#[uniffi::export]
pub fn usb_key_register(request: SigninKeyRequest, exclude: Vec<Vec<u8>>, pin: Option<String>) -> Res<Vec<u8>> {
    usb_key::add(&request.rp_id, &exclude, pin.as_deref().filter(|p| !p.is_empty())).map_err(|message| PlaintextError::Invalid { message })
}

/// The new credential's answer to `proof`, from the one USB key plugged in.
#[uniffi::export]
pub fn usb_key_prove(rp_id: String, proof: SigninKeyProof, pin: Option<String>) -> Res<SigninKeyAnswer> {
    let (auth_data, signature) = usb_key::answer(&rp_id, &proof.credential_id, &proof.client_data, pin.as_deref().filter(|p| !p.is_empty())).map_err(|message| PlaintextError::Invalid { message })?;
    Ok(SigninKeyAnswer { auth_data, signature })
}

#[cfg(test)]
mod tests;

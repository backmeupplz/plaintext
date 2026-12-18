//! `plaintext`: the command line for people and agents, and an MCP server.

mod app;
mod child;
mod mcp;
mod seckey;
mod state;
mod wallet;

use std::io::{Read, Write};

use clap::{Parser, Subcommand};
use plaintext_client::plaintext_core::api::{AccountResponse, Changes, Contents, Hex, Kind, Plan, Policy, Role, SigninKeyAction};
use plaintext_client::plaintext_core::item::{Field, Item, Section};
use plaintext_client::plaintext_core::tools::{self, Recipe};
use plaintext_client::plaintext_core::{Content, new_item_id};
use plaintext_client::{Http, Session, import, now, now_ms, organize};
use state::{Config, Res, S};
use zeroize::Zeroizing;

/// Print a line made safe for a terminal. Text from items, other people and
/// servers could otherwise carry escape sequences that rewrite the screen, set
/// the clipboard (OSC 52) or disguise links. Output to a pipe or file stays exact.
macro_rules! say {
    ($($t:tt)*) => {{
        let s = format!($($t)*);
        if std::io::IsTerminal::is_terminal(&std::io::stdout()) { println!("{}", $crate::clean(&s)) } else { println!("{s}") }
    }};
}
macro_rules! note {
    ($($t:tt)*) => {{
        let s = format!($($t)*);
        if std::io::IsTerminal::is_terminal(&std::io::stderr()) { eprintln!("{}", $crate::clean(&s)) } else { eprintln!("{s}") }
    }};
}

/// Control characters and invisible direction overrides, shown as `\u{..}`.
pub fn clean(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\n' | '\t' => c.to_string(),
            c if c.is_control() || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') => c.escape_unicode().to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// Write a file only this user can read, replacing what's at `path` in one step
/// (a symlink there is replaced, not followed).
fn write_private(path: &std::path::Path, data: &[u8]) -> Res<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    let tmp = dir.join(format!(".plaintext-{}.tmp", hex::encode(plaintext_client::plaintext_core::crypto::random::<8>())));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(&tmp)?;
    let r = f.write_all(data).and_then(|_| f.sync_all()).and_then(|_| std::fs::rename(&tmp, path));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(r?)
}

/// A secret typed at a hidden prompt, or one line from stdin when piped. Never
/// from arguments: other users of the computer can read those (`ps`).
fn ask_secret(prompt: &str) -> Res<Zeroizing<String>> {
    if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        return Ok(Zeroizing::new(rpassword::prompt_password(prompt)?));
    }
    read_secret_line(&mut std::io::stdin().lock())
}

/// One line from piped stdin. An empty line is an answer; nothing left to read
/// is an error, so a closed stdin never sets or clears a secret.
fn read_secret_line(r: &mut impl std::io::BufRead) -> Res<Zeroizing<String>> {
    let mut line = Zeroizing::new(String::new());
    if r.read_line(&mut line)? == 0 {
        return Err("standard input ended before the secret".into());
    }
    Ok(Zeroizing::new(line.trim_end_matches(['\r', '\n']).to_string()))
}

/// An empty answer removes the one-time code; anything else must be valid.
fn set_totp(item: &mut Item, t: &str) -> Res<()> {
    let t = t.trim();
    if !t.is_empty() && tools::totp(t, 0).is_none() {
        return Err("that isn't a one-time password secret or otpauth://totp/ URI".into());
    }
    item.totp = t.to_string();
    Ok(())
}

#[derive(Parser)]
#[command(name = "plaintext", version, about = "End-to-end encrypted, post-quantum password manager. Your server only ever sees ciphertext.")]
struct Cli {
    /// Which account to use when you have several: username@server, a username, or a server
    #[arg(long, global = true, env = "PLAINTEXT_ACCOUNT")]
    account: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create an account on a server (the first account becomes its admin)
    Signup {
        #[arg(long)]
        server: String,
        #[arg(long)]
        username: String,
        /// Invite code from an admin; for the first account, give the server's setup code here instead (if it has one)
        #[arg(long)]
        invite: Option<String>,
    },
    /// Sign in on this computer
    Signin {
        #[arg(long)]
        server: Option<String>,
        #[arg(long)]
        username: Option<String>,
        /// Show a code to scan with a phone that's signed in to the account (Settings → the account → Add a device), instead of typing the Secret Key
        #[arg(long, conflicts_with = "username")]
        qr: bool,
    },
    /// Unlock this terminal: a security key you added here (its PIN and a touch), else the password
    Unlock,
    /// Forget the unlocked session (the Secret Key stays in the keychain)
    Lock,
    /// Pair with the Plaintext app on this computer, so `plaintext unlock` asks it (Windows Hello, or a fingerprint where it can) instead of the password
    Pair {
        /// Forget the pairing here instead (remove it from the app in its Settings)
        #[arg(long)]
        remove: bool,
    },
    /// Security keys (FIDO2, such as a YubiKey) that unlock this computer instead of the password
    #[command(subcommand)]
    Key(KeyCmd),
    /// Security keys that signing in to your account on a new device needs, on top of the password
    #[command(subcommand, name = "signin-key")]
    SigninKey(SigninKeyCmd),
    /// Who you're signed in as, and your fingerprint
    Whoami,
    /// List items, optionally matching a search
    Ls {
        query: Option<String>,
        #[arg(long)]
        vault: Option<String>,
        #[arg(long)]
        json: bool,
        /// Items in Recently Deleted instead (deleted for good after 30 days)
        #[arg(long)]
        deleted: bool,
    },
    /// Show an item, or one field of it
    Get {
        item: String,
        #[arg(long)]
        field: Option<String>,
        #[arg(long)]
        vault: Option<String>,
        #[arg(long)]
        json: bool,
        /// Show notes that are hidden until revealed (`--field notes` always shows them)
        #[arg(long)]
        reveal: bool,
    },
    /// Print one secret reference: pt://Vault/Item/field
    Read { reference: String },
    /// Add an item
    Add {
        title: String,
        #[command(flatten)]
        fields: Fields,
        #[arg(long)]
        vault: Option<String>,
    },
    /// Change an item (only the flags you pass)
    Edit {
        item: String,
        #[arg(long)]
        title: Option<String>,
        #[command(flatten)]
        fields: Fields,
        #[arg(long)]
        vault: Option<String>,
    },
    /// Move an item to Recently Deleted, where it's kept for 30 days
    Rm {
        item: String,
        #[arg(long)]
        vault: Option<String>,
        /// Delete it for good now (also one in Recently Deleted)
        #[arg(long)]
        for_good: bool,
    },
    /// Bring an item back from Recently Deleted
    Restore {
        item: String,
        #[arg(long)]
        vault: Option<String>,
    },
    /// Make a password
    Generate {
        #[arg(long, default_value_t = 20)]
        length: u32,
        #[arg(long)]
        no_symbols: bool,
        /// Memorable: this many words
        #[arg(long)]
        words: Option<u32>,
        /// Digits only, this long
        #[arg(long)]
        pin: Option<u32>,
    },
    /// Crypto wallets made and kept in the vault: the recovery phrase and keys never leave this process
    #[command(subcommand)]
    Wallet(wallet::Cmd),
    /// The current one-time code for an item
    Totp { item: String },
    /// Weak, reused and unsecured passwords; --breaches also checks Have I Been Pwned. Works at every agent level: it says which checks an item fails, never a value
    Watchtower {
        #[arg(long)]
        breaches: bool,
        #[arg(long)]
        vault: Option<String>,
        /// [{id, vault, title, flags, reused_with}], flags by name: weak, reused, unsecured, no_two_factor, breached
        #[arg(long)]
        json: bool,
    },
    /// Tags: list them, rename one (onto an existing tag merges the two) or take one off every item
    #[command(subcommand)]
    Tag(TagCmd),
    /// Your accounts, on one server or several
    #[command(subcommand)]
    Account(AccountCmd),
    #[command(subcommand)]
    Vault(VaultCmd),
    #[command(subcommand)]
    User(UserCmd),
    /// Your team on a hosted server: one person pays for others' plans. Alone, shows it
    Team {
        #[command(subcommand)]
        cmd: Option<TeamCmd>,
    },
    #[command(subcommand)]
    Agent(AgentCmd),
    /// Send an item to someone's inbox, sealed to their key
    Send {
        item: String,
        #[arg(long)]
        to: String,
        /// e.g. 7d, 12h
        #[arg(long)]
        expires: Option<String>,
    },
    /// Make a link anyone can open (no account needed)
    Link {
        item: String,
        #[arg(long, default_value = "7d")]
        expires: String,
        #[arg(long)]
        views: Option<u32>,
    },
    /// Your inbox: shared items and agents' access requests
    Inbox {
        /// Save this message's item into a vault
        #[arg(long)]
        save: Option<String>,
        #[arg(long)]
        vault: Option<String>,
        #[arg(long)]
        delete: Option<String>,
    },
    /// Ask a human for access (for agents)
    Request {
        text: String,
        #[arg(long)]
        to: String,
    },
    /// Run a command with pt:// references in its environment replaced by secrets
    Run {
        /// Also load variables from this file (KEY=value lines)
        #[arg(long)]
        env_file: Option<String>,
        #[arg(trailing_var_arg = true, required = true)]
        cmd: Vec<String>,
    },
    /// Replace {{ pt://Vault/Item/field }} in a template (stdin to stdout by default)
    Inject {
        #[arg(short, long)]
        input: Option<String>,
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Attach a file to an item
    Attach { item: String, file: String },
    /// Save an item's attachment
    Download {
        item: String,
        name: String,
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Import from 1Password (.1pux), Bitwarden (.json), Credential Exchange (CXF .json) or CSV
    Import {
        #[arg(value_parser = ["1pux", "bitwarden", "cxf", "csv"])]
        format: String,
        file: String,
        #[arg(long)]
        vault: Option<String>,
    },
    /// Export a vault as an unencrypted Bitwarden JSON file (handle with care)
    Export {
        #[arg(long)]
        vault: Option<String>,
    },
    /// Change your password
    Passwd,
    /// Devices signed in to your account
    Sessions {
        #[arg(long)]
        end: Option<String>,
    },
    /// Open a share link (https://getplaintext.org/s/#…) and show the item
    Open { link: String },
    /// Serve the Model Context Protocol on stdio, for AI agents
    ///
    /// Runs as an agent (PLAINTEXT_SERVER and PLAINTEXT_AGENT_KEY). For an organizer agent (`agent create --organize`)
    /// it runs blind: its tools list, search, update and merge items, move and delete them where it may delete, and find duplicates, and show
    /// titles, usernames, URLs, tags and field labels, never a password, one-time code, note or field value.
    ///
    /// That's a blind on the tools, not a lock: the agent's key can open every vault it may edit. It keeps contents out
    /// of the model's context only when the model has nothing but these tools: no shell and no file access, or it can
    /// find the key and run plaintext itself. For example:
    ///
    ///   claude -p "Tidy up my vaults" --tools "" --strict-mcp-config --allowedTools mcp__plaintext
    ///     --mcp-config '{"mcpServers":{"plaintext":{"command":"plaintext","args":["mcp"]}}}'
    ///
    /// `plaintext whoami` says "(organizer agent)" when this binary knows the mark; an older one doesn't run blind.
    #[command(verbatim_doc_comment)]
    Mcp,
    /// Email feedback to Plaintext's developers: opens your mail app with the version and system filled in
    Feedback,
}

#[derive(clap::Args, Default)]
struct Fields {
    #[arg(long)]
    kind: Option<String>,
    #[arg(long)]
    username: Option<String>,
    /// Ask for the password (or read it from stdin when piped)
    #[arg(long)]
    password: bool,
    /// Generate a strong password
    #[arg(long)]
    generate: bool,
    #[arg(long)]
    url: Vec<String>,
    #[arg(long)]
    notes: Option<String>,
    /// Hide the notes until revealed (`get` needs --reveal to show them)
    #[arg(long, overrides_with = "no_conceal_notes")]
    conceal_notes: bool,
    /// Show the notes as usual
    #[arg(long)]
    no_conceal_notes: bool,
    /// Ask for the one-time password's otpauth:// URI or base32 secret (or read
    /// it from stdin when piped, on the line after --password's). An empty
    /// answer removes the one-time code
    #[arg(long)]
    totp: bool,
    #[arg(long)]
    tag: Vec<String>,
    /// label=value
    #[arg(long)]
    field: Vec<String>,
    /// A hidden field: its label (you're asked for the value), or label=value
    #[arg(long)]
    concealed: Vec<String>,
}

#[derive(Subcommand)]
enum KeyCmd {
    /// Add the security key plugged in (asks for the password once; the key needs a PIN)
    Add {
        /// What to call it, e.g. "blue yubikey"
        name: String,
    },
    /// The security keys added on this computer
    Ls,
    /// Stop a security key unlocking this computer
    Remove {
        #[arg(required_unless_present = "all")]
        name: Option<String>,
        /// Every key, even if the list of them is damaged
        #[arg(long, conflicts_with = "name")]
        all: bool,
    },
}

#[derive(Subcommand)]
enum SigninKeyCmd {
    /// Make the security key plugged in one that signing in needs (asks for the password)
    Add {
        /// What to call it, e.g. "blue yubikey"
        name: String,
    },
    /// The account's security keys for signing in, and how many recovery codes are left
    Ls,
    /// Stop a security key being needed to sign in; removing the last one turns the requirement off
    Remove { name: String },
    /// New recovery codes, replacing the old ones
    Codes,
    /// `on`: refuse the approval page, so only a key asked by the device signing in (the CLI,
    /// the browser extension, the apps) or a recovery code signs in; an iPad then needs a
    /// recovery code, except on Plaintext Cloud
    DirectOnly {
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
}

#[derive(Subcommand)]
enum AccountCmd {
    /// Accounts on this computer; * marks the one used by default
    Ls,
    /// Use this account by default
    Use { account: String },
    /// Sign out and forget this account's Secret Key on this computer
    Remove { account: String },
    /// Delete the account you're signed in to from its server, for good
    Delete,
    /// Your plan on a hosted server, and where to pay for it
    Plan,
    /// Your server's notice, such as a coming change to its terms; --ok stops every device showing it
    Notice {
        #[arg(long)]
        ok: bool,
    },
}

#[derive(Subcommand)]
enum TagCmd {
    /// Each tag with how many items have it, per vault (archived ones too)
    Ls {
        #[arg(long)]
        vault: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Rename a tag on every item that has it, in --vault or every vault you may edit; onto a tag that exists, the two become one
    Rename {
        from: String,
        to: String,
        #[arg(long)]
        vault: Option<String>,
    },
    /// Take a tag off every item that has it, in --vault or every vault you may edit
    Rm {
        tag: String,
        #[arg(long)]
        vault: Option<String>,
    },
}

#[derive(Subcommand)]
enum VaultCmd {
    /// Your vaults
    Ls,
    Create { name: String },
    Rename { vault: String, name: String },
    /// Who has access, with fingerprints
    Members { vault: String },
    /// Give someone access: --role reader|writer|owner, --expires 30d
    Share {
        vault: String,
        user: String,
        #[arg(long, default_value = "writer")]
        role: String,
        #[arg(long)]
        expires: Option<String>,
    },
    /// Remove someone and replace the vault key
    Revoke { vault: String, user: String },
    /// Stop using a vault (your agents leave it too), even one this device can't open (give its full id); deletes it if nobody else uses it
    Leave { vault: String },
    /// Who read or wrote what (owners)
    Audit { vault: String },
    /// Show this device's changes to a vault that haven't reached the server;
    /// with --yes, drop them and download the vault again
    Reset {
        vault: String,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum UserCmd {
    /// Everyone on this server
    Ls,
    /// An invite code for someone new (admins)
    Invite,
    /// Show a user's fingerprint; with --yes, mark it verified after comparing.
    /// With --fingerprint (theirs, as they read it to you), verify against that:
    /// it also replaces keys the server had substituted for theirs.
    Verify {
        user: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        fingerprint: Option<String>,
    },
    /// Stop an account (admins, or the owner of an agent)
    Disable { user: String },
    /// Turn a disabled account back on (admins). Its agents stay off; its
    /// cancelled subscriptions, team and child agents don't come back.
    Enable { user: String },
    /// Set a person's plan on a hosted server (admins): once it lapses their
    /// account is read-only. --remove gives them the server's quota for good.
    Plan {
        user: String,
        /// What the apps call it
        #[arg(long, default_value = "personal")]
        name: String,
        /// Megabytes it may store (default: the server's quota)
        #[arg(long, value_parser = clap::value_parser!(u64).range(..=(i64::MAX >> 20) as u64))]
        quota_mb: Option<u64>,
        /// How long until it lapses: 30d, 52w (default: never)
        #[arg(long)]
        expires: Option<String>,
        /// Take their plan away
        #[arg(long, conflicts_with_all = ["name", "quota_mb", "expires"])]
        remove: bool,
    },
}

#[derive(Subcommand)]
enum TeamCmd {
    /// Make a team you own, for your family or team; you take a seat too
    Create {
        name: String,
        /// How many people it pays for, you included
        #[arg(long, default_value_t = 1)]
        seats: u32,
    },
    /// Invite someone with an account here by username, or with --code someone new
    Invite {
        #[arg(required_unless_present = "code")]
        user: Option<String>,
        /// An invite code that also signs them up (and verifies both of you)
        #[arg(long, conflicts_with = "user")]
        code: bool,
    },
    /// Take an invite back
    Uninvite { user: String },
    /// Join a team that invited you (its name or id; needed if several did)
    Join { team: Option<String> },
    /// Say no to a team's invite
    Decline { team: Option<String> },
    /// Take someone out of your team. With --vaults, also out of the vaults you own that list them (with a new key)
    Remove {
        user: String,
        #[arg(long)]
        vaults: bool,
    },
    /// Leave your team: it stops paying for your plan
    Leave,
    /// Change how many people your team pays for (charged or credited at once)
    Seats { seats: u32 },
    /// Hand your team to another member
    Owner { user: String },
    /// Delete your team: its subscription is cancelled
    Delete {
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum AgentCmd {
    /// Create an agent; optionally give it access to vaults right away
    Create {
        name: String,
        /// A vault, as VAULT or VAULT:LEVEL (repeat for more). LEVEL is what it may see (names, use or see), then what
        /// it may change (none, add, edit or delete), joined by +, and optionally :tag1,tag2 to limit it to items
        /// with those tags: CI:use+add, Imported:names+delete, Prod:use:deploy. Add +ask to have each of its sessions
        /// wait for your approval in your Inbox before it gets anything from that vault: CI:use+ask. With names only,
        /// add +compare to show it a fingerprint of each value, never the value, so it can tell which items share one:
        /// Imported:names+delete+compare
        #[arg(long)]
        vault: Vec<String>,
        /// For a plain VAULT: reader (see, none: the default) or writer (see+delete)
        #[arg(long)]
        role: Option<String>,
        /// For a plain VAULT: an organizer (names+delete), marked as one in its keyring too; see `plaintext mcp --help`
        /// for how to run it locked down
        #[arg(long, conflicts_with = "role")]
        organize: bool,
        #[arg(long)]
        expires: Option<String>,
    },
    /// Show what an agent may do in each of your vaults, or change it: --vault VAULT:LEVEL as for `create` (its tags
    /// stay unless given; VAULT:LEVEL: with none after the colon takes them away)
    /// (taking away its changes gives the vault a new key; `plaintext vault revoke VAULT NAME` takes the vault away)
    Access {
        name: String,
        #[arg(long)]
        vault: Vec<String>,
        /// 30d, 52w, or never; without it, each vault's end stays as it was (needed where it has no access now)
        #[arg(long)]
        expires: Option<String>,
    },
    /// Child agents: an agent makes one that can read only a few of its items, from a vault of copies of its own
    #[command(subcommand)]
    Child(ChildCmd),
}

#[derive(Subcommand)]
enum ChildCmd {
    /// As an agent, make child agent PARENT.NAME that can read only these items. Its key is saved where --save-to
    /// says and never printed to a terminal; it works like any agent key (PLAINTEXT_AGENT_KEY, run, mcp)
    Create {
        name: String,
        /// An item, as pt://Vault/Item (repeat for more)
        #[arg(long, required = true)]
        item: Vec<String>,
        /// What it may do with them: names, use (secrets go into commands, never shown) or see. At most, and by
        /// default, what you may
        #[arg(long)]
        level: Option<String>,
        /// At most, and by default, your own access's expiry
        #[arg(long)]
        expires: Option<String>,
        /// keychain:SERVICE/ACCOUNT, file:PATH (a new file, readable only by you), or - for standard output, only
        /// when that's a pipe (never where a model reads it)
        #[arg(long)]
        save_to: String,
    },
    /// Your child agents (as an agent), or your agents' (as a person)
    Ls,
    /// Remove a child agent for good: its key stops working and its vault of copies is deleted
    Rm { name: String },
}

/// `VAULT` (with `plain`'s levels) or `VAULT:LEVEL` (`AgentCmd::Create`).
fn vault_policy(s: &S, spec: &str, plain: &str) -> Res<(Hex, Policy)> {
    if let Ok(v) = s.vault(spec) {
        return Ok((v, Policy::parse(plain)?));
    }
    let (v, level) = spec.split_once(':').ok_or_else(|| format!("no vault {spec}"))?;
    Ok((s.vault(v)?, Policy::parse(level)?))
}

/// Whether this is the plaintext snap (not just `SNAP`, which classic snaps pass on to what they start).
fn in_snap() -> bool {
    std::env::var_os("SNAP_NAME").is_some_and(|n| n == "plaintext")
}

/// Why a command didn't start. In the snap, commands run inside it, so a system program is missing there.
pub fn spawn_error(prog: &str, e: std::io::Error) -> Box<dyn std::error::Error> {
    if e.kind() == std::io::ErrorKind::NotFound && in_snap() {
        format!("{prog} isn't in the snap: commands run inside it and can't see your system's programs. Plaintext's other Linux packages can run them.").into()
    } else {
        e.into()
    }
}

fn main() {
    if let Err(e) = run(Cli::parse()) {
        note!("plaintext: {e}");
        // snapd doesn't connect the snap to the keyring by itself.
        if in_snap() && ["Platform failure", "platform storage"].iter().any(|m| e.to_string().contains(m)) {
            note!("The snap can reach your keyring once you run: sudo snap connect plaintext:password-manager-service");
        }
        std::process::exit(1);
    }
}

pub fn duration(s: &str) -> Res<u64> {
    let (n, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let too_long = || format!("duration {s} is too long");
    // All digits, so it fails only when empty or too big.
    let n: u64 = n.parse().map_err(|_| if n.is_empty() { format!("bad duration {s}; use e.g. 30m, 12h, 7d") } else { too_long() })?;
    let unit = match unit {
        "m" => 60,
        "h" | "" => 3600,
        "d" => 86400,
        "w" => 7 * 86400,
        _ => return Err(format!("bad duration {s}; use e.g. 30m, 12h, 7d").into()),
    };
    // Room to add it to now and still fit the server's i64 timestamps.
    Ok(n.checked_mul(unit).filter(|d| *d <= i64::MAX as u64 / 2).ok_or_else(too_long)?)
}

fn role(s: &str) -> Res<Role> {
    Ok(serde_json::from_value(serde_json::Value::String(s.into())).map_err(|_| "role is reader, writer or owner")?)
}

fn password_twice() -> Res<Zeroizing<String>> {
    let a = Zeroizing::new(rpassword::prompt_password("New password: ")?);
    let b = Zeroizing::new(rpassword::prompt_password("Again: ")?);
    if *a != *b {
        return Err("the passwords don't match".into());
    }
    if tools::strength_bits(&a) < 50.0 {
        note!("That password is on the weak side. Your Secret Key still protects you if the server is breached, but not if someone steals this device.");
    }
    Ok(a)
}

fn vault_opt(s: &S, v: &Option<String>) -> Res<Option<Hex>> {
    Ok(v.as_deref().map(|v| s.vault(v)).transpose()?)
}

/// With names only, a value it chose could be compared with the others' (`find_duplicates`, a merge's "(from …)"
/// fields and notes), so it may set only what it sees there, and a password only generated.
fn chosen_password(s: &S, vid: &Hex, f: &Fields) -> Res<()> {
    let chose = f.password || f.totp || f.notes.is_some() || !f.field.is_empty() || !f.concealed.is_empty();
    if chose && s.policy(vid).contents == Contents::Names {
        return Err(format!(
            "{} sees names only in {}: it may set the title, username, URLs and tags there, and --generate makes a password without it seeing it",
            s.username(),
            s.vaults[vid].meta.name
        )
        .into());
    }
    Ok(())
}

fn apply_fields(item: &mut Item, f: &Fields) -> Res<()> {
    if let Some(k) = &f.kind {
        item.kind = k.clone();
    }
    if let Some(u) = &f.username {
        item.username = u.clone();
    }
    if f.password {
        item.password = ask_secret("Password: ")?.to_string();
    }
    if f.generate {
        item.password = tools::generate(&Recipe::default());
    }
    if !f.url.is_empty() {
        item.urls = f.url.clone();
    }
    if let Some(n) = &f.notes {
        item.notes = n.clone();
    }
    if f.conceal_notes || f.no_conceal_notes {
        item.conceal_notes = f.conceal_notes;
    }
    if f.totp {
        set_totp(item, &ask_secret("One-time password secret or otpauth:// URI (empty removes it): ")?)?;
    }
    if !f.tag.is_empty() {
        item.tags = f.tag.clone();
    }
    for (list, kind) in [(&f.field, "text"), (&f.concealed, "concealed")] {
        for kv in list {
            let asked;
            let (label, value) = match kv.split_once('=') {
                Some(lv) => lv,
                None if kind == "concealed" => {
                    asked = ask_secret(&format!("{kv}: "))?;
                    (kv.as_str(), asked.as_str())
                }
                None => return Err("fields are label=value".into()),
            };
            let fields = &mut item.sections.iter_mut().find(|s| s.title.is_empty()).map(|s| &mut s.fields);
            let field = Field { label: label.into(), kind: kind.into(), value: value.into(), ..Default::default() };
            match fields {
                Some(fs) => {
                    fs.retain(|x| x.label != label);
                    fs.push(field);
                }
                None => item.sections.push(Section { title: String::new(), fields: vec![field] }),
            }
        }
    }
    Ok(())
}

/// What `get` prints for notes hidden until revealed, without --reveal.
const HIDDEN_NOTES: &str = "(hidden, --reveal to show)";

/// Notes hidden until revealed leave `get` as a placeholder, or out of `--json`
/// altogether. Earlier versions' notes go too, all of them when the item's are
/// hidden (they hold the same text), else those that were hidden at the time.
fn hide_notes(it: &mut Item, json: bool) {
    for v in &mut it.history {
        if let Some(o) = v.as_object_mut()
            && (it.conceal_notes || o.get("conceal_notes") == Some(&serde_json::Value::Bool(true)))
        {
            o.remove("notes");
        }
    }
    if it.conceal_notes {
        it.notes = if json || it.notes.is_empty() { String::new() } else { HIDDEN_NOTES.into() };
    }
}

fn show(item: &Item, vault: &str) {
    say!("{}  ({}, in {vault})", item.title, if item.kind.is_empty() { "item" } else { &item.kind });
    let row = |k: &str, v: &str| {
        if !v.is_empty() {
            say!("  {k:<12} {v}");
        }
    };
    row("username", &item.username);
    row("password", &item.password);
    for u in &item.urls {
        row("url", u);
    }
    if let Some((code, left)) = tools::totp(&item.totp, now()) {
        row("one-time", &format!("{code} ({left}s)"));
    }
    for s in &item.sections {
        if !s.title.is_empty() {
            say!("  [{}]", s.title);
        }
        for f in &s.fields {
            row(&f.label, &f.value);
        }
    }
    row("tags", &item.tags.join(", "));
    for f in &item.files {
        row("file", &format!("{} ({} bytes)", f.name, f.size));
    }
    if !item.passkeys.is_empty() {
        row("passkeys", &item.passkeys.iter().map(|p| p.rp_id.as_str()).collect::<Vec<_>>().join(", "));
    }
    if let Some(n) = item.extra.get("bitwarden_passkeys").and_then(|v| v.as_array()).map(Vec::len) {
        row("passkeys", &format!("{n} from Bitwarden that couldn't be imported (see `plaintext get ITEM --json`)"));
    }
    if let Some(n) = item.extra.get("cxf_credentials").and_then(|v| v.as_array()).map(Vec::len) {
        row("not imported", &format!("{n} from Credential Exchange that couldn't be read (see `plaintext get ITEM --json`)"));
    }
    row("notes", &item.notes);
}

/// The items Plaintext's own commands and MCP tools read in this run, by vault (no item: it listed them), for the
/// agent's report to its owner (`report`).
static USED: std::sync::Mutex<std::collections::BTreeMap<Hex, std::collections::BTreeSet<Hex>>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

pub fn used(vault: Hex, item: Option<Hex>) {
    let mut u = USED.lock().unwrap_or_else(|e| e.into_inner());
    let set = u.entry(vault).or_default();
    set.extend(item);
}

/// Tell an agent's owner, in each vault's log, what `tool` read there (`Session::report_use`), and forget it; a tool
/// not in `AUDIT_TOOLS` only forgets. Best effort: it never fails a command.
pub fn report(s: &S, tool: &str) {
    let used = std::mem::take(&mut *USED.lock().unwrap_or_else(|e| e.into_inner()));
    if !plaintext_client::plaintext_core::api::AUDIT_TOOLS.contains(&tool) {
        return;
    }
    for (v, items) in used {
        let _ = s.report_use(&v, tool, &items.into_iter().collect::<Vec<_>>());
    }
}

/// Every vault, or `vault`, as read by a listing.
pub fn used_vaults(s: &S, vault: Option<&Hex>) {
    for v in s.vaults.keys().filter(|v| vault.is_none_or(|w| w == *v)) {
        used(*v, None);
    }
}

/// Resolve `pt://Vault/Item/field` (item by title or id; field by label).
/// A pt:// reference's value, where the agent's policy lets it `use` (`Contents::Use`) or `see` secrets.
pub fn resolve(s: &S, reference: &str, min: Contents) -> Res<String> {
    let rest = reference.strip_prefix("pt://").ok_or("references look like pt://Vault/Item/field")?;
    // Vault names have no slash; the field is the last segment; titles may contain '/'.
    let (vault, rest) = rest.split_once('/').ok_or("references look like pt://Vault/Item/field")?;
    let (item, field) = rest.rsplit_once('/').ok_or("references look like pt://Vault/Item/field")?;
    let vid = s.vault(vault)?;
    s.need(&vid, min, Changes::None)?;
    let (_, iid, it) = s.one(item, Some(&vid))?;
    used(vid, Some(iid));
    if field.eq_ignore_ascii_case("totp") || field.eq_ignore_ascii_case("otp") {
        return Ok(tools::totp(&it.totp, now()).ok_or("no one-time code on that item")?.0);
    }
    Ok(it.field(field).filter(|v| !v.is_empty()).ok_or(format!("no field {field} on {item}"))?.to_string())
}

fn run(cli: Cli) -> Res<()> {
    if let Some(a) = cli.account {
        let _ = state::PICK.set(a);
    }
    match cli.cmd {
        Cmd::Signup { server, username, invite } => {
            let cfg = Config { server: server.trim_end_matches('/').into(), username: username.clone() };
            let http = state::http(&cfg.server)?;
            let pw = password_twice()?;
            let (sk, s) = Session::signup(http, &username, &pw, invite.as_deref(), &state::device())?;
            // The account exists now: show its Secret Key before anything else can fail.
            say!("Your Secret Key: {}\n", sk.encode());
            say!("Write it down with your server address ({}) and keep it somewhere safe.", cfg.server);
            say!("You need it with your password to sign in on a new device, and nobody can recover it for you.\n");
            state::save_config(&cfg)?;
            state::save_secret_key(&cfg, &sk)?;
            let mut s = s.map_err(|e| {
                format!(
                    "account created, but signing in failed: {e}; run `plaintext signin` \
                     (if it keeps failing, the server's PLAINTEXT_URL may not match the address you use)"
                )
            })?;
            state::remember(&cfg, &s, false)?;
            say!("Welcome, {username}.{}", if s.admin { " You're this server's admin." } else { "" });
            say!("Your Secret Key is saved on this computer.\nYour fingerprint: {}", s.me().fingerprint());
            // Best effort: the account is made either way. Not saved on failure, so a
            // copy that didn't reach the server never goes out later.
            match s.save_account_login(&cfg.server, &pw, &sk.encode(), None) {
                Ok(_) => {
                    let _ = state::save(&s);
                    say!("A login for this account, with your Secret Key, is in your Account vault. Keep the Secret Key outside it too: a copy in the vault can't open the vault.");
                }
                Err(e) => note!("\nCouldn't save a login for this account in your Account vault ({e}). Your account is ready anyway."),
            }
            // Checked after the account exists, so a mismatch never costs the Secret Key.
            if let Some(e) = invite.as_deref().filter(|c| c.contains('.')).and_then(|c| s.trust_inviter(c).err()) {
                note!("\nWarning: couldn't confirm who invited you ({e}).");
                note!("The server showed keys for them that don't match your invite code. Someone may be listening in.");
                note!("Don't share anything with them until you've compared fingerprints in person: `plaintext user verify NAME --fingerprint ...`.");
            }
        }
        Cmd::Signin { server, username: _, qr: true } => {
            let server = server.map(|s| s.trim_end_matches('/').to_string()).or(state::load_config().ok().map(|c| c.server)).ok_or("--server is needed the first time")?;
            let (username, sk) = scanned(&server)?;
            let cfg = Config { server, username };
            // Saved only once it signed in: someone who glimpsed the code could answer first with another key.
            let s = state::sign_in_with(&cfg, &sk)?;
            state::save_secret_key(&cfg, &sk)?;
            state::save_config(&cfg)?;
            say!("Signed in as {} until you run `plaintext lock` (or 12 hours pass).", s.username());
        }
        Cmd::Signin { server, username, qr: false } => {
            let old = state::load_config().ok();
            let cfg = Config {
                server: server.map(|s| s.trim_end_matches('/').into()).or(old.as_ref().map(|c| c.server.clone())).ok_or("--server is needed the first time")?,
                username: username.or(old.map(|c| c.username)).ok_or("--username is needed the first time")?,
            };
            let s = state::sign_in(&cfg)?;
            state::save_config(&cfg)?;
            say!("Signed in as {} until you run `plaintext lock` (or 12 hours pass).", s.username());
        }
        Cmd::Unlock => {
            let s = state::open()?;
            say!("Unlocked as {} in this terminal until you run `plaintext lock` (or 12 hours pass).", s.username());
            if app::could_pair() {
                say!("Tip: run `plaintext pair` to unlock through the Plaintext app on this computer next time.");
            }
        }
        Cmd::Pair { remove: false } => {
            app::pair()?;
            say!("Paired. `plaintext unlock` now asks the Plaintext app.");
        }
        Cmd::Pair { remove: true } => {
            say!("{}", if app::unpair()? { "Unpaired. If the app wasn't running, also remove the CLI in its Settings, under Browsers and the CLI." } else { "This CLI isn't paired with the app." });
        }
        Cmd::Key(k) => key_cmd(k)?,
        Cmd::SigninKey(k) => signin_key_cmd(k)?,
        Cmd::Lock => {
            state::forget(&state::load_config()?, false)?;
            say!("Locked.");
        }
        Cmd::Whoami => {
            let s = state::open_account()?;
            say!("{}{}  fingerprint {}", s.username(), if s.admin { " (admin)" } else if s.keyring.organizer { " (organizer agent)" } else { "" }, s.me().fingerprint());
        }
        Cmd::Ls { query, vault, json, deleted } => {
            let s = state::open()?;
            let v = vault_opt(&s, &vault)?;
            let mut rows: Vec<(Hex, Hex, &Item)> = match &query {
                Some(q) => s.find_in(q, v.as_ref(), deleted),
                None => s.items(v.as_ref(), deleted).collect(),
            };
            rows.sort_by_key(|(_, _, i)| i.title.to_lowercase());
            used_vaults(&s, v.as_ref());
            report(&s, "cli:ls");
            if json {
                let out: Vec<_> = rows
                    .iter()
                    .map(|(vid, id, i)| {
                        let mut row = serde_json::json!({"id": id, "vault": s.vaults[vid].meta.name, "title": i.title, "kind": i.kind, "username": i.username, "urls": i.urls});
                        // An agent that may compare values there (DESIGN "Agents"): each value's fingerprint, by field label.
                        if s.policy(vid).compare {
                            let (mut fps, fields) = plaintext_client::organize::fingerprints(&s.vaults[vid], i);
                            fps["fields"] = i.sections.iter().flat_map(|x| &x.fields).zip(fields).map(|(f, x)| serde_json::json!({"label": f.label, "fingerprint": x})).collect();
                            row["fingerprints"] = fps;
                        }
                        organize::with_history(row, i)
                    })
                    .collect();
                say!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                for (vid, id, i) in rows {
                    say!("{}  {:<32} {:<24} {}", &id.to_string()[..8], i.title, i.username, s.vaults[&vid].meta.name);
                }
            }
        }
        Cmd::Get { item, field, vault, json, reveal } => {
            let s = state::open()?;
            let (vid, id, mut it) = s.one(&item, vault_opt(&s, &vault)?.as_ref())?;
            used(vid, Some(id));
            // An agent that may not see its values gets what MCP's get_item shows with names only: no value, history
            // masked, fingerprints where it may compare values (DESIGN "Agents").
            if json && field.is_none() && !reveal && s.policy(&vid).contents < Contents::See {
                say!("{}", serde_json::to_string_pretty(&organize::blind(&id, &s.vaults[&vid].meta.name, &it, s.policy(&vid).compare.then(|| &s.vaults[&vid])))?);
                report(&s, "cli:get");
                return Ok(());
            }
            s.need(&vid, Contents::See, Changes::None)?;
            report(&s, "cli:get");
            // has_history and versions as every level shows them, from the item before its hidden notes are taken out.
            let history = organize::with_history(serde_json::json!({}), &it);
            if !reveal && field.is_none() {
                hide_notes(&mut it, json);
            }
            match (field, json) {
                (Some(f), _) => say!("{}", resolve(&s, &format!("pt://{}/{}/{f}", vid, it.title), Contents::See)?),
                (None, true) => {
                    // The whole item, values and all (its own password_history is the passwords themselves).
                    let mut shown = serde_json::to_value(&it)?;
                    for k in ["has_history", "versions"] {
                        shown[k] = history[k].clone();
                    }
                    say!("{}", serde_json::to_string_pretty(&shown)?)
                }
                (None, false) => show(&it, &s.vaults[&vid].meta.name),
            }
        }
        Cmd::Read { reference } => {
            let s = state::open()?;
            let v = resolve(&s, &reference, Contents::See)?;
            report(&s, "cli:read");
            say!("{v}");
        }
        Cmd::Add { title, fields, vault } => {
            let mut s = state::open()?;
            let vid = match vault_opt(&s, &vault)? {
                Some(v) => v,
                None => s.default_vault()?,
            };
            let mut item = Item { kind: "login".into(), title, created: now_ms(), updated: now_ms(), ..Default::default() };
            chosen_password(&s, &vid, &fields)?;
            apply_fields(&mut item, &fields)?;
            s.within_tags(&vid, &mut item);
            let id = new_item_id();
            let r = s.put_item(&vid, id, item);
            kept(&s, r)?;
            say!("Added {} to {}.", &id.to_string()[..8], s.vaults[&vid].meta.name);
        }
        Cmd::Edit { item, title, fields, vault } => {
            let mut s = state::open()?;
            let (vid, id, old) = s.one(&item, vault_opt(&s, &vault)?.as_ref())?;
            let mut next = old.clone();
            next.history.clear();
            if let Some(t) = title {
                next.title = t;
            }
            chosen_password(&s, &vid, &fields)?;
            apply_fields(&mut next, &fields)?;
            let mut it = old;
            it.edit(next, now_ms());
            let r = s.put_item(&vid, id, it);
            kept(&s, r)?;
            say!("Saved.");
        }
        Cmd::Rm { item, vault, for_good } => {
            let mut s = state::open()?;
            let v = vault_opt(&s, &vault)?;
            if for_good {
                let (vid, id, it) = s.one_anywhere(&item, v.as_ref())?;
                let r = s.delete_item(&vid, id);
                kept(&s, r)?;
                say!("Deleted {} for good.", it.title);
            } else {
                let (vid, id, it) = s.one(&item, v.as_ref())?;
                let r = s.set_trashed(&vid, id, true);
                kept(&s, r)?;
                say!("Moved {} to Recently Deleted (plaintext restore {} brings it back within 30 days).", it.title, &id.to_string()[..8]);
            }
        }
        Cmd::Restore { item, vault } => {
            let mut s = state::open()?;
            let (vid, id, it) = s.one_in(&item, vault_opt(&s, &vault)?.as_ref(), true)?;
            let r = s.set_trashed(&vid, id, false);
            kept(&s, r)?;
            say!("Restored {}.", it.title);
        }
        Cmd::Generate { length, no_symbols, words, pin } => {
            let r = match (words, pin) {
                (Some(w), _) => Recipe::Memorable { words: w, separator: "-".into(), capitalize: false, number: false },
                (_, Some(p)) => Recipe::Pin { length: p },
                _ => Recipe::Random { length, digits: true, symbols: !no_symbols },
            };
            say!("{}", tools::generate(&r));
        }
        Cmd::Totp { item } => {
            let s = state::open()?;
            let (vid, id, it) = s.one(&item, None)?;
            s.need(&vid, Contents::See, Changes::None)?;
            let (code, left) = tools::totp(&it.totp, now()).ok_or("no one-time code on that item")?;
            used(vid, Some(id));
            report(&s, "cli:totp");
            say!("{code}  ({left}s left)");
        }
        Cmd::Watchtower { breaches, vault, json } => {
            let s = state::open()?;
            let http = breaches.then(|| Http::new(plaintext_client::BREACH_API));
            let rows = s.watchtower(vault_opt(&s, &vault)?.as_ref(), http.as_ref())?;
            if json {
                say!("{}", serde_json::to_string_pretty(&rows)?);
            }
            for r in rows.iter().filter(|_| !json) {
                let f: Vec<&str> = r["flags"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_str).map(|f| if f == "no_two_factor" { "no 2FA code saved" } else { f }).collect();
                say!("{:<32} {:<12} {}", r["title"].as_str().unwrap_or_default(), r["vault"].as_str().unwrap_or_default(), f.join(", "));
            }
        }
        Cmd::Tag(TagCmd::Ls { vault, json }) => {
            let s = state::open()?;
            let v = vault_opt(&s, &vault)?;
            let mut rows: Vec<(&str, &str, usize)> = vec![];
            for (vid, meta) in s.vaults.iter().filter(|(id, _)| v.is_none_or(|w| w == **id)).map(|(id, x)| (id, &x.meta)) {
                rows.extend(plaintext_client::organize::tag_counts(s.items(Some(vid), false).map(|(_, _, i)| i)).into_iter().map(|(t, n)| (t, meta.name.as_str(), n)));
            }
            rows.sort_by_key(|(t, v, _)| (t.to_lowercase(), *t, *v));
            if json {
                say!("{}", serde_json::to_string_pretty(&rows.iter().map(|(t, v, n)| serde_json::json!({"tag": t, "vault": v, "items": n})).collect::<Vec<_>>())?);
            } else {
                for (t, v, n) in rows {
                    say!("{t:<32} {v:<16} {n}");
                }
            }
        }
        Cmd::Tag(TagCmd::Rename { from, to, vault }) => retag(&from, Some(&to), &vault)?,
        Cmd::Tag(TagCmd::Rm { tag, vault }) => retag(&tag, None, &vault)?,
        Cmd::Account(a) => account_cmd(a)?,
        Cmd::Vault(v) => vault_cmd(v)?,
        Cmd::Wallet(w) => wallet::run(w)?,
        Cmd::User(u) => user_cmd(u)?,
        Cmd::Team { cmd } => team_cmd(cmd)?,
        Cmd::Agent(AgentCmd::Create { name, vault, role: r, organize, expires }) => {
            let plain = match (organize, r.as_deref()) {
                (true, _) => "names+delete",
                (_, None | Some("reader")) => "see",
                (_, Some("writer")) => "see+delete",
                _ => return Err("role is reader or writer; for more, give the vault as VAULT:LEVEL".into()),
            };
            if r.is_some() && vault.iter().any(|v| v.contains(':')) {
                return Err("--role is for a plain VAULT; VAULT:LEVEL says it all (such as CI:see+edit)".into());
            }
            let mut s = state::open()?;
            let exp = expires.as_deref().map(duration).transpose()?.map(|d| now() + d);
            // Checked before the account exists (and by `new_agent_with`): an agent whose key was never shown is just litter.
            let grants = vault.iter().map(|v| vault_policy(&s, v, plain)).collect::<Res<Vec<_>>>()?;
            let key = if grants.is_empty() {
                let (key, saved) = if organize { s.create_organizer(&name)? } else { s.create_agent(&name)? };
                // Keep its pin here too: an upload that failed goes out with the next one.
                let _ = state::save(&s);
                (key.encode(), saved.err().map(|e| e.to_string()))
            } else {
                let r = s.new_agent_with(&name, &grants, organize, exp, |e| e.to_string())?;
                let _ = state::save(&s);
                r
            };
            say!("\nAgent key (shown once; store it in the agent's secret store):\n{}\n", key.0);
            if let Some(w) = key.1 {
                note!("warning: {w}");
            }
            for (vid, p) in &grants {
                say!("{name} in {}: {}{}.", s.vaults[vid].meta.name, p.summary(), if exp.is_some() { ", until it expires" } else { "" });
            }
            let server = state::load_config()?.server;
            if !grants.is_empty() && grants.iter().all(|(_, p)| p.contents == Contents::Names) {
                say!("Its tools never show it a password, code, note or field value, but its key can still open these vaults,");
                say!("so give the model only Plaintext's tools, with no shell or file access:");
                say!("  PLAINTEXT_SERVER={server} PLAINTEXT_AGENT_KEY=ptk_… claude -p \"Tidy up my vaults\" --tools \"\" --strict-mcp-config \\");
                say!("    --allowedTools mcp__plaintext --mcp-config '{{\"mcpServers\":{{\"plaintext\":{{\"command\":\"plaintext\",\"args\":[\"mcp\"]}}}}}}'");
            } else {
                say!("Use it with:\n  PLAINTEXT_SERVER={server} PLAINTEXT_AGENT_KEY=ptk_… plaintext run -- your-command");
            }
        }
        Cmd::Agent(AgentCmd::Access { name, vault, expires }) => {
            let mut s = state::open()?;
            // All checked before any access is changed (sharing Personal may first move the account's own login out of
            // it, with a new key: DESIGN "The account's own login"). Without --expires, an end it has there stays; one that has passed, or a
            // vault it isn't in now (an owner's sync takes ended ones out of the roster), needs it said again.
            let mut plan = Vec::new();
            for spec in &vault {
                if s.vault(spec).is_ok() || !spec.contains(':') {
                    return Err(format!("say what {name} may do there: {spec}:LEVEL, such as {spec}:use+add").into());
                }
                let (vid, mut p) = vault_policy(&s, spec, "")?;
                s.ready_to_share(&vid, &name)?;
                // Its tags stay unless the spec says them (VAULT:LEVEL: with none takes them away).
                let now_has = s.vaults[&vid].roster.as_ref().and_then(|r| r.members.iter().find(|m| m.username == name)).and_then(|m| m.policy.clone());
                if !spec.split_once(':').is_some_and(|(_, l)| l.contains(':'))
                    && let Some(was) = now_has
                {
                    p.tags = was.tags;
                }
                let exp = match expires.as_deref() {
                    None => match s.vaults[&vid].roster.as_ref().and_then(|r| r.members.iter().find(|m| m.username == name)) {
                        Some(m) if m.expires.is_none_or(|e| e > now()) => m.expires,
                        _ => return Err(format!("{name} has no access to {} now: say how long it gets with --expires (or --expires never)", s.vaults[&vid].meta.name).into()),
                    },
                    Some("never") => None,
                    Some(d) => Some(now() + duration(d)?),
                };
                plan.push((vid, p, exp));
            }
            for (vid, p, exp) in plan {
                s.set_agent_access(&vid, &name, p, exp)?;
            }
            state::save(&s)?;
            let ag = s.agents()?.into_iter().find(|a| a.name == name).ok_or_else(|| format!("{name} isn't one of your agents"))?;
            if ag.access.is_empty() {
                say!("{name} has no vaults of yours.");
            }
            for x in &ag.access {
                say!("{:<24} {}{}", x.vault_name, x.policy.summary(), x.expires.map(|e| format!(", until {}", local_day(e))).unwrap_or_default());
            }
        }
        Cmd::Agent(AgentCmd::Child(ChildCmd::Create { name, item, level, expires, save_to })) => {
            // Checked before the child exists: one whose key went nowhere is litter.
            let d = child::dest(&save_to, true)?;
            let mut s = state::open()?;
            let (name, went) = child::create(&mut s, &name, &item, level.as_deref(), expires.as_deref(), &d)?;
            note!("Made {name}; its key is in the {went}. Use it as PLAINTEXT_AGENT_KEY with plaintext run or plaintext mcp.");
        }
        Cmd::Agent(AgentCmd::Child(ChildCmd::Ls)) => {
            // A parent reads a child vault only in a session let into the vaults its copies come from that ask first,
            // so this waits for its owner as other commands do.
            let s = state::open()?;
            let kids = if s.keyring.owner.is_some() { s.children()? } else { s.agents()?.into_iter().flat_map(|a| a.children).collect() };
            if kids.is_empty() {
                say!("No child agents.");
            }
            for k in kids {
                let level = match k.level {
                    Contents::Names => "names only",
                    Contents::Use => "uses without seeing",
                    Contents::See => "sees contents",
                };
                let exp = k.expires.map(|e| format!(", until {}", import::days_to_date((e / 86400) as i64))).unwrap_or_default();
                let used = k.last_active.map_or("never used".to_string(), |t| format!("last used {}", import::days_to_date((t / 86400) as i64)));
                let ask = if k.ask { ", asks first" } else { "" };
                say!("{}  {level}{ask}{exp}, {used}: {}", k.name, k.items.join(", "));
            }
        }
        Cmd::Agent(AgentCmd::Child(ChildCmd::Rm { name })) => {
            let mut s = state::open_now()?;
            state::done(&s);
            // An agent may leave out its own name and the dot.
            let me = s.username().to_string();
            let name = if s.keyring.owner.is_some() && !name.starts_with(&format!("{me}.")) { format!("{me}.{name}") } else { name };
            s.remove_child(&name)?;
            say!("Removed {name}: its key stopped working and its vault of copies is gone.");
        }
        Cmd::Send { item, to, expires } => {
            let mut s = state::open()?;
            let (vid, _, it) = s.one(&item, None)?;
            s.need(&vid, Contents::See, Changes::None)?;
            let exp = expires.as_deref().map(duration).transpose()?.map(|d| now() + d);
            s.send(&to, &Content::Item(Box::new(it.clone())), exp)?;
            say!("Sent {} to {to}. {to}'s fingerprint: {}", it.title, s.fingerprint(&to).unwrap_or_default());
        }
        Cmd::Link { item, expires, views } => {
            let s = state::open()?;
            let (vid, _, it) = s.one(&item, None)?;
            s.need(&vid, Contents::See, Changes::None)?;
            let cfg = state::load_config()?;
            say!("{}", s.create_link(&std::env::var("PLAINTEXT_LINK_PAGE").unwrap_or_else(|_| plaintext_client::LINK_PAGE.into()), &cfg.server, &it, now() + duration(&expires)?, views)?);
            if !it.files.is_empty() || !it.passkeys.is_empty() || it.extra.contains_key("bitwarden_passkeys") || it.extra.contains_key("cxf_credentials") {
                note!("Attachments and passkeys aren't included in share links.");
            }
        }
        Cmd::Inbox { save, vault, delete } => {
            let mut s = state::open()?;
            let inbox = s.inbox()?;
            for (from, r) in &inbox {
                match r {
                    Ok((m, Content::Item(it))) => {
                        let id = m.id.to_string();
                        if save.as_deref().is_some_and(|x| id.starts_with(x)) {
                            let vid = match vault_opt(&s, &vault)? {
                                Some(v) => v,
                                None => s.default_vault()?,
                            };
                            if s.policy(&vid).contents == Contents::Names {
                                // Its values would be compared there with ones it can't see (as `add` refuses).
                                return Err(format!("{} sees names only in {}: save it in a vault where it may see or use contents", s.username(), s.vaults[&vid].meta.name).into());
                            }
                            let mut it = (**it).clone();
                            // An older app sends the whole item, from Recently Deleted too.
                            it.untrash();
                            s.within_tags(&vid, &mut it);
                            s.put_item(&vid, new_item_id(), it.clone())?;
                            s.delete_message(&m.id)?;
                            say!("Saved {} from {from}.", it.title);
                        } else {
                            say!("{}  item     from {from:<16} {}", &id[..8], it.title);
                        }
                    }
                    Ok((m, Content::Request(text))) => say!("{}  request  from {from:<16} {text}", &m.id.to_string()[..8]),
                    Err(e) => say!("?         unreadable from {from}: {e}"),
                }
                if let (Some(d), Ok((m, _))) = (&delete, r)
                    && m.id.to_string().starts_with(d.as_str())
                {
                    s.delete_message(&m.id)?;
                    say!("Deleted.");
                }
            }
            state::save(&s)?;
        }
        Cmd::Request { text, to } => {
            // Asking for access opens no vault, so it asks the owner nothing.
            let mut s = state::open_account()?;
            s.send(&to, &Content::Request(text), Some(now() + 7 * 86400))?;
            say!("Asked {to}.");
        }
        Cmd::Run { env_file, cmd } => {
            let s = state::open()?;
            let mut vars: Vec<(String, String)> = std::env::vars().collect();
            if let Some(f) = env_file {
                for line in std::fs::read_to_string(f)?.lines() {
                    if let Some((k, v)) = line.split_once('=').filter(|_| !line.trim_start().starts_with('#')) {
                        vars.push((k.trim().into(), v.trim().trim_matches('"').into()));
                    }
                }
            }
            let mut c = std::process::Command::new(&cmd[0]);
            c.args(&cmd[1..]);
            for (k, v) in vars {
                if v.starts_with("pt://") {
                    c.env(k, resolve(&s, &v, Contents::Use)?);
                } else {
                    c.env(k, v);
                }
            }
            c.env_remove("PLAINTEXT_AGENT_KEY");
            report(&s, "cli:run");
            std::process::exit(c.status().map_err(|e| spawn_error(&cmd[0], e))?.code().unwrap_or(1));
        }
        Cmd::Inject { input, output } => {
            let s = state::open()?;
            let mut tpl = String::new();
            match input {
                Some(f) => tpl = std::fs::read_to_string(f)?,
                None => {
                    std::io::stdin().read_to_string(&mut tpl)?;
                }
            }
            let mut out = String::new();
            let mut rest = tpl.as_str();
            while let Some(start) = rest.find("{{") {
                let end = rest[start..].find("}}").ok_or("unclosed {{")? + start;
                out.push_str(&rest[..start]);
                out.push_str(&resolve(&s, rest[start + 2..end].trim(), Contents::Use)?);
                rest = &rest[end + 2..];
            }
            out.push_str(rest);
            report(&s, "cli:inject");
            match output {
                Some(f) => write_private(std::path::Path::new(&f), out.as_bytes())?,
                None if std::io::IsTerminal::is_terminal(&std::io::stdout()) => print!("{}", clean(&out)),
                None => std::io::stdout().write_all(out.as_bytes())?,
            }
        }
        Cmd::Attach { item, file } => {
            let mut s = state::open()?;
            let (vid, id, it) = s.one(&item, None)?;
            // Checked before the upload, so a refused agent leaves no file behind.
            if s.keyring.owner.is_some() {
                s.need(&vid, Contents::Names, Changes::Edit)?;
            }
            // Where it compares values, a file it chose could be compared with the others' (as `add` refuses values).
            if s.policy(&vid).compare {
                return Err(format!("{} may compare values in {}, so it may not attach files there: its files could be compared with the others'", s.username(), s.vaults[&vid].meta.name).into());
            }
            let data = std::fs::read(&file)?;
            let name = std::path::Path::new(&file).file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
            attach(&mut s, &vid, id, it, &name, &data)?;
            state::save(&s)?;
            say!("Attached {name}.");
        }
        Cmd::Download { item, name, output } => {
            let s = state::open()?;
            let (vid, id, it) = s.one(&item, None)?;
            s.need(&vid, Contents::See, Changes::None)?;
            let f = it.files.iter().find(|f| f.name == name).ok_or("no attachment with that name")?;
            used(vid, Some(id));
            report(&s, "cli:download");
            // The name is whatever the item's author chose: never a path.
            let out = output.unwrap_or_else(|| plaintext_client::plaintext_core::item::safe_file_name(&f.name));
            write_private(std::path::Path::new(&out), &s.download_file(&vid, f)?)?;
            say!("Saved {out}.");
        }
        Cmd::Import { format, file, vault } => {
            // Agents keep nothing on the device, so a refused push would lose the import.
            if std::env::var("PLAINTEXT_AGENT_KEY").is_ok() {
                return Err("agents can't import; import as yourself and share the vault with the agent".into());
            }
            let mut s = state::open()?;
            let data = std::fs::read(&file)?;
            let imported = match format.as_str() {
                "1pux" => import::onepux(&data)?,
                "bitwarden" => import::bitwarden(&data)?,
                "cxf" => import::cxf(&data)?,
                _ => import::csv(&String::from_utf8_lossy(&data))?,
            };
            let unread = import::unread(&imported);
            let into = vault.as_deref().map(|v| s.vault(v)).transpose()?;
            let r = s.import(imported, into)?;
            let n = r.items;
            state::save(&s)?;
            if let Some(e) = r.upload_error {
                eprintln!("warning: {e}");
                say!("These attachments weren't uploaded; add them with `plaintext attach ITEM FILE`:");
                for f in &r.skipped {
                    say!("  {f}");
                }
            }
            if unread > 0 {
                let what = match (format == "cxf", unread == 1) {
                    (true, true) => "1 credential couldn't be imported: an attachment, whose contents don't come along, or a passkey or other kind Plaintext can't read.".to_string(),
                    (true, false) => format!("{unread} credentials couldn't be imported: attachments, whose contents don't come along, or passkeys and other kinds Plaintext can't read."),
                    (false, true) => "1 passkey couldn't be read.".to_string(),
                    (false, false) => format!("{unread} passkeys couldn't be read."),
                };
                say!("{what} {} kept as it was in its item's data (see `plaintext get ITEM --json`).", if unread == 1 { "It's" } else { "Each is" });
            }
            if format == "1pux" {
                say!("1Password's export file doesn't include passkeys. The Plaintext apps on iPhone and iPad (iOS 26) and Android can take them straight from 1Password (Credential Exchange); otherwise create new ones on the sites where you used them.");
            }
            if let Some(e) = r.sync_error {
                return Err(format!("{e}\nThe {n} items are saved on this device and go to the server with the next sync; don't import {file} again.").into());
            }
            if r.skipped.is_empty() {
                say!("Imported {n} items. Delete {file} now: it holds your passwords unencrypted.");
            } else {
                say!("Imported {n} items. Delete {file} once the attachments above are in: it holds your passwords unencrypted.");
            }
        }
        Cmd::Export { vault } => {
            let s = state::open()?;
            let v = vault_opt(&s, &vault)?;
            for vid in s.vaults.keys().filter(|id| v.is_none_or(|w| w == **id)) {
                s.need(vid, Contents::See, Changes::None)?;
            }
            let items: Vec<&Item> = s.items(v.as_ref(), false).map(|(_, _, i)| i).collect();
            say!("{}", serde_json::to_string_pretty(&import::to_bitwarden(&items))?);
        }
        Cmd::Passwd => {
            // The signup login isn't edited automatically (#1248).
            const REMIND_LOGIN: &str = "If your Account vault has a login for this Plaintext account, update its password there too.";
            let s = state::open()?;
            let cfg = state::load_config()?;
            let sk = state::secret_key(&cfg)?;
            let old = Zeroizing::new(rpassword::prompt_password("Current password: ")?);
            let new = password_twice()?;
            s.change_password(&plaintext_client::plaintext_core::crypto::derive(&old, &sk), &sk, &new)?;
            // Security keys keep working, after the new password once. Ended as its own, so that
            // when this terminal runs on one of their sessions, the trust the server kept stays.
            for k in seckey::load(&cfg).map(|k| k.keys).unwrap_or_default() {
                let _ = s.end_own_session(&k.session);
            }
            state::forget(&cfg, true).map_err(|e| format!("changed the password, but couldn't forget this terminal's session on this computer ({e}); run `plaintext lock`. {REMIND_LOGIN}"))?;
            say!("Password changed. Other devices need to sign in again. {REMIND_LOGIN}");
        }
        Cmd::Sessions { end } => {
            let s = state::open()?;
            if let Some(id) = end {
                s.end_session(&id)?;
                say!("Signed that device out.");
            }
            for d in s.sessions()? {
                say!("{}  {:<32} {}", d.id, d.device, if d.current { "(this one)" } else { "" });
            }
        }
        Cmd::Open { link } => {
            let frag = link.split_once('#').map(|(_, f)| f).ok_or("that's not a Plaintext share link")?;
            let (server_and_id, key) = frag.rsplit_once('/').ok_or("that's not a Plaintext share link")?;
            let (server, id) = server_and_id.rsplit_once('/').ok_or("that's not a Plaintext share link")?;
            let item = plaintext_client::open_link(&Http::new(server), &id.parse()?, key)?;
            // A link may open only once, so everything it holds is shown, hidden notes too.
            show(&item, "a share link");
        }
        Cmd::Mcp => mcp::serve()?,
        Cmd::Feedback => feedback()?,
    }
    Ok(())
}

/// `plaintext feedback`: the mail app with the email filled in (UI.md "Feedback"), else the address and details to paste.
fn feedback() -> Res<()> {
    use plaintext_client::plaintext_core::feedback::{About, feedback};
    let run = |cmd: &str, args: &[&str]| std::process::Command::new(cmd).args(args).output().ok().filter(|o| o.status.success());
    let os = match std::env::consts::OS {
        "macos" => format!("macOS {}", run("sw_vers", &["-productVersion"]).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()),
        "linux" => std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|r| r.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|v| v.trim_matches('"').to_string()))
            .unwrap_or_else(|| "Linux".into()),
        "windows" => "Windows".into(),
        os => os.into(),
    };
    // en_US.UTF-8 → en-US
    let language = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().map(|v| v.split(['.', '@']).next().unwrap_or("").replace('_', "-")).filter(|l| !l.is_empty() && l != "C" && l != "POSIX"))
        .unwrap_or_default();
    let servers = state::load_accounts().map(|a| a.accounts.into_iter().map(|c| c.server).collect()).unwrap_or_default();
    let f = feedback(&About { platform: "CLI".into(), version: env!("CARGO_PKG_VERSION").into(), os: os.trim().into(), device: std::env::consts::ARCH.into(), language, servers, ..Default::default() });
    // The opener keeps the terminal: with no mail app, xdg-open may hand the link to a text browser that asks there.
    let open = |cmd: &str, args: &[&str]| std::process::Command::new(cmd).args(args).status().is_ok_and(|s| s.success());
    let opened = match std::env::consts::OS {
        "macos" => open("open", &[&f.url]),
        // No shell in between, so the & in the link stays a character.
        "windows" => open("rundll32", &["url.dll,FileProtocolHandler", &f.url]),
        _ => open("xdg-open", &[&f.url]),
    };
    if opened && std::env::consts::OS != "windows" {
        say!("Opened your mail app with an email to Plaintext's developers. Write above the line and send it.");
    } else if opened {
        // rundll32 says nothing about whether a mail app took it.
        say!("Your mail app should open with an email to Plaintext's developers. If it doesn't, send your feedback to this address, with these details below it:\n\n{}", f.text);
    } else {
        say!("No mail app opened. Send your feedback to this address, with these details below it:\n\n{}\n{}", f.text, f.url);
    }
    Ok(())
}

/// `signin --qr`: a code in the terminal for a signed-in phone to scan (DESIGN "Signing in by showing a code"), then
/// the username and Secret Key it sends.
fn scanned(server: &str) -> Res<(String, plaintext_client::plaintext_core::crypto::SecretKey)> {
    let p = plaintext_client::Pairing::start(state::http(server)?, server, &state::device()).map_err(|e| match e {
        plaintext_client::Error::Server(404 | 405, _) => "this server can't show a sign-in code yet: its operator needs to update it".into(),
        e => e.to_string(),
    })?;
    let qr = qrcode::QrCode::new(p.code.encode()).map_err(|e| e.to_string())?;
    // Black on white whatever the terminal's colours, with the quiet zone the scanner needs.
    let drawn = qr.render::<qrcode::render::unicode::Dense1x2>().dark_color(qrcode::render::unicode::Dense1x2::Dark).light_color(qrcode::render::unicode::Dense1x2::Light).build();
    for line in drawn.lines() {
        eprintln!("\x1b[30;107m{line}\x1b[0m");
    }
    eprintln!("Scan this with a phone or tablet that's signed in to your account: Settings → the account → Add a device → Scan a code on the new device. Where that can't scan, paste this code there instead:\n{}\nWaiting…", p.code.encode());
    loop {
        match p.wait() {
            Ok(Some((username, sk))) => return Ok((username, plaintext_client::plaintext_core::crypto::SecretKey::parse(&sk)?)),
            Ok(None) => {}
            Err(plaintext_client::Error::Server(404, _)) => return Err("the code expired; run `plaintext signin --qr` again".into()),
            Err(plaintext_client::Error::Core(_)) => return Err("the answer to the code didn't come from a device that scanned it; run `plaintext signin --qr` again".into()),
            Err(e) => return Err(e.into()),
        }
    }
}

fn key_cmd(k: KeyCmd) -> Res<()> {
    let cfg = state::load_config()?;
    match k {
        KeyCmd::Add { name } => {
            let ask = &mut |m: &str| Ok(Zeroizing::new(rpassword::prompt_password(m)?));
            seckey::add(&cfg, &mut seckey::Hid::default(), &name, ask)?;
            say!("Added {name}. In a new terminal, `plaintext unlock` (or any command) now asks for its PIN and a touch instead of your password.");
            say!("Your password still works without it, and a new device still needs your password and Secret Key.");
        }
        KeyCmd::Ls => {
            let keys = seckey::load(&cfg)?.keys;
            if keys.is_empty() {
                say!("No security keys on this computer for {}. `plaintext key add` adds the one plugged in.", cfg.name());
            }
            for k in keys {
                say!("{}", k.name);
            }
        }
        KeyCmd::Remove { name, all } => {
            let ended: Vec<String> = match name {
                Some(name) => {
                    let k = seckey::remove(&cfg, &name)?;
                    say!("Removed {name} from this computer.");
                    vec![k.session]
                }
                None => {
                    let ids = match seckey::load(&cfg) {
                        Ok(k) => k.keys.into_iter().map(|k| k.session).collect(),
                        Err(_) => {
                            note!("Their sessions can't be told apart; end the \"(security key: …)\" ones with `plaintext sessions --end ID`.");
                            vec![]
                        }
                    };
                    seckey::clear(&cfg)?;
                    say!("Removed every security key from this computer.");
                    ids
                }
            };
            // End their server sessions too (unlocking first if nothing here can);
            // the copies that held them are gone either way.
            let end = || state::end_sessions(&cfg, ended.clone()).map_err(|e| format!("couldn't delete this terminal's ended session on this computer ({e}); run `plaintext lock`"));
            if !end()? && !(state::open().is_ok() && end()?) {
                note!("Couldn't end their sessions on the server ({}); they end on their own within 30 days, or with `plaintext sessions --end ID`.", ended.join(", "));
                if !all && state::stored_session(&cfg).is_some_and(|id| ended.contains(&id)) {
                    // This terminal runs on the removed key's session: let `lock` end it.
                    state::unkey(&cfg);
                }
            }
            if all {
                // Whatever this terminal runs on may be a key's that's gone now (or unknown, if the list was damaged).
                state::forget(&cfg, true).map_err(|e| format!("removed them, but couldn't lock this terminal ({e}); run `plaintext lock`"))?;
                say!("This terminal is locked.");
            }
        }
    }
    Ok(())
}

fn show_codes(codes: &[String]) {
    say!("\nRecovery codes, each good for one sign-in without a security key. They aren't shown again: keep them somewhere safe, apart from your keys.");
    for c in codes {
        say!("  {c}");
    }
}

fn signin_key_cmd(k: SigninKeyCmd) -> Res<()> {
    let cfg = state::load_config()?;
    let s = state::open()?;
    let ask = &mut |m: &str| Ok(Zeroizing::new(rpassword::prompt_password(m)?));
    match k {
        SigninKeyCmd::Add { name } => {
            let codes = seckey::add_for_sign_in(&cfg, &s, &mut seckey::Hid::default(), &name, ask)?;
            say!("Added {name}. Signing in to {} on a new device now needs a security key as well as your password and Secret Key.", cfg.name());
            say!("A device that asks the key itself asks once; after that it's remembered until your password is changed on another device, you sign that device out from another one while it's signed in (`plaintext sessions --end ID`), or it goes 90 days without signing in. One approved on the page is asked every time.");
            if !codes.is_empty() {
                show_codes(&codes);
            }
        }
        SigninKeyCmd::Ls => {
            let k = s.signin_keys()?;
            if k.keys.is_empty() {
                say!("Signing in to {} needs no security key. `plaintext signin-key add NAME` adds the one plugged in.", cfg.name());
            }
            for key in &k.keys {
                say!("{}  (for {})", key.name, key.rp_id);
            }
            if !k.keys.is_empty() {
                say!("{} recovery codes left; `plaintext signin-key codes` makes new ones.", k.codes_left);
                match k.direct_only {
                    true => say!("The approval page is refused: only a key asked by the device signing in counts (`plaintext signin-key direct-only off` allows it again)."),
                    false => say!("The approval page is allowed (`plaintext signin-key direct-only on` refuses it, so a phished approval gets nothing)."),
                }
            }
        }
        SigninKeyCmd::Remove { name } => {
            let keys = s.signin_keys()?.keys;
            let key = keys.iter().find(|k| k.name == name).ok_or_else(|| format!("no security key named {name}; plaintext signin-key ls lists them"))?;
            seckey::change_sign_in(&cfg, &s, SigninKeyAction::Remove { id: key.id.clone() }, ask)?;
            if keys.len() == 1 {
                // The server forgot every trusted device with it.
                let _ = state::entry(&cfg, "trust").and_then(|e| e.delete());
                say!("Removed {name}. Signing in needs no security key any more, and the recovery codes are gone.");
            } else {
                say!("Removed {name}.");
            }
        }
        SigninKeyCmd::Codes => show_codes(&seckey::change_sign_in(&cfg, &s, SigninKeyAction::Codes, ask)?),
        SigninKeyCmd::DirectOnly { state } => {
            let on = state == "on";
            seckey::change_sign_in(&cfg, &s, SigninKeyAction::DirectOnly { on }, ask)?;
            match on {
                true => say!("The approval page is refused now. Sign in with a key asked by the device itself (the CLI, the browser extension and the apps); on an iPad away from Plaintext Cloud, with a recovery code."),
                false => say!("The approval page works again."),
            }
        }
    }
    Ok(())
}

fn account_cmd(a: AccountCmd) -> Res<()> {
    let accts = state::load_accounts()?;
    match a {
        AccountCmd::Ls => {
            for (i, c) in accts.accounts.iter().enumerate() {
                say!("{} {:<40} {}", if i == accts.current { "*" } else { " " }, c.name(), c.server);
            }
        }
        AccountCmd::Use { account } => {
            let c = accts.accounts[state::pick(&accts.accounts, &account)?].clone();
            state::save_config(&c)?;
            say!("Using {} by default.", c.name());
        }
        AccountCmd::Remove { account } => {
            let c = accts.accounts[state::pick(&accts.accounts, &account)?].clone();
            state::remove_account(&c).map_err(|e| format!("couldn't forget {} on this computer ({e}), so it's still listed; try again", c.name()))?;
            say!("Signed out of {} and forgot its Secret Key on this computer. Your data on the server is untouched.", c.name());
        }
        AccountCmd::Plan => {
            let s = state::open()?;
            match &s.plan {
                None => say!("{} has no plan of its own on this server.", s.username()),
                Some(p) if s.lapsed => say!("Your {} plan ended on {}, so the account is read-only until it's renewed: reading, exporting and deleting items for good (plaintext rm --for-good) still work. If it stays read-only for 12 months with no sign-in, it may be deleted, along with the vaults nobody else uses.", p.name, local_day(p.until.unwrap_or_default())),
                Some(p) => say!("Your {} plan{}.", p.name, p.until.map(|u| format!(" runs until {}", local_day(u))).unwrap_or_default()),
            }
            if let Some(url) = &s.checkout {
                say!("Subscribe at {url}");
            }
            if let Some(url) = &s.manage {
                say!("Manage your subscription at {url}");
            }
        }
        AccountCmd::Notice { ok } => {
            let mut s = state::open()?;
            // The session's own server: an agent's comes from PLAINTEXT_SERVER, not the saved account.
            let host = plaintext_client::Transport::host(&s.t);
            match s.notice.clone() {
                None => say!("{host} has no notice for you."),
                Some(n) => {
                    // What --ok dismisses is printed too: the server may have reworded it since.
                    say!("A notice from {host}:\n\n{}\n", n.text);
                    if let Some(u) = &n.url {
                        say!("More: {u}\n");
                    }
                    if ok {
                        s.dismiss_notice(&n.id)?;
                        say!("Done: no device shows this notice again.");
                    } else {
                        say!("Once you've read it, plaintext account notice --ok stops every device showing it.");
                    }
                }
            }
        }
        AccountCmd::Delete => {
            let mut s = state::open()?;
            let cfg = state::load_config()?;
            let sk = state::secret_key(&cfg)?;
            println!("This deletes {} for good, with its agents, inbox and share links, and every vault nobody else uses.", cfg.name());
            println!("Vaults you share stay with the other members. Nobody can undo this or recover the data.");
            let acct: AccountResponse = s.call("GET", "/v1/account", None::<&()>)?;
            if acct.limited() {
                println!("A shared vault that counts against your storage is deleted for everyone if none of the others has room for it, unless you created it, still own it and this computer can open it: then your account can't be deleted until one of them has room or you remove them.");
            }
            let pw = Zeroizing::new(rpassword::prompt_password("Password: ")?);
            print!("Type your username ({}) to confirm: ", s.username());
            std::io::stdout().flush()?;
            let mut typed = String::new();
            std::io::stdin().read_line(&mut typed)?;
            if typed.trim() != s.username() {
                return Err("that's not your username; nothing was deleted".into());
            }
            s.delete_account(&plaintext_client::plaintext_core::crypto::derive(&pw, &sk))?;
            let _ = std::fs::remove_dir_all(state::snapshot_dir(&s));
            let _ = seckey::clear(&cfg); // remove_account retries and reports it; the server ended their sessions with the account
            let _ = state::entry(&cfg, "trust").and_then(|e| e.delete()); // gone with the account: nothing to revoke
            state::remove_account(&cfg).map_err(|e| format!("deleted {} on the server, but couldn't forget it on this computer ({e}); run `plaintext account remove {}`", cfg.name(), cfg.name()))?;
            println!("Deleted {} and forgot it on this computer.", cfg.name());
        }
    }
    Ok(())
}

fn vault_cmd(v: VaultCmd) -> Res<()> {
    let mut s = state::open()?;
    match v {
        VaultCmd::Ls => {
            let me = s.username().to_string();
            for (id, vl) in &s.vaults {
                let role = vl.role(&me, now()).map(|r| format!("{r:?}").to_lowercase()).unwrap_or_default();
                let members = vl.roster.as_ref().map_or(0, |r| r.members.len());
                say!("{}  {:<24} {:<7} {} items, {} members", &id.to_string()[..8], vl.meta.name, role, vl.items().filter(|(_, i)| !i.is_trashed()).count(), members);
            }
        }
        VaultCmd::Create { name } => {
            s.create_vault(&name)?;
            say!("Created {name}.");
        }
        VaultCmd::Rename { vault, name } => {
            let id = s.vault(&vault)?;
            let mut meta = s.vaults[&id].meta.clone();
            meta.name = name;
            let r = s.rename_vault(&id, meta);
            kept(&s, r)?;
            say!("Renamed.");
        }
        VaultCmd::Members { vault } => {
            let id = s.vault(&vault)?;
            for m in s.vaults[&id].roster.as_ref().map(|r| r.members.clone()).unwrap_or_default() {
                let verified = s.member_verified(&m);
                let mut exp = m.expires.map(|e| format!(" until {}", e)).unwrap_or_default();
                if let Some(p) = &m.policy {
                    exp += &format!(" ({})", p.summary());
                }
                say!(
                    "{:<20} {:<7}{exp}  {}  {}",
                    m.username,
                    format!("{:?}", m.role).to_lowercase(),
                    plaintext_client::plaintext_core::crypto::fingerprint(&m.username, &m.sign_pk.0, &m.enc_pk.0, &m.kem_pk.0),
                    if verified { "verified" } else { "not verified" }
                );
            }
        }
        VaultCmd::Share { vault, user, role: r, expires } => {
            let id = s.vault(&vault)?;
            let exp = expires.as_deref().map(duration).transpose()?.map(|d| now() + d);
            // An organizer only edits: read access would give it nothing to do (as on the apps' Agents page).
            if s.keyring.organizers.iter().any(|o| o.eq_ignore_ascii_case(&user)) && role(&r)? != Role::Writer {
                return Err(format!("{user} is an organizer, which needs edit access: --role writer").into());
            }
            s.share_vault(&id, &user, role(&r)?, exp)?;
            let verified = s.keyring.contacts.get(&user).is_some_and(|c| c.verified);
            say!("Shared {vault} with {user} as {r}.");
            if !verified {
                say!("{user} isn't verified yet. Compare this fingerprint with them: {}", s.fingerprint(&user).unwrap_or_default());
                say!("then run `plaintext user verify {user} --yes`.");
            }
        }
        VaultCmd::Revoke { vault, user } => {
            let id = s.vault(&vault)?;
            s.revoke(&id, &user)?;
            say!("Removed {user} and replaced the vault key.");
        }
        VaultCmd::Leave { vault } => {
            // Also a vault this device can't open (sync names it by its full id),
            // or one only an agent of yours is in.
            let (id, known) = match s.vault(&vault) {
                Ok(id) => (id, s.vaults[&id].roster.is_some()),
                Err(e) => (vault.parse::<Hex>().map_err(|_| e)?, false),
            };
            let (what, name) = if known { ("name", s.vaults[&id].meta.name.clone()) } else { ("full id", id.to_string()) };
            println!("This takes you and your agents out of {name}. If nobody else uses it, it's deleted with everything in it.");
            if s.keyring.default_vault == Some(id) {
                println!("It's the vault you made at signup, where new items go. If sync can't update it or the server stopped listing it, don't leave it for that: a server can do that on purpose to get it deleted.");
            }
            if s.leaves_ownerless(&id)? {
                println!("You're its only owner: the others keep it, but nobody can add people to it or replace its key any more.");
            }
            if s.leave_may_delete(&id)? {
                println!("It counts against your storage: if none of the others has room for it, it's deleted for everyone.");
            }
            if s.vaults.get(&id).or(s.hidden.get(&id)).is_some_and(|v| v.has_changes()) {
                println!("Changes to it that haven't reached the server yet are lost.");
            }
            print!("Type the vault's {what} ({name}) to confirm: ");
            std::io::stdout().flush()?;
            let mut typed = String::new();
            std::io::stdin().read_line(&mut typed)?;
            if typed.trim() != name {
                return Err(format!("that's not the vault's {what}; you're still in it").into());
            }
            s.leave_vault(&id)?;
            say!("Left {vault}.");
        }
        VaultCmd::Audit { vault } => {
            let id = s.vault(&vault)?;
            for e in s.audit(&id)? {
                let t = e.ts as i64;
                let date = plaintext_client::import::days_to_date(t.div_euclid(86400));
                // In the apps' words, with this device's titles for the items it names.
                say!("{date} {:02}:{:02} UTC  {:<20} {}", t.rem_euclid(86400) / 3600, t.rem_euclid(3600) / 60, e.username, clean(&s.describe(&id, &e.action, &e.items, &e.deleted)));
            }
        }
        VaultCmd::Reset { vault, yes } => {
            // Also one the server stopped listing, whose changes can't be sent either.
            let id = s.vault_or_hidden(&vault)?;
            let v = s.vaults.get(&id).or(s.hidden.get(&id)).expect("found above");
            if v.changes() == 0 {
                say!("{vault} has no unsent changes on this device.");
            } else if yes {
                match s.discard_changes(&id)? {
                    1 => say!("Dropped 1 unsent change to {vault}."),
                    n => say!("Dropped {n} unsent changes to {vault}."),
                }
            } else {
                // They may exist nowhere else: show them before anything is dropped.
                say!("Unsent changes to {vault} on this device:");
                // `get` can't reach a vault the server stopped listing: show them in
                // full, secrets behind one-time codes and passkeys included (as `get --json`).
                let unlisted = s.hidden.contains_key(&id);
                for (_, i) in v.changed() {
                    if unlisted {
                        say!("{}", serde_json::to_string_pretty(i)?);
                    } else {
                        say!("  added or edited: {}", i.title);
                    }
                }
                match v.deleted() {
                    0 => {}
                    1 => say!("  1 item deleted"),
                    n => say!("  {n} items deleted"),
                }
                if v.meta_changed() {
                    say!("  the vault's name or description changed");
                }
                if unlisted {
                    say!("Copy out anything you want to keep from above, then run again with --yes to drop these changes.");
                } else {
                    say!("Copy out anything you want to keep (`plaintext get ITEM`), then run again with --yes to drop these changes.");
                }
            }
        }
    }
    state::save(&s)
}

fn user_cmd(u: UserCmd) -> Res<()> {
    let mut s = state::open()?;
    match u {
        UserCmd::Ls => {
            for u in s.users()? {
                let id: plaintext_client::plaintext_core::api::Identity = serde_json::from_slice(&u.identity.body.0)?;
                let verified = s.keyring.contacts.get(&id.username).is_some_and(|c| c.verified);
                // An agent names its owner itself; only our own agents (verified
                // when we made them) are known to really be ours.
                let tag = match (id.kind, &id.owner) {
                    (Kind::Agent, Some(o)) if *o == s.username() && verified => "your agent".into(),
                    (Kind::Agent, _) => "agent".into(),
                    _ if u.admin => "admin".into(),
                    _ => String::new(),
                };
                say!("{:<20} {:<16} {}{}", id.username, tag, if verified { "verified" } else { "" }, if u.disabled { " disabled" } else { "" });
            }
        }
        UserCmd::Invite => {
            let code = s.invite()?;
            let cfg = state::load_config()?;
            say!("Send this to the person you're inviting (valid 7 days, one use):\n");
            say!("  plaintext signup --server {} --username THEIR_NAME --invite {code}\n", cfg.server);
            say!("When they join, your devices verify their keys automatically.");
        }
        UserCmd::Verify { user, fingerprint: Some(fp), .. } => {
            match s.verify_fingerprint(&user, &fp)? {
                true => say!("{user} verified. The keys you had for them were different (likely put there by the server); they're replaced."),
                false => say!("{user} verified."),
            }
        }
        UserCmd::Verify { user, yes, fingerprint: None } => {
            // Pinned only now (a vault's members aren't pinned): --yes would mark keys nobody has compared yet.
            let new = !s.keyring.contacts.contains_key(&user) && user != s.username();
            if new {
                s.pin_user(&user)?;
            }
            say!("{user}: {}", s.fingerprint(&user).unwrap_or_default());
            if yes && !new {
                s.mark_verified(&user)?;
                say!("Marked verified.");
            } else {
                say!("Compare this with {user}'s `plaintext whoami`; if it matches, run again with --yes.");
            }
        }
        UserCmd::Enable { user } => {
            s.enable_user(&user)?;
            say!("Enabled {user}: they can sign in again.");
        }
        UserCmd::Disable { user } => {
            s.disable_user(&user)?;
            say!("Disabled {user}: they can't sign in any more.");
            say!("They still know the keys of vaults they were in; run `plaintext vault revoke VAULT {user}` to replace those keys.");
        }
        UserCmd::Plan { user, name, quota_mb, expires, remove } => {
            let until = expires.as_deref().map(duration).transpose()?.map(|d| now() + d);
            let plan = (!remove).then(|| Plan { name, quota: quota_mb.map(|mb| mb.saturating_mul(1 << 20)), until });
            s.call::<()>("PUT", &format!("/v1/users/{user}/plan"), Some(&plan))?;
            match plan {
                None => say!("{user} has no plan now: the server's quota applies for good."),
                Some(p) => say!("{user} is on the {} plan now{}.", p.name, expires.map(|e| format!(", for {e}")).unwrap_or_default()),
            }
        }
    }
    Ok(())
}

/// The date of `t` (seconds since 1970) where you are, as the apps show it; in UTC (and
/// saying so) where the CLI can't tell the time zone.
fn team_cmd(cmd: Option<TeamCmd>) -> Res<()> {
    let mut s = state::open()?;
    let after = |s: &S| -> Res<()> { show_team(&s.team()?, s) };
    let decline = matches!(cmd, Some(TeamCmd::Decline { .. }));
    match cmd {
        None => after(&s)?,
        Some(TeamCmd::Create { name, seats }) => {
            s.create_team(&name, seats)?;
            after(&s)?;
        }
        Some(TeamCmd::Invite { code: true, .. }) => {
            let code = s.invite_code(true)?;
            let cfg = state::load_config()?;
            say!("Send this to the person you're inviting (valid 7 days, one use):\n");
            say!("  plaintext signup --server {} --username THEIR_NAME --invite {code}\n", cfg.server);
            say!("Once they've signed up, they join your team with plaintext team join. Your devices verify their keys automatically.");
        }
        Some(TeamCmd::Invite { user, .. }) => {
            let user = user.unwrap_or_default();
            s.team_invite(&user)?;
            say!("Invited {user}. They join with plaintext team join (or in their app).");
        }
        Some(TeamCmd::Uninvite { user }) => {
            s.team_uninvite(&user)?;
            say!("{user} isn't invited any more.");
        }
        Some(TeamCmd::Join { team: want }) | Some(TeamCmd::Decline { team: want }) => {
            let invites = s.team()?.invites;
            let hits: Vec<_> = invites
                .iter()
                .filter(|i| want.as_deref().is_none_or(|w| i.name.eq_ignore_ascii_case(w) || i.team.to_string().starts_with(&w.to_lowercase())))
                .collect();
            let i = match hits.as_slice() {
                [one] => *one,
                [] => return Err("no team has invited you".into()),
                _ => return Err("several teams invited you: name one".into()),
            };
            if decline {
                s.decline_team(&i.team)?;
                say!("Declined {}'s team {}.", i.owner, i.name);
            } else {
                s.join_team(&i.team)?;
                say!("You're in {}'s team {} now: it pays for your plan.", i.owner, i.name);
            }
        }
        Some(TeamCmd::Remove { user, vaults }) => {
            match s.remove_team_member(&user) {
                // Out already (a run that stopped at a vault): the vaults are what's left.
                Err(plaintext_client::Error::Server(404, m)) if vaults && m.contains("aren't in the team") => say!("{user} isn't in a team of yours; taking them out of your vaults."),
                r => {
                    r?;
                    say!("{user} is out of your team. They keep its cover for as long as they were in it, up to 30 days.");
                }
            }
            let shared = s.team_vaults(&user);
            if vaults {
                for v in &shared {
                    let name = s.vaults[v].meta.name.clone();
                    s.revoke(v, &user)?;
                    say!("Removed {user} from {name} (with a new key).");
                }
            } else if !shared.is_empty() {
                let names: Vec<String> = shared.iter().map(|v| s.vaults[v].meta.name.clone()).collect();
                say!("They're still in your vaults {}: plaintext team remove {user} --vaults, or plaintext vault revoke, takes them out.", names.join(", "));
            }
        }
        Some(TeamCmd::Leave) => {
            s.leave_team()?;
            say!("You've left your team. It keeps paying for your plan for as long as you were in it, up to 30 days; then your own plan applies (plaintext account plan).");
        }
        Some(TeamCmd::Seats { seats }) => {
            s.set_team_seats(seats)?;
            after(&s)?;
        }
        Some(TeamCmd::Owner { user }) => {
            let bought = s.team()?.team.is_some_and(|t| t.bought);
            s.set_team_owner(&user)?;
            say!("{user} owns the team now.");
            if bought {
                say!("Its subscription keeps billing your card until they subscribe themselves, and it's cancelled then.");
            }
        }
        Some(TeamCmd::Delete { yes }) => {
            if !yes {
                return Err("this deletes your team and cancels its subscription; everyone in it keeps its cover for up to 30 days. Add --yes to go ahead".into());
            }
            s.delete_team()?;
            say!("Your team is deleted and its subscription cancelled.");
        }
    }
    Ok(())
}

fn show_team(v: &plaintext_client::plaintext_core::api::TeamView, s: &S) -> Res<()> {
    let me = s.username();
    for i in &v.invites {
        say!("{}'s team {} invites you: plaintext team join {} (or decline).", i.owner, i.name, &i.team.to_string()[..8]);
    }
    let Some(t) = &v.team else {
        if v.invites.is_empty() {
            say!("You're in no team. Make one for your family or team with plaintext team create NAME --seats N.");
        }
        return Ok(());
    };
    let paid = match t.until {
        Some(u) if t.paid => format!("paid until {}", local_day(u)),
        Some(u) => format!("its payment ran out on {}", local_day(u)),
        None => "not paid for yet".into(),
    };
    if t.owner != me {
        say!("You're in {}'s team {}, {paid}.", t.owner, t.name);
        return Ok(());
    }
    let asked = if t.asked != t.seats { format!(" ({} asked for)", t.asked) } else { String::new() };
    say!("Your team {}: {} seats paid for{asked}, {paid}.", t.name, t.seats);
    for m in &t.members {
        let seen = if m.last_active > 0 { format!("last signed in {}", local_day(m.last_active / 1000)) } else { "never signed in".into() };
        let verified = if m.username == me || s.is_verified(&m.username) { "verified" } else { "not verified" };
        let covered = if m.covered { "" } else { ", no seat (add one)" };
        say!("  {:<20} {verified}, joined {}, {seen}{covered}", m.username, local_day(m.joined));
    }
    if !t.invited.is_empty() {
        say!("Invited: {}", t.invited.join(", "));
    }
    if let Some(url) = &t.checkout {
        // A team invites people only once it's paid for.
        let then = if t.until.is_none() { ", then invite people" } else { "" };
        say!("Pay for {} seats at {url}{then}", t.asked);
    }
    if let Some(url) = &t.manage {
        say!("Manage the subscription at {url}");
    }
    Ok(())
}

fn local_day(t: u64) -> String {
    #[cfg(unix)]
    {
        // SAFETY: localtime_r only writes the `tm` it's given.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        if let Ok(at) = libc::time_t::try_from(t)
            && !unsafe { libc::localtime_r(&at, &mut tm) }.is_null()
        {
            return format!("{}-{:02}-{:02}", i64::from(tm.tm_year) + 1900, tm.tm_mon + 1, tm.tm_mday);
        }
    }
    format!("{} UTC", import::days_to_date((t / 86400).min(i64::MAX as u64) as i64))
}

/// Whether a change the server didn't take still waits on this device for the next
/// sync: held back (a full or lapsed account, another device first; DESIGN "Plans")
/// or not answered (offline, a proxy's 5xx), as in the apps.
fn waits(e: &plaintext_client::Error) -> bool {
    e.held_back() || matches!(e, plaintext_client::Error::Network(_) | plaintext_client::Error::Server(500..=599, _))
}

/// `plaintext tag rename` and `tag rm`.
fn retag(from: &str, to: Option<&str>, vault: &Option<String>) -> Res<()> {
    let mut s = state::open()?;
    let v = vault_opt(&s, vault)?;
    let (changed, not) = match s.retag(v.as_ref(), from, to) {
        Ok(r) => r,
        Err(e) => return kept(&s, Err(e)),
    };
    kept(&s, Ok(()))?;
    for (vid, n) in changed {
        say!("{}: {n} item{} {}.", s.vaults[&vid].meta.name, if n == 1 { "" } else { "s" }, if to.is_some() { "retagged" } else { "untagged" });
    }
    for vid in not {
        note!("{}: not changed, you may not change items there", s.vaults[&vid].meta.name);
    }
    Ok(())
}

/// Save the session after a change, sent or waiting; the command still fails if the
/// server doesn't have it yet. Any other refusal is dropped, as before: one the
/// server will never take (a 400) would otherwise fail every sync after it. A
/// refusal as read-only is saved too, since the client already took the change back out.
fn kept(s: &S, r: Result<(), plaintext_client::Error>) -> Res<()> {
    let saved = match &r {
        Err(e) => waits(e) || matches!(e, plaintext_client::Error::Core(plaintext_client::plaintext_core::Error::ReadOnly)),
        Ok(()) => true,
    };
    if saved {
        state::save(s)?;
    }
    // Agents keep nothing on the device (`state::save`), so theirs is lost.
    r.map_err(|e| match waits(&e) && std::env::var("PLAINTEXT_AGENT_KEY").is_err() {
        true => format!("{e}; the change is saved on this device and goes out with the next sync").into(),
        false => e.into(),
    })
}

/// Upload `data` as an attachment and push `it` listing it.
fn attach(s: &mut S, vid: &Hex, id: Hex, mut it: Item, name: &str, data: &[u8]) -> Result<(), plaintext_client::Error> {
    let f = s.upload_file(vid, name, data)?;
    let fid = f.id;
    it.files.push(f);
    s.put_item(vid, id, it).inspect_err(|e| {
        // The server refused the item, so nothing lists the file: don't leave
        // it behind. After a network error or a proxy's 5xx the push may have
        // landed; a later sync collects the file if it didn't.
        if matches!(e, plaintext_client::Error::Server(400..=499 | 507, _)) {
            let _ = s.delete_file(vid, &fid);
        }
    })
}

#[cfg(test)]
mod tests {
    /// 1971-01-01 00:00 UTC is that day or the one before, wherever this runs.
    #[test]
    fn local_day() {
        let d = super::local_day(365 * 86400);
        assert!(["1970-12-31", "1971-01-01"].iter().any(|day| d.starts_with(day)), "{d}");
    }

    #[test]
    fn totp_is_never_an_argument() {
        use clap::Parser;
        let ok = super::Cli::try_parse_from(["plaintext", "edit", "GitHub", "--totp"]);
        assert!(ok.is_ok());
        for args in [["plaintext", "edit", "GitHub", "--totp", "JBSWY3DPEHPK3PXP"], ["plaintext", "add", "GitHub", "--totp", "JBSWY3DPEHPK3PXP"]] {
            assert!(super::Cli::try_parse_from(args).is_err(), "{args:?}");
        }
        let line = |s: &str| super::read_secret_line(&mut s.as_bytes()).map(|l| l.to_string());
        assert_eq!(line("\n").unwrap(), "");
        assert_eq!(line("JBSWY3DPEHPK3PXP\r\nnext\n").unwrap(), "JBSWY3DPEHPK3PXP");
        assert!(line("").is_err(), "a closed stdin is no answer");
        let mut it = super::Item { totp: "JBSWY3DPEHPK3PXP".into(), ..Default::default() };
        assert!(super::set_totp(&mut it, "not a secret!").is_err());
        assert_eq!(it.totp, "JBSWY3DPEHPK3PXP");
        super::set_totp(&mut it, "").unwrap();
        assert_eq!(it.totp, "");
    }

    /// --conceal-notes and --no-conceal-notes set the flag, the last one given wins, and leaving both out keeps it.
    #[test]
    fn conceal_notes_flags() {
        use clap::Parser;
        let set = |args: &[&str], it: &mut super::Item| {
            let mut all = vec!["plaintext", "edit", "x"];
            all.extend_from_slice(args);
            let super::Cmd::Edit { fields, .. } = super::Cli::try_parse_from(all).unwrap().cmd else { unreachable!() };
            super::apply_fields(it, &fields).unwrap();
        };
        let mut it = super::Item::default();
        set(&["--conceal-notes"], &mut it);
        assert!(it.conceal_notes);
        set(&[], &mut it);
        assert!(it.conceal_notes);
        set(&["--conceal-notes", "--no-conceal-notes"], &mut it);
        assert!(!it.conceal_notes);
        set(&["--no-conceal-notes", "--conceal-notes"], &mut it);
        assert!(it.conceal_notes);
    }

    /// Without --reveal, hidden notes leave `get` as a placeholder, or out of --json, earlier versions' too.
    #[test]
    fn get_hides_notes() {
        let mut it = super::Item { notes: "pin 1234".into(), conceal_notes: true, history: vec![serde_json::json!({"title": "x", "notes": "pin 0000"})], ..Default::default() };
        let mut j = it.clone();
        super::hide_notes(&mut j, true);
        let out = serde_json::to_string(&j).unwrap();
        assert!(!out.contains("pin") && !out.contains(r#""notes":"#) && out.contains(r#""conceal_notes":true"#), "{out}");
        super::hide_notes(&mut it, false);
        assert_eq!(it.notes, super::HIDDEN_NOTES);
        // Shown now, but an earlier version hid its own notes.
        let was = serde_json::json!({"notes": "pin 0000", "conceal_notes": true});
        let mut shown = super::Item { notes: "pin 1234".into(), history: vec![was, serde_json::json!({"notes": "pin 1111"})], ..Default::default() };
        super::hide_notes(&mut shown, true);
        assert_eq!(shown.notes, "pin 1234");
        assert_eq!((shown.history[0].get("notes"), shown.history[1]["notes"].as_str()), (None, Some("pin 1111")));
    }

    /// Sizes and durations past what the server stores are refused here, not answered with "bad plan".
    #[test]
    fn huge_plans_are_refused() {
        use clap::Parser;
        assert!(super::Cli::try_parse_from(["plaintext", "user", "plan", "bob", "--quota-mb", "8796093022207"]).is_ok());
        assert!(super::Cli::try_parse_from(["plaintext", "user", "plan", "bob", "--quota-mb", "8796093022208"]).is_err());
        assert_eq!(super::duration("2w").unwrap(), 14 * 86400);
        assert!(super::duration("99999999999999w").unwrap_err().to_string().contains("too long"));
        assert!(super::duration("99999999999999999999w").unwrap_err().to_string().contains("too long"));
        assert!(super::duration("w").unwrap_err().to_string().contains("bad duration"));
    }

    /// An attachment whose item the server refuses doesn't stay behind on it.
    #[test]
    fn a_refused_attach_deletes_its_upload() {
        let (url, db) = crate::seckey::tests::server();
        let (_, s) = plaintext_client::Session::signup(crate::state::http(&url).unwrap(), "alice", "correct horse", None, "test").unwrap();
        let mut s = s.unwrap();
        s.sync().unwrap();
        let vid = s.default_vault().unwrap();
        let id = super::new_item_id();
        // Over the server's 1 MiB an item: refused with a 400.
        let big = super::Item { title: "Scan".into(), notes: "x".repeat(1 << 20), ..Default::default() };
        let err = super::attach(&mut s, &vid, id, big, "scan.pdf", b"%PDF").unwrap_err();
        assert!(matches!(err, plaintext_client::Error::Server(400..=499, _)), "{err}");
        assert!(s.files(&vid).unwrap().files.is_empty(), "the upload is gone");
        // An item the server takes keeps its attachment.
        let ok = super::Item { title: "Scan".into(), ..Default::default() };
        super::attach(&mut s, &vid, id, ok, "scan.pdf", b"%PDF").unwrap();
        assert_eq!(s.files(&vid).unwrap().files.len(), 1);
        let _ = std::fs::remove_file(db);
    }

    /// An item added while the plan has lapsed is kept on disk and goes out once it's renewed.
    #[test]
    fn a_change_refused_as_lapsed_waits_for_renewal() {
        use plaintext_client::plaintext_core::crypto::derive;
        use plaintext_client::{Error, Session};
        crate::seckey::tests::home();
        let (url, db) = crate::seckey::tests::server();
        let http = || crate::state::http(&url).unwrap();
        let (sk, s) = Session::signup(http(), "alice", "correct horse", None, "test").unwrap();
        let mut s = s.unwrap();
        s.sync().unwrap();
        let vid = s.default_vault().unwrap();
        let plan = |s: &super::S, until| s.call::<()>("PUT", "/v1/users/alice/plan", Some(&Some(super::Plan { name: "personal".into(), quota: None, until })));
        let _ = plan(&s, Some(1));
        let id = super::new_item_id();
        let err = s.put_item(&vid, id, super::Item { title: "Lapse test".into(), ..Default::default() }).unwrap_err();
        assert!(matches!(&err, Error::Server(507, m) if m.contains("plan")), "{err}");
        // `kept` saves it for the next run and still fails the command (exit 1).
        let msg = super::kept(&s, Err(err)).unwrap_err().to_string();
        assert!(msg.contains("saved on this device"), "{msg}");
        let dir = crate::state::snapshot_dir(&s);
        // The next run: a new session from what's on disk.
        let mut s = Session::login(http(), &derive("correct horse", &sk), "test").unwrap();
        s.load_local(&dir).unwrap();
        let _ = plan(&s, None);
        s.sync().unwrap();
        let mut fresh = Session::login(http(), &derive("correct horse", &sk), "test").unwrap();
        fresh.sync().unwrap();
        assert_eq!(fresh.vaults[&vid].get(&id).map(|i| i.title.as_str()), Some("Lapse test"), "the waiting item went through");
        // A change the server will never take isn't kept: it would fail every sync.
        assert!(!super::waits(&Error::Server(400, "blob size".into())));
        let _ = (std::fs::remove_file(db), std::fs::remove_dir_all(dir));
    }

    #[test]
    fn terminal_escapes_become_visible() {
        let hostile = "Payroll\u{1b}]52;c;Y3VybA==\u{7}\u{1b}[2K\u{202e}gpj.exe\tok\n";
        let shown = super::clean(hostile);
        assert!(!shown.chars().any(|c| c.is_control() && c != '\n' && c != '\t'));
        assert!(!shown.contains('\u{202e}'));
        assert!(shown.starts_with("Payroll\\u{1b}]52;c;"));
        assert_eq!(super::clean("plain text, ünïcødé"), "plain text, ünïcødé");
    }
}

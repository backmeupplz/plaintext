//! `plaintext`: the command line for people and agents, and an MCP server.

mod app;
mod browser;
mod child;
mod mask;
mod mcp;
mod seckey;
mod state;
#[cfg(test)]
#[path = "../../server/src/testdir.rs"]
mod testdir;
#[cfg(unix)]
mod ssh_agent;
mod wallet;

use std::io::{Read, Write};

use clap::{Parser, Subcommand};
use plaintext_client::plaintext_core::api::{AccountResponse, Changes, Contents, Hex, Kind, Plan, Policy, Role, SigninKeyAction};
use plaintext_client::plaintext_core::generated::own_names;
use plaintext_client::plaintext_core::item::{self, Field, Item, Section};
use plaintext_client::plaintext_core::findings::SiteBreaches;
use plaintext_client::plaintext_core::template::{self, Template};
use plaintext_client::plaintext_core::tools::{self, Recipe};
use plaintext_client::plaintext_core::{Content, address, card, new_item_id, place, signin};
use plaintext_client::{Http, ImportStage, Session, generated, import, now, now_ms, organize, ssh};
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

/// A new file only this user can read; an error if there's one at `path` already.
fn create_private(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)
}

/// Write a file only this user can read, replacing what's at `path` in one step
/// (a symlink there is replaced, not followed).
fn write_private(path: &std::path::Path, data: &[u8]) -> Res<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    let tmp = dir.join(format!(".plaintext-{}.tmp", hex::encode(plaintext_client::plaintext_core::crypto::random::<8>())));
    let mut f = create_private(&tmp)?;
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
        return Ok(Zeroizing::new(state::prompt_password(prompt)?));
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
        /// Paste a sign-in code instead of typing the Secret Key: your Emergency Kit's, or one another device shows under
        /// Add a device (`plaintext device code`). It's asked for, never an argument, since it holds the Secret Key
        #[arg(long, conflicts_with_all = ["username", "server", "qr"])]
        code: bool,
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
    /// Who you're signed in as, your fingerprint and your server's version
    Whoami,
    /// Save your Emergency Kit as a PDF: your Secret Key, server, username and the code that signs in a new device.
    /// Asks for your password first
    Kit {
        /// Where to save it (a new file)
        #[arg(short, long, default_value = "Plaintext Emergency Kit.pdf")]
        output: String,
    },
    /// Add a device: sign in a new one from this computer, or show the code a new one scans
    #[command(subcommand)]
    Device(DeviceCmd),
    /// List items, optionally matching a search (archived ones only with --archived)
    Ls {
        query: Option<String>,
        #[arg(long)]
        vault: Option<String>,
        #[arg(long)]
        json: bool,
        /// Items in Recently Deleted instead (deleted for good after 30 days)
        #[arg(long, conflicts_with = "archived")]
        deleted: bool,
        /// Archived items instead
        #[arg(long)]
        archived: bool,
        /// Only favorites
        #[arg(long)]
        favorites: bool,
        /// Only items of this kind (login, card, note…)
        #[arg(long)]
        kind: Option<String>,
        /// Only items with this tag
        #[arg(long)]
        tag: Option<String>,
        /// By title (the default), or the most recently changed first
        #[arg(long, value_parser = ["title", "changed"], default_value = "title")]
        sort: String,
        /// Only items with a location within a kilometer of this place, the closest first: coordinates
        /// ("52.5219, 13.4132") or a map link that has them. A terminal doesn't know where it is, so you say it
        #[arg(long, value_name = "PLACE", conflicts_with_all = ["sort", "archived", "deleted"], allow_hyphen_values = true)]
        near: Option<String>,
    },
    /// Show an item, or one field of it
    Get {
        /// Its title, its id, or its item link (`plaintext get ITEM --link`, or *Copy item link* in the apps)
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
        /// Draw a Wi-Fi item's code, which a phone's camera joins the network with (it holds the password)
        #[arg(long, conflicts_with_all = ["field", "json", "reveal"])]
        qr: bool,
        /// Print the item's link instead: it opens the item in Plaintext, for people who already have its vault
        #[arg(long, conflicts_with_all = ["field", "json", "reveal", "qr"])]
        link: bool,
    },
    /// Link items of one vault that belong together, such as a server and its SSH key: each shows the other (`get`)
    Relate {
        item: String,
        #[arg(required = true)]
        others: Vec<String>,
        /// Take the links between them off instead
        #[arg(long)]
        remove: bool,
        #[arg(long)]
        vault: Option<String>,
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
        /// Give a field another name, as Label=New name or Section/Label=New name. It keeps its value and type
        #[arg(long, value_name = "LABEL=NAME")]
        rename_field: Vec<String>,
        /// Take a section off, with every field in it and what they hold; `/` is the one without a name. The version
        /// from before stays in the item's history (`plaintext restore ITEM --version 1` brings it back)
        #[arg(long, value_name = "SECTION")]
        remove_section: Vec<String>,
        /// Give a section another name, as Section=New name (`/=New name` for the one without)
        #[arg(long, value_name = "SECTION=NAME")]
        rename_section: Vec<String>,
        #[command(flatten)]
        fields: Fields,
        #[arg(long)]
        vault: Option<String>,
    },
    /// Move an item to Recently Deleted, where it's kept for 30 days, or take an attachment or a passkey off it
    Rm {
        item: String,
        #[arg(long)]
        vault: Option<String>,
        /// Delete it for good now (also one in Recently Deleted)
        #[arg(long, conflicts_with_all = ["attachment", "passkey"])]
        for_good: bool,
        /// Remove this attachment from the item instead
        #[arg(long, conflicts_with = "passkey")]
        attachment: Option<String>,
        /// Delete the item's passkey for this site instead (USER@SITE when it has several there, or the start of its
        /// id as `get --json` shows it), for good: you won't be able to sign in to that site with it on any of your devices
        #[arg(long)]
        passkey: Option<String>,
    },
    /// Bring an item back from Recently Deleted, or an earlier version of it back (`plaintext history ITEM` lists them)
    Restore {
        item: String,
        #[arg(long)]
        vault: Option<String>,
        /// The earlier version to bring back, as `history` numbers them. What the item is now stays in its history,
        /// and its attachments and passkeys stay as they are
        #[arg(long)]
        version: Option<usize>,
    },
    /// Archive an item: it leaves `ls`, Watchtower and autofill but keeps everything
    Archive {
        item: String,
        #[arg(long)]
        vault: Option<String>,
    },
    /// Take an item out of the archive
    Unarchive {
        item: String,
        #[arg(long)]
        vault: Option<String>,
    },
    /// Move an item to another vault, also one of another of your accounts (it's re-encrypted there). It gets a new id
    Mv {
        item: String,
        /// The vault to move it to
        to: String,
        /// The vault it's in, when the name is in several
        #[arg(long)]
        vault: Option<String>,
        /// The account the vault is in, when it's another of yours: username@server, a username, or a server
        #[arg(long)]
        to_account: Option<String>,
    },
    /// What each save of an item changed, newest first (Plaintext keeps the last 10 versions)
    History {
        item: String,
        #[arg(long)]
        vault: Option<String>,
    },
    /// Make a password or a username. While Plaintext is unlocked in this terminal, each one is kept for 30 days, so one you never saved can be found again
    Generate {
        #[arg(long, default_value_t = 20)]
        length: u32,
        #[arg(long)]
        no_symbols: bool,
        /// Memorable: this many words
        #[arg(long)]
        words: Option<u32>,
        /// Digits only, this long
        #[arg(long, conflicts_with = "words")]
        pin: Option<u32>,
        /// A username: two words and two digits
        #[arg(long, conflicts_with_all = ["words", "pin", "length", "no_symbols"])]
        username: bool,
        /// The usernames and email addresses in your Identity items, instead of a new one
        #[arg(long, requires = "username", conflicts_with = "site")]
        mine: bool,
        /// The website it's for, noted in the history
        #[arg(long)]
        site: Option<String>,
        /// What was made on this computer in the last 30 days, passwords hidden unless --reveal
        #[arg(long, conflicts_with_all = ["words", "pin", "length", "no_symbols", "username", "site"])]
        history: bool,
        #[arg(long, requires = "history")]
        reveal: bool,
        /// Forget everything the history holds, for every account on this computer
        #[arg(long, exclusive = true)]
        clear_history: bool,
    },
    /// Crypto wallets made and kept in the vault: the recovery phrase and keys never leave this process
    #[command(subcommand)]
    Wallet(wallet::Cmd),
    /// The current one-time code for an item
    Totp { item: String },
    /// Weak, reused and unsecured passwords, expiring items, duplicates, and sites that offer two-factor or passkeys; --breaches also checks Have I Been Pwned for breached passwords and breached sites. Works at every agent level: it says which checks an item fails, never a value
    Watchtower {
        #[arg(long)]
        breaches: bool,
        #[arg(long)]
        vault: Option<String>,
        /// [{id, vault, title, flags, reused_with}], flags by name: weak, reused, unsecured, expiring (with expires, and expired once it is), duplicate (with duplicate_of), no_two_factor, passkey_available, and with --breaches breached and breached_site (with site_breach)
        #[arg(long)]
        json: bool,
        /// Stop showing a finding (--finding) on this item, on every device
        #[arg(long, group = "one", conflicts_with_all = ["dismissed", "breaches", "json"])]
        dismiss: Option<String>,
        /// Show it on this item again
        #[arg(long, group = "one", conflicts_with_all = ["dismissed", "breaches", "json"])]
        show_again: Option<String>,
        /// The finding to dismiss or show again. A duplicate goes with the items it looks like
        #[arg(long, value_enum, default_value = "two-factor", requires = "one")]
        finding: Dismissible,
        /// List the items with something dismissed (breached sites with --breaches)
        #[arg(long)]
        dismissed: bool,
    },
    /// Make one item of several of the same type, from any of your vaults: the first keeps its password, stays where it is and gets everything the others have, and the others go to Recently Deleted. An agent merges items of one vault, into the archive where it may edit but not delete
    Merge {
        /// The item to keep (an id when the names are the same: `plaintext watchtower --json`)
        keep: String,
        #[arg(required = true)]
        others: Vec<String>,
        #[arg(long)]
        vault: Option<String>,
        /// Don't ask first
        #[arg(long, short)]
        yes: bool,
    },
    /// Tags: list them, rename one (onto an existing tag merges the two) or take one off every item
    #[command(subcommand)]
    Tag(TagCmd),
    /// The kinds of item `add --kind` takes, with their fields: the built-in ones, then your vaults' templates
    Kinds {
        #[arg(long)]
        json: bool,
    },
    /// Your own item templates, next to the built-in kinds (`kinds` lists them). Everyone in the vault one is in can use
    /// it, and whoever may change its items may change it
    #[command(subcommand)]
    Template(TemplateCmd),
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
    /// Make a link anyone can open (no account needed), or list and delete the ones you made
    #[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
    Link {
        #[command(subcommand)]
        cmd: Option<LinkCmd>,
        /// The item. One called "ls", "rm" or "help": give its id
        #[arg(required = true)]
        item: Option<String>,
        #[arg(long, default_value = "7d")]
        expires: String,
        /// How many times it opens
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        views: Option<u32>,
        /// Share only these: password, totp, username, urls, notes, tags or a field's label (repeat it, or separate with commas)
        #[arg(long, value_delimiter = ',')]
        only: Vec<String>,
    },
    /// Your inbox: your agents' sessions waiting for you, shared items and agents' access requests
    Inbox {
        /// Let this waiting session (its code, which the agent shows where it waits) into the vault it asks you first for
        #[arg(long, conflicts_with_all = ["turn_down", "save", "delete"])]
        allow: Option<String>,
        /// Turn this waiting session down (its code)
        #[arg(long, conflicts_with_all = ["save", "delete"])]
        turn_down: Option<String>,
        /// With --allow or --turn-down: only this agent's session, when sessions of two agents show the same code
        #[arg(long)]
        agent: Option<String>,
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
    ///
    /// Where the command's output isn't a terminal (a pipe, a file, CI, an AI agent), each of those secrets in it is
    /// replaced with [secret]: as it is, base64-encoded or percent-encoded, and at least 4 characters long. This
    /// prevents accidents and isn't a wall: a command can change a secret before printing it. A terminal gets the
    /// output as it is.
    ///
    /// To print a secret, use `plaintext read` (an agent needs See there): `plaintext run -- printenv X` in a script
    /// gives [secret]. For output that must stay exact, such as a database dump, add --no-masking.
    ///
    /// While it hides secrets, it ends once nothing holds the output any more, so give a process the command leaves
    /// in the background an output of its own (`server >server.log 2>&1 &`).
    Run {
        /// Leave secrets in the command's output
        #[arg(long)]
        no_masking: bool,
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
    /// Import from 1Password (.1pux), Bitwarden (.json or .zip), Credential Exchange (CXF .json) or CSV
    Import {
        #[arg(value_parser = ["1pux", "bitwarden", "cxf", "csv"])]
        format: String,
        file: String,
        #[arg(long)]
        vault: Option<String>,
        /// Only say what the file holds and where each part would go, and import nothing
        #[arg(long)]
        dry_run: bool,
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
    /// Open a share link (https://getplaintext.org/s/#…) or an item link (plaintext://item/…) and show the item
    Open { link: String },
    /// Print an item's public SSH key, as authorized_keys and GitHub take it, or save its private key as a file
    SshKey {
        item: String,
        #[arg(long)]
        vault: Option<String>,
        /// Write the private key here instead, as an OpenSSH file (on Mac and Linux, one only you can read). It has no
        /// passphrase, so anyone who gets the file can use the key
        #[arg(long, value_name = "FILE")]
        save: Option<std::path::PathBuf>,
    },
    /// Answer ssh, git and other programs that want a signature from your vaults' SSH keys
    ///
    /// For a computer without the Plaintext app, whose Settings turn on the same agent. The private keys never leave this
    /// process. It prints the line that points a shell at it (SSH_AUTH_SOCK), and answers until you press Ctrl+C or lock.
    #[cfg(unix)]
    SshAgent {
        /// Only these items' keys (titles or ids), not every SSH key
        items: Vec<String>,
        /// Only this vault's keys
        #[arg(long)]
        vault: Option<String>,
        /// Ask here before a key is used: every time, or once per key until this stops. What a server asks through agent
        /// forwarding is asked about even with never
        #[arg(long, default_value = "always", value_parser = ["always", "once", "never"])]
        approve: String,
        /// Where to listen, in a folder only you can write to
        #[arg(long)]
        socket: Option<std::path::PathBuf>,
    },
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

#[derive(clap::ValueEnum, Clone, Copy)]
enum KeyType {
    Ed25519,
    #[value(name = "rsa-3072")]
    Rsa3072,
    #[value(name = "rsa-4096")]
    Rsa4096,
}

impl KeyType {
    fn kind(self) -> ssh::Kind {
        match self {
            KeyType::Ed25519 => ssh::Kind::Ed25519,
            KeyType::Rsa3072 => ssh::Kind::Rsa3072,
            KeyType::Rsa4096 => ssh::Kind::Rsa4096,
        }
    }
}

#[derive(clap::Args, Default)]
struct Fields {
    /// login (the default), password, note, card, identity, bank, ssh_key, server, wifi… or one of your templates by name
    /// (`plaintext kinds` lists them all; `add` gives it that kind's fields, which --field fills by label)
    #[arg(long)]
    kind: Option<String>,
    #[arg(long)]
    username: Option<String>,
    /// Ask for the password (or read it from stdin when piped)
    #[arg(long)]
    password: bool,
    /// Generate a strong password, or a new key for an SSH key item (`--kind ssh_key`)
    #[arg(long)]
    generate: bool,
    /// The kind of SSH key to generate
    #[arg(long, value_enum, requires = "generate")]
    key_type: Option<KeyType>,
    /// Import a private SSH key from this file: OpenSSH, PKCS#8, PKCS#1 or SEC1. If it has a passphrase you're asked for it
    /// (or it's read from stdin when piped), and it isn't kept
    #[arg(long, value_name = "FILE", conflicts_with_all = ["generate", "key_type"])]
    import_key: Option<std::path::PathBuf>,
    #[arg(long)]
    url: Vec<String>,
    /// Fill in this login only on its websites' subdomains and what's under them (app.example.com and
    /// www.app.example.com, not example.com), as new logins do
    #[arg(long, overrides_with = "any_subdomain")]
    exact_websites: bool,
    /// Fill it in anywhere on its websites' sites, on every subdomain
    #[arg(long)]
    any_subdomain: bool,
    /// Add it to Favorites
    #[arg(long, overrides_with = "no_favorite")]
    favorite: bool,
    /// Take it out of Favorites
    #[arg(long)]
    no_favorite: bool,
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
    /// label=value, or Section/label=value for a field in a section (made if it isn't there). A field with that
    /// label gets the value and keeps its kind. A date goes in as YYYY-MM-DD, a month as YYYY-MM or MM/YY
    #[arg(long)]
    field: Vec<String>,
    /// A hidden field: its label (you're asked for the value), or label=value, either one with Section/ in front
    #[arg(long)]
    concealed: Vec<String>,
    /// Where it belongs, which `ls --near` finds it by and the apps' Nearby shows it by: an address, coordinates
    /// ("52.5219, 13.4132"), a map link that has them, or an address with coordinates in parentheses after it. It
    /// replaces the item's location, and "" clears it
    #[arg(long, value_name = "PLACE", allow_hyphen_values = true)]
    location: Option<String>,
    /// Which other account signs in to this login: Google, Apple, GitHub or any other name. The browser extension then
    /// offers that button on the site. It replaces what the item said, and "" clears it
    #[arg(long, value_name = "PROVIDER")]
    sign_in_with: Option<String>,
}

#[derive(Subcommand)]
enum DeviceCmd {
    /// Sign in a new device: paste the code it shows as text (`plaintext signin --qr` prints one; the apps show only a QR
    /// code, which a phone signed in to the account scans instead). It gets your username and Secret Key and still
    /// needs your password. Asks for your password here first
    Add,
    /// Show this account's sign-in code for a new device to scan (Sign in, then Scan your Emergency Kit or another
    /// device). It holds your Secret Key: scan it only with the Plaintext app. Asks for your password first
    Code,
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
enum LinkCmd {
    /// The links you made that still open: what each shows, when it expires and how many views are left
    Ls {
        /// Print each link too, to send it again
        #[arg(long)]
        urls: bool,
    },
    /// Delete a link, so it stops opening
    Rm {
        /// Its id, or the start of it (`plaintext link ls`)
        id: String,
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
enum TemplateCmd {
    /// Make a template
    New {
        name: String,
        /// Start from this item: its kind and fields, never what's in them
        #[arg(long, value_name = "ITEM")]
        from: Option<String>,
        /// Its picture: key, home, heart, star, people, phone, mail, calendar, clock, camera, computer, document, game,
        /// music, plane or place
        #[arg(long)]
        icon: Option<String>,
        /// A field, as Label=type or Section/Label=type: text (the default), concealed, email, url, phone, date,
        /// month_year, address, location, otp, card_number, ssh_key or sign_in (Sign in with)
        #[arg(long, value_name = "LABEL=TYPE")]
        field: Vec<String>,
        #[arg(long)]
        vault: Option<String>,
    },
    /// Change a template (only the flags you pass). Items already made from it stay as they are
    Edit {
        template: String,
        #[arg(long, value_name = "NAME")]
        rename: Option<String>,
        #[arg(long)]
        icon: Option<String>,
        /// Add a field, or give one it has another type, as Label=type or Section/Label=type
        #[arg(long, value_name = "LABEL=TYPE")]
        field: Vec<String>,
        /// Take a field off, as Label or Section/Label
        #[arg(long, value_name = "LABEL")]
        remove_field: Vec<String>,
        #[arg(long)]
        vault: Option<String>,
    },
    /// Delete a template. Items made from it stay as they are
    Rm {
        template: String,
        #[arg(long)]
        vault: Option<String>,
    },
}

#[derive(Subcommand)]
enum VaultCmd {
    /// Your vaults
    Ls,
    /// Make a vault. An agent makes one that's its owner's too, with --level for its own access there (names, use or
    /// see, then none, add, edit or delete, joined by +; all by default), which it can only ever lower
    Create {
        name: String,
        #[arg(long)]
        level: Option<String>,
    },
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
    /// Stop using a vault (your agents leave it too), even one this device can't open (give its full id); deletes it if nobody else is in it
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
    Invite {
        /// A vault to share with whoever signs up with it, as VAULT or VAULT:ROLE (reader, writer or owner; default:
        /// writer). Repeat for more. They get it the next time one of your devices syncs after that
        #[arg(long)]
        vault: Vec<String>,
    },
    /// The invite codes you made that nobody has used yet
    Invites,
    /// Take back an invite code nobody has used, by its start (as `user invites` lists it): nobody can sign up with it any more
    Uninvite { invite: String },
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
    /// Delete a disabled account for good (admins), with its agents and the
    /// vaults nobody else uses. Asks for your own password.
    Delete { user: String },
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
        /// A vault to share with them too, as VAULT or VAULT:ROLE (reader, writer or owner; default: writer). Repeat
        /// for more. With --code, they get it the next time one of your devices syncs after they sign up
        #[arg(long)]
        vault: Vec<String>,
    },
    /// Take an invite back (a code nobody has used: plaintext user uninvite)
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
    /// Your agents: each one's access, when it was last used, and whether it's off
    Ls,
    /// What an agent did in the vaults you own, newest first
    Activity {
        name: String,
        /// Show this many at most
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Delete its activity for good from the vaults you own instead (each vault's own activity notes that you cleared it)
        #[arg(long)]
        clear: bool,
    },
    /// Remove an agent for good: its key stops working everywhere, it leaves each vault of yours (which gets a new
    /// key), and its child agents go too
    Rm { name: String },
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
    let a = Zeroizing::new(state::prompt_password("New password: ")?);
    let b = Zeroizing::new(state::prompt_password("Again: ")?);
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
    let chose = f.password || f.totp || f.import_key.is_some() || f.notes.is_some() || f.location.is_some() || f.sign_in_with.is_some() || !f.field.is_empty() || !f.concealed.is_empty();
    if chose && s.policy(vid).contents == Contents::Names {
        return Err(format!(
            "{} sees names only in {}: it may set the title, username, URLs and tags there, and --generate makes a password or an SSH key without it seeing it",
            s.username(),
            s.vaults[vid].meta.name
        )
        .into());
    }
    Ok(())
}

fn apply_fields(item: &mut Item, f: &Fields) -> Res<()> {
    let number = card::number(item).to_string();
    if let Some(u) = &f.username {
        item.username = u.clone();
    }
    if f.password {
        item.password = ask_secret("Password: ")?.to_string();
    }
    if f.generate && item.kind == "ssh_key" {
        ssh::fill(item, None, &ssh::generate(f.key_type.unwrap_or(KeyType::Ed25519).kind()));
    } else if f.key_type.is_some() {
        return Err("--key-type is for an SSH key item (--kind ssh_key)".into());
    } else if f.generate {
        item.password = tools::generate(&Recipe::default());
    }
    if let Some(file) = &f.import_key {
        ssh::fill(item, None, &read_key(file)?);
    }
    if !f.url.is_empty() {
        item.urls = f.url.clone();
    }
    if f.exact_websites || f.any_subdomain {
        item.exact_host = f.exact_websites;
    }
    if f.favorite || f.no_favorite {
        item.favorite = f.favorite;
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
            let (s, f) = set_field(item, label, kind, value)?;
            // One set here is somebody's own word, the number's network or not.
            item.sections[s].fields[f].extra.remove(card::FROM_NUMBER);
        }
    }
    if f.sign_in_with.is_some() {
        signin::tidy(&mut item.sections);
    }
    for (value, kind, label) in [(&f.location, place::KIND, "Location"), (&f.sign_in_with, signin::KIND, signin::LABEL)] {
        let Some(v) = value else { continue };
        let mut says = item.sections.iter_mut().flat_map(|s| &mut s.fields).filter(|f| f.kind == kind || (kind == signin::KIND && signin::says(f)));
        match says.next() {
            Some(f) => {
                (f.kind, f.value) = (kind.into(), v.clone());
                // Another that says so would still.
                says.filter(|_| kind == signin::KIND).for_each(|f| f.value.clear());
            }
            None if v.trim().is_empty() => {}
            None => {
                let field = Field { label: label.into(), kind: kind.into(), value: v.clone(), ..Default::default() };
                match item.sections.iter_mut().find(|s| s.title.is_empty()) {
                    Some(s) => s.fields.push(field),
                    None => item.sections.push(Section { title: String::new(), fields: vec![field] }),
                }
            }
        }
    }
    for f in item.sections.iter_mut().flat_map(|s| &mut s.fields).filter(|f| f.kind == place::KIND) {
        f.value = place::tidy(&f.value);
    }
    for f in item.sections.iter_mut().flat_map(|s| &mut s.fields).filter(|f| f.kind == signin::KIND) {
        f.value = signin::named(&f.value);
    }
    if card::number(item) != number {
        card::fill_type(&item.kind, &mut item.sections);
    }
    Ok(())
}

/// A new, empty item of `kind`: a built-in one, by its id or name, or someone's template by name, one in the item's own
/// vault first. Any other name is a kind with no fields of its own.
fn new_of_kind(s: &S, vid: &Hex, kind: &str) -> Res<Item> {
    let same = |a: &str| a.to_lowercase() == kind.trim().to_lowercase();
    if let Some(id) = item::kind_called(kind) {
        return Ok(item::template(id));
    }
    let named: Vec<_> = s.templates().into_iter().filter(|(.., t)| same(&t.name)).collect();
    // Two of one name in a vault: made on two devices at once.
    match &named.iter().filter(|(v, ..)| v == vid).collect::<Vec<_>>()[..] {
        [] => {}
        [(.., t)] => return Ok(t.item()),
        two => return Err(same_name(&s.vaults[vid].meta.name, kind, two.iter().map(|(_, id, _)| id)).into()),
    }
    match &named[..] {
        [] => {
            note!("{kind} isn't a kind or a template here, so the apps show it without fields of its own. `plaintext kinds` lists them.");
            Ok(Item { kind: kind.trim().into(), ..Default::default() })
        }
        [(.., t)] => Ok(t.item()),
        [(v, ..), rest @ ..] if rest.iter().all(|(o, ..)| o == v) => Err(same_name(&s.vaults[v].meta.name, kind, named.iter().map(|(_, id, _)| id)).into()),
        _ => Err(format!("{} all have a template called {kind}: rename one, or add the item to the vault whose template you mean", named.iter().map(|(v, ..)| *v).collect::<std::collections::BTreeSet<_>>().iter().map(|v| s.vaults[v].meta.name.as_str()).collect::<Vec<_>>().join(", ")).into()),
    }
}

/// Templates of one name in one vault, which only their ids tell apart.
fn same_name<'a>(vault: &str, name: &str, ids: impl Iterator<Item = &'a Hex>) -> String {
    format!("{vault} has more than one template called {name}: rename or delete one by its id ({})", ids.map(|i| i.to_string()).collect::<Vec<_>>().join(", "))
}

/// The types a template's field can have, as the apps' editors offer them.
const FIELD_TYPES: &[&str] = &["text", "concealed", "email", "url", "phone", "date", "month_year", "address", place::KIND, "otp", "card_number", "ssh_key", signin::KIND];

/// `template new` and `edit`: the fields to take off, then `Label=type` or `Section/Label=type` for each to add or change.
fn template_fields(t: &mut Template, add: &[String], remove: &[String]) -> Res<()> {
    let mut it = Item { title: "the template".into(), sections: std::mem::take(&mut t.sections), ..Default::default() };
    for whole in remove {
        let (section, label) = whole.split_once('/').map_or((None, whole.trim()), |(s, l)| (Some(s.trim()), l.trim()));
        let fields = |it: &Item| it.sections.iter().map(|s| s.fields.len()).sum::<usize>();
        let before = fields(&it);
        for s in it.sections.iter_mut() {
            let here = section.is_none_or(|x| s.title.eq_ignore_ascii_case(x));
            s.fields.retain(|f| !(f.label.eq_ignore_ascii_case(whole.trim()) || (here && f.label.eq_ignore_ascii_case(label))));
        }
        if fields(&it) == before {
            return Err(format!("the template has no field called {whole}").into());
        }
    }
    for f in add {
        let (label, kind) = f.rsplit_once('=').map_or((f.as_str(), None), |(l, k)| (l, Some(k.trim())));
        if let Some(kind) = kind.filter(|k| !FIELD_TYPES.contains(k)) {
            return Err(format!("{kind} isn't a type of field: they are {}", FIELD_TYPES.join(", ")).into());
        }
        // One that's there keeps its type when none is given: a hidden field never turns into plain text by itself.
        let (s, f) = set_field(&mut it, label, kind.unwrap_or("text"), "")?;
        if let Some(kind) = kind {
            it.sections[s].fields[f].kind = kind.into();
        }
    }
    t.sections = it.sections;
    if let Some(long) = t.sections.iter().flat_map(|s| s.fields.iter().map(|f| &f.label).chain([&s.title])).find(|n| n.chars().count() > template::LABEL_MAX) {
        return Err(format!("{long} is too long: a section's or field's name can have up to {} characters", template::LABEL_MAX).into());
    }
    Ok(())
}

/// The one template called `name` (or with that id), in `vault` when it's given.
fn one_template(s: &S, name: &str, vault: &Option<String>) -> Res<(Hex, Hex, Template)> {
    let v = vault_opt(s, vault)?;
    let mut hits: Vec<_> = s.templates().into_iter().filter(|(vid, id, t)| v.is_none_or(|v| v == *vid) && (t.name.to_lowercase() == name.trim().to_lowercase() || id.to_string() == name)).collect();
    match hits.len() {
        1 => Ok(hits.remove(0)),
        0 => Err(format!("no template is called {name} (`plaintext kinds` lists them)").into()),
        _ if hits.iter().all(|h| h.0 == hits[0].0) => Err(same_name(&s.vaults[&hits[0].0].meta.name, name, hits.iter().map(|h| &h.1)).into()),
        _ => Err(format!("more than one vault has a template called {name}: say which with --vault").into()),
    }
}

fn template_cmd(c: TemplateCmd) -> Res<()> {
    let mut s = state::open()?;
    let icon_of = |icon: &str| match template::ICONS.iter().find(|(id, _)| *id == icon) {
        Some(_) => Ok(icon.to_string()),
        None => Err(format!("--icon is one of {}", template::ICONS.iter().map(|(id, _)| *id).collect::<Vec<_>>().join(", "))),
    };
    let (vid, id, t, said) = match c {
        TemplateCmd::New { name, from, icon, field, vault } => {
            let vid = match vault_opt(&s, &vault)? {
                Some(v) => v,
                None => s.default_vault()?,
            };
            let mut t = match from {
                Some(item) => Template::of(&s.one(&item, None)?.2),
                None => Template::default(),
            };
            t.name = name.clone();
            if let Some(i) = icon {
                t.icon = icon_of(&i)?;
            }
            template_fields(&mut t, &field, &[])?;
            let said = format!("Added the template {name} to {}: `plaintext add TITLE --kind '{name}'` starts an item from it.", s.vaults[&vid].meta.name);
            (vid, new_item_id(), Some(t), said)
        }
        TemplateCmd::Edit { template, rename, icon, field, remove_field, vault } => {
            let (vid, id, mut t) = one_template(&s, &template, &vault)?;
            if let Some(n) = rename {
                t.name = n;
            }
            if let Some(i) = icon {
                t.icon = icon_of(&i)?;
            }
            template_fields(&mut t, &field, &remove_field)?;
            (vid, id, Some(t), "Saved. Items already made from it stay as they are.".into())
        }
        TemplateCmd::Rm { template, vault } => {
            let (vid, id, t) = one_template(&s, &template, &vault)?;
            (vid, id, None, format!("Deleted the template {}. Items made from it stay as they are.", t.name))
        }
    };
    if t.as_ref().is_some_and(|t| t.name.chars().count() > template::NAME_MAX) {
        return Err(format!("a template's name can have up to {} characters", template::NAME_MAX).into());
    }
    s.set_template_here(&vid, id, t)?;
    let r = s.sync_vault(&vid);
    kept(&s, r)?;
    say!("{said}");
    Ok(())
}

/// `plaintext kinds`: what `--kind` takes, with each one's fields.
fn kinds(json: bool) -> Res<()> {
    let s = state::open()?;
    let fields = |it: &Item| it.sections.iter().flat_map(|x| x.fields.iter().map(|f| (x.title.clone(), f.label.clone(), f.kind.clone()))).collect::<Vec<_>>();
    // A field's section, label and type; a template's vault and id.
    type Row = (String, String, Option<(String, Hex)>, Vec<(String, String, String)>);
    let mut rows: Vec<Row> = item::KINDS.iter().map(|(id, name, _)| ((*id).into(), (*name).into(), None, fields(&item::template(id)))).collect();
    rows.extend(s.templates().into_iter().map(|(v, id, t)| (t.item_kind().into(), t.name.clone(), Some((s.vaults[&v].meta.name.clone(), id)), fields(&t.item()))));
    if json {
        let out: Vec<_> = rows.iter().map(|(kind, name, of, f)| serde_json::json!({"kind": kind, "name": name, "vault": of.as_ref().map(|o| &o.0), "template": of.as_ref().map(|o| o.1), "fields": f.iter().map(|(s, l, t)| serde_json::json!({"section": s, "label": l, "type": t})).collect::<Vec<_>>()})).collect();
        say!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    let list = |f: &[(String, String, String)]| f.iter().map(|(_, l, _)| l.as_str()).collect::<Vec<_>>().join(", ");
    for (kind, name, _, f) in rows.iter().filter(|r| r.2.is_none()) {
        say!("{kind:<18} {name:<18} {}", list(f));
    }
    for (_, name, of, f) in rows.iter().filter(|r| r.2.is_some()) {
        say!("{name:<37} {} (template in {})", list(f), of.as_ref().map_or("", |o| &o.0));
    }
    Ok(())
}

/// `--import-key`: the private key in `file`, asking for its passphrase when it has one.
fn read_key(file: &std::path::Path) -> Res<ssh::Key> {
    let data = Zeroizing::new(std::fs::read(file).map_err(|e| format!("couldn't read {}: {e}", file.display()))?);
    let text = Zeroizing::new(String::from_utf8_lossy(&data).into_owned());
    let mut r = ssh::Key::import(&text, "");
    if let Err(ssh::Refused::Passphrase) = r {
        r = ssh::Key::import(&text, &ask_secret("The key's passphrase (used once, not kept): ")?);
    }
    r.map_err(|e| match e {
        ssh::Refused::Why(why) => why.into(),
        _ => "that isn't this key's passphrase".into(),
    })
}

/// After a save that made or imported an SSH key: its public half, to put where it signs in.
fn say_key(it: &Item) {
    if let Some(Ok(k)) = ssh::Key::of(it) {
        say!("Public key:  {}\nFingerprint: {}", k.public_line(), k.fingerprint());
    }
}

/// What `watchtower --dismiss` takes, as people say it.
#[derive(clap::ValueEnum, Clone, Copy)]
enum Dismissible {
    TwoFactor,
    Expiring,
    Duplicate,
    BreachedSite,
    Passkey,
}

impl Dismissible {
    fn finding(self) -> tools::Finding {
        match self {
            Dismissible::TwoFactor => tools::Finding::NoTwoFactor,
            Dismissible::Expiring => tools::Finding::Expiring,
            Dismissible::Duplicate => tools::Finding::Duplicate,
            Dismissible::BreachedSite => tools::Finding::BreachedSite,
            Dismissible::Passkey => tools::Finding::PasskeyAvailable,
        }
    }
}

/// Have I Been Pwned's breached sites when asked for (`--breaches`), else none.
fn breached_sites(asked: bool) -> Res<SiteBreaches> {
    if asked { Ok(plaintext_client::breached_sites(&Http::new(plaintext_client::SITES_API))?) } else { Ok(SiteBreaches::default()) }
}

/// `watchtower --dismiss` / `--show-again`: a finding on an item, on every device. Like the apps, it changes without a
/// save: no new version. A duplicate is dismissed on each item of its group, as in the apps: on one alone it stays.
fn dismiss(item: &str, vault: &Option<String>, what: Dismissible, dismiss: bool) -> Res<()> {
    let mut s = state::open()?;
    let (vid, id, it) = s.one(item, vault_opt(&s, vault)?.as_ref())?;
    let title = it.title.clone();
    let sites = breached_sites(dismiss && matches!(what, Dismissible::BreachedSite))?;
    let mut ids = vec![id];
    let mut there = false;
    for f in tools::watch(s.items(None, false).map(|(v, i, it)| ((), v, i, it)), tools::Now { ms: s.clocks_ms().1, breaches: &sites }).iter().filter(|f| (f.vault, f.id) == (vid, id)) {
        there = f.findings.contains(&what.finding()) || f.dismissed.contains(&what.finding());
        if let Dismissible::Duplicate = what {
            ids.extend(f.copies());
        }
    }
    if dismiss && !there {
        return Err(format!("Watchtower doesn't say that of {title}, so there's nothing to dismiss").into());
    }
    let r = s.set_dismissed(&vid, &ids, what.finding(), dismiss, &sites);
    kept(&s, r)?;
    let name = clap::ValueEnum::to_possible_value(&what).map(|v| v.get_name().to_string()).unwrap_or_default();
    let short = &id.to_string()[..8];
    match (what, dismiss) {
        (Dismissible::TwoFactor, true) => say!("Watchtower stops suggesting two-factor for {title}. `plaintext watchtower --show-again {short}` brings it back."),
        (Dismissible::TwoFactor, false) => say!("Watchtower suggests two-factor for {title} again."),
        (_, true) => say!("Dismissed for {title}. `plaintext watchtower --show-again {short} --finding {name}` brings it back."),
        (_, false) => say!("Watchtower shows it for {title} again."),
    }
    Ok(())
}

/// One of a Watchtower row's flags (`Session::watchtower`), in words.
fn flag_words(r: &serde_json::Value, flag: &str) -> String {
    let s = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
    match flag {
        "no_two_factor" => "no 2FA code saved".into(),
        "passkey_available" => "the site takes passkeys".into(),
        "breached" => "breached password".into(),
        "breached_site" => format!("the site was breached on {} ({}), after this password was set", s(&r["site_breach"]["date"]), s(&r["site_breach"]["name"])),
        "expiring" => format!("{} {}", if r["expired"] == true { "expired" } else { "expires" }, s(&r["expires"])),
        "duplicate" => match r["duplicate_of"].as_array().map_or(0, Vec::len) {
            1 => "looks like a copy of another item".into(),
            n if n == plaintext_client::organize::MOST_COPIES => format!("looks like a copy of {n} or more other items"),
            n => format!("looks like a copy of {n} other items"),
        },
        f => f.into(),
    }
}

/// Set by Ctrl+C while an import runs (`stoppable`), which then stops before its next item: what it saved so far
/// still syncs. A second Ctrl+C ends the process at once, as before.
static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Runs `f` with Ctrl+C setting `STOP` instead of ending the process.
fn stoppable<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(unix)]
    extern "C" fn on_int(_: libc::c_int) {
        if STOP.swap(true, std::sync::atomic::Ordering::Relaxed) {
            // SAFETY: _exit is async-signal-safe.
            unsafe { libc::_exit(130) };
        }
    }
    #[cfg(unix)]
    // SAFETY: the handler only stores to an atomic, which is async-signal-safe. Ctrl+C ignored already (a script's
    // `cmd &`) stays ignored.
    let old = unsafe { libc::signal(libc::SIGINT, on_int as *const () as libc::sighandler_t) };
    #[cfg(unix)]
    if old == libc::SIG_IGN {
        // SAFETY: puts back what was there.
        unsafe { libc::signal(libc::SIGINT, old) };
    }
    #[cfg(windows)]
    unsafe extern "system" fn on_ctrl(t: u32) -> windows_sys::core::BOOL {
        // Not handled (0): Windows ends the process, as for a second Ctrl+C.
        if t != windows_sys::Win32::System::Console::CTRL_C_EVENT || STOP.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return 0;
        }
        1
    }
    #[cfg(windows)]
    // SAFETY: registers a handler that only stores to an atomic; removed below.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(on_ctrl), 1)
    };
    let r = f();
    #[cfg(unix)]
    // SAFETY: puts back the handler that was there.
    unsafe {
        libc::signal(libc::SIGINT, old)
    };
    #[cfg(windows)]
    // SAFETY: removes the handler added above.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(on_ctrl), 0)
    };
    r
}

/// Bytes as `1.2 MB`.
fn size(b: u64) -> String {
    match b {
        0..1000 => format!("{b} bytes"),
        1000..1_000_000 => format!("{:.1} kB", b as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", b as f64 / 1e6),
        _ => format!("{:.1} GB", b as f64 / 1e9),
    }
}

/// `plaintext archive` and `unarchive`. Archive changes without a save, as in the apps: no new version.
fn archive(item: &str, vault: &Option<String>, archive: bool) -> Res<()> {
    let mut s = state::open()?;
    let (vid, id, mut it) = s.one(item, vault_opt(&s, vault)?.as_ref())?;
    let title = it.title.clone();
    it.set_archived(archive);
    let r = s.put_item(&vid, id, it);
    kept(&s, r)?;
    match archive {
        true => say!("Archived {title}. `plaintext ls --archived` lists it, and `plaintext unarchive {}` brings it back.", &id.to_string()[..8]),
        false => say!("Took {title} out of the archive."),
    }
    Ok(())
}

/// Whether `ls` lists an item: archived ones only with --archived (in Recently Deleted every one is archived), and
/// only favorites, a kind or a tag when asked. Tags are told apart exactly, as in the apps' sidebar.
fn listed(i: &Item, archived: bool, favorites: bool, kind: Option<&str>, tag: Option<&str>) -> bool {
    i.archived == archived && (!favorites || i.favorite) && kind.is_none_or(|k| i.kind.to_lowercase() == k.to_lowercase()) && tag.is_none_or(|t| i.tags.iter().any(|x| x == t))
}

/// The credential id of an item's passkey for `site` (its `rp_id`), or `user@site` when it has several there, or
/// the start of its id (as `get --json` shows it) when even that names more than one (a site registered again).
fn passkey_id(it: &Item, site: &str) -> Res<Vec<u8>> {
    use base64::Engine;
    let id = |p: &item::Passkey| base64::engine::general_purpose::STANDARD.encode(&p.credential_id.0);
    let on = |rp: &str| it.passkeys.iter().filter(|p| p.rp_id.eq_ignore_ascii_case(rp)).collect::<Vec<_>>();
    let mut hits = on(site);
    if hits.is_empty()
        && let Some((user, rp)) = site.rsplit_once('@')
    {
        hits = on(rp).into_iter().filter(|p| p.user_name == user).collect();
    }
    if hits.is_empty() && site.len() >= 4 {
        hits = it.passkeys.iter().filter(|p| id(p).starts_with(site)).collect();
    }
    match hits[..] {
        [p] => Ok(p.credential_id.0.clone()),
        [] => Err(format!("{} has no passkey for {site}", it.title).into()),
        _ => Err(format!(
            "{} has {} passkeys for {site}: name one as USER@SITE, or by the start of its id ({})",
            it.title,
            hits.len(),
            hits.iter().map(|p| format!("{}@{} {}", p.user_name, p.rp_id, id(p).chars().take(8).collect::<String>())).collect::<Vec<_>>().join(", ")
        )
        .into()),
    }
}

/// A field's section and its place there.
type Place = (usize, usize);

/// The field called `label`, or `Section/label` (`/label` is the unnamed section's, for a label with a slash in it; a
/// field labelled `label`, slash and all, is it too): its section and its place there when it's there, and the section
/// and label it's named by.
fn find_field<'a>(item: &Item, label: &'a str) -> Res<(Option<Place>, Option<&'a str>, &'a str)> {
    let whole = label.trim();
    let (section, label) = match whole.split_once('/') {
        _ if item.sections.iter().flat_map(|s| &s.fields).any(|f| f.label.eq_ignore_ascii_case(whole)) => (None, whole),
        Some((s, l)) => (Some(s.trim()), l.trim()),
        None => (None, whole),
    };
    let fits = |s: &Section| section.is_none_or(|t| s.title.eq_ignore_ascii_case(t));
    let has = |s: &Section| s.fields.iter().any(|f| f.label.eq_ignore_ascii_case(label));
    // Named sections may be told apart; two fields of one label in one section can't, so the first gets it.
    if section.is_none() && item.sections.iter().filter(|s| has(s)).map(|s| s.title.to_lowercase()).collect::<std::collections::BTreeSet<_>>().len() > 1 {
        return Err(format!("{label} is in more than one section of {}: name one as Section/{label}", item.title).into());
    }
    let found = item.sections.iter().enumerate().filter(|(_, s)| fits(s)).find_map(|(i, s)| Some((i, s.fields.iter().position(|f| f.label.eq_ignore_ascii_case(label))?)));
    Ok((found, section, label))
}

/// `--rename-field Label=New name`.
fn rename_field(item: &mut Item, spec: &str) -> Res<()> {
    let (from, to) = spec.split_once('=').map(|(f, t)| (f.trim(), t.trim())).filter(|(_, t)| !t.is_empty()).ok_or("--rename-field takes Label=New name")?;
    let (Some((i, j)), ..) = find_field(item, from)? else { return Err(format!("{} has no field called {from}", item.title).into()) };
    let fields = &mut item.sections[i].fields;
    if fields.iter().enumerate().any(|(n, f)| n != j && f.label.eq_ignore_ascii_case(to)) {
        return Err(format!("there's a field called {to} beside it already").into());
    }
    fields[j].label = to.into();
    Ok(())
}

/// Whether someone who sees names only may make this `--rename-field`: not from a label another field has, nor to one.
/// The item's history says which labels' values changed, so two fields taking each other's places would say whether their
/// values are equal (as MCP's `update_item`; DESIGN "History, values left out").
fn blind_rename(item: &Item, spec: &str) -> Res<()> {
    let Some((from, to)) = spec.split_once('=') else { return Ok(()) };
    let (Some((i, j)), ..) = find_field(item, from)? else { return Ok(()) };
    let from = &item.sections[i].fields[j].label;
    let called = |l: &str| item.sections.iter().flat_map(|s| &s.fields).filter(|f| f.label.eq_ignore_ascii_case(l)).count();
    if called(from) > 1 || (called(to.trim()) > 0 && !to.trim().eq_ignore_ascii_case(from)) {
        return Err(format!("another field of {} has that label: with names only, you can't rename {from} to {}", item.title, to.trim()).into());
    }
    Ok(())
}

/// The section called `title` (the first, when an import made two), or the one without a name for `/`.
fn find_section(item: &Item, title: &str) -> Res<usize> {
    let title = match title.trim() {
        "" => return Err("say which section, by its name (/ is the one without)".into()),
        "/" => "",
        t => t,
    };
    item.sections.iter().position(|s| s.title.eq_ignore_ascii_case(title)).ok_or_else(|| match title {
        "" => format!("every section of {} has a name", item.title).into(),
        t => format!("{} has no section called {t}", item.title).into(),
    })
}

/// The section to take off by `title`: never one of several called that, which would say nothing of the others.
fn sole_section(item: &Item, title: &str) -> Res<usize> {
    let i = find_section(item, title)?;
    match item.sections.iter().filter(|s| s.title.eq_ignore_ascii_case(&item.sections[i].title)).count() {
        1 => Ok(i),
        n => Err(format!("{} has {n} sections called {}: --rename-section gives the first another name", item.title, title.trim()).into()),
    }
}

/// `--rename-section Section=New name`.
fn rename_section(item: &mut Item, spec: &str) -> Res<()> {
    let (from, to) = spec.split_once('=').map(|(f, t)| (f.trim(), t.trim())).filter(|(_, t)| !["", "/"].contains(t)).ok_or("--rename-section takes Section=New name")?;
    let i = find_section(item, from)?;
    if item.sections.iter().enumerate().any(|(n, s)| n != i && s.title.eq_ignore_ascii_case(to)) {
        return Err(format!("there's a section called {to} already").into());
    }
    item.sections[i].title = to.into();
    Ok(())
}

/// `--field` / `--concealed`: the field called `label` (`find_field`) gets `value`, a date or a month in the form every
/// app reads. It keeps its place and kind, but turns hidden for `--concealed`, so a kind's fields fill in by label;
/// else a new field of `kind` goes at the end of the section, which is made if it isn't there.
/// Gives where it is: its section and its place there.
fn set_field(item: &mut Item, label: &str, kind: &str, value: &str) -> Res<(usize, usize)> {
    let (found, section, label) = find_field(item, label)?;
    if let Some((i, j)) = found {
        let f = &mut item.sections[i].fields[j];
        f.value = plaintext_client::plaintext_core::dates::read(&f.kind, value, "");
        if kind == "concealed" && !item::SECRET_KINDS.contains(&f.kind.as_str()) {
            f.kind = kind.into();
        }
        return Ok((i, j));
    }
    // A card's address goes into its separate fields, as the apps' editors put it there.
    if item.kind == "card" && section.is_none() && kind == "text" && label.eq_ignore_ascii_case("address") {
        let read = address::section(address::SECTION, &address::read(value));
        let mut at = vec![];
        for f in &read.fields {
            at.push(set_field(item, &format!("{}/{}", address::SECTION, f.label), &f.kind, &f.value)?);
        }
        return Ok(at[0]);
    }
    let field = Field { label: label.into(), kind: kind.into(), value: value.into(), ..Default::default() };
    let title = section.unwrap_or_default();
    let i = item.sections.iter().position(|s| s.title.eq_ignore_ascii_case(title)).unwrap_or_else(|| {
        item.sections.push(Section { title: title.into(), fields: vec![] });
        item.sections.len() - 1
    });
    item.sections[i].fields.push(field);
    Ok((i, item.sections[i].fields.len() - 1))
}

/// What `get` prints for notes hidden until revealed, without --reveal.
const HIDDEN_NOTES: &str = "(hidden, --reveal to show)";

/// `it` with only what `--only` names: a part's id (`Item::share_parts`) or a field's label, in any case. A name nothing
/// has, or that two fields share, is an error, never a guess about what to share.
fn only_parts(it: &Item, only: &[String]) -> Res<Item> {
    let parts = it.share_parts();
    let mut ids = vec![];
    for name in only.iter().map(|n| n.trim()) {
        let hits: Vec<_> = match parts.iter().find(|p| p.id == name) {
            Some(p) => vec![p],
            None => parts.iter().filter(|p| p.label.eq_ignore_ascii_case(name)).collect(),
        };
        match hits.as_slice() {
            [p] => ids.push(p.id.clone()),
            hits => {
                let known: Vec<&str> = parts.iter().map(|p| p.id.as_str()).collect();
                let why = if hits.is_empty() { "nothing in this item is" } else { "more than one field is" };
                return Err(format!("{why} called \"{name}\"; it has: {}", known.join(", ")).into());
            }
        }
    }
    it.shareable_parts(&ids).ok_or_else(|| "that field is gone".into())
}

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

/// Notes for a terminal, their Markdown as styles (`notes::parse`), each piece made safe first (`clean`). A link's
/// address is in the text.
fn styled_notes(notes: &str) -> String {
    use plaintext_client::plaintext_core::notes::{Kind, parse};
    let mut out = String::new();
    let mut last = None;
    for b in parse(notes) {
        if let Some(last) = last {
            out.push_str(if (last, b.kind) == (Kind::Item, Kind::Item) { "\n" } else { "\n\n" });
        }
        last = Some(b.kind);
        // Further lines of an item line up with its first.
        let indent = "  ".repeat(b.level as usize);
        let (lead, next) = if b.kind == Kind::Item { (format!("{indent}{} ", b.marker), format!("\n{indent}{}", " ".repeat(b.marker.chars().count() + 1))) } else { (String::new(), "\n".into()) };
        out.push_str(&lead);
        for s in &b.spans {
            let style: String = [(s.bold || b.kind == Kind::Heading, "1"), (s.italic, "3"), (s.link.is_some(), "4"), (s.code || b.kind == Kind::Code, "36")]
                .iter()
                .filter(|(on, _)| *on)
                .map(|(_, code)| format!("\x1b[{code}m"))
                .collect();
            let text = clean(&s.text).replace('\n', &next);
            out.push_str(&if style.is_empty() { text } else { format!("{style}{text}\x1b[0m") });
        }
    }
    out
}

/// `related`: the titles and ids of the items linked to it (`Session::related`).
fn show(item: &Item, vault: &str, related: &[(Hex, &Item)]) {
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
    for s in &card::shown_sections(&item.kind, &item.sections) {
        if !s.title.is_empty() {
            say!("  [{}]", s.title);
        }
        for f in &s.fields {
            row(&f.label, &f.value);
        }
    }
    if let Some(k) = ssh::shown(item) {
        row("public key", &k.public.unwrap_or_default());
        row("fingerprint", &k.fingerprint.unwrap_or_default());
    }
    row("tags", &item.tags.join(", "));
    for (id, it) in related {
        row("related", &format!("{} ({})", it.title, &id.to_string()[..8]));
    }
    for f in &item.files {
        row("file", &format!("{} ({} bytes)", f.name, f.size));
    }
    if !item.passkeys.is_empty() {
        row("passkeys", &item.passkeys.iter().map(|p| if p.user_name.is_empty() { p.rp_id.clone() } else { format!("{} ({})", p.rp_id, p.user_name) }).collect::<Vec<_>>().join(", "));
    }
    if let Some(n) = item.extra.get("bitwarden_passkeys").and_then(|v| v.as_array()).map(Vec::len) {
        row("passkeys", &format!("{n} from Bitwarden that couldn't be imported (see `plaintext get ITEM --json`)"));
    }
    if let Some(n) = item.extra.get("cxf_credentials").and_then(|v| v.as_array()).map(Vec::len) {
        row("not imported", &format!("{n} from Credential Exchange that couldn't be read (see `plaintext get ITEM --json`)"));
    }
    if item.extra.contains_key("bitwarden_item") {
        row("not imported", "its details, of a kind from Bitwarden that Plaintext doesn't know (see `plaintext get ITEM --json`)");
    }
    for p in &item.password_history {
        // An import may not say when (Bitwarden's history has no date Plaintext keeps).
        row("old password", &if p.changed == 0 { p.password.clone() } else { format!("{}  (replaced {})", p.password, local_day(p.changed / 1000)) });
    }
    // Styled where a terminal shows styles (on Windows that's sure only of Windows Terminal); a pipe or a file gets what was typed.
    let plain = std::env::var_os("NO_COLOR").is_some() || std::env::var("TERM").is_ok_and(|t| t == "dumb") || (cfg!(windows) && std::env::var_os("WT_SESSION").is_none());
    if !item.notes.is_empty() && !plain && std::io::IsTerminal::is_terminal(&std::io::stdout()) {
        println!("  {:<12} {}", "notes", styled_notes(&item.notes));
    } else {
        row("notes", &item.notes);
    }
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
    // As `show` has them: a card's Type says its number's network.
    let it = Item { sections: card::shown_sections(&it.kind, &it.sections), ..it.clone() };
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
            let kit = Zeroizing::new(plaintext_client::kit::pdf(&sk.encode(), &cfg.server, &username, &long_day(now())));
            match s.save_account_login(&cfg.server, &pw, &sk.encode(), Some(&kit)) {
                Ok(attached) => {
                    let _ = state::save(&s);
                    let with = if attached { "your Secret Key and your Emergency Kit" } else { "your Secret Key" };
                    say!("A login for this account, with {with}, is in your Account vault. Keep the Secret Key outside it too: a copy in the vault can't open the vault.");
                }
                Err(e) => note!("\nCouldn't save a login for this account in your Account vault ({e}). Your account is ready anyway."),
            }
            say!("Run `plaintext kit` to save your Emergency Kit as a PDF to print.");
            // Checked after the account exists, so a mismatch never costs the Secret Key.
            if let Some(e) = invite.as_deref().filter(|c| c.contains('.')).and_then(|c| s.trust_inviter(c).err()) {
                note!("\nWarning: couldn't confirm who invited you ({e}).");
                note!("The server showed keys for them that don't match your invite code. Someone may be listening in.");
                note!("Don't share anything with them until you've compared fingerprints in person: `plaintext user verify NAME --fingerprint ...`.");
            }
        }
        Cmd::Signin { code: true, .. } => {
            let code = ask_secret("Sign-in code (from your Emergency Kit or another device's Add a device): ")?;
            let (server, username, sk) = plaintext_client::parse_device_code(&code).ok_or("that isn't a Plaintext sign-in code")?;
            let cfg = Config { server: server.trim_end_matches('/').into(), username };
            state::http(&cfg.server)?;
            let sk = plaintext_client::plaintext_core::crypto::SecretKey::parse(&sk)?;
            // The code chose the server: say which before the password goes to it (DESIGN "A sign-in code names its server").
            note!("This code signs you in as {} on {}.", cfg.username, cfg.server);
            // Saved only once the password proves it's this account's, as for a scanned code.
            let s = state::sign_in_with(&cfg, &sk)?;
            state::save_secret_key(&cfg, &sk)?;
            state::save_config(&cfg)?;
            say!("Signed in as {} on {} until you run `plaintext lock` (or 12 hours pass).", s.username(), cfg.server);
        }
        Cmd::Signin { server, username: _, qr: true, .. } => {
            let server = server.map(|s| s.trim_end_matches('/').to_string()).or(state::load_config().ok().map(|c| c.server)).ok_or("--server is needed the first time")?;
            let (username, sk) = scanned(&server)?;
            let cfg = Config { server, username };
            // Saved only once it signed in: someone who glimpsed the code could answer first with another key.
            let s = state::sign_in_with(&cfg, &sk)?;
            state::save_secret_key(&cfg, &sk)?;
            state::save_config(&cfg)?;
            say!("Signed in as {} until you run `plaintext lock` (or 12 hours pass).", s.username());
        }
        Cmd::Signin { server, username, qr: false, .. } => {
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
            // Best effort, as the apps' About: whoami works without it.
            if let Ok(i) = plaintext_client::server_info(&s.t) {
                say!("server {}, version {}", s.t.base, i.version);
            }
        }
        Cmd::Kit { output } => {
            let path = std::path::Path::new(&output);
            if path.exists() {
                return Err(format!("{output} is there already: give another file with --output").into());
            }
            let (cfg, sk) = secret_key_again()?;
            let pdf = Zeroizing::new(plaintext_client::kit::pdf(&sk.encode(), &cfg.server, &cfg.username, &long_day(now())));
            // A new file only, readable only by you: one that turned up while the password was asked for stays as it was.
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
            let mut f = o.open(path).map_err(|e| format!("couldn't make {output}: {e}"))?;
            if let Err(e) = f.write_all(&pdf).and_then(|_| f.sync_all()) {
                let _ = std::fs::remove_file(path);
                return Err(e.into());
            }
            say!("Saved your Emergency Kit as {output}. Print it and keep it somewhere safe, then delete the file.");
            say!("It holds your Secret Key: with your password, it opens your account.");
        }
        Cmd::Device(DeviceCmd::Code) => {
            // It holds the Secret Key: on a screen in front of someone, never into a pipe or a file.
            if !std::io::IsTerminal::is_terminal(&std::io::stderr()) {
                return Err("the sign-in code holds your Secret Key, so it's shown only in a terminal".into());
            }
            let (cfg, sk) = secret_key_again()?;
            print_qr(&plaintext_client::device_code(&cfg.server, &cfg.username, &sk.encode()))?;
            eprintln!("On the new device, choose Sign in, then Scan your Emergency Kit or another device. It asks for your password next.");
            eprintln!("Scan this only with the Plaintext app. It holds your Secret Key.");
        }
        Cmd::Device(DeviceCmd::Add) => {
            let code = ask_secret("The code the new device shows (plaintext:pair:…): ")?;
            if plaintext_client::PairingCode::parse(&code).is_none() {
                return Err("that isn't a code from a new device's sign-in screen".into());
            }
            let cfg = state::load_config()?;
            // The Secret Key goes out only to someone who knows the password, as the apps ask for a fingerprint first.
            let s = state::sign_in(&cfg)?;
            let req = s.pairing_request(&code).map_err(|e| match e {
                plaintext_client::Error::Server(404, _) => "that code expired or was already used: show a new one on the new device".into(),
                plaintext_client::Error::Core(_) => "the server changed what that code asks for, so it wasn't used".into(),
                e => e.to_string(),
            })?;
            say!("Sign in {} as {}?", req.device, cfg.name());
            say!("Only do this for a code on a screen in front of you. Someone who shows you a code, on a call say, is trying to get into your account.");
            say!("That device gets your username and Secret Key, and still needs your password.{}", if req.ip.is_empty() { String::new() } else { format!(" It asked from {}.", req.ip) });
            if !confirm("Sign it in? [y/N] ")? {
                return Err("nothing was sent".into());
            }
            s.answer_pairing(&req, &state::secret_key(&cfg)?).map_err(|e| match e {
                plaintext_client::Error::Server(404, _) => "that code expired or was already used: show a new one on the new device".into(),
                e => e.to_string(),
            })?;
            say!("{} is signing in: type your password there.", req.device);
        }
        Cmd::Ls { query, vault, json, deleted, archived, favorites, kind, tag, sort, near } => {
            let here = near.map(|p| place::parse(&p).1.ok_or(format!("{p} has no coordinates in it: give them as \"52.5219, 13.4132\", or a map link that has them"))).transpose()?;
            let s = state::open()?;
            let v = vault_opt(&s, &vault)?;
            let keep = |i: &Item| listed(i, deleted || archived, favorites, kind.as_deref(), tag.as_deref());
            let mut rows: Vec<(Hex, Hex, &Item)> = match &query {
                Some(q) => s.find_where(q, v.as_ref(), deleted, keep),
                None => s.items(v.as_ref(), deleted).filter(|(_, _, i)| keep(i)).collect(),
            };
            rows.sort_by_key(|(_, _, i)| i.title.to_lowercase());
            if sort == "changed" {
                rows.sort_by_key(|(_, _, i)| std::cmp::Reverse(i.updated));
            }
            // A location is a field's value, so where an agent sees names only this says nothing about it.
            let far = |vid: &Hex, i: &Item| here.filter(|_| s.policy(vid).contents > Contents::Names).and_then(|h| place::near(i, h, 0.0));
            if here.is_some() {
                rows.retain(|(v, _, i)| far(v, i).is_some());
                rows.sort_by(|a, b| far(&a.0, a.2).partial_cmp(&far(&b.0, b.2)).expect("numbers"));
            }
            used_vaults(&s, v.as_ref());
            report(&s, "cli:ls");
            if json {
                let out: Vec<_> = rows
                    .iter()
                    .map(|(vid, id, i)| {
                        let mut row = serde_json::json!({"id": id, "vault": s.vaults[vid].meta.name, "title": i.title, "kind": i.kind, "username": i.username, "urls": i.urls, "favorite": i.favorite});
                        // An agent that may compare values there (DESIGN "Agents"): each value's fingerprint, by field label.
                        if s.policy(vid).compare {
                            let (mut fps, fields) = plaintext_client::organize::fingerprints(&s.vaults[vid], i);
                            fps["fields"] = i.sections.iter().flat_map(|x| &x.fields).zip(fields).map(|(f, x)| serde_json::json!({"label": f.label, "fingerprint": x})).collect();
                            row["fingerprints"] = fps;
                        }
                        if let Some(m) = far(vid, i) {
                            row["meters"] = (m.round() as u64).into();
                        }
                        organize::with_history(row, i)
                    })
                    .collect();
                say!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                for (vid, id, i) in rows {
                    // A card's network and last four digits, as the apps' lists have them, only for who may see its number.
                    let card = i.kind == "card" && i.username.is_empty() && s.policy(&vid).contents == Contents::See;
                    let who = if card { i.subtitle() } else { i.username.clone() };
                    let far = far(&vid, i).map(|m| format!("{:>4.0} m  ", m)).unwrap_or_default();
                    say!("{}  {far}{:<32} {:<24} {}", &id.to_string()[..8], i.title, who, s.vaults[&vid].meta.name);
                }
            }
        }
        Cmd::Get { item, field, vault, json, reveal, qr, link } => {
            let s = match plaintext_client::plaintext_core::link::parse(&item) {
                Some((v, _)) if vault.is_none() => state::open_with(&v)?,
                _ => state::open()?,
            };
            let (vid, id, mut it) = s.one(&item, vault_opt(&s, &vault)?.as_ref())?;
            if link {
                say!("{}", plaintext_client::plaintext_core::link::item_link(None, &vid, &id));
                return Ok(());
            }
            used(vid, Some(id));
            // An agent that may not see its values gets what MCP's get_item shows with names only: no value, history
            // masked, fingerprints where it may compare values (DESIGN "Agents").
            if json && field.is_none() && !reveal && s.policy(&vid).contents < Contents::See {
                let mut shown = organize::blind(&id, &s.vaults[&vid].meta.name, &it, s.policy(&vid).compare.then(|| &s.vaults[&vid]));
                shown["related"] = s.related_shown(&vid, &id);
                say!("{}", serde_json::to_string_pretty(&shown)?);
                report(&s, "cli:get");
                return Ok(());
            }
            s.need(&vid, Contents::See, Changes::None)?;
            report(&s, "cli:get");
            if qr {
                use plaintext_client::plaintext_core::wifi::{Code, code};
                return match code(&it) {
                    Some(Code::Text(text)) => {
                        print_qr(&text)?;
                        note!("Scan it with a phone's camera to join the network. Anyone who can see it can join too.");
                        Ok(())
                    }
                    Some(Code::Enterprise) => Err("networks that sign each person in (WPA Enterprise) can't be joined with a QR code".into()),
                    None if it.kind == "wifi" => Err(format!("{} has no network name, or no password for it", it.title).into()),
                    None => Err(format!("{} isn't a Wi-Fi item", it.title).into()),
                };
            }
            // has_history and versions as every level shows them, from the item before its hidden notes are taken out.
            let history = organize::with_history(serde_json::json!({}), &it);
            if !reveal && field.is_none() {
                hide_notes(&mut it, json);
            }
            match (field, json) {
                (Some(f), _) => say!("{}", resolve(&s, &format!("pt://{vid}/{id}/{f}"), Contents::See)?),
                (None, true) => {
                    // The whole item, values and all (its own password_history is the passwords themselves).
                    let mut shown = serde_json::to_value(&it)?;
                    for k in ["has_history", "versions"] {
                        shown[k] = history[k].clone();
                    }
                    // Both ends' links with their titles, never the ids as saved: an agent limited to some tags may not
                    // see every item they name.
                    shown["related"] = s.related_shown(&vid, &id);
                    for v in shown["history"].as_array_mut().into_iter().flatten().filter_map(|v| v.as_object_mut()) {
                        v.remove("related");
                    }
                    say!("{}", serde_json::to_string_pretty(&shown)?)
                }
                (None, false) => show(&it, &s.vaults[&vid].meta.name, &s.related(&vid, &id)),
            }
        }
        Cmd::Relate { item, others, remove, vault } => {
            let mut s = state::open()?;
            let v = vault_opt(&s, &vault)?;
            let (vid, id, it) = s.one(&item, v.as_ref())?;
            let mut ids = vec![];
            let mut titles = vec![];
            for o in &others {
                // In the item's own vault, where the title may be another item's too; one elsewhere is said to be.
                let (ov, oid, other) = s.one(o, Some(&vid)).or_else(|e| s.one(o, v.as_ref()).map_err(|_| e))?;
                if ov != vid {
                    return Err(format!("{} is in {}, and {} in {}: only items of one vault can be related", other.title, s.vaults[&ov].meta.name, it.title, s.vaults[&vid].meta.name).into());
                }
                ids.push(oid);
                titles.push(other.title);
            }
            let r = s.set_related(&vid, id, &ids, !remove);
            kept(&s, r)?;
            say!("{} {} and {}.", if remove { "Took off the links between" } else { "Linked" }, it.title, titles.join(", "));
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
            let kind = fields.kind.as_deref().unwrap_or(if fields.import_key.is_some() || fields.key_type.is_some() { "ssh_key" } else { "login" });
            // The kind's fields, as the apps' editors start it (a login fills only on its own subdomain).
            let mut item = Item { title, created: now_ms(), updated: now_ms(), ..new_of_kind(&s, &vid, kind)? };
            chosen_password(&s, &vid, &fields)?;
            apply_fields(&mut item, &fields)?;
            s.within_tags(&vid, &mut item);
            let id = new_item_id();
            let r = s.put_item(&vid, id, item.clone());
            kept(&s, r)?;
            say!("Added {} to {}.", &id.to_string()[..8], s.vaults[&vid].meta.name);
            if (fields.generate && item.kind == "ssh_key") || fields.import_key.is_some() {
                say_key(&item);
            }
        }
        Cmd::Edit { item, title, rename_field: renames, remove_section: gone, rename_section: titles, fields, vault } => {
            let mut s = state::open()?;
            let (vid, id, mut it) = s.one(&item, vault_opt(&s, &vault)?.as_ref())?;
            let was = it.clone();
            // Favorites change without a save, as in the apps: no new version for them.
            if fields.favorite || fields.no_favorite {
                it.favorite = fields.favorite;
            }
            let mut next = it.clone();
            next.history.clear();
            if let Some(t) = title {
                next.title = t;
            }
            if let Some(k) = &fields.kind {
                let of = new_of_kind(&s, &vid, k)?;
                (next.kind, next.icon) = (of.kind, of.icon);
            }
            if s.policy(&vid).contents == Contents::Names {
                if !gone.is_empty() || !titles.is_empty() || renames.len() > 1 {
                    return Err(format!("{} sees names only in {}: it may rename one field at a time there, and no sections", s.username(), s.vaults[&vid].meta.name).into());
                }
                renames.iter().try_for_each(|r| blind_rename(&next, r))?;
            }
            for s in &gone {
                let i = sole_section(&next, s)?;
                next.sections.remove(i);
            }
            for r in &titles {
                rename_section(&mut next, r)?;
            }
            for r in &renames {
                rename_field(&mut next, r)?;
            }
            chosen_password(&s, &vid, &fields)?;
            apply_fields(&mut next, &fields)?;
            if next != (Item { history: vec![], ..it.clone() }) {
                it.edit(next, now_ms());
            }
            if it == was {
                say!("Nothing to change: {} is like that already.", it.title);
                return Ok(());
            }
            let r = s.put_item(&vid, id, it.clone());
            kept(&s, r)?;
            say!("Saved.");
            // Not for a password made in an item that also has a key: that one isn't new, and a names-only agent doesn't see it.
            if (fields.generate && it.kind == "ssh_key") || fields.import_key.is_some() {
                say_key(&it);
            }
        }
        Cmd::Rm { attachment: Some(_), .. } | Cmd::Rm { passkey: Some(_), .. } if std::env::var("PLAINTEXT_AGENT_KEY").is_ok() => {
            // Neither is versioned, so taking one off is deleting it for good, which is the people's: an agent's
            // deletes go to Recently Deleted.
            return Err("only people take attachments and passkeys off items: it's for good, and an agent's deletes go to Recently Deleted".into());
        }
        Cmd::Rm { item, vault, attachment: Some(name), .. } => {
            let mut s = state::open()?;
            let (vid, id, mut it) = s.one(&item, vault_opt(&s, &vault)?.as_ref())?;
            // The one `download` saves. The file itself stays on the server until a later sync collects it, as in the apps.
            let at = it.files.iter().position(|f| f.name == name).ok_or(format!("{} has no attachment {name}", it.title))?;
            it.files.remove(at);
            let r = s.put_item(&vid, id, it);
            kept(&s, r)?;
            say!("Removed {name}.");
        }
        Cmd::Rm { item, vault, passkey: Some(site), .. } => {
            let mut s = state::open()?;
            let (vid, id, it) = s.one(&item, vault_opt(&s, &vault)?.as_ref())?;
            let cid = passkey_id(&it, &site)?;
            let rp = it.passkeys.iter().find(|p| p.credential_id.0 == cid).map(|p| p.rp_id.clone()).unwrap_or_default();
            let r = s.remove_passkey(&vid, id, &cid);
            kept(&s, r)?;
            say!("Deleted the passkey for {rp}.");
        }
        Cmd::Rm { item, vault, for_good, .. } => {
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
        Cmd::Restore { item, vault, version: Some(n) } => {
            let mut s = state::open()?;
            let (vid, id, it) = s.one(&item, vault_opt(&s, &vault)?.as_ref())?;
            // It brings back values: as `add` and `edit` refuse values it chose, with names only (`chosen_password`).
            if s.policy(&vid).contents == Contents::Names {
                return Err(format!("{} sees names only in {}, so it may not bring back an earlier version's values", s.username(), s.vaults[&vid].meta.name).into());
            }
            let i = n.checked_sub(1).filter(|i| *i < it.history.len()).ok_or(format!("{} has no version {n}; `plaintext history {item}` lists them", it.title))?;
            let at = it.version(i).ok_or("that version can't be read")?;
            let r = s.restore_version(&vid, id, i);
            kept(&s, r)?;
            say!("Restored the version from {} of {}. What it was a moment ago is in its history.", local_time(at.updated), it.title);
        }
        Cmd::Archive { item, vault } => archive(&item, &vault, true)?,
        Cmd::Unarchive { item, vault } => archive(&item, &vault, false)?,
        Cmd::Mv { to_account: Some(_), .. } if std::env::var("PLAINTEXT_AGENT_KEY").is_ok() => {
            return Err("an agent has one account, so it moves items only between its own vaults".into());
        }
        Cmd::Mv { item, to, vault, to_account } => {
            let mut s = state::open()?;
            let (vid, id, it) = s.one(&item, vault_opt(&s, &vault)?.as_ref())?;
            let here = state::load_config().ok().map(|c| c.name());
            let there = to_account.as_deref().map(|a| -> Res<Config> {
                let list = state::load_accounts()?.accounts;
                Ok(list[state::pick(&list, a)?].clone())
            });
            let (nid, name) = match there.transpose()? {
                Some(cfg) if Some(cfg.name()) != here => {
                    let mut o = state::open_for(&cfg)?;
                    let tv = o.vault(&to)?;
                    let nid = s.move_to_account(&vid, id, &mut o, &tv)?;
                    state::save(&o)?;
                    (nid, format!("{} ({})", o.vaults[&tv].meta.name, cfg.name()))
                }
                _ => {
                    let tv = s.vault(&to)?;
                    (s.move_item(&vid, id, &tv)?, s.vaults[&tv].meta.name.clone())
                }
            };
            state::save(&s)?;
            say!("Moved {} to {name}. Its id there is {}.", it.title, &nid.to_string()[..8]);
        }
        Cmd::History { item, vault } => {
            let s = state::open()?;
            let (vid, id, it) = s.one(&item, vault_opt(&s, &vault)?.as_ref())?;
            used(vid, Some(id));
            // What `get --json` shows too, so it's logged as that.
            report(&s, "cli:get");
            // What every level may see (`with_history`): a passkey's site only where it may see contents.
            let saves: Vec<(u64, Vec<String>)> = if s.policy(&vid).contents == Contents::See {
                it.history_lines()
            } else {
                organize::with_history(serde_json::json!({}), &it)["versions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|v| (v["saved"].as_u64().unwrap_or_default(), v["changes"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(String::from)).collect()))
                    .collect()
            };
            say!("{}", it.title);
            for (n, (at, changes)) in saves.iter().enumerate() {
                let what = if changes.is_empty() { "Edited".to_string() } else { changes.join(", ") };
                say!("  {:<4} {:<16}  {what}", if n == 0 { "now".to_string() } else { n.to_string() }, local_time(*at));
            }
            if saves.len() > 1 {
                say!("Plaintext keeps the last 10 versions. `plaintext restore {} --version N` brings one back.", &id.to_string()[..8]);
            }
        }
        Cmd::Restore { item, vault, version: None } => {
            let mut s = state::open()?;
            let (vid, id, it) = s.one_in(&item, vault_opt(&s, &vault)?.as_ref(), true)?;
            let r = s.set_trashed(&vid, id, false);
            kept(&s, r)?;
            say!("Restored {}.", it.title);
        }
        Cmd::Generate { history: true, .. } | Cmd::Generate { clear_history: true, .. } | Cmd::Generate { mine: true, .. } if std::env::var("PLAINTEXT_AGENT_KEY").is_ok() => {
            return Err("an agent has no history of generated values, nor its owner's Identity items to suggest from".into());
        }
        Cmd::Generate { clear_history: true, .. } => {
            state::clear_generated()?;
            say!("Cleared the history of generated passwords and usernames on this computer.");
        }
        Cmd::Generate { history: true, reveal, .. } => {
            // Unlocks here first when it has to; the history itself never needs the server.
            let (dir, account) = match state::generated() {
                Some(g) => g,
                None => {
                    state::open()?;
                    state::generated().ok_or("Plaintext is locked in this terminal; run plaintext unlock first")?
                }
            };
            let all = generated::list(&dir, &account)?;
            for g in &all {
                let shown = if g.username || reveal { g.value.as_str() } else { "••••••••" };
                say!("{:<16}  {:<8}  {shown}{}", local(g.at, true), if g.username { "username" } else { "password" }, if g.site.is_empty() { String::new() } else { format!("  ({})", g.site) });
            }
            if all.is_empty() {
                say!("Nothing generated here in the last 30 days.");
            } else if !reveal && all.iter().any(|g| !g.username) {
                say!("`plaintext generate --history --reveal` shows the passwords.");
            }
        }
        Cmd::Generate { mine: true, .. } => {
            let s = state::open()?;
            let own = own_names(s.items(None, false).filter(|(v, ..)| s.trusted_vault(v)).map(|(.., it)| it));
            if own.is_empty() {
                return Err("none of your Identity items has a username or an email address".into());
            }
            for (name, title) in own {
                say!("{name}  ({title})");
            }
        }
        Cmd::Generate { length, no_symbols, words, pin, username, site, .. } => {
            let r = match (words, pin) {
                _ if username => Recipe::Username,
                (Some(w), _) => Recipe::Memorable { words: w, separator: "-".into(), capitalize: false, number: false },
                (_, Some(p)) => Recipe::Pin { length: p },
                _ => Recipe::Random { length, digits: true, symbols: !no_symbols },
            };
            let made = tools::generate(&r);
            // Before it's printed, so what was shown can always be found; a history that can't be written doesn't keep it
            // back. A script's own (no terminal) isn't kept, nor is the keychain asked for it.
            if (std::io::IsTerminal::is_terminal(&std::io::stdin()) || std::io::IsTerminal::is_terminal(&std::io::stderr()))
                && let Some((dir, account)) = state::generated()
                && let Err(e) = generated::record(&dir, &account, &made, username, site.as_deref().unwrap_or_default())
            {
                eprintln!("plaintext: warning: couldn't keep it in the history: {e}");
            }
            say!("{made}");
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
        Cmd::Watchtower { dismiss: Some(_), .. } | Cmd::Watchtower { show_again: Some(_), .. } | Cmd::Watchtower { dismissed: true, .. } if std::env::var("PLAINTEXT_AGENT_KEY").is_ok() => {
            // As MCP's update_item: what Watchtower suggests on every device is the people's to decide. Nor the list of
            // what they dismissed, which would tell what an agent isn't told (`Session::watchtower`).
            return Err("only people dismiss Watchtower's suggestions, bring them back or list the dismissed ones".into());
        }
        Cmd::Watchtower { vault, dismiss: Some(item), finding, .. } => dismiss(&item, &vault, finding, true)?,
        Cmd::Watchtower { vault, show_again: Some(item), finding, .. } => dismiss(&item, &vault, finding, false)?,
        Cmd::Watchtower { breaches, vault, json, dismissed: true, .. } => {
            let s = state::open()?;
            let v = vault_opt(&s, &vault)?;
            let sites = breached_sites(breaches)?;
            let rows: Vec<_> = s.items(v.as_ref(), false).map(|(vid, id, it)| ((), vid, id, it)).collect();
            let off: Vec<_> = tools::watch(rows, tools::Now { ms: s.clocks_ms().1, breaches: &sites }).into_iter().filter_map(|f| {
                let what: Vec<&str> = f.dismissed.iter().filter(|x| x.dismissible()).map(tools::Finding::name).collect();
                (!what.is_empty()).then_some((f, what))
            }).collect();
            if json {
                say!("{}", serde_json::to_string_pretty(&off.iter().map(|(f, what)| serde_json::json!({"id": f.id, "vault": s.vaults[&f.vault].meta.name, "title": f.item.title, "dismissed": what})).collect::<Vec<_>>())?);
            }
            for (f, what) in off.iter().filter(|_| !json) {
                say!("{:<32} {:<12} {}", f.item.title, s.vaults[&f.vault].meta.name, what.join(", "));
            }
        }
        Cmd::Watchtower { breaches, vault, json, .. } => {
            let s = state::open()?;
            let http = breaches.then(|| Http::new(plaintext_client::BREACH_API));
            // The passwords are checked all the same without the list of sites.
            let sites = breached_sites(breaches).unwrap_or_else(|e| {
                note!("Couldn't get Have I Been Pwned's list of breached sites, so those weren't checked: {e}");
                SiteBreaches::default()
            });
            let rows = s.watchtower(vault_opt(&s, &vault)?.as_ref(), http.as_ref(), &sites)?;
            if json {
                say!("{}", serde_json::to_string_pretty(&rows)?);
            }
            for r in rows.iter().filter(|_| !json) {
                let f: Vec<String> = r["flags"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_str).map(|f| flag_words(r, f)).collect();
                say!("{:<32} {:<12} {}", r["title"].as_str().unwrap_or_default(), r["vault"].as_str().unwrap_or_default(), f.join(", "));
            }
        }
        Cmd::Merge { keep, others, vault, yes } => {
            let mut s = state::open()?;
            let within = vault_opt(&s, &vault)?;
            let (vid, keep, it) = s.one(&keep, within.as_ref())?;
            let title = it.title.clone();
            // The others by name or id, from any vault; of several with one name, the one in the same vault.
            let others = others.iter().map(|o| Ok(s.one(o, within.as_ref()).or_else(|e| s.one(o, Some(&vid)).map_err(|_| e))?)).collect::<Res<Vec<(Hex, Hex, Item)>>>()?;
            if others.iter().any(|o| o.2.kind != it.kind) {
                return Err(organize::ONE_TYPE.into());
            }
            let one_vault = others.iter().all(|o| o.0 == vid);
            if !one_vault && std::env::var("PLAINTEXT_AGENT_KEY").is_ok() {
                return Err(organize::ONE_VAULT.into());
            }
            if one_vault {
                s.merge_plan(&vid, keep, &others.iter().map(|o| o.1).collect::<Vec<_>>())?;
            }
            let trash = s.policy(&vid).changes == Changes::Delete;
            let name = |v: &Hex| s.vaults[v].meta.name.clone();
            let all: Vec<_> = std::iter::once((0, vid, keep, &it)).chain(others.iter().map(|(v, id, o)| (0, *v, *id, o))).collect();
            let readers = organize::merge_readers(&[&organize::Access::of(&s)], &all).swap_remove(0);
            if !readers.is_empty() {
                note!("They can open {}, so they'll see everything merged into {title}: {}", name(&vid), readers.join(", "));
            }
            if !yes {
                // An agent that doesn't see contents gets the titles alone, and isn't told which passwords are the same.
                let see = s.policy(&vid).contents == Contents::See;
                note!("Merge into {title} ({}) in {}:", &keep.to_string()[..8], name(&vid));
                for (v, id, o) in &others {
                    let sub = o.subtitle();
                    note!("  {} ({}{}){}", o.title, &id.to_string()[..8], if one_vault { String::new() } else { format!(" in {}", name(v)) }, if see && !sub.is_empty() { format!(", {sub}") } else { String::new() });
                }
                if see && others.iter().map(|(_, _, o)| o).chain([&it]).map(|o| o.password.as_str()).filter(|p| !p.is_empty()).collect::<std::collections::BTreeSet<_>>().len() > 1 {
                    note!("Their passwords are different: {title} has one of them, and the others go to its password history.");
                }
                if !confirm(&format!("It gets everything the others have, and they go to {}. Merge? [y/N] ", if trash { "Recently Deleted" } else { "the archive" }))? {
                    return Err("nothing was merged".into());
                }
            }
            let at: Vec<organize::At> = others.iter().map(|(v, id, _)| (0, *v, *id)).collect();
            let r = organize::merge_across(&mut [&mut s], (0, vid, keep), &at);
            let stayed: Vec<String> = r.iter().flatten().zip(&others).filter_map(|(r, o)| Some(format!("{} in {} ({})", o.2.title, s.vaults[&o.0].meta.name, r.as_ref().err()?))).collect();
            // Across vaults an error means the others stayed where they were, and the merge isn't left to a later sync.
            match r {
                Err(e) if !one_vault => return Err(e.into()),
                r => kept(&s, r.map(drop))?,
            }
            if !stayed.is_empty() {
                return Err(format!("{title} has everything the others have now, but these stayed where they were: {}", stayed.join(", ")).into());
            }
            say!("Merged {} into {title}.", if others.len() == 1 { "1 item".to_string() } else { format!("{} items", others.len()) });
        }
        Cmd::Kinds { json } => kinds(json)?,
        Cmd::Template(c) => template_cmd(c)?,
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
        Cmd::Agent(AgentCmd::Ls) => {
            let s = state::open()?;
            // One removed (off, with no vault left) is gone for good, as in the apps.
            let agents: Vec<_> = s.agents()?.into_iter().filter(|a| !(a.disabled && a.access.is_empty())).collect();
            if agents.is_empty() {
                say!("No agents yet. `plaintext agent create NAME` makes one.");
            }
            for ag in agents {
                say!("{:<20} {} · {}", ag.name, agent_access(&ag), agent_used(&ag));
            }
        }
        Cmd::Agent(AgentCmd::Activity { name, limit, clear }) => {
            let s = state::open()?;
            let limit = limit as usize;
            if clear {
                // clear_agent_activity refuses anyone but your own agents.
                say!("It's deleted for good from the vaults you own. Each vault's own activity notes that you cleared it.");
                if !confirm(&format!("Clear {name}'s activity? [y/N] "))? {
                    return Err("nothing was cleared".into());
                }
                s.clear_agent_activity(&name)?;
                say!("Cleared {name}'s activity in the vaults you own.");
                return Ok(());
            }
            if !s.agents()?.iter().any(|a| a.name == name) {
                return Err(format!("{name} isn't one of your agents").into());
            }
            let (mut events, mut more) = s.agent_activity(&name, None, 50)?;
            while more && events.len() < limit {
                let (page, m) = s.agent_activity(&name, events.last().map(|e| e.seq), 50)?;
                (more, events) = (m && !page.is_empty(), events.into_iter().chain(page).collect());
            }
            if events.is_empty() {
                say!("Nothing yet. What {name} opens, uses and changes in your vaults shows here.");
            }
            more |= events.len() > limit;
            for e in events.iter().take(limit) {
                say!("{}  {:<20} {}", local_day(e.ts), e.vault_name, e.action);
            }
            if more {
                say!("Older activity: --limit {}", limit.saturating_mul(2));
            }
        }
        Cmd::Agent(AgentCmd::Rm { name }) => {
            let mut s = state::open()?;
            let ag = s.agents()?.into_iter().find(|a| a.name == name).ok_or_else(|| format!("{name} isn't one of your agents"))?;
            let me = s.username().to_string();
            let owned: Vec<(Hex, String)> = ag
                .access
                .iter()
                .filter(|x| s.vaults.get(&x.vault).is_some_and(|v| v.role(&me, now()) == Some(Role::Owner) && !s.is_my_account_vault(v)))
                .map(|x| (x.vault, x.vault_name.clone()))
                .collect();
            // Asked first, as the apps do: it can't be undone.
            let what = match owned.len() {
                0 => "Its key stops working everywhere".to_string(),
                1 => format!("Its key stops working everywhere, and {} gets a new key", owned[0].1),
                n => format!("Its key stops working everywhere, and the {n} vaults it's in get new keys"),
            };
            let kids = match ag.children.len() {
                0 => String::new(),
                1 => " Its child agent goes too, with its copies.".into(),
                n => format!(" Its {n} child agents go too, with their copies."),
            };
            say!("{what}.{kids} This can't be undone.");
            if !confirm(&format!("Remove {name}? [y/N] "))? {
                return Err("nothing was removed".into());
            }
            // Off first: its key stops working at once, whatever happens to the rest. Then out of each vault you own,
            // every one tried, so running it again finishes what failed.
            if !ag.disabled {
                s.disable_agent(&name)?;
            }
            let failed: Vec<String> = owned.iter().filter_map(|(v, n)| s.revoke(v, &name).err().map(|e| format!("{n} ({e})"))).collect();
            let _ = state::save(&s);
            if !failed.is_empty() {
                return Err(format!("{name} is off, but taking it out of {} failed: run `plaintext agent rm {name}` again", failed.join(", ")).into());
            }
            let vaults = match owned.len() {
                0 => String::new(),
                1 => format!(", and {} has a new key", owned[0].1),
                n => format!(", and the {n} vaults it was in have new keys"),
            };
            let kids = match ag.children.len() {
                0 => String::new(),
                1 => " Its child agent went too, with its copies.".into(),
                n => format!(" Its {n} child agents went too, with their copies."),
            };
            say!("Removed {name}: its key stopped working everywhere{vaults}.{kids}");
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
        Cmd::Link { cmd: Some(LinkCmd::Ls { urls }), .. } => {
            let list = state::open_account()?.links()?;
            if list.is_empty() {
                note!("You have no active share links.");
            }
            for l in list {
                let what = match &l.note {
                    Some(n) if n.shows.is_empty() => n.title.clone(),
                    Some(n) => format!("{}: {}", n.title, n.shows.iter().map(|s| if s.is_empty() { "Field" } else { s }).collect::<Vec<_>>().join(", ")),
                    None => "(made by an older version, title not known)".into(),
                };
                let views = match l.views_left {
                    None => "any number of views".to_string(),
                    Some(1) => "1 view left".into(),
                    Some(n) => format!("{n} views left"),
                };
                say!("{}  {what}  (expires {}, {views})", l.id, local(l.expires, true));
                if let Some(n) = l.note.filter(|_| urls) {
                    say!("    {}", n.url);
                }
            }
        }
        Cmd::Link { cmd: Some(LinkCmd::Rm { id }), .. } => {
            let s = state::open_account()?;
            let id = id.trim().to_lowercase();
            // A whole id goes to the server even when no list has it: one that can't list links yet, or lists only so many.
            let whole = id.parse::<Hex>().ok();
            let list = match s.links() {
                Err(e) if whole.is_none() => return Err(e.into()),
                r => r.unwrap_or_default(),
            };
            let mut hits: Vec<_> = list.into_iter().filter(|l| !id.is_empty() && l.id.to_string().starts_with(&id)).collect();
            let link = match (hits.len(), whole) {
                (1, _) => hits.remove(0),
                (0, Some(id)) => {
                    s.delete_link(&id)?;
                    // The server's answer is the same for a link that was someone else's, or none.
                    say!("If {id} was your link, it doesn't open any more.");
                    return Ok(());
                }
                (0, None) => return Err(format!("you have no active link {id} (`plaintext link ls` lists them)").into()),
                (n, _) => return Err(format!("{n} links start with {id}: give more of the id").into()),
            };
            s.delete_link(&link.id)?;
            say!("Deleted the link{}. It doesn't open any more.", link.note.map(|n| format!(" to {}", n.title)).unwrap_or_default());
        }
        Cmd::Link { cmd: None, item, expires, views, only } => {
            let item = item.ok_or("which item?")?;
            // After an option (`link --account bob ls`) clap takes these for the item, and a loose match would share one.
            if matches!(item.as_str(), "ls" | "rm" | "help") {
                return Err(format!("put {item} right after link, and options after it (`plaintext link {item} --account NAME`). For an item called {item}, give its id").into());
            }
            let s = state::open()?;
            let (vid, _, it) = s.one(&item, None)?;
            s.need(&vid, Contents::See, Changes::None)?;
            let shared = if only.is_empty() { it.clone() } else { only_parts(&it, &only)? };
            say!("{}", s.create_link(&std::env::var("PLAINTEXT_LINK_PAGE").unwrap_or_else(|_| plaintext_client::LINK_PAGE.into()), &s.t.base, &shared, now() + duration(&expires)?, views)?);
            if only.is_empty() && (!it.files.is_empty() || !it.passkeys.is_empty() || it.extra.contains_key("bitwarden_passkeys") || it.extra.contains_key("cxf_credentials")) {
                note!("Attachments and passkeys aren't included in share links.");
            }
        }
        Cmd::Inbox { allow, turn_down, agent, save, vault, delete } => {
            let mut s = state::open()?;
            // Your agents' sessions that wait for you first (UI.md "Inbox"); an agent has none to answer.
            let answer = allow.as_ref().map(|c| (c, true)).or(turn_down.as_ref().map(|c| (c, false)));
            let waiting = match s.keyring.owner {
                Some(_) => vec![],
                None if answer.is_some() => s.approvals()?,
                // The rest of the Inbox still shows.
                None => s.approvals().unwrap_or_else(|e| {
                    note!("plaintext: warning: couldn't read your agents' waiting sessions ({e})");
                    vec![]
                }),
            };
            // The code the agent prints where it waits (an older server's sessions have none: the id's first 8 digits).
            let code = |a: &plaintext_client::plaintext_core::api::SessionApproval| if a.session.is_empty() { a.id.to_string()[..8].to_string() } else { a.session.clone() };
            if let Some((c, yes)) = answer {
                // Exactly the session named, in every vault it waits for: never one that only starts the same.
                let theirs: Vec<_> = waiting.iter().filter(|a| code(a).eq_ignore_ascii_case(c.trim()) && agent.as_ref().is_none_or(|n| *n == a.agent)).collect();
                if theirs.is_empty() {
                    return Err(format!("no session {c} waits for you: `plaintext inbox` lists the ones that do").into());
                }
                // The code is short, so one agent's key could make a session that shows another's: never answer both.
                let mut agents: Vec<&str> = theirs.iter().map(|a| a.agent.as_str()).collect();
                agents.sort_unstable();
                agents.dedup();
                if agents.len() > 1 {
                    return Err(format!("sessions of {} all show {c}: add --agent NAME for the one you mean", agents.join(", ")).into());
                }
                for a in theirs {
                    let vault = s.vault_title(&a.vault).unwrap_or_else(|| "a vault".into());
                    match s.answer_approval(&a.id, yes) {
                        // Answered elsewhere already: the rest of its vaults still get this answer.
                        Err(plaintext_client::Error::Server(404, _)) => {
                            note!("{}'s session isn't waiting for {vault} any more.", a.agent);
                            continue;
                        }
                        r => r?,
                    }
                    if yes {
                        say!("Let {}'s session into {vault}, for as long as that session lasts (12 hours at most).", a.agent);
                    } else {
                        say!("Turned down {}'s session: it doesn't get into {vault}.", a.agent);
                    }
                }
                return Ok(());
            }
            for a in &waiting {
                let code = code(a);
                let vault = s.vault_title(&a.vault).unwrap_or_else(|| "a vault".into());
                say!("{code:<8}  session  A new session of {} wants to open {vault} and checks with you first (asked {}).", a.agent, local_day(a.asked));
                say!("          Allow it only if you just started it, or expected it to run now: --allow {code} or --turn-down {code}");
            }
            for i in &s.team_invites {
                say!("{}  team     {}'s team {} invites you: plaintext team join {0} (or decline)", &i.team.to_string()[..8], i.owner, i.name);
            }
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
                            // As the apps do: it's new here, and the sender's dates would say when its password was set.
                            (it.created, it.updated) = (now_ms(), now_ms());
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
        Cmd::Run { no_masking, env_file, cmd } => {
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
            let mut secrets = Vec::new();
            for (k, v) in vars {
                if v.starts_with("pt://") {
                    let secret = resolve(&s, &v, Contents::Use)?;
                    if !no_masking {
                        secrets.extend(mask::hidden(&s, &v, &secret));
                    }
                    c.env(k, secret);
                } else {
                    c.env(k, v);
                }
            }
            c.env_remove("PLAINTEXT_AGENT_KEY");
            report(&s, "cli:run");
            std::process::exit(mask::run(c, &secrets).map_err(|e| spawn_error(&cmd[0], e))?);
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
        Cmd::Import { format, file, vault, dry_run } => {
            // Agents keep nothing on the device, so a refused push would lose the import.
            if std::env::var("PLAINTEXT_AGENT_KEY").is_ok() && !dry_run {
                return Err("agents can't import; import as yourself and share the vault with the agent".into());
            }
            let mut s = state::open()?;
            let data = std::fs::read(&file)?;
            let imported = import::Format::named(&format).unwrap_or(import::Format::Csv).parse(&data)?;
            let unread = import::unread(&imported);
            let into = vault.as_deref().map(|v| s.vault(v)).transpose()?;
            if dry_run {
                let plan = s.import_plan(&imported);
                let (items, files, bytes) = plan.iter().fold((0, 0, 0), |(i, f, b), p| (i + p.items, f + p.attachments, b + p.bytes));
                say!("{file} holds {items} items and {files} attachments ({}).", size(bytes));
                for p in &plan {
                    let to = match (into, p.to) {
                        (Some(v), _) | (None, Some(v)) => s.vaults[&v].meta.name.clone(),
                        (None, None) if p.name.is_empty() || p.name.eq_ignore_ascii_case("personal") => "your default vault".into(),
                        (None, None) => format!("a new vault, {}", p.name),
                    };
                    say!("  {:<24} {} items, {} attachments → {to}", if p.name.is_empty() { "(no vault)" } else { &p.name }, p.items, p.attachments);
                }
                match std::env::var("PLAINTEXT_AGENT_KEY") {
                    Ok(_) => say!("Nothing is imported."),
                    Err(_) => say!("Nothing is imported yet: run it again without --dry-run to import."),
                }
                return Ok(());
            }
            let (mut shown, mut told) = (None, false);
            let tty = std::io::IsTerminal::is_terminal(&std::io::stderr());
            let r = stoppable(|| s.import_progress(imported, into, |p| {
                let text = match p.stage {
                    ImportStage::Vaults if p.vault.is_empty() => "Making vaults…".to_string(),
                    ImportStage::Vaults => format!("Making {}…", p.vault),
                    ImportStage::Items => format!("Saving items {} of {}", p.done, p.total),
                    ImportStage::Attachments => format!("Uploading attachments {} of {} ({} of {})", p.done, p.total, size(p.bytes), size(p.bytes_total)),
                    ImportStage::Sync if p.vault.is_empty() => "Syncing…".to_string(),
                    ImportStage::Sync => format!("Syncing {}…", p.vault),
                };
                // On a terminal one line that updates; elsewhere a line as each stage starts. No vaults to make or
                // attachments to upload: nothing to say about them.
                let idle = p.total == 0 && matches!(p.stage, ImportStage::Vaults | ImportStage::Attachments);
                if tty && !idle {
                    eprint!("\r\x1b[K{}", clean(&text));
                } else if !idle && shown != Some(p.stage) {
                    eprintln!("{text}");
                }
                shown = Some(p.stage);
                let stop = STOP.load(std::sync::atomic::Ordering::Relaxed);
                // Once it syncs there's no next item to stop before: it finishes.
                if stop && !told && p.stage != ImportStage::Sync {
                    eprintln!("{}Stopping before the next item; what's saved so far still goes to the server. Press Ctrl+C again to end it now.", if tty { "\n" } else { "" });
                    told = true;
                }
                !stop
            }));
            if tty && shown.is_some() {
                eprint!("\r\x1b[K");
            }
            let r = r?;
            let (n, unlinked) = (r.items, r.unlinked_note());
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
                    (false, true) => "1 passkey or item couldn't be read.".to_string(),
                    (false, false) => format!("{unread} passkeys or items couldn't be read."),
                };
                say!("{what} {} kept as it was in its item's data (see `plaintext get ITEM --json`).", if unread == 1 { "It's" } else { "Each is" });
            }
            if let Some(note) = unlinked {
                say!("{note}");
            }
            if format == "1pux" {
                say!("1Password's export file doesn't include passkeys. The Plaintext apps on iPhone and iPad (iOS 26) and Android can take them straight from 1Password (Credential Exchange); otherwise create new ones on the sites where you used them.");
            }
            if let Some(e) = r.sync_error {
                return Err(format!("{e}\nThe {n} items are saved on this device and go to the server with the next sync; don't import {file} again.").into());
            }
            if r.stopped {
                match n {
                    0 => say!("Stopped. Nothing was imported, so you can import {file} again."),
                    _ => say!("Stopped after {n} items, which are in your vaults. Importing {file} again would add them twice: add what's missing by hand, or delete what was imported and import it again."),
                }
                return Ok(());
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
            let old = Zeroizing::new(state::prompt_password("Current password: ")?);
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
        Cmd::Open { link } if plaintext_client::plaintext_core::link::parse(&link).is_some() => {
            return run(Cli { account: None, cmd: Cmd::Get { item: link, field: None, vault: None, json: false, reveal: false, qr: false, link: false } });
        }
        Cmd::Open { link } => {
            let frag = link.split_once('#').map(|(_, f)| f).ok_or("that's not a Plaintext share link")?;
            let (server_and_id, key) = frag.rsplit_once('/').ok_or("that's not a Plaintext share link")?;
            let (server, id) = server_and_id.rsplit_once('/').ok_or("that's not a Plaintext share link")?;
            let item = plaintext_client::open_link(&Http::new(server), &id.parse()?, key)?;
            // A link may open only once, so everything it holds is shown, hidden notes too.
            show(&item, "a share link", &[]);
        }
        Cmd::SshKey { item, vault, save } => {
            let s = state::open()?;
            let (vid, id, it) = s.one(&item, vault_opt(&s, &vault)?.as_ref())?;
            s.need(&vid, if save.is_some() { Contents::See } else { Contents::Use }, Changes::None)?;
            let key = ssh::Key::of(&it).ok_or(format!("{} has no SSH key", it.title))??;
            used(vid, Some(id));
            report(&s, "cli:get");
            let Some(path) = save else {
                say!("{}", key.public_line());
                return Ok(());
            };
            // Never over a file that's there: it may be another key.
            let mut f = create_private(&path).map_err(|e| match e.kind() {
                std::io::ErrorKind::AlreadyExists => format!("{} exists already: name a new file", path.display()),
                _ => format!("couldn't write {}: {e}", path.display()),
            })?;
            if let Err(e) = f.write_all(key.private().as_bytes()).and_then(|_| f.sync_all()) {
                let _ = std::fs::remove_file(&path);
                return Err(e.into());
            }
            say!("Saved {}. It has no passphrase: anyone who gets the file can use the key.", path.display());
        }
        #[cfg(unix)]
        Cmd::SshAgent { items, vault, approve, socket } => ssh_agent::run(&items, &vault, approve, socket)?,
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
    print_qr(&p.code.encode())?;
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

/// A QR code on the terminal (stderr): black on white whatever the terminal's colours, with the quiet zone the scanner needs.
fn print_qr(text: &str) -> Res<()> {
    let qr = qrcode::QrCode::new(text).map_err(|e| e.to_string())?;
    let drawn = qr.render::<qrcode::render::unicode::Dense1x2>().dark_color(qrcode::render::unicode::Dense1x2::Dark).light_color(qrcode::render::unicode::Dense1x2::Light).build();
    for line in drawn.lines() {
        eprintln!("\x1b[30;107m{line}\x1b[0m");
    }
    Ok(())
}

/// The current account and its Secret Key, once the password is typed again: the apps ask for a fingerprint before
/// the Secret Key leaves the device (the kit, Add a device), and a terminal stays unlocked for hours.
fn secret_key_again() -> Res<(Config, plaintext_client::plaintext_core::crypto::SecretKey)> {
    let cfg = state::load_config()?;
    state::sign_in(&cfg)?;
    let sk = state::secret_key(&cfg)?;
    Ok((cfg, sk))
}

/// A yes from the terminal (or a piped line).
fn confirm(question: &str) -> Res<bool> {
    eprint!("{question}");
    let mut a = String::new();
    std::io::stdin().read_line(&mut a)?;
    Ok(matches!(a.trim().to_lowercase().as_str(), "y" | "yes"))
}

/// An agent's access in a line, as the apps' rows say it: one vault's name and level, or how many vaults.
fn agent_access(ag: &plaintext_client::AgentInfo) -> String {
    let access = match ag.access.as_slice() {
        [] => "No vaults".to_string(),
        [x] => format!("{} · {}", x.vault_name, x.policy.summary()),
        l => format!("{} vaults", l.len()),
    };
    match ag.children.len() {
        0 => access,
        1 => format!("{access} · 1 child agent"),
        k => format!("{access} · {k} child agents"),
    }
}

fn agent_used(ag: &plaintext_client::AgentInfo) -> String {
    match (ag.disabled, ag.last_active) {
        (true, _) => "Turned off".into(),
        (false, None) => "Not used yet".into(),
        (false, Some(t)) => format!("Last used {}", local_day(t)),
    }
}

/// `t` as the Emergency Kit dates it, "December 20, 2026", where you are (UTC where the CLI can't tell).
fn long_day(t: u64) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let d = local_day(t);
    let (y, m, day) = (&d[..4], d[5..7].parse::<usize>().unwrap_or(1), d[8..10].parse::<u32>().unwrap_or(1));
    format!("{} {day}, {y}", MONTHS[m.clamp(1, 12) - 1])
}

fn key_cmd(k: KeyCmd) -> Res<()> {
    let cfg = state::load_config()?;
    match k {
        KeyCmd::Add { name } => {
            let ask = &mut |m: &str| Ok(Zeroizing::new(state::prompt_password(m)?));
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
    let ask = &mut |m: &str| Ok(Zeroizing::new(state::prompt_password(m)?));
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
            let pw = Zeroizing::new(state::prompt_password("Password: ")?);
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
        VaultCmd::Create { name, level } => {
            match level {
                Some(l) => s.create_agent_vault(&name, Some(Policy::parse(&l)?))?,
                None => s.create_vault(&name)?,
            };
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
            let c = s.leave_check(&id)?;
            let alone = c.others.as_ref().is_some_and(Vec::is_empty);
            match &c.others {
                Some(o) if o.is_empty() => println!("Nobody else can use {name} now, so it will be deleted for good, with everything in it."),
                Some(o) => println!("This takes you and your agents out of {name}. Everyone else in it keeps access: {}.", o.join(", ")),
                None => println!("This takes you and your agents out of {name}. If nobody else uses it, it's deleted with everything in it."),
            }
            if c.own_login {
                println!("It holds the login for your Plaintext account, with your password and Secret Key. You need both to sign in on a new device, so save your Emergency Kit somewhere else first.");
            }
            if s.keyring.default_vault == Some(id) {
                println!("It's the vault you made at signup, where new items go. If sync can't update it or the server stopped listing it, don't leave it for that: a server can do that on purpose to get it deleted.");
            }
            if c.only_owner {
                println!("You're its only owner: the others keep it, but nobody can add people to it or replace its key any more.");
            }
            if c.may_delete {
                println!("It counts against your storage: if none of the others has room for it, it's deleted for everyone.");
            }
            if c.unsent && !alone {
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
            say!("{} {vault}.", if alone { "Deleted" } else { "Left" });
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
                    say!("  the vault's name, description or templates changed");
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
        UserCmd::Invite { vault } => {
            let code = s.invite_code(false, &vault_roles(&s, &vault)?)?;
            let cfg = state::load_config()?;
            say!("Send this to the person you're inviting (valid 7 days, one use):\n");
            say!("  plaintext signup --server {} --username THEIR_NAME --invite {code}\n", cfg.server);
            say!("When they join, your devices verify their keys automatically.");
        }
        UserCmd::Invites => {
            let links = s.people_page()?.links;
            if links.is_empty() {
                say!("No unused invites. Make one with plaintext user invite.");
            }
            for l in &links {
                let vaults: Vec<&str> = l.vaults.iter().filter_map(|(id, _)| Some(s.vaults.get(id)?.meta.name.as_str())).collect();
                let vaults = if vaults.is_empty() { String::new() } else { format!(", with {}", vaults.join(", ")) };
                say!("{}  until {}{}{vaults}", &l.id.to_string()[..8], local_day(l.expires), if l.team { ", for your team" } else { "" });
                match &l.code {
                    Some(c) => say!("          {c}"),
                    None => say!("          (its code isn't on this device; to take it back: plaintext user uninvite {})", &l.id.to_string()[..8]),
                }
            }
        }
        UserCmd::Uninvite { invite } => {
            // A whole code works too, as it was sent.
            let want = invite.split('.').next().unwrap_or_default().trim().to_lowercase();
            let links = s.people_page()?.links;
            let hits: Vec<_> = links.iter().filter(|l| !want.is_empty() && l.id.to_string().starts_with(&want)).collect();
            match hits.as_slice() {
                [l] => s.take_back_invite(&l.id)?,
                [] => return Err("no unused invite of yours starts with that: plaintext user invites lists them".into()),
                _ => return Err("several invites start with that: give more of it".into()),
            }
            say!("Took it back: nobody can sign up with it any more.");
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
        UserCmd::Delete { user } => {
            let sk = state::secret_key(&state::load_config()?)?;
            println!("This deletes {user}'s account for good, with its agents, inbox and share links, and every vault nobody else uses.");
            println!("Vaults they share stay with the other members. Nobody can undo this or recover the data.");
            let pw = Zeroizing::new(state::prompt_password(&format!("Your own password, for {}: ", s.username()))?);
            s.delete_user(&user, &plaintext_client::plaintext_core::crypto::derive(&pw, &sk))?;
            say!("Deleted {user}. The username is free again.");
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

/// Without a seat to give, in the CLI's words: it can't buy one along with an invite.
fn no_seat(e: plaintext_client::Error) -> plaintext_client::Error {
    match e {
        plaintext_client::Error::Refused(m) if m.starts_with("no seat is free") => plaintext_client::Error::Refused("no seat is free in your team: add some with plaintext team seats, take back an unused invite (plaintext user invites), or remove someone".into()),
        e => e,
    }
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
        Some(TeamCmd::Invite { code: true, vault, .. }) => {
            let vaults = vault_roles(&s, &vault)?;
            let code = s.add_by_link(true, None, &vaults).map_err(no_seat)?;
            let cfg = state::load_config()?;
            say!("Send this to the person you're inviting (valid 7 days, one use):\n");
            say!("  plaintext signup --server {} --username THEIR_NAME --invite {code}\n", cfg.server);
            say!("Once they've signed up, they join your team with plaintext team join. Your devices verify their keys automatically.");
        }
        Some(TeamCmd::Invite { user, vault, .. }) => {
            let user = user.unwrap_or_default();
            let vaults = vault_roles(&s, &vault)?;
            let r = s.add_person(&user, true, None, &vaults).map_err(no_seat);
            kept(&s, r)?;
            for (id, _) in &vaults {
                say!("Shared {} with {user}.", s.vaults[id].meta.name);
            }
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

/// `--vault VAULT[:ROLE]` of an invite.
fn vault_roles(s: &S, vaults: &[String]) -> Res<Vec<(plaintext_client::plaintext_core::api::Hex, Role)>> {
    vaults
        .iter()
        .map(|v| {
            // A vault's own name may have a colon in it: only a role after the last one counts.
            let (name, role) = match v.rsplit_once(':') {
                Some((n, "reader")) => (n, Role::Reader),
                Some((n, "writer")) => (n, Role::Writer),
                Some((n, "owner")) => (n, Role::Owner),
                _ => (v.as_str(), Role::Writer),
            };
            Ok((s.vault(name)?, role))
        })
        .collect()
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
    if t.links > 0 {
        say!("Unused invite codes: {} (plaintext user invites)", t.links);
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
    local(t, false)
}

/// A Unix ms time as the local date and minute: `2026-12-20 14:03`.
fn local_time(ms: u64) -> String {
    local(ms / 1000, true)
}

fn local(t: u64, minute: bool) -> String {
    let hm = |h: i64, m: i64| if minute { format!(" {h:02}:{m:02}") } else { String::new() };
    #[cfg(unix)]
    {
        // SAFETY: localtime_r only writes the `tm` it's given.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        if let Ok(at) = libc::time_t::try_from(t)
            && !unsafe { libc::localtime_r(&at, &mut tm) }.is_null()
        {
            return format!("{}-{:02}-{:02}{}", i64::from(tm.tm_year) + 1900, tm.tm_mon + 1, tm.tm_mday, hm(tm.tm_hour.into(), tm.tm_min.into()));
        }
    }
    format!("{}{} UTC", import::days_to_date((t / 86400).min(i64::MAX as u64) as i64), hm((t % 86400 / 3600) as i64, (t % 3600 / 60) as i64))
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
    #[test]
    fn a_link_shares_only_what_only_names() {
        use super::*;
        use plaintext_client::plaintext_core::item::Section;
        let field = |label: &str, value: &str| Field { label: label.into(), kind: "concealed".into(), value: value.into(), ..Default::default() };
        let it = Item {
            title: "Shop".into(),
            password: "hunter2".into(),
            totp: "JBSWY3DPEHPK3PXP".into(),
            sections: vec![Section { title: "Recovery".into(), fields: vec![field("Backup codes", "1111"), field("PIN", "1"), field("pin", "2")] }],
            ..Default::default()
        };
        let only = |names: &[&str]| only_parts(&it, &names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        let got = only(&["Password", " one-time code"]).unwrap();
        assert_eq!((got.password.as_str(), got.totp.is_empty(), got.sections.len()), ("hunter2", false, 0));
        assert_eq!(only(&["backup codes"]).unwrap().sections[0].fields.len(), 1);
        // Never a guess: a typo, and a label two fields have.
        assert!(only(&["pasword"]).unwrap_err().to_string().contains("nothing in this item"));
        assert!(only(&["pin"]).unwrap_err().to_string().contains("more than one"));
        assert_eq!(only(&["field/0/2/pin"]).unwrap().sections[0].fields[0].value, "2");
    }

    /// `template new --field` and `edit`: types, sections, a type changed in place, fields taken off.
    #[test]
    fn template_fields_from_flags() {
        let list = |t: &super::Template| t.sections.iter().flat_map(|s| s.fields.iter().map(|f| format!("{}/{}={}", s.title, f.label, f.kind))).collect::<Vec<_>>();
        let f = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let mut t = super::Template::default();
        super::template_fields(&mut t, &f(&["Combination=concealed", "Row", "Lock/Serial=text", "Lock/Bought=date", "a=b=text"]), &[]).unwrap();
        assert_eq!(list(&t), ["/Combination=concealed", "/Row=text", "/a=b=text", "Lock/Serial=text", "Lock/Bought=date"]);
        super::template_fields(&mut t, &f(&["row=phone", "lock/Serial=concealed", "combination"]), &f(&["a=b", "Lock/Bought"])).unwrap();
        assert_eq!(list(&t), ["/Combination=concealed", "/Row=phone", "Lock/Serial=concealed"]);
        assert!(super::template_fields(&mut t.clone(), &f(&[&"x".repeat(101)]), &[]).unwrap_err().to_string().contains("too long"));
        assert!(super::template_fields(&mut t.clone(), &f(&["X=nope"]), &[]).unwrap_err().to_string().contains("isn't a type"));
        assert!(super::template_fields(&mut t, &[], &f(&["Nope"])).unwrap_err().to_string().contains("no field called"));
    }

    /// A kind's fields fill in by label and keep their kind; sections by name; slashes in labels; one label in two
    /// sections needs its section.
    #[test]
    fn fields_by_label_and_section() {
        use super::item::template;
        let mut it = template("card");
        super::set_field(&mut it, "number", "text", "4111").unwrap();
        super::set_field(&mut it, "expiry date", "text", "7/31").unwrap();
        super::set_field(&mut it, "Valid from", "text", "last May").unwrap();
        super::set_field(&mut it, "Verification number", "concealed", "123").unwrap();
        super::set_field(&mut it, "Bank/Phone", "text", "555").unwrap();
        super::set_field(&mut it, "bank/phone", "text", "556").unwrap();
        super::set_field(&mut it, "/TCP/IP", "text", "x").unwrap();
        super::set_field(&mut it, "TCP/IP", "text", "y").unwrap();
        let f = |label: &str| it.sections.iter().flat_map(|s| &s.fields).find(|f| f.label == label).unwrap().clone();
        assert_eq!((f("Number").kind.as_str(), f("Number").value.as_str()), ("card_number", "4111"));
        assert_eq!(f("Verification number").value, "123");
        assert_eq!((f("Expiry date").value.as_str(), f("Valid from").value.as_str()), ("2031-07", "last May"), "a month as every app reads it, or as typed");
        assert_eq!(it.sections.iter().filter(|s| s.title == "Bank").map(|s| s.fields.len()).sum::<usize>(), 1);
        assert_eq!(f("Phone").value, "556");
        assert_eq!(f("TCP/IP").value, "y", "a label with a slash, matched whole");
        // A card's address goes into its separate fields, on one from before it had them too, and replaces what's there.
        for mut card in [template("card"), super::Item { kind: "card".into(), ..Default::default() }] {
            super::set_field(&mut card, "Address", "text", "1 Main St, Apt 4, Springfield, IL 62701, USA").unwrap();
            super::set_field(&mut card, "address", "text", "2 Work Rd, Shelbyville, IL 62702").unwrap();
            let own = &card.sections.last().unwrap();
            assert_eq!(own.title, "Billing address");
            assert_eq!(own.fields.iter().map(|f| f.value.as_str()).collect::<Vec<_>>(), ["2 Work Rd", "", "Shelbyville", "IL", "62702", ""]);
        }
        super::set_field(&mut it, "Work/Phone", "text", "1").unwrap();
        assert!(super::set_field(&mut it, "Phone", "text", "2").unwrap_err().to_string().contains("name one as Section/Phone"));
        // Two of one label in one section (an import can make that): the first gets it.
        it.sections.iter_mut().find(|s| s.title == "Work").unwrap().fields.push(super::Field { label: "Phone".into(), kind: "text".into(), ..Default::default() });
        super::set_field(&mut it, "Work/Phone", "text", "3").unwrap();
        assert_eq!(it.sections.iter().find(|s| s.title == "Work").unwrap().fields.iter().map(|f| f.value.as_str()).collect::<Vec<_>>(), ["3", ""]);
        // Renamed, it keeps its value and type.
        super::rename_field(&mut it, "Bank/Phone=Sort code").unwrap();
        super::rename_field(&mut it, "expiry date = Good until").unwrap();
        let f = |label: &str| it.sections.iter().flat_map(|s| &s.fields).find(|f| f.label == label).cloned();
        assert_eq!(f("Sort code").unwrap().value, "556");
        assert_eq!(f("Good until").map(|f| (f.kind, f.value)).unwrap(), ("month_year".into(), "2031-07".into()));
        assert!(f("Expiry date").is_none());
        for (bad, why) in [("Nope=x", "no field called Nope"), ("Number", "takes Label=New name"), ("Number= ", "takes Label=New name"), ("Number=pin", "called pin beside it")] {
            assert!(super::rename_field(&mut it, bad).unwrap_err().to_string().contains(why), "{bad}");
        }
        // A section renamed keeps its fields.
        super::rename_section(&mut it, "bank = My bank").unwrap();
        let i = super::find_section(&it, "my bank").unwrap();
        assert_eq!((it.sections[i].title.as_str(), it.sections[i].fields[0].value.as_str()), ("My bank", "556"));
        for (bad, why) in [("Bank=x", "no section called Bank"), ("Work", "takes Section=New name"), ("Work= ", "takes Section=New name"), ("Work=/", "takes Section=New name"), ("Work=my bank", "called my bank already"), ("=x", "by its name")] {
            assert!(super::rename_section(&mut it, bad).unwrap_err().to_string().contains(why), "{bad}");
        }
        super::rename_section(&mut it, "/=Card").unwrap();
        assert_eq!(super::find_section(&it, "Card").unwrap(), 0);
        assert!(super::find_section(&it, "/").is_err());
        // One of two that share a name isn't taken off until they're told apart.
        assert_eq!(super::sole_section(&it, "Card").unwrap(), 0);
        it.sections.push(super::Section { title: "card".into(), fields: vec![] });
        assert!(super::sole_section(&it, "Card").unwrap_err().to_string().contains("2 sections called Card"));
        super::rename_section(&mut it, "Card=First").unwrap();
        assert_eq!(super::sole_section(&it, "Card").unwrap(), it.sections.len() - 1);
        // With names only, no rename that would have the history compare two fields.
        let field = |l: &str| super::Field { label: l.into(), ..Default::default() };
        let two = super::Item { sections: vec![super::Section { title: "A".into(), fields: vec![field("PIN"), field("Desk")] }, super::Section { title: "B".into(), fields: vec![field("PIN")] }], ..Default::default() };
        for (spec, fine) in [("Desk=Seat", true), ("Desk=desk", true), ("A/PIN=Code", false), ("Desk=pin", false)] {
            assert_eq!(super::blind_rename(&two, spec).is_ok(), fine, "{spec}");
        }
    }

    /// A passkey by its site, or USER@SITE among several there.
    #[test]
    fn passkey_by_site() {
        use plaintext_client::plaintext_core::{api::B64, item::Passkey};
        let pk = |rp: &str, user: &str, id: u8| Passkey { rp_id: rp.into(), credential_id: B64(vec![id; 6]), user_handle: B64(vec![]), user_name: user.into(), private_key: B64(vec![]), counter: 0, created: 0, extra: Default::default() };
        let it = super::Item { title: "GitHub".into(), passkeys: vec![pk("github.com", "me", 1), pk("github.com", "a@b.c", 2), pk("gist.github.com", "me", 3)], ..Default::default() };
        assert_eq!(super::passkey_id(&it, "gist.github.com").unwrap(), [3; 6]);
        assert_eq!(super::passkey_id(&it, "a@b.c@github.com").unwrap(), [2; 6]);
        assert!(super::passkey_id(&it, "github.com").unwrap_err().to_string().contains("USER@SITE, or by the start of its id (me@github.com AQEBAQEB, a@b.c@github.com AgICAgIC)"));
        // Registered again for the same user: told apart by the start of the id (`get --json` shows it).
        let it = super::Item { title: "GitHub".into(), passkeys: vec![pk("github.com", "me", 1), pk("github.com", "me", 2)], ..Default::default() };
        assert!(super::passkey_id(&it, "me@github.com").is_err());
        assert_eq!(super::passkey_id(&it, "AgIC").unwrap(), [2; 6]);
        assert!(super::passkey_id(&it, "Ag").is_err(), "too short to be an id");
        assert!(super::passkey_id(&it, "x.com").is_err());
    }

    /// 1971-01-01 00:00 UTC is that day or the one before, wherever this runs.
    #[test]
    fn local_day() {
        let d = super::local_day(365 * 86400);
        assert!(["1970-12-31", "1971-01-01"].iter().any(|day| d.starts_with(day)), "{d}");
    }

    #[test]
    fn kit_dates_read_as_people_write_them() {
        let d = super::long_day(365 * 86400 + 43200);
        assert!(["December 31, 1970", "January 1, 1971"].contains(&d.as_str()), "{d}");
    }

    #[test]
    fn a_sign_in_code_is_never_an_argument() {
        use clap::Parser;
        assert!(super::Cli::try_parse_from(["plaintext", "signin", "--code"]).is_ok());
        assert!(super::Cli::try_parse_from(["plaintext", "signin", "--code", "plaintext:device:alice:A1-X:https://x"]).is_err());
        assert!(super::Cli::try_parse_from(["plaintext", "signin", "--code", "--qr"]).is_err());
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

    /// Notes on a terminal: Markdown as styles, nothing of theirs an escape, and plain ones as they are.
    #[test]
    fn notes_get_styles() {
        assert_eq!(super::styled_notes("a\nb *not one\n\nc_d_e"), "a\nb *not one\n\nc_d_e");
        assert_eq!(
            super::styled_notes("# Hi\n- **one**\n  more\n  - [x](https://a.example/)\nend \u{1b}]52;c;AA\u{7} `c`"),
            "\x1b[1mHi\x1b[0m\n\n• \x1b[1mone\x1b[0m\n  more\n  • \x1b[4mx\x1b[0m (\x1b[4mhttps://a.example/\x1b[0m)\n\nend \\u{1b}]52;c;AA\\u{7} \x1b[36mc\x1b[0m"
        );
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

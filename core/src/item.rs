//! What's inside a sealed item. Mirrors 1Password's model (a category, the login
//! designations, then free-form sections of typed fields) so imports are lossless.
//! Unknown fields are kept, so an older client never drops data a newer one wrote.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::api::B64;

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// How long Recently Deleted keeps an item before any writer deletes it for good.
pub const TRASH_MS: u64 = 30 * 24 * 3600 * 1000;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Item {
    /// `login`, `password`, `note`, `card`, `identity`, `document`, `bank`,
    /// `database`, `server`, `ssh_key`, `api_credential`, `wifi`, `passport`,
    /// `license`, `membership`, `crypto_wallet`, … (see DESIGN.md).
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub username: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub urls: Vec<String>,
    /// Offer this login only on its URLs' exact hosts, not their whole site.
    #[serde(default, skip_serializing_if = "is_false")]
    pub exact_host: bool,
    /// `otpauth://` URI or a base32 secret.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub totp: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Show the notes hidden until revealed, like a concealed field, and never
    /// in a list row or search result. Apps from before this field keep it as an
    /// unknown field and show the notes as usual.
    #[serde(default, skip_serializing_if = "is_false")]
    pub conceal_notes: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<Section>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub favorite: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub archived: bool,
    /// Watchtower findings dismissed on this item, by name (`no_two_factor`, …;
    /// `tools::Finding::name`). Watchtower leaves them out. Names this app
    /// doesn't know are kept, and apps from before this field keep it as an
    /// unknown field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub watchtower_exclusions: Vec<String>,
    /// When this item went to Recently Deleted (Unix ms), or 0. A trashed item
    /// is also `archived`, so apps from before this field, which keep it as an
    /// unknown field, leave it out of their lists, Watchtower and autofill as
    /// they do archived items. One such app can still unarchive it: `trashed`
    /// without `archived` is a live item (`is_trashed`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub trashed: u64,
    /// Whether it was archived before it was trashed, so restoring puts it back there.
    #[serde(default, skip_serializing_if = "is_false")]
    pub trashed_archived: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FileRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passkeys: Vec<Passkey>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub password_history: Vec<OldPassword>,
    /// Earlier versions of this item (without their own history), newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<Value>,
    /// Unix milliseconds.
    #[serde(default)]
    pub created: u64,
    #[serde(default)]
    pub updated: u64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Section {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default)]
    pub fields: Vec<Field>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Field {
    pub label: String,
    /// `text`, `concealed`, `url`, `email`, `phone`, `date`, `month_year`, `otp`,
    /// `address`, `menu`, `card_number`, `card_type`, `ssh_key`, `boolean`.
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub value: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// An attachment. The file is sealed with its own random key, stored here, so a
/// vault key change never has to re-upload files.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FileRef {
    pub id: crate::api::Hex,
    pub name: String,
    pub size: u64,
    pub key: B64,
    /// SHA-256 of the sealed upload.
    pub hash: B64,
}

/// An attachment's name made safe to use as a file name: its last path part
/// only, without control characters, and never empty, `.` or `..`. Names come
/// from whoever saved the item (anyone who can write to a shared vault) and from
/// import files, so never join one to a directory as it is.
pub fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    // No `:` either: on Windows `C:name` is relative to drive C's own folder and `a:b` names a stream.
    let clean: String = base.chars().filter(|c| !c.is_control() && *c != ':').take(200).collect();
    // Windows' device names (`CON`, `nul.txt`, `COM1`) open the device, not a file.
    let stem = clean.trim().split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && matches!(&stem[3..], "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"));
    match clean.trim() {
        "" | "." | ".." => "attachment".into(),
        n if device => format!("_{n}"),
        n => n.into(),
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Passkey {
    pub rp_id: String,
    pub credential_id: B64,
    pub user_handle: B64,
    #[serde(default)]
    pub user_name: String,
    /// PKCS#8 private key.
    pub private_key: B64,
    #[serde(default)]
    pub counter: u32,
    #[serde(default)]
    pub created: u64,
    /// `rp_name`, `user_display_name`, `discoverable`, and anything newer.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct OldPassword {
    pub password: String,
    pub changed: u64,
}

const HISTORY: usize = 10;

/// Field kinds whose values are secrets (never shown to an AI agent, never searched for it).
pub const SECRET_KINDS: &[&str] = &["concealed", "password", "ssh_key", "card_number", "otp", "pin"];

impl Item {
    /// In Recently Deleted (see `trashed`).
    pub fn is_trashed(&self) -> bool {
        self.trashed > 0 && self.archived
    }

    /// Whether Recently Deleted has kept it for 30 days, so it's due to be deleted for good.
    pub fn trash_expired(&self, now_ms: u64) -> bool {
        self.is_trashed() && now_ms.saturating_sub(self.trashed) >= TRASH_MS
    }

    /// Move to Recently Deleted (again, it starts its 30 days over).
    pub fn trash(&mut self, now_ms: u64) {
        if !self.is_trashed() {
            self.trashed_archived = self.archived;
        }
        (self.trashed, self.archived) = (now_ms.max(1), true);
    }

    /// Take out of Recently Deleted, back to the list (or Archive) it was in.
    pub fn untrash(&mut self) {
        if self.is_trashed() {
            self.archived = self.trashed_archived;
        }
        (self.trashed, self.trashed_archived) = (0, false);
    }

    /// Archive or unarchive. A `trashed` left by an older app that
    /// unarchived the item goes, or archiving it would put it back in Recently
    /// Deleted with its old date (and so delete it at the next sync).
    /// On a trashed item it's where restoring puts it (`was_archived`).
    pub fn set_archived(&mut self, archived: bool) {
        if self.is_trashed() {
            self.trashed_archived = archived;
        } else {
            (self.trashed, self.trashed_archived, self.archived) = (0, false, archived);
        }
    }

    /// Dismiss a Watchtower finding (by name) on this item, or show it again.
    pub fn exclude(&mut self, finding: &str, on: bool) {
        self.watchtower_exclusions.retain(|f| f != finding);
        if on {
            self.watchtower_exclusions.push(finding.to_string());
        }
    }

    /// Archived as people see it: for a trashed item, whether it was before.
    pub fn was_archived(&self) -> bool {
        if self.is_trashed() { self.trashed_archived } else { self.archived }
    }

    /// Like `matches`, but only on what an AI agent may see: not notes, not secret fields.
    pub fn matches_shown(&self, query: &str) -> bool {
        let q = query.to_lowercase();
        let hit = |s: &str| s.to_lowercase().contains(&q);
        hit(&self.title)
            || hit(&self.username)
            || self.urls.iter().any(|u| hit(u))
            || self.tags.iter().any(|t| hit(t))
            || self.sections.iter().flat_map(|s| &s.fields).any(|f| !SECRET_KINDS.contains(&f.kind.as_str()) && (hit(&f.label) || hit(&f.value)))
    }

    /// What leaves an account when an item is shared (a link, someone's inbox):
    /// its current fields, without password history, earlier versions, passkey
    /// private keys, attachment keys, flags other than hidden notes, or unknown
    /// fields (`extra`, which a newer client may have used for anything).
    pub fn shareable(&self) -> Item {
        Item {
            kind: self.kind.clone(),
            title: self.title.clone(),
            username: self.username.clone(),
            password: self.password.clone(),
            urls: self.urls.clone(),
            totp: self.totp.clone(),
            notes: self.notes.clone(),
            conceal_notes: self.conceal_notes,
            sections: self.sections.clone(),
            tags: self.tags.clone(),
            created: self.created,
            updated: self.updated,
            ..Default::default()
        }
    }

    /// Replace this item with `next`, keeping the old version in `history` and the
    /// old password in `password_history`.
    pub fn edit(&mut self, mut next: Item, now_ms: u64) {
        let mut old = std::mem::take(self);
        next.history = std::mem::take(&mut old.history);
        next.password_history = std::mem::take(&mut old.password_history);
        if !old.password.is_empty() && old.password != next.password {
            next.password_history.insert(0, OldPassword { password: old.password.clone(), changed: now_ms });
        }
        if let Ok(v) = serde_json::to_value(&old) {
            next.history.insert(0, v);
            // A version sits two levels deeper than the item: past the cap it would stop the vault's pushes.
            if crate::too_deep(&next) {
                next.history.remove(0);
            }
        }
        next.history.truncate(HISTORY);
        next.created = old.created;
        next.updated = now_ms;
        *self = next;
    }

    /// Put `password` at the top of the password history and leave the current
    /// one as it is: Watchtower's Change keeps a new password safe before the
    /// website has it (UI.md "Watchtower").
    pub fn keep_password(&mut self, password: String, now_ms: u64) {
        self.password_history.insert(0, OldPassword { password, changed: now_ms });
    }

    /// The files this item refers to, in its current fields and its earlier versions.
    pub fn file_ids(&self) -> impl Iterator<Item = crate::api::Hex> + '_ {
        let earlier = self.history.iter().flat_map(|h| h.get("files").and_then(Value::as_array).into_iter().flatten());
        let earlier = earlier.filter_map(|f| f.get("id")?.as_str()?.parse().ok());
        self.files.iter().map(|f| f.id).chain(earlier)
    }

    /// Every concealed value, for Watchtower-style checks and search exclusion.
    pub fn secrets(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.password.as_str())
            .chain(self.sections.iter().flat_map(|s| &s.fields).filter(|f| f.kind == "concealed").map(|f| f.value.as_str()))
            .filter(|s| !s.is_empty())
    }

    /// Case-insensitive match on title, username, URLs, tags and non-secret fields.
    pub fn matches(&self, query: &str) -> bool {
        let q = query.to_lowercase();
        let hit = |s: &str| s.to_lowercase().contains(&q);
        hit(&self.title)
            || hit(&self.username)
            || self.urls.iter().any(|u| hit(u))
            || self.tags.iter().any(|t| hit(t))
            || hit(&self.notes)
            || self.sections.iter().flat_map(|s| &s.fields).any(|f| f.kind != "concealed" && (hit(&f.label) || hit(&f.value)))
    }

    /// Whether autofill may offer this login on `page` (see `site::matches`).
    pub fn matches_page(&self, page: &str) -> bool {
        self.urls.iter().any(|u| crate::site::matches(u, page, self.exact_host))
    }

    /// A list row's second line: a card's last four digits, a note's first line
    /// (unless its notes are hidden),
    /// an identity's name, else the username, the website's host or the first
    /// field that isn't secret.
    pub fn subtitle(&self) -> String {
        let i = self;
        let field = |name: &str| i.field(name).filter(|v| !v.is_empty()).map(String::from);
        match i.kind.as_str() {
            "card" => field("number").map(|n| {
                let digits: String = n.chars().filter(char::is_ascii_digit).collect();
                format!("•••• {}", &digits[digits.len().saturating_sub(4)..])
            }),
            "note" if i.conceal_notes => None,
            "note" => i.notes.lines().find(|l| !l.trim().is_empty()).map(|l| l.chars().take(80).collect()),
            "identity" => {
                let name = [field("first name"), field("last name")].into_iter().flatten().collect::<Vec<_>>().join(" ");
                (!name.is_empty()).then_some(name).or(field("email"))
            }
            _ => None,
        }
        .or_else(|| (!i.username.is_empty()).then(|| i.username.clone()))
        .or_else(|| i.urls.first().map(|u| host(u)))
        .or_else(|| {
            let concealed = |k: &str| matches!(k, "concealed" | "ssh_key" | "otp");
            i.sections.iter().flat_map(|s| &s.fields).find(|f| !concealed(&f.kind) && !f.value.is_empty()).map(|f| f.value.chars().take(80).collect())
        })
        .unwrap_or_default()
    }

    /// What an editor's save makes of this item: its editable fields from
    /// `next` (URLs and tags trimmed, empty ones and empty sections dropped),
    /// and everything else (attachments, passkeys, unknown fields, the exact-host
    /// setting, Recently Deleted) as it is here. Attachments change only on their own, so an
    /// editor open meanwhile can't drop a file another device just attached.
    /// Pass the result to `edit` to keep this version in the history.
    pub fn edited(&self, next: Item) -> Item {
        let mut it = self.clone();
        let archived = next.was_archived();
        it.history.clear();
        it.kind = next.kind;
        it.title = next.title;
        it.username = next.username;
        it.password = next.password;
        it.urls = next.urls.into_iter().map(|u| u.trim().to_string()).filter(|u| !u.is_empty()).collect();
        it.totp = next.totp.trim().to_string();
        it.notes = next.notes;
        it.conceal_notes = next.conceal_notes;
        it.sections = next.sections.into_iter().filter(|s| !s.fields.is_empty() || !s.title.is_empty()).collect();
        it.tags = next.tags.into_iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
        it.favorite = next.favorite;
        it.set_archived(archived);
        it
    }

    /// A field by label (case-insensitive), or one of the built-ins.
    pub fn field(&self, name: &str) -> Option<&str> {
        match name.to_lowercase().as_str() {
            "title" => Some(&self.title),
            "username" => Some(&self.username),
            "password" => Some(&self.password),
            "notes" => Some(&self.notes),
            "url" => self.urls.first().map(String::as_str),
            "totp" | "otp" => Some(&self.totp),
            n => self.sections.iter().flat_map(|s| &s.fields).find(|f| f.label.to_lowercase() == n).map(|f| f.value.as_str()),
        }
    }
}

pub type Template = &'static [(&'static str, &'static str, &'static str)];

/// (id, name, [(section, label, type)]). Logins and passwords use the built-in
/// username/password/URL/one-time code fields instead of sections.
pub const KINDS: &[(&str, &str, Template)] = &[
    ("login", "Login", &[]),
    ("password", "Password", &[]),
    ("note", "Secure Note", &[]),
    (
        "card",
        "Credit Card",
        &[
            ("", "Cardholder name", "text"),
            ("", "Type", "card_type"),
            ("", "Number", "card_number"),
            ("", "Verification number", "concealed"),
            ("", "Expiry date", "month_year"),
            ("", "Valid from", "month_year"),
            ("", "PIN", "concealed"),
        ],
    ),
    (
        "identity",
        "Identity",
        &[
            ("Identification", "First name", "text"),
            ("Identification", "Last name", "text"),
            ("Identification", "Birth date", "date"),
            ("Identification", "Occupation", "text"),
            ("Address", "Address", "address"),
            ("Contact", "Email", "email"),
            ("Contact", "Phone", "phone"),
        ],
    ),
    ("document", "Document", &[]),
    ("ssh_key", "SSH Key", &[("", "Private key", "ssh_key"), ("", "Public key", "text"), ("", "Fingerprint", "text")]),
    (
        "api_credential",
        "API Credential",
        &[("", "Username", "text"), ("", "Credential", "concealed"), ("", "Type", "menu"), ("", "Hostname", "text"), ("", "Expires", "date")],
    ),
    (
        "bank",
        "Bank Account",
        &[
            ("", "Bank name", "text"),
            ("", "Name on account", "text"),
            ("", "Type", "menu"),
            ("", "Routing number", "text"),
            ("", "Account number", "concealed"),
            ("", "SWIFT", "text"),
            ("", "IBAN", "concealed"),
            ("", "PIN", "concealed"),
        ],
    ),
    (
        "database",
        "Database",
        &[
            ("", "Type", "menu"),
            ("", "Server", "text"),
            ("", "Port", "text"),
            ("", "Database", "text"),
            ("", "Username", "text"),
            ("", "Password", "concealed"),
        ],
    ),
    ("server", "Server", &[("", "URL", "url"), ("", "Username", "text"), ("", "Password", "concealed")]),
    ("wifi", "Wi-Fi", &[("", "Network name", "text"), ("", "Wireless password", "concealed"), ("", "Security", "menu")]),
    (
        "passport",
        "Passport",
        &[
            ("", "Full name", "text"),
            ("", "Number", "text"),
            ("", "Issuing country", "text"),
            ("", "Nationality", "text"),
            ("", "Date of birth", "date"),
            ("", "Issued on", "date"),
            ("", "Expiry date", "date"),
        ],
    ),
    (
        "driver_license",
        "Driver License",
        &[
            ("", "Full name", "text"),
            ("", "Number", "text"),
            ("", "License class", "text"),
            ("", "State", "text"),
            ("", "Country", "text"),
            ("", "Date of birth", "date"),
            ("", "Expiry date", "date"),
        ],
    ),
    (
        "membership",
        "Membership",
        &[("", "Group", "text"), ("", "Member name", "text"), ("", "Member ID", "text"), ("", "Member since", "month_year"), ("", "PIN", "concealed")],
    ),
    (
        "crypto_wallet",
        "Crypto Wallet",
        &[("", "Recovery phrase", "concealed"), ("", "Password", "concealed"), ("", "Wallet address", "text")],
    ),
    (
        "software_license",
        "Software License",
        &[("", "License key", "concealed"), ("", "Licensed to", "text"), ("", "Registered email", "email"), ("", "Version", "text")],
    ),
];

/// A new item of `kind` with its built-in fields (`KINDS`), empty.
pub fn template(kind: &str) -> Item {
    let fields = KINDS.iter().find(|(id, _, _)| *id == kind).map_or(&[][..], |(_, _, f)| *f);
    let mut sections: Vec<Section> = Vec::new();
    for (section, label, ty) in fields {
        if sections.last().is_none_or(|s| s.title != *section) {
            sections.push(Section { title: (*section).into(), fields: vec![] });
        }
        let f = Field { label: (*label).into(), kind: (*ty).into(), value: String::new(), extra: Map::new() };
        sections.last_mut().expect("pushed above").fields.push(f);
    }
    Item { kind: kind.into(), sections, ..Default::default() }
}

/// `https://www.example.com/login` → `www.example.com`.
fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or(rest).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_keeps_history() {
        let mut it = Item { title: "a".into(), password: "one".into(), created: 5, ..Default::default() };
        it.edit(Item { title: "a".into(), password: "two".into(), ..Default::default() }, 10);
        it.edit(Item { title: "b".into(), password: "two".into(), ..Default::default() }, 20);
        assert_eq!(it.password_history.len(), 1);
        assert_eq!(it.password_history[0].password, "one");
        assert_eq!(it.history.len(), 2);
        assert_eq!(it.history[0]["title"], "a");
        assert_eq!((it.created, it.updated), (5, 20));
        assert!(it.history[0].get("history").is_none());
    }

    #[test]
    fn trash_and_restore() {
        let mut it = Item { archived: true, ..Default::default() };
        it.trash(100);
        assert!(it.is_trashed() && it.trashed_archived);
        assert!(!it.trash_expired(100 + TRASH_MS - 1) && it.trash_expired(100 + TRASH_MS));
        // A clock behind the trash date never makes it due.
        assert!(!it.trash_expired(0));
        it.untrash();
        assert!(it.archived && !it.is_trashed() && it.trashed == 0);
        let mut it = Item::default();
        it.trash(100);
        assert!(it.archived && !it.trashed_archived);
        it.untrash();
        assert!(!it.archived);
        // An older app unarchives a trashed item: it's live, and archiving it
        // later doesn't send it back to Recently Deleted.
        it.trash(100);
        let mut old: Item = serde_json::from_str(&serde_json::to_string(&it).unwrap().replace("\"archived\":true", "\"archived\":false")).unwrap();
        assert!(old.trashed == 100 && !old.is_trashed());
        old.set_archived(true);
        assert!(old.archived && !old.is_trashed() && old.trashed == 0);
        // Trashed, `archived` stays as older apps need it; restoring goes by the new choice.
        it.set_archived(true);
        assert!(it.is_trashed() && it.was_archived());
        it.untrash();
        assert!(it.archived);
    }

    #[test]
    fn unknown_fields_survive() {
        let item: Item = serde_json::from_str(r#"{"title":"t","future":{"x":1},"sections":[{"fields":[{"label":"l","type":"text","value":"v","new":true}]}]}"#).unwrap();
        let out = serde_json::to_string(&item).unwrap();
        assert!(out.contains("future") && out.contains("\"new\":true"));
    }
}

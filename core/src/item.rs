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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<Section>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub favorite: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub archived: bool,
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
    let clean: String = base.chars().filter(|c| !c.is_control()).take(200).collect();
    match clean.trim() {
        "" | "." | ".." => "attachment".into(),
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
    /// private keys, attachment keys, flags or unknown fields (`extra`, which a
    /// newer client may have used for anything).
    pub fn shareable(&self) -> Item {
        Item {
            kind: self.kind.clone(),
            title: self.title.clone(),
            username: self.username.clone(),
            password: self.password.clone(),
            urls: self.urls.clone(),
            totp: self.totp.clone(),
            notes: self.notes.clone(),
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
        }
        next.history.truncate(HISTORY);
        next.created = old.created;
        next.updated = now_ms;
        *self = next;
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

//! What's inside a sealed item. Mirrors 1Password's model (a category, the login
//! designations, then free-form sections of typed fields) so imports are lossless.
//! Unknown fields are kept, so an older client never drops data a newer one wrote.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::api::{B64, Hex};

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// A list of ids that passes over anything else in it, which another app may have written: one bad entry mustn't keep the
/// whole vault from opening.
fn ids<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Hex>, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(v.as_array().into_iter().flatten().filter_map(|x| x.as_str()?.parse().ok()).collect())
}

/// How long Recently Deleted keeps an item before any writer deletes it for good.
pub const TRASH_MS: u64 = 30 * 24 * 3600 * 1000;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Item {
    /// `login`, `password`, `note`, `card`, `identity`, `document`, `bank`,
    /// `database`, `server`, `ssh_key`, `api_credential`, `wifi`, `passport`,
    /// `license`, `membership`, `crypto_wallet`, … (see DESIGN.md).
    /// Any other is a person's own, called what the template it's from was called (`template::Template`).
    #[serde(default)]
    pub kind: String,
    /// The picture of the template it was made from (`template::ICONS`), or "". Kept here, so it outlives the template.
    /// Apps from before this field keep it as an unknown field.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub username: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub urls: Vec<String>,
    /// Offer this login only on its URLs' hosts and the subdomains under them (`www.` aside), not
    /// their whole site. Off for items from before it; `template` turns it on (`new_logins_exact`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub exact_host: bool,
    /// `otpauth://` URI, a base32 secret or a Steam Guard one (`steam://…`): what `tools::totp` reads.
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
    /// `tools::Finding::name`), some with what was dismissed (`expiring:2027-03-31`;
    /// `tools::dismissal`). Watchtower leaves them out. Names this app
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
    /// After a merge: since when the password is this one (Unix ms), or 0 when nobody knows, as what's here can't tell
    /// (`password_set`). An app from before this field keeps it as an unknown one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_since: Option<u64>,
    /// Items of the same vault that belong with this one, by id (DESIGN "Related items and item links"). Saved on one
    /// of the two only: `organize::related` finds a link from either end, and passes over an id that isn't there. Apps
    /// from before this field keep it as an unknown field and show nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "ids")]
    pub related: Vec<Hex>,
    /// Earlier versions of this item (without their own history), newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<Value>,
    /// In a child agent's vault: the item this is a copy of, which its parent's syncs copy again (DESIGN "Agents").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_of: Option<CopyOf>,
    /// Unix milliseconds.
    #[serde(default)]
    pub created: u64,
    #[serde(default)]
    pub updated: u64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// In `extra`, on a copy a merge archived rather than deleted (an agent that may edit but not delete): the id of the
/// item it was merged into. Unarchiving takes it off (`set_archived`).
pub const MERGED_INTO: &str = "merged_into";

/// Where a copy in a child vault comes from (`Item::copy_of`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyOf {
    pub vault: Hex,
    pub item: Hex,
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
    /// `address`, `location` (`place`), `menu`, `card_number`, `card_type`, `ssh_key`, `boolean`, `sign_in`
    /// (`signin`).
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

/// Where `Passkey::extra` keeps Credential Exchange's `fido2Extensions`, as an import brought them, and the member with
/// the PRF secrets.
pub(crate) const EXTENSIONS: &str = "fido2_extensions";
pub(crate) const HMAC: &str = "hmacCredentials";

impl Passkey {
    /// Its PRF output for `salt` (`passkey::prf_salt`), or None when it has no secret (made before Plaintext kept one,
    /// or imported without it) or one of a kind Plaintext doesn't know.
    pub fn prf(&self, salt: &[u8; 32]) -> Option<[u8; 32]> {
        use base64::Engine;
        let h = self.extra.get(EXTENSIONS)?.get(HMAC)?;
        if h.get("algorithm").is_some_and(|a| a != "hmac-sha256") {
            return None;
        }
        let secret = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(h.get("credWithUV").and_then(Value::as_str)?.trim_end_matches('=')).ok()?;
        // An empty or very short one would make outputs anybody could guess.
        (secret.len() >= 16).then(|| crate::crypto::hmac(&secret, salt))
    }

    /// Takes the PRF secret of `other`, another copy of the same passkey, when this one has none.
    pub fn adopt_prf(&mut self, other: &Passkey) {
        if self.credential_id != other.credential_id || self.private_key != other.private_key || self.prf(&[0; 32]).is_some() || other.prf(&[0; 32]).is_none() {
            return;
        }
        let theirs = other.extra[EXTENSIONS][HMAC].clone();
        match self.extra.get_mut(EXTENSIONS).and_then(Value::as_object_mut) {
            Some(mine) => drop(mine.insert(HMAC.into(), theirs)),
            None => drop(self.extra.insert(EXTENSIONS.into(), serde_json::json!({ HMAC: theirs }))),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct OldPassword {
    pub password: String,
    pub changed: u64,
}

const HISTORY: usize = 10;

/// One thing a share link can carry or leave out (`Item::share_parts`).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct SharePart {
    /// Names it to `Item::shareable_parts`.
    pub id: String,
    /// The field's own label (it may be empty), or a built-in one's English name; the apps translate both by lookup.
    pub label: String,
    pub secret: bool,
}

/// A section's field in `SharePart::id`: where it is and its label, so a pick never lands on another field.
fn field_part(section: usize, field: usize, f: &Field) -> String {
    format!("field/{section}/{field}/{}", f.label)
}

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
        if !archived {
            self.extra.remove(MERGED_INTO);
        }
    }

    /// Dismiss a Watchtower finding on this item, or show it again (`tools::dismissal` says which names that takes).
    /// With nothing of it to dismiss, it stays as it was.
    pub fn exclude(&mut self, finding: &crate::tools::Finding, on: bool, now: crate::tools::Now) {
        let names = if on { crate::tools::dismissal(self, finding, now) } else { vec![] };
        if on && names.is_empty() {
            return;
        }
        self.watchtower_exclusions.retain(|f| f.split(':').next() != Some(finding.name()));
        self.watchtower_exclusions.extend(names);
    }

    /// Since when its password is the current one (Unix ms), or 0 when that isn't known (an import without dates): the
    /// save that brought it, by the versions kept. When none of them had another, the last change its password history
    /// tells of from before them (an import's), or else when the item was made. `updated` won't do: any edit moves it.
    /// A merge says it itself (`password_since`).
    pub fn password_set(&self) -> u64 {
        // A child agent's copy (`child_copy`) comes without either history, and `password_since` may be from before an
        // older app's change that only they tell of.
        if self.copy_of.is_some() {
            return 0;
        }
        let mut since = self.updated;
        // A merge from before `password_since` gave an item the earliest `created` of all it took in; the versions
        // before it still have its own.
        let mut created = self.created;
        for v in &self.history {
            if v.get("password").and_then(Value::as_str).unwrap_or_default() != self.password {
                // A merge's word came with this password, unless the version before has it too: changed since, by an app
                // that doesn't know the field.
                let told = v.get("password_since").and_then(Value::as_u64);
                return self.password_since.filter(|s| told != Some(*s)).unwrap_or(since);
            }
            since = v.get("updated").and_then(Value::as_u64).unwrap_or_default();
            created = created.max(v.get("created").and_then(Value::as_u64).unwrap_or_default());
        }
        if let Some(s) = self.password_since {
            return s;
        }
        // A later entry isn't a change: Watchtower's Change keeps the new password there first (`keep_password`), and a
        // merge the other item's.
        self.password_history.iter().map(|p| p.changed).filter(|c| *c <= since).max().unwrap_or_default().max(created)
    }

    /// How many passkeys an import brought along but couldn't read, kept as they were in `extra`: Bitwarden's, and
    /// Credential Exchange's credentials of type passkey.
    pub fn unreadable_passkeys(&self) -> u32 {
        let n = |k: &str, f: &dyn Fn(&Value) -> bool| self.extra.get(k).and_then(Value::as_array).map_or(0, |a| a.iter().filter(|c| f(c)).count() as u32);
        n("bitwarden_passkeys", &|_| true) + n("cxf_credentials", &|c| c["type"] == "passkey")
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

    /// Its copy in a child agent's vault (DESIGN "Agents"): its current fields, without attachments (sealed under
    /// the source vault), earlier versions or password history, naming where it came from. For a child that sees
    /// names only, without any value either (its password, one-time code, notes, every field's value, passkeys and
    /// unknown fields), so its key can't open what its level doesn't show. Above that, `related` stays as an app from
    /// before it copies it (or the two would rewrite the copy in turn): the ids name nothing in the child's vault.
    pub fn child_copy(&self, vault: Hex, item: Hex, level: crate::api::Contents) -> Item {
        let mut c = self.clone();
        c.files.clear();
        c.history.clear();
        c.password_history.clear();
        if level == crate::api::Contents::Names {
            (c.password, c.totp, c.notes) = (String::new(), String::new(), String::new());
            c.password_since = None;
            c.passkeys.clear();
            c.extra.clear();
            c.related.clear();
            // A dismissed expiry names its date.
            c.watchtower_exclusions.retain(|x| !x.contains(':'));
            // What names only shows of a field is its label and kind, never a value (`organize::blind`).
            for f in c.sections.iter_mut().flat_map(|s| &mut s.fields) {
                f.value.clear();
                f.extra.clear();
            }
        }
        c.copy_of = Some(CopyOf { vault, item });
        c
    }

    /// What leaves an account when an item is shared (a link, someone's inbox):
    /// its current fields, without password history, earlier versions, passkey
    /// private keys, attachment keys, flags other than hidden notes, related
    /// items, or unknown fields (`extra`, which a newer client may have used for anything).
    pub fn shareable(&self) -> Item {
        Item {
            kind: self.kind.clone(),
            icon: self.icon.clone(),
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

    /// What a share link of this item can carry besides its title, in the order the apps show an item: what the person
    /// picks from (`shareable_parts`). Empty fields aren't in it.
    pub fn share_parts(&self) -> Vec<SharePart> {
        let own = |id: &str, label: &str, secret, there: bool| there.then(|| SharePart { id: id.into(), label: label.into(), secret });
        let mut out: Vec<SharePart> = [
            own("username", "Username", false, !self.username.is_empty()),
            own("password", "Password", true, !self.password.is_empty()),
            own("totp", "One-time code", true, !self.totp.is_empty()),
            own("urls", "Websites", false, self.urls.iter().any(|u| !u.is_empty())),
        ]
        .into_iter()
        .flatten()
        .collect();
        for (s, sec) in self.sections.iter().enumerate() {
            for (f, field) in sec.fields.iter().enumerate().filter(|(_, f)| !f.value.is_empty()) {
                out.push(SharePart { id: field_part(s, f, field), label: field.label.clone(), secret: SECRET_KINDS.contains(&field.kind.as_str()) });
            }
        }
        out.extend(own("notes", "Notes", self.conceal_notes, !self.notes.is_empty()));
        out.extend(own("tags", "Tags", false, !self.tags.is_empty()));
        out
    }

    /// `shareable`, with only the parts `ids` names (from `share_parts`) and the title. None when one isn't there any
    /// more: the item changed since the person picked, and another field may be in its place.
    pub fn shareable_parts(&self, ids: &[String]) -> Option<Item> {
        let parts = self.share_parts();
        if ids.iter().any(|id| !parts.iter().any(|p| p.id == *id)) {
            return None;
        }
        let on = |id: &str| ids.iter().any(|i| i == id);
        let mut it = self.shareable();
        for (id, value) in [("username", &mut it.username), ("password", &mut it.password), ("totp", &mut it.totp), ("notes", &mut it.notes)] {
            if !on(id) {
                value.clear();
            }
        }
        for (id, list) in [("urls", &mut it.urls), ("tags", &mut it.tags)] {
            if !on(id) {
                list.clear();
            }
        }
        for (s, sec) in it.sections.iter_mut().enumerate() {
            let mut f = 0;
            sec.fields.retain(|field| {
                f += 1;
                on(&field_part(s, f - 1, field))
            });
        }
        // Nothing of a section left out, not even its name.
        it.sections.retain(|s| !s.fields.is_empty());
        Some(it)
    }

    /// Replace this item with `next`, keeping the old version in `history` and the
    /// old password in `password_history`.
    pub fn edit(&mut self, mut next: Item, now_ms: u64) {
        let set = self.password_set();
        let mut old = std::mem::take(self);
        next.history = std::mem::take(&mut old.history);
        next.password_history = std::mem::take(&mut old.password_history);
        if !old.password.is_empty() && old.password != next.password {
            next.password_history.insert(0, OldPassword { password: old.password.clone(), changed: now_ms });
        }
        next.password_since = match old.password == next.password {
            // Not `old.password_since` itself: an app that doesn't know it may have changed the password since.
            true => old.password_since.map(|_| set),
            // Another password: an earlier version put back has its own.
            false if next.password_since == old.password_since => None,
            false => next.password_since,
        };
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

    /// An earlier version (index into `history`) as an item, or None when there's none or it can't be read.
    pub fn version(&self, index: usize) -> Option<Item> {
        serde_json::from_value(self.history.get(index)?.clone()).ok()
    }

    /// One row per save, newest first: when it happened and what it changed
    /// (`changes`). The first is the item as it is now, the rest its `history`
    /// in order. The oldest says "Created" unless the cap has dropped what came
    /// before it.
    pub fn history_lines(&self) -> Vec<(u64, Vec<String>)> {
        let versions: Vec<Option<Item>> = (0..self.history.len()).map(|i| self.version(i)).collect();
        let mut all = vec![Some(self.clone())];
        all.extend(versions);
        let at = |i: usize| match &all[i] {
            Some(v) => v.updated,
            None => self.history[i - 1].get("updated").and_then(Value::as_u64).unwrap_or_default(),
        };
        (0..all.len())
            .map(|i| {
                let lines = match (all.get(i), all.get(i + 1)) {
                    (Some(Some(new)), Some(Some(old))) => new.changes(old),
                    (_, Some(_)) => vec!["Edited".into()],
                    // The oldest: the cap may have dropped versions (and a too deep one is never kept, see `edit`). At the
                    // cap, it's where the item began only when saved with it (a new item's two dates can be ms apart).
                    _ if self.history.len() < HISTORY || at(i).saturating_sub(self.created) < 1000 => vec!["Created".into()],
                    _ => vec!["Oldest version kept".into()],
                };
                (at(i), lines)
            })
            .collect()
    }

    /// What changed from `older` to this item, as lines to show ("Password
    /// changed", "Renamed from “Bank”"). Names what changed, never a secret's
    /// value: titles, field labels, tags and attachment names only. Agents
    /// that may see no value get these lines too (`organize::with_history`,
    /// which only takes out a passkey's site), so a line never carries one.
    pub fn changes(&self, older: &Item) -> Vec<String> {
        let (new, old) = (self, older);
        let mut out: Vec<String> = vec![];
        fn said(out: &mut Vec<String>, what: &str, was: &str, is: &str, changed: &str) {
            if was == is {
            } else if was.is_empty() {
                out.push(format!("{what} added"));
            } else if is.is_empty() {
                out.push(format!("{what} removed"));
            } else {
                out.push(format!("{what} {changed}"));
            }
        }
        if new.title != old.title && !old.title.is_empty() {
            out.push(format!("Renamed from “{}”", old.title));
        } else if new.title != old.title {
            out.push("Title added".into());
        }
        if new.kind != old.kind {
            out.push("Type changed".into());
        }
        said(&mut out, "Username", &old.username, &new.username, "changed");
        said(&mut out, "Password", &old.password, &new.password, "changed");
        said(&mut out, "One-time code", &old.totp, &new.totp, "changed");
        // Websites, fields and tags by what's gone and what's new: a reorder changes nothing.
        // Through sets and maps, here and for the fields below: a vault's writer decides how many there are.
        let gone = |a: &[String], b: &[String]| {
            let b: std::collections::BTreeSet<&String> = b.iter().collect();
            a.iter().filter(|x| !b.contains(x)).count()
        };
        let (added, removed) = (gone(&new.urls, &old.urls), gone(&old.urls, &new.urls));
        match (added, removed) {
            (0, 0) => {}
            (1, 1) => out.push("Website changed".into()),
            (a, r) if a > 0 && r > 0 => out.push("Websites changed".into()),
            (1, 0) => out.push("Website added".into()),
            (a, 0) => out.push(format!("{a} websites added")),
            (0, 1) => out.push("Website removed".into()),
            (_, r) => out.push(format!("{r} websites removed")),
        }
        if new.exact_host != old.exact_host {
            out.push(if new.exact_host { "Fills only on its subdomain" } else { "Fills on every subdomain of its site" }.into());
        }
        // Fields by section, label and which of that name it is; empty ones count as absent. By the label as it is, so
        // one without a label (shown as "Field") is never compared with one labelled "Field".
        use std::collections::BTreeMap;
        type Key<'a> = (&'a str, &'a str, usize);
        fn fields(it: &Item) -> (Vec<(Key<'_>, &str)>, BTreeMap<Key<'_>, &str>) {
            let mut nth: BTreeMap<(&str, &str), usize> = BTreeMap::new();
            let mut seen = vec![];
            for s in &it.sections {
                for f in s.fields.iter().filter(|f| !f.value.is_empty()) {
                    let n = nth.entry((s.title.as_str(), f.label.as_str())).or_default();
                    seen.push(((s.title.as_str(), f.label.as_str(), *n), f.value.as_str()));
                    *n += 1;
                }
            }
            let by_key = seen.iter().copied().collect();
            (seen, by_key)
        }
        let shown = |l: &str| if l.is_empty() { "Field".to_string() } else { l.to_string() };
        let ((was, was_by), (is, is_by)) = (fields(old), fields(new));
        // One that's in another section now as it was, whose section was renamed say, is neither added nor removed: by
        // label and value, how many left a section, less those that turned up in another.
        type Counts<'a> = BTreeMap<(&'a str, &'a str), usize>;
        let mut left = Counts::new();
        for (k, v) in was.iter().filter(|(k, _)| !is_by.contains_key(k)) {
            *left.entry((k.1, v)).or_default() += 1;
        }
        fn take<'a>(from: &mut Counts<'a>, label: &'a str, value: &'a str) -> bool {
            match from.get_mut(&(label, value)) {
                Some(n) if *n > 0 => {
                    *n -= 1;
                    true
                }
                _ => false,
            }
        }
        for (k, v) in &is {
            if was_by.contains_key(k) || !take(&mut left, k.1, v) {
                said(&mut out, &shown(k.1), was_by.get(k).copied().unwrap_or_default(), v, "changed");
            }
        }
        for (k, v) in was.iter().filter(|(k, _)| !is_by.contains_key(k)) {
            if take(&mut left, k.1, v) {
                said(&mut out, &shown(k.1), v, "", "changed");
            }
        }
        said(&mut out, "Notes", &old.notes, &new.notes, "edited");
        if new.conceal_notes != old.conceal_notes {
            out.push(if new.conceal_notes { "Notes hidden" } else { "Notes no longer hidden" }.into());
        }
        out.extend(new.tags.iter().filter(|t| !old.tags.contains(t)).map(|t| format!("Tag #{t} added")));
        out.extend(old.tags.iter().filter(|t| !new.tags.contains(t)).map(|t| format!("Tag #{t} removed")));
        if new.favorite != old.favorite {
            out.push(if new.favorite { "Added to Favorites" } else { "Removed from Favorites" }.into());
        }
        if new.was_archived() != old.was_archived() {
            out.push(if new.was_archived() { "Archived" } else { "Unarchived" }.into());
        }
        let name = |f: &FileRef| safe_file_name(&f.name);
        out.extend(new.files.iter().filter(|f| !old.files.iter().any(|o| o.id == f.id)).map(|f| format!("Attachment “{}” added", name(f))));
        out.extend(old.files.iter().filter(|f| !new.files.iter().any(|n| n.id == f.id)).map(|f| format!("Attachment “{}” removed", name(f))));
        let key = |p: &Passkey| p.credential_id.0.clone();
        out.extend(new.passkeys.iter().filter(|p| !old.passkeys.iter().any(|o| key(o) == key(p))).map(|p| format!("Passkey for {} added", p.rp_id)));
        out.extend(old.passkeys.iter().filter(|p| !new.passkeys.iter().any(|n| key(n) == key(p))).map(|p| format!("Passkey for {} removed", p.rp_id)));
        let ids = |it: &Item| it.related.iter().copied().collect::<std::collections::BTreeSet<Hex>>();
        let (was, is) = (ids(old), ids(new));
        match (is.difference(&was).count(), was.difference(&is).count()) {
            (0, 0) => {}
            (1, 0) => out.push("Related item added".into()),
            (0, 1) => out.push("Related item removed".into()),
            _ => out.push("Related items changed".into()),
        }
        if out.is_empty() {
            out.push("Edited".into());
        }
        out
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
            || hit(&crate::card::shown_type(&self.kind, &self.sections))
            || self.sections.iter().flat_map(|s| &s.fields).any(|f| f.kind != "concealed" && (hit(&f.label) || hit(&f.value)))
    }

    /// Whether autofill may offer this login on `page` (see `site::matches`).
    pub fn matches_page(&self, page: &str) -> bool {
        self.urls.iter().any(|u| crate::site::matches(u, page, self.exact_host))
    }

    /// A list row's second line: a card's network and last four digits, a note's first line
    /// (unless its notes are hidden),
    /// an identity's name, else the username, the website's host or the first
    /// field that isn't secret.
    pub fn subtitle(&self) -> String {
        let i = self;
        // More digits than a name has: a card's number, put in the wrong field.
        let long = |s: &str| s.chars().filter(char::is_ascii_digit).count() >= 8;
        let field = |name: &str| i.field(name).filter(|v| !v.is_empty()).map(String::from);
        match i.kind.as_str() {
            "card" => {
                let digits: String = crate::card::number(i).chars().filter(char::is_ascii_digit).collect();
                let kind = crate::card::shown_type(&i.kind, &i.sections);
                let kind = crate::card::named(&kind).map_or_else(|| kind.chars().take(40).collect(), String::from);
                let kind = if long(&kind) { String::new() } else { kind };
                (!digits.is_empty()).then(|| format!("{kind} •••• {}", &digits[digits.len().saturating_sub(4)..]).trim_start().into())
            }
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
            // Nor a date, which says little without its label and shows in each system's own format.
            let skipped = |k: &str| SECRET_KINDS.contains(&k) || matches!(k, "date" | "month_year");
            i.sections.iter().flat_map(|s| &s.fields).find(|f| !skipped(&f.kind) && !f.value.is_empty() && !(i.kind == "card" && long(&f.value))).map(|f| {
                // A location's address, without the coordinates after it.
                let address = if f.kind == crate::place::KIND { crate::place::parse(&f.value).0 } else { "" };
                (if address.is_empty() { &f.value } else { address }).chars().take(80).collect()
            })
        })
        .unwrap_or_default()
    }

    /// What an editor's save makes of this item: its editable fields from
    /// `next` (URLs, tags and locations tidied, empty ones and sections without fields dropped, the
    /// exact-host setting), and everything else (attachments, passkeys, unknown
    /// fields, Recently Deleted) as it is here. Attachments and related items change only on their
    /// own, so an editor open meanwhile can't drop a file another device just attached.
    /// Pass the result to `edit` to keep this version in the history.
    pub fn edited(&self, next: Item) -> Item {
        let mut it = self.clone();
        let archived = next.was_archived();
        it.history.clear();
        it.kind = next.kind;
        it.icon = next.icon;
        it.title = next.title;
        it.username = next.username;
        it.password = next.password;
        it.urls = next.urls.into_iter().map(|u| u.trim().to_string()).filter(|u| !u.is_empty()).collect();
        it.exact_host = next.exact_host;
        it.totp = next.totp.trim().to_string();
        it.notes = next.notes;
        it.conceal_notes = next.conceal_notes;
        it.sections = next.sections.into_iter().filter(|s| !s.fields.is_empty()).collect();
        for f in it.sections.iter_mut().flat_map(|s| &mut s.fields).filter(|f| f.kind == crate::place::KIND) {
            f.value = crate::place::tidy(&f.value);
        }
        for f in it.sections.iter_mut().flat_map(|s| &mut s.fields).filter(|f| f.kind == crate::signin::KIND) {
            f.value = crate::signin::named(&f.value);
        }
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
        "Payment Card",
        &[
            ("", "Cardholder name", "text"),
            ("", "Type", "card_type"),
            ("", "Number", "card_number"),
            ("", "Verification number", "concealed"),
            ("", "Expiry date", "month_year"),
            ("", "Valid from", "month_year"),
            ("", "PIN", "concealed"),
            // The names an address's parts are filled by (`fields.js`'s `place`).
            ("Billing address", "Street address", "text"),
            ("Billing address", "Apartment", "text"),
            ("Billing address", "City", "text"),
            ("Billing address", "State", "text"),
            ("Billing address", "Postal code", "text"),
            ("Billing address", "Country", "text"),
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

/// The built-in kind (`KINDS`' id) that's called `name`, by its id, its name or the name it had before, in any case.
pub fn kind_called(name: &str) -> Option<&'static str> {
    let name = name.trim().to_lowercase();
    KINDS.iter().find(|(id, now, _)| *id == name || now.to_lowercase() == name).map(|k| k.0).or((name == "credit card").then_some("card"))
}

/// Settings' *New logins fill only on their subdomain*, as the app last said (on until it does).
static NEW_LOGINS_EXACT: AtomicBool = AtomicBool::new(true);

/// Whether new logins get `exact_host`: from a template, and those a save prompt makes.
pub fn new_logins_exact() -> bool {
    NEW_LOGINS_EXACT.load(Ordering::Relaxed)
}

/// Each app says its setting as it starts, and when it changes. For the whole process: a template belongs to no account.
pub fn set_new_logins_exact(on: bool) {
    NEW_LOGINS_EXACT.store(on, Ordering::Relaxed);
}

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
    // New logins fill only on the subdomain they're for, not the rest of its site (the editors' checkbox).
    Item { kind: kind.into(), sections, exact_host: kind == "login" && new_logins_exact(), ..Default::default() }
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
    fn changes_name_what_changed() {
        let field = |label: &str, kind: &str, value: &str| Field { label: label.into(), kind: kind.into(), value: value.into(), extra: Map::new() };
        let file = |n: u8, name: &str| FileRef { id: crate::api::Hex([n; 16]), name: name.into(), size: 1, key: B64(vec![]), hash: B64(vec![]) };
        let old = Item {
            title: "Bank".into(),
            username: "zed42".into(),
            password: "hunter2".into(),
            urls: vec!["https://a.com".into()],
            notes: "pin is 1234".into(),
            sections: vec![Section { title: String::new(), fields: vec![field("Recovery", "concealed", "r-secret")] }],
            tags: vec!["money".into()],
            files: vec![file(1, "scan.pdf")],
            ..Default::default()
        };
        let new = Item {
            title: "Big Bank".into(),
            username: "zed42".into(),
            password: "correct horse".into(),
            urls: vec!["https://a.com".into(), "https://b.com".into()],
            notes: "pin is 9999".into(),
            totp: "JBSWY3DPEHPK3PXP".into(),
            sections: vec![Section { title: String::new(), fields: vec![field("Secret Key", "concealed", "A3-XYZ")] }],
            tags: vec!["work".into()],
            favorite: true,
            archived: true,
            ..Default::default()
        };
        let lines = new.changes(&old);
        assert_eq!(
            lines,
            [
                "Renamed from “Bank”",
                "Password changed",
                "One-time code added",
                "Website added",
                "Secret Key added",
                "Recovery removed",
                "Notes edited",
                "Tag #work added",
                "Tag #money removed",
                "Added to Favorites",
                "Archived",
                "Attachment “scan.pdf” removed",
            ]
        );
        // Never a secret's value, from either side.
        for secret in ["hunter2", "correct horse", "1234", "9999", "JBSWY3DPEHPK3PXP", "r-secret", "A3-XYZ", "zed42"] {
            assert!(lines.iter().chain(&old.changes(&new)).all(|l| !l.contains(secret)), "{secret}");
        }
        assert_eq!(old.changes(&old), ["Edited"]);
        // A reorder changes nothing; a swap of one website is a change.
        let a = Item { urls: vec!["x".into(), "y".into()], ..Default::default() };
        assert_eq!(Item { urls: vec!["y".into(), "x".into()], ..Default::default() }.changes(&a), ["Edited"]);
        assert_eq!(Item { urls: vec!["x".into(), "z".into()], ..Default::default() }.changes(&a), ["Website changed"]);
        // A trashed item that was archived is still archived as people see it.
        let mut t = a.clone();
        t.trash(5);
        assert_eq!(t.changes(&a), ["Edited"]);
    }

    #[test]
    fn unlabelled_field_is_never_compared_with_one_labelled_field() {
        // Renaming "Field" away must not compare its value with the unlabelled one's, equal or not.
        let field = |label: &str, value: &str| Field { label: label.into(), kind: "text".into(), value: value.into(), extra: Default::default() };
        for (a, b) in [("same", "same"), ("one", "two")] {
            for order in [[("Field", a), ("", b)], [("", b), ("Field", a)]] {
                let old = Item { sections: vec![Section { title: String::new(), fields: order.iter().map(|(l, v)| field(l, v)).collect() }], ..Default::default() };
                let mut new = old.clone();
                new.sections[0].fields.iter_mut().filter(|f| f.label == "Field").for_each(|f| f.label = "z".into());
                assert_eq!(new.changes(&old), ["z added", "Field removed"], "{order:?}");
            }
        }
    }

    #[test]
    fn a_renamed_section_adds_and_removes_nothing() {
        let sec = |title: &str, fields: &[(&str, &str)]| Section { title: title.into(), fields: fields.iter().map(|(l, v)| Field { label: (*l).into(), kind: "text".into(), value: (*v).into(), ..Default::default() }).collect() };
        let item = |sections| Item { sections, ..Default::default() };
        let old = item(vec![sec("Bank", &[("PIN", "1"), ("PIN", "1"), ("Desk", "12")]), sec("Work", &[("PIN", "1")])]);
        assert_eq!(item(vec![sec("My bank", &[("PIN", "1"), ("PIN", "1"), ("Desk", "12")]), sec("Work", &[("PIN", "1")])]).changes(&old), ["Edited"]);
        // What else that save changed is still said, once for each field.
        assert_eq!(item(vec![sec("My bank", &[("PIN", "1"), ("Desk", "13")]), sec("Work", &[("PIN", "1")])]).changes(&old), ["Desk added", "PIN removed", "Desk removed"]);
        assert_eq!(item(vec![sec("Work", &[("PIN", "1")])]).changes(&old), ["PIN removed", "PIN removed", "Desk removed"]);
        assert_eq!(old.changes(&item(vec![sec("My bank", &[("PIN", "1")])])), ["PIN added", "Desk added", "PIN added"]);
    }

    #[test]
    fn history_lines_per_save() {
        let mut it = Item { title: "a".into(), password: "one".into(), created: 5, updated: 5, ..Default::default() };
        it.edit(Item { title: "a".into(), password: "two".into(), ..Default::default() }, 2_000);
        it.edit(Item { title: "b".into(), password: "two".into(), ..Default::default() }, 3_000);
        let lines = it.history_lines();
        assert_eq!(lines, [(3_000, vec!["Renamed from “a”".to_string()]), (2_000, vec!["Password changed".to_string()]), (5, vec!["Created".to_string()])]);
        assert_eq!(it.version(1).unwrap().password, "one");
        assert!(it.version(2).is_none());
        // At the cap with nothing dropped yet, the oldest is still where it began; past it, not.
        for n in 0..8 {
            it.edit(Item { title: format!("t{n}"), ..Default::default() }, 4_000 + n * 1_000);
        }
        assert_eq!((it.history.len(), it.history_lines().last().unwrap().1[0].as_str()), (HISTORY, "Created"));
        for n in 8..12 {
            it.edit(Item { title: format!("t{n}"), ..Default::default() }, 4_000 + n * 1_000);
        }
        let lines = it.history_lines();
        assert_eq!(lines.len(), HISTORY + 1);
        assert_eq!(lines.last().unwrap().1, ["Oldest version kept"]);
        // An unreadable version still has its row.
        it.history[0] = serde_json::json!({"title": 5, "updated": 40_000});
        let lines = it.history_lines();
        assert_eq!((lines[0].1[0].as_str(), lines[1].0, lines[1].1[0].as_str()), ("Edited", 40_000, "Edited"));
    }

    #[test]
    fn trash_and_restore() {
        let mut left = Item { archived: true, extra: [(MERGED_INTO.to_string(), serde_json::json!("id"))].into_iter().collect(), ..Default::default() };
        left.set_archived(false);
        assert!(!left.archived && left.extra.is_empty(), "unarchived, a merge's leftover is an item like any other");
        let mut left = Item { archived: true, extra: [(MERGED_INTO.to_string(), serde_json::json!("id"))].into_iter().collect(), ..Default::default() };
        left.trash(100);
        left.set_archived(false);
        assert!(left.extra.is_empty(), "and so in Recently Deleted, where unarchiving says where restoring puts it");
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
    fn related_passes_over_what_isnt_an_id() {
        let good = Hex([7; 16]);
        for (json, want) in [(format!(r#"["x", 5, null, "{good}", "{good}00"]"#), vec![good]), ("null".into(), vec![]), (r#"{"a":1}"#.into(), vec![]), ("7".into(), vec![])] {
            let it: Item = serde_json::from_str(&format!(r#"{{"kind":"login","title":"a","related":{json}}}"#)).unwrap();
            assert_eq!(it.related, want, "{json}");
        }
    }

    #[test]
    fn unknown_fields_survive() {
        let item: Item = serde_json::from_str(r#"{"title":"t","future":{"x":1},"sections":[{"fields":[{"label":"l","type":"text","value":"v","new":true}]}]}"#).unwrap();
        let out = serde_json::to_string(&item).unwrap();
        assert!(out.contains("future") && out.contains("\"new\":true"));
    }
}

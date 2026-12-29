//! Organizer agents (DESIGN "Agents"): what an organizer's tools show of an item, and the duplicates, merges and
//! moves they work with. What's shown is built from an allowlist (names, labels, kinds, sizes), never by hiding
//! parts of an item, so a value of a password, code, note, field or passkey can't slip through.

use std::collections::{BTreeMap, BTreeSet};

use plaintext_core::api::{Changes, Contents, Hex, Member, Role};
use plaintext_core::Vault;
use plaintext_core::findings::SiteBreaches;
use plaintext_core::item::{Field, FileRef, Item, MERGED_INTO, OldPassword, SECRET_KINDS, Section};
use plaintext_core::site;
use plaintext_core::tools::{self, Finding};
use serde_json::{Value, json};

use crate::{AsyncTransport, Error, Result, Session, item_hash};

/// `items` (`(vault, item)`) by vault, each with its place in the list; one listed again fails in `out`.
fn by_vault<R>(items: &[(Hex, Hex)], out: &mut [Option<Result<R>>]) -> BTreeMap<Hex, Vec<(usize, Hex)>> {
    let mut g: BTreeMap<Hex, Vec<(usize, Hex)>> = BTreeMap::new();
    for (at, (vid, id)) in items.iter().enumerate() {
        let ids = g.entry(*vid).or_default();
        if ids.iter().any(|(_, x)| x == id) {
            out[at] = Some(Err(Error::NotFound("that item".into())));
        } else {
            ids.push((at, *id));
        }
    }
    g
}

/// An item as an organizer sees it: no value of any kind, only whether it has a password, code, notes or passkeys,
/// and its history as `with_history` shows it. With `fp`, the vault where the agent may compare values
/// (`Policy::compare`), each of them also as its fingerprint (`fingerprints`).
pub fn blind(id: &Hex, vault: &str, it: &Item, fp: Option<&Vault>) -> Value {
    let mut out = with_history(json!({
        "id": id, "vault": vault, "title": it.title, "kind": it.kind, "username": it.username, "urls": it.urls, "tags": it.tags,
        "favorite": it.favorite, "archived": it.archived, "created": it.created, "updated": it.updated,
        "fields": it.sections.iter().flat_map(|s| s.fields.iter().map(move |f| json!({"section": s.title, "label": f.label, "kind": f.kind}))).collect::<Vec<_>>(),
        "has_password": !it.password.is_empty(), "has_one_time_code": !it.totp.is_empty(), "has_notes": !it.notes.is_empty(), "passkeys": it.passkeys.len(),
        "files": it.files.iter().map(|f| json!({"name": f.name, "size": f.size})).collect::<Vec<_>>(),
    }), it);
    if let Some(v) = fp {
        let fps = fingerprints(v, it);
        for (f, x) in out["fields"].as_array_mut().into_iter().flatten().zip(&fps.1) {
            f["fingerprint"] = json!(x);
        }
        out["fingerprints"] = fps.0;
    }
    out
}

/// The kind a field's value is fingerprinted as: a one-time code's as one (a merge keeps another item's different code
/// as an `otp` field), any other's as a field's, whatever its label (so "PIN (from Dup)" matches the PIN it came from).
fn field_kind(f: &Field) -> &'static str {
    if f.kind == "otp" { "totp" } else { "field" }
}

/// The fingerprints (`Vault::fingerprint`) of an item's password, one-time code and notes, and of each field's value
/// in order; none where it's empty.
pub fn fingerprints(v: &Vault, it: &Item) -> (Value, Vec<Option<String>>) {
    let fp = |kind: &str, s: &str| if s.is_empty() { None } else { v.fingerprint(kind, s.as_bytes()) };
    let top = json!({"password": fp("password", &it.password), "one_time_code": fp("totp", &it.totp), "notes": fp("notes", &it.notes)});
    (top, it.sections.iter().flat_map(|s| &s.fields).map(|f| fp(field_kind(f), &f.value)).collect())
}

/// `shown` with the item's history as any agent may see it (DESIGN "Agents"), values masked: how many earlier
/// passwords and the date of each, and every save, newest first (the first is the item as it is now), with when and
/// what it changed (`Item::history_lines`: titles, labels, tags and attachment names, as `blind` shows them, never a
/// value; a passkey without its site, as `blind` counts them). An item with no current password can still have one
/// here: it isn't empty.
pub fn with_history(mut shown: Value, it: &Item) -> Value {
    let saves = it.history_lines();
    let earlier = it.history.iter().filter_map(|h| h.get("passkeys")?.as_array()).flatten().filter_map(|p| p.get("rp_id")?.as_str());
    let sites: BTreeSet<&str> = it.passkeys.iter().map(|p| p.rp_id.as_str()).chain(earlier).collect();
    let masked = |line: String| {
        let site = |w: &str| sites.iter().any(|r| line == format!("Passkey for {r} {w}"));
        ["added", "removed"].into_iter().find(|w| site(w)).map_or(line.clone(), |w| format!("Passkey {w}"))
    };
    let saves: Vec<(u64, Vec<String>)> = saves.into_iter().map(|(at, lines)| (at, lines.into_iter().map(masked).collect())).collect();
    shown["has_history"] = json!(!it.history.is_empty() || !it.password_history.is_empty());
    shown["password_history"] = json!({"count": it.password_history.len(), "changed": it.password_history.iter().map(|p| p.changed).collect::<Vec<_>>()});
    shown["versions"] = saves.into_iter().map(|(saved, changes)| json!({"saved": saved, "changes": changes})).collect();
    shown
}

/// A search on what `blind` shows, and nothing else: matching on values would let the model learn them a character
/// at a time.
pub fn matches(it: &Item, query: &str) -> bool {
    let q = query.to_lowercase();
    let hit = |s: &str| s.to_lowercase().contains(&q);
    hit(&it.title) || hit(&it.username) || it.urls.iter().any(|u| hit(u)) || it.tags.iter().any(|t| hit(t)) || it.sections.iter().flat_map(|s| &s.fields).any(|f| hit(&f.label))
}

/// Likely duplicates among live items: the same password, the same username on the same site, the same title. Each
/// group is its items' ids with its reasons; the values (or a hash of them) never leave this function. An item given
/// with its vault is in one where the agent may compare values (`Policy::compare`): it's also matched by the same
/// one-time code, notes or value in a field, with items of that vault only, as fingerprints would be. The copies a
/// merge archived (`MERGED_INTO`) are left out while they stay archived, or they'd be the kept one's duplicates again.
pub fn duplicates<'a>(items: impl IntoIterator<Item = (Hex, &'a Item, Option<Hex>)>) -> Vec<(Vec<Hex>, Vec<&'static str>)> {
    let mut by: BTreeMap<(&'static str, String), BTreeSet<Hex>> = BTreeMap::new();
    for (id, it, compared) in items.into_iter().filter(|(_, it, _)| !it.is_trashed() && !(it.archived && it.extra.contains_key(MERGED_INTO))) {
        let mut add = |why, key: String| {
            by.entry((why, key)).or_default().insert(id);
        };
        if !it.password.is_empty() {
            add("same password", it.password.clone());
        }
        if let Some(v) = compared {
            let mut value = |why, kind: &str, x: &str| {
                if !x.is_empty() {
                    add(why, format!("{v}\n{kind}\n{x}"));
                }
            };
            value("same one-time code", "totp", &it.totp);
            value("same notes", "notes", &it.notes);
            for f in it.sections.iter().flat_map(|s| &s.fields) {
                let kind = field_kind(f);
                value(if kind == "totp" { "same one-time code" } else { "same value in a field" }, kind, &f.value);
            }
        }
        let user = it.username.trim().to_lowercase();
        if !user.is_empty() {
            for s in it.urls.iter().filter_map(|u| site::host(u)).map(|h| site::site(&h)).collect::<BTreeSet<_>>() {
                add("same username on the same site", format!("{user}\n{s}"));
            }
        }
        let title = it.title.trim().to_lowercase();
        if !title.is_empty() {
            add("same title", title);
        }
    }
    let mut groups: BTreeMap<Vec<Hex>, Vec<&'static str>> = BTreeMap::new();
    for ((why, _), ids) in by.into_iter().filter(|(_, ids)| ids.len() > 1) {
        let g = groups.entry(ids.into_iter().collect()).or_default();
        if !g.contains(&why) {
            g.push(why);
        }
    }
    groups.into_iter().collect()
}

/// `keep` with `others` merged in, saved as an edit of `keep` (its earlier version goes into its history), and what
/// was taken from where, in labels and ids only:
/// - secrets (and the username): keep's, or where keep's is empty, the newest non-empty one of the others; the others'
///   different passwords go into the password history, their different one-time codes and values of fields keep has
///   too into fields labelled "<label> (from <title>)", and their different usernames into the notes, so nothing is
///   lost once they're purged;
/// - urls, tags, fields (by label), passkeys and attachments: all of them;
/// - notes: the others' different notes, appended under a "Merged from <title>" line.
pub fn merged(keep: &Item, others: &[(Hex, &Item)], now_ms: u64) -> (Item, Vec<String>) {
    let mut next = keep.clone();
    next.history.clear();
    // Kept, it's no one's leftover (it may have been one).
    next.extra.remove(MERGED_INTO);
    let mut plan = vec![];
    let mut newest: Vec<&(Hex, &Item)> = others.iter().collect();
    newest.sort_by_key(|(_, o)| std::cmp::Reverse(o.updated));
    let fill = |plan: &mut Vec<String>, what: &str, mine: &mut String, get: fn(&Item) -> &String| {
        if mine.is_empty()
            && let Some((id, o)) = newest.iter().find(|(_, o)| !get(o).is_empty())
        {
            mine.clone_from(get(o));
            plan.push(format!("{what} from {id}"));
        }
    };
    fill(&mut plan, "username", &mut next.username, |i| &i.username);
    fill(&mut plan, "password", &mut next.password, |i| &i.password);
    fill(&mut plan, "one-time code", &mut next.totp, |i| &i.totp);
    let orig: Vec<(usize, usize)> = keep.sections.iter().enumerate().flat_map(|(a, s)| (0..s.fields.len()).map(move |b| (a, b))).collect();
    let add = |next: &mut Item, section: &str, f: Field| {
        let at = match next.sections.iter().position(|x| x.title == section) {
            Some(at) => at,
            None => {
                next.sections.push(Section { title: section.to_string(), fields: vec![] });
                next.sections.len() - 1
            }
        };
        next.sections[at].fields.push(f);
    };
    for (id, o) in &newest {
        // A site one of them fills only on its own subdomain never gets the password on others.
        next.exact_host |= o.exact_host && !o.urls.is_empty();
        for u in o.urls.iter().filter(|u| !next.urls.contains(u)).collect::<Vec<_>>() {
            next.urls.push(u.clone());
            plan.push(format!("url {u} from {id}"));
        }
        for t in &o.tags {
            if !next.tags.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                next.tags.push(t.clone());
            }
        }
        // Named by title, or by id when it has none.
        let from = if o.title.trim().is_empty() { id.to_string()[..8].to_string() } else { o.title.clone() };
        for s in &o.sections {
            for f in &s.fields {
                // Matched only with keep's own fields: labels may repeat (an import's "other username" twice).
                let same: Vec<(usize, usize)> = orig.iter().copied().filter(|&(a, b)| next.sections[a].fields[b].label.trim().eq_ignore_ascii_case(f.label.trim())).collect();
                // Said from labels alone, whatever the values: a plan that told equal values from different ones would
                // let the model compare secrets it can't see by renaming labels and asking for a dry run.
                plan.push(if same.is_empty() {
                    format!("field {} from {id}, unless the same one is there already", f.label)
                } else {
                    format!("field {} from {id}: fills an empty {0}, or kept as {0} (from {from}) if different", f.label)
                });
                // What its number says of its network, which comes along: next to `keep`'s own number it would be wrong.
                if next.kind == "card" && plaintext_core::card::told(o, f) {
                    continue;
                }
                let value = |(a, b): (usize, usize)| next.sections[a].fields[b].value.clone();
                if f.value.is_empty() || same.iter().any(|&p| value(p) == f.value) {
                    // The same value: concealed here if it was there.
                    let equal: Vec<(usize, usize)> = same.iter().copied().filter(|&p| !f.value.is_empty() && value(p) == f.value).collect();
                    for (a, b) in equal {
                        if SECRET_KINDS.contains(&f.kind.as_str()) && !SECRET_KINDS.contains(&next.sections[a].fields[b].kind.as_str()) {
                            next.sections[a].fields[b].kind.clone_from(&f.kind);
                        }
                    }
                    if same.is_empty() && !next.sections.iter().flat_map(|s| &s.fields).any(|x| x.label == f.label) {
                        add(&mut next, &s.title, f.clone());
                    }
                    continue;
                }
                if let Some(&(a, b)) = same.iter().find(|&&p| value(p).is_empty()) {
                    // The stricter kind of the two: a value concealed in either stays concealed.
                    next.sections[a].fields[b].value.clone_from(&f.value);
                    // A card's Type the number said goes on following it, `keep`'s here.
                    if let Some(v) = f.extra.get(plaintext_core::card::FROM_NUMBER) {
                        next.sections[a].fields[b].extra.insert(plaintext_core::card::FROM_NUMBER.into(), v.clone());
                    }
                    if SECRET_KINDS.contains(&f.kind.as_str()) && !SECRET_KINDS.contains(&next.sections[a].fields[b].kind.as_str()) {
                        next.sections[a].fields[b].kind.clone_from(&f.kind);
                    }
                    continue;
                }
                let mut g = f.clone();
                if !same.is_empty() {
                    g.label = format!("{} (from {from})", f.label);
                }
                if !next.sections.iter().flat_map(|s| &s.fields).any(|x| x.label == g.label && x.value == g.value) {
                    add(&mut next, &s.title, g);
                }
            }
        }
        // A different one-time code (keep's or the one filled in above) is kept as a field. A different username goes
        // with the notes instead: the model can set usernames, and a field it set could be compared with a secret one.
        if !o.totp.is_empty() {
            plan.push(format!("one-time code from {id}: kept as one-time code (from {from}) if different"));
        }
        if !o.totp.is_empty() && o.totp != next.totp {
            let label = format!("one-time code (from {from})");
            if !next.sections.iter().flat_map(|s| &s.fields).any(|x| x.label == label && x.value == o.totp) {
                add(&mut next, "", Field { label, kind: "otp".into(), value: o.totp.clone(), extra: Default::default() });
            }
        }
        // The same passkey in both: the copy that came with its PRF secret passes it on, and the higher sign count stays,
        // since a site refuses one it has seen.
        for p in &mut next.passkeys {
            for q in o.passkeys.iter().filter(|q| q.credential_id == p.credential_id).collect::<Vec<_>>() {
                p.counter = p.counter.max(q.counter);
                p.adopt_prf(q);
            }
        }
        let n = o.passkeys.iter().filter(|p| !next.passkeys.iter().any(|x| x.credential_id == p.credential_id)).cloned().collect::<Vec<_>>();
        if !n.is_empty() {
            plan.push(format!("{} passkeys from {id}", n.len()));
            next.passkeys.extend(n);
        }
        let n = o.files.iter().filter(|f| !next.files.iter().any(|x| x.id == f.id)).cloned().collect::<Vec<_>>();
        for f in &n {
            plan.push(format!("file {} from {id}", f.name));
        }
        next.files.extend(n);
        next.favorite |= o.favorite;
        // Data kept from an import (passkeys that couldn't be read, say): lists are joined.
        for (k, v) in o.extra.iter().filter(|(k, _)| *k != MERGED_INTO) {
            match (next.extra.get_mut(k), v) {
                (Some(serde_json::Value::Array(mine)), serde_json::Value::Array(theirs)) => mine.extend(theirs.iter().filter(|x| !mine.contains(x)).cloned().collect::<Vec<_>>()),
                (Some(_), _) => {}
                (None, _) => {
                    next.extra.insert(k.clone(), v.clone());
                }
            }
        }
    }
    // A title and a username go into the notes on one line each, whatever made them: with lines of its own an agent
    // could make notes equal to ones it can't see, which comparing values (fingerprints) would then tell it.
    let line = |s: &str| s.chars().map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }).collect::<String>();
    let mut seen = vec![keep.notes.trim().to_string()];
    for (id, o) in others {
        let from = if o.title.trim().is_empty() { id.to_string()[..8].to_string() } else { line(&o.title) };
        let mut block = String::new();
        if !o.username.is_empty() && o.username != next.username {
            block.push_str(&format!("username: {}\n", line(&o.username)));
            plan.push(format!("username of {id} into the notes"));
        }
        let n = o.notes.trim();
        // Said whether or not they're the same as ones already there: a plan that told them apart would let the model
        // compare notes it can't see with text it chose.
        if !n.is_empty() {
            plan.push(format!("notes of {id} appended, unless the same ones are there already"));
        }
        if !n.is_empty() && !seen.iter().any(|s| s == n) {
            block.push_str(n);
            next.conceal_notes |= o.conceal_notes;
            seen.push(n.to_string());
        }
        let block = format!("Merged from {from}\n{}", block.trim_end());
        // Not twice, when a merge whose answer got lost is made again.
        if block.trim_end().contains('\n') && !format!("{}\n\n", next.notes).contains(&format!("{block}\n\n")) {
            if !next.notes.is_empty() {
                next.notes.push_str("\n\n");
            }
            next.notes.push_str(&block);
        }
    }
    let mut it = keep.clone();
    it.edit(next, now_ms);
    // `created` is the oldest one's below, whatever its password was: the first of them to have this one says since when.
    let had = std::iter::once(keep).chain(others.iter().map(|(_, o)| *o)).filter(|i| !i.password.is_empty() && i.password == it.password).map(Item::password_set).filter(|t| *t > 0).min();
    it.password_since = (!it.password.is_empty()).then(|| had.unwrap_or(0));
    // After the edit, which keeps only keep's password history.
    for (_, o) in &newest {
        let olds = std::iter::once(OldPassword { password: o.password.clone(), changed: o.updated }).chain(o.password_history.iter().cloned());
        for p in olds {
            if !p.password.is_empty() && p.password != it.password && !it.password_history.iter().any(|x| x.password == p.password) {
                it.password_history.push(p);
            }
        }
    }
    // Whether or not any was different, for the same reason as the fields.
    plan.push("password history: the others' passwords and earlier passwords, where different".into());
    it.password_history.sort_by_key(|p| std::cmp::Reverse(p.changed));
    it.created = std::iter::once(keep.created).chain(others.iter().map(|(_, o)| o.created)).filter(|c| *c > 0).min().unwrap_or(keep.created);
    (it, plan)
}

/// Said of a merge of a login and a card, say.
pub const ONE_TYPE: &str = "Only items of the same type can be merged.";
/// Why one of the others stayed where it was.
pub const CHANGED: &str = "It changed on another device meanwhile.";
pub const ONE_VAULT: &str = "an agent merges only items of one vault";

/// An item to merge, or to merge into (`merge_across_async`): which of the sessions it's in, its vault and its id.
pub type At = (usize, Hex, Hex);

/// An item an earlier merge archived (`MERGED_INTO`) is in its item already: merging it, or into it, would append its
/// notes again.
fn unmerged<'a>(mut items: impl Iterator<Item = (Hex, &'a Item)>) -> Result<()> {
    match items.find(|(_, it)| it.archived && it.extra.contains_key(MERGED_INTO)) {
        Some((id, it)) => Err(Error::Refused(format!("{id} ({}) was merged already; unarchive it to merge it again", it.title))),
        None => Ok(()),
    }
}

/// Merge `others` into `keep` (`merged`), from any vaults and accounts (`sessions`), all of one kind; the others go to
/// Recently Deleted in their own vaults (DESIGN "Merging"). In one vault it's `merge_items_async`, one change that also
/// waits offline. Otherwise the merged item, with the others' attachments encrypted again for its vault, has to reach
/// the server first: until it does, an error leaves all the others where they were. Then gives for each of the others
/// whether it went to Recently Deleted, or why it stayed where it was: what it holds is in the merged item either way.
pub async fn merge_across_async<T: AsyncTransport>(sessions: &mut [&mut Session<T>], keep: At, others: &[At]) -> Result<Vec<Result<()>>> {
    let (ks, kv, kid) = keep;
    // A vault two of the accounts share is one vault.
    let others: Vec<At> = others.iter().map(|&(s, v, id)| (if v == kv { ks } else { s }, v, id)).collect();
    let all: Vec<At> = std::iter::once(keep).chain(others.iter().copied()).collect();
    if others.is_empty() || all.iter().map(|(_, v, id)| (v, id)).collect::<BTreeSet<_>>().len() != all.len() {
        return Err(Error::Refused("name the item to keep and at least one other, each once".into()));
    }
    let kind = &sessions[ks].live(&kv, &kid)?.kind;
    for (s, v, id) in &others {
        if sessions[*s].live(v, id)?.kind != *kind {
            return Err(Error::Refused(ONE_TYPE.into()));
        }
    }
    if others.iter().all(|(s, v, _)| (*s, *v) == (ks, kv)) {
        sessions[ks].may_write(&kv)?;
        let ids: Vec<Hex> = others.iter().map(|o| o.2).collect();
        let trash = sessions[ks].policy(&kv).changes == Changes::Delete;
        sessions[ks].merge_items_async(&kv, kid, &ids, trash).await?;
        return Ok(vec![Ok(()); others.len()]);
    }
    if sessions.iter().any(|s| s.keyring.owner.is_some()) {
        return Err(Error::Refused(ONE_VAULT.into()));
    }
    // The latest of each, from vaults it may still change: offline it ends here.
    for (s, v) in all.iter().map(|(s, v, _)| (*s, *v)).collect::<BTreeSet<_>>() {
        sessions[s].pull_async(&v).await?;
        sessions[s].may_write(&v)?;
    }
    let k = sessions[ks].live(&kv, &kid)?.clone();
    let mut taken: Vec<(Hex, Item)> = vec![];
    for (s, v, id) in &others {
        taken.push((*id, sessions[*s].live(v, id)?.clone()));
    }
    // Again, now that the pulls may have changed one.
    if taken.iter().any(|(_, it)| it.kind != k.kind) {
        return Err(Error::Refused(ONE_TYPE.into()));
    }
    unmerged(taken.iter().map(|(id, it)| (*id, it)).chain([(kid, &k)]))?;
    let hashes: Vec<String> = taken.iter().map(|(_, it)| item_hash(it)).collect();
    // Attachments one at a time, each once: one `keep` has already (in both, or from a merge whose answer got lost) or
    // another of them brought isn't uploaded again.
    let mut sent: Vec<([u8; 32], FileRef)> = vec![];
    for ((s, v, _), (_, it)) in others.iter().zip(&mut taken).filter(|((s, v, _), _)| (*s, *v) != (ks, kv)) {
        for f in std::mem::take(&mut it.files) {
            let data = zeroize::Zeroizing::new(sessions[*s].download_file_async(v, &f).await?);
            let hash = plaintext_core::crypto::sha256(&data);
            for mine in k.files.iter().filter(|m| m.name == f.name && m.size == f.size && !sent.iter().any(|(_, x)| x.id == m.id)).collect::<Vec<_>>() {
                // One that can't be fetched is only not compared.
                if let Ok(d) = sessions[ks].download_file_async(&kv, mine).await {
                    sent.push((plaintext_core::crypto::sha256(&zeroize::Zeroizing::new(d)), mine.clone()));
                }
            }
            let there = match sent.iter().find(|(h, x)| *h == hash && x.name == f.name) {
                Some((_, x)) => x.clone(),
                None => {
                    let x = sessions[ks].upload_file_async(&kv, &f.name, &data).await?;
                    sent.push((hash, x.clone()));
                    x
                }
            };
            // An item with the same attachment twice brings it once.
            if !it.files.iter().any(|x| x.id == there.id) {
                it.files.push(there);
            }
        }
    }
    let s = &mut *sessions[ks];
    let (mut item, _) = merged(&k, &taken.iter().map(|(id, it)| (*id, it)).collect::<Vec<_>>(), s.clocks_ms().1);
    // Nobody in the kept one's vault can see what the others were linked to in theirs.
    let here: Vec<Hex> = others.iter().filter(|(x, v, _)| (*x, *v) == (ks, kv)).map(|o| o.2).collect();
    item.related = s.joined_links(&kv, kid, &here);
    s.put_landed_async(&kv, kid, item).await?;
    let mut out: Vec<Option<Result<()>>> = vec![None; others.len()];
    for (s, v) in others.iter().map(|(s, v, _)| (*s, *v)).collect::<BTreeSet<_>>() {
        let at: Vec<usize> = (0..others.len()).filter(|&n| (others[n].0, others[n].1) == (s, v)).collect();
        let originals: Vec<(Hex, String)> = at.iter().map(|&n| (others[n].2, hashes[n].clone())).collect();
        for (n, r) in at.into_iter().zip(sessions[s].trash_merged_async(&v, &originals).await) {
            out[n] = Some(r);
        }
    }
    Ok(out.into_iter().map(|r| r.expect("each is in a vault")).collect())
}

/// Who can see an account's items, kept apart from its session so an app can ask without waiting for it (`merge_readers`).
#[derive(Clone, Default)]
pub struct Access {
    host: String,
    me: String,
    vaults: BTreeMap<Hex, Vec<Member>>,
    /// A child agent's copies (DESIGN "Agents"): each original's vault and id, the child, and whether the copy is there now.
    copies: Vec<((Hex, Hex), Member, bool)>,
}

impl Access {
    pub fn of<T: AsyncTransport>(s: &Session<T>) -> Access {
        let members = |v: &Vault| v.roster.iter().flat_map(|r| &r.members).cloned().collect::<Vec<_>>();
        let copies = s.child_vaults.values().flat_map(|v| {
            let children = members(v).into_iter().filter(|m| m.role != Role::Owner).collect::<Vec<_>>();
            Session::<T>::copies(v).into_iter().flat_map(move |(of, copy)| children.clone().into_iter().map(move |m| ((of.vault, of.item), m, v.get(&copy).is_some())))
        });
        Access { host: s.t.login_host(), me: s.username().to_string(), vaults: s.vaults.iter().map(|(id, v)| (*id, members(v))).collect(), copies: copies.collect() }
    }

    /// Who sees an item of this account with these tags, and how much of it: the people and agents of its vault, an agent
    /// only within its policy, and the child agents given it by any of the `accounts` on its server. `merged`: once it's
    /// merged, when a child gets its copy again.
    fn sees<'a>(&'a self, accounts: &[&'a Access], vault: Hex, id: Hex, tags: &[String], merged: bool) -> BTreeMap<&'a str, Contents> {
        let now = crate::now();
        let members = self.vaults.get(&vault).into_iter().flatten().filter(|m| m.policy.as_ref().is_none_or(|p| p.covers(tags)));
        let copies = accounts.iter().filter(|a| a.host == self.host).flat_map(|a| &a.copies).filter(|(of, _, there)| *of == (vault, id) && (merged || *there)).map(|(_, m, _)| m);
        members.chain(copies).filter(|m| m.expires.is_none_or(|e| e > now)).map(|m| (m.username.as_str(), m.policy.as_ref().map_or(Contents::See, |p| p.contents))).collect()
    }
}

/// For each of `items` (whose account it's in, its vault, its id and itself), who sees something new if the rest are
/// merged into it: the people and agents, by username, who will see it and don't see all of them as much now. Not the
/// accounts themselves. To say before merging.
pub fn merge_readers(accounts: &[&Access], items: &[(usize, Hex, Hex, &Item)]) -> Vec<Vec<String>> {
    let tags: Vec<String> = items.iter().flat_map(|i| &i.3.tags).collect::<BTreeSet<_>>().into_iter().cloned().collect();
    // Everyone who sees all of them now, with the least they see of one. People of two servers told apart.
    let mut all: Option<BTreeMap<(&str, &str), Contents>> = None;
    for (a, v, id, it) in items {
        let now = accounts[*a].sees(accounts, *v, *id, &it.tags, false);
        let host = accounts[*a].host.as_str();
        all = Some(match all {
            None => now.into_iter().map(|(u, l)| ((host, u), l)).collect(),
            Some(all) => all.into_iter().filter(|((h, _), _)| *h == host).filter_map(|(k, l)| Some((k, l.min(*now.get(k.1)?)))).collect(),
        });
    }
    let all = all.unwrap_or_default();
    let new = |(a, v, id, _): &(usize, Hex, Hex, &Item)| {
        let host = accounts[*a].host.as_str();
        let me = |u: &str| accounts.iter().any(|x| x.host == host && x.me == u);
        let will = accounts[*a].sees(accounts, *v, *id, &tags, true);
        will.into_iter().filter(|(u, l)| !me(u) && all.get(&(host, *u)).is_none_or(|had| had < l)).map(|(u, _)| u.to_string()).collect()
    };
    items.iter().map(new).collect()
}

/// See `merge_across_async`.
pub fn merge_across<T: AsyncTransport>(sessions: &mut [&mut Session<T>], keep: At, others: &[At]) -> Result<Vec<Result<()>>> {
    crate::block_on(merge_across_async(sessions, keep, others))
}

/// How many copies of an item `watchtower_async` names on its row, so a vault full of one item isn't an answer without end.
pub const MOST_COPIES: usize = 20;

/// What `retag` did: each vault it changed with how many items, and the vaults with the tag where it may not change items.
pub type Retagged = (Vec<(Hex, usize)>, Vec<Hex>);

/// The items of one vault that belong with `id` (`Item::related`), linked from either end, by title. `items` are the
/// vault's as the caller may see them. One in Recently Deleted is passed over until it's restored, and so are ids the
/// vault doesn't have and the copies a merge archived. The first 200: nobody links that many by hand, and a page lists
/// them all, so someone else who can write to the vault can't make one that hangs.
pub fn related<'a>(id: &Hex, items: impl Iterator<Item = (Hex, &'a Item)> + Clone) -> Vec<(Hex, &'a Item)> {
    let mine: BTreeSet<Hex> = items.clone().find(|(i, _)| i == id).map(|(_, it)| it.related.iter().copied().collect()).unwrap_or_default();
    let mut out: Vec<(Hex, &Item)> = items
        .filter(|(i, it)| i != id && !it.is_trashed() && !(it.archived && it.extra.contains_key(MERGED_INTO)))
        .filter(|(i, it)| mine.contains(i) || it.related.contains(id))
        .collect();
    out.sort_by_cached_key(|(i, it)| (it.title.to_lowercase(), *i));
    out.truncate(200);
    out
}

/// Items on their way to another vault (each its old vault and id, its new id and itself): they keep their links to
/// each other when they left the same vault, under the new ids, and lose the rest. Nobody in the new vault can see
/// those items, so nor do earlier versions name them.
pub fn carry_related(moving: &mut [(Hex, Hex, Hex, &mut Item)]) {
    let new: BTreeMap<(Hex, Hex), Hex> = moving.iter().map(|(v, id, nid, _)| ((*v, *id), *nid)).collect();
    for (v, _, _, it) in moving {
        it.related = it.related.iter().filter_map(|r| new.get(&(*v, *r)).copied()).collect();
        it.history.iter_mut().filter_map(Value::as_object_mut).for_each(|h| drop(h.remove("related")));
    }
}

/// Each tag of `items` with how many of them carry it (tags are told apart exactly, as the apps' sidebar does).
pub fn tag_counts<'a>(items: impl IntoIterator<Item = &'a Item>) -> BTreeMap<&'a str, usize> {
    let mut out = BTreeMap::new();
    for it in items {
        for t in it.tags.iter().map(String::as_str).collect::<BTreeSet<_>>() {
            *out.entry(t).or_default() += 1;
        }
    }
    out
}

/// `tags` with `from` renamed to `to`, or taken off (`to` None), each tag once: renaming onto a tag the item has
/// already merges the two. None when that changes nothing.
pub fn retagged(tags: &[String], from: &str, to: Option<&str>) -> Option<Vec<String>> {
    let mut out: Vec<String> = vec![];
    for t in tags {
        let t = if t == from { to } else { Some(t.as_str()) };
        if let Some(t) = t.filter(|t| !out.iter().any(|o| o == t)) {
            out.push(t.to_string());
        }
    }
    (tags.iter().any(|t| t == from) && out != tags).then_some(out)
}

impl<T: AsyncTransport> Session<T> {
    fn live(&self, vault: &Hex, id: &Hex) -> Result<&Item> {
        self.vaults.get(vault).and_then(|v| v.get(id)).filter(|i| !i.is_trashed()).ok_or(Error::NotFound(format!("item {id} in that vault")))
    }

    /// `merged` for live items of one vault, without saving it.
    pub fn merge_plan(&self, vault: &Hex, keep: Hex, others: &[Hex]) -> Result<(Item, Vec<String>)> {
        if others.is_empty() || others.contains(&keep) || others.iter().collect::<BTreeSet<_>>().len() != others.len() {
            return Err(Error::Refused("name the item to keep and at least one other, each once".into()));
        }
        let o = others.iter().map(|id| Ok((*id, self.live(vault, id)?))).collect::<Result<Vec<_>>>()?;
        let k = self.live(vault, &keep)?;
        if o.iter().any(|(_, i)| i.kind != k.kind) {
            return Err(Error::Refused(ONE_TYPE.into()));
        }
        unmerged(o.iter().copied().chain([(keep, k)]))?;
        let (mut it, mut plan) = merged(k, &o, self.clocks_ms().1);
        it.related = self.joined_links(vault, keep, others);
        plan.extend(o.iter().filter(|(id, _)| !self.related(vault, id).is_empty()).map(|(id, _)| format!("related items from {id}")));
        Ok((it, plan))
    }

    /// What `keep` is linked to once `others` of its vault are merged into it: everything linked to one of them, from
    /// either end. The items at the other end aren't edited: their link to a merged one counts again if it's restored.
    fn joined_links(&self, vault: &Hex, keep: Hex, others: &[Hex]) -> Vec<Hex> {
        let gone: BTreeSet<Hex> = others.iter().copied().chain([keep]).collect();
        let (mut links, v) = (BTreeSet::new(), &self.vaults[vault]);
        links.extend(gone.iter().filter_map(|id| v.get(id)).flat_map(|i| &i.related).copied());
        links.extend(v.items().filter(|(_, i)| i.related.iter().any(|r| gone.contains(r))).map(|(id, _)| *id));
        links.difference(&gone).copied().filter(|id| v.get(id).is_some()).collect()
    }

    /// Save an edit of an item only if it reaches the server now: one that doesn't is taken back, rather than wait here
    /// for a later sync.
    async fn put_landed_async(&mut self, vault: &Hex, id: Hex, item: Item) -> Result<()> {
        let before = self.vaults.get(vault).and_then(|v| Vault::restore(&self.account, *vault, &v.snapshot(&self.account)).ok());
        let Err(e) = self.put_item_async(vault, id, item.clone()).await else { return Ok(()) };
        let Some(v) = self.vaults.get_mut(vault) else { return Err(e) };
        if v.changed().any(|(i, _)| *i == id) {
            // False when the pull merged a newer copy into it: then it stays, and goes out with the next sync.
            let _ = before.is_some_and(|b| v.take_back(id, &b));
            return Err(e);
        }
        // Landed in an early part of a push that then failed (other changes split it), unless it was refused.
        if v.get(&id) == Some(&item) { Ok(()) } else { Err(e) }
    }

    /// The last step of a merge across vaults, once the merged item is on the server: one vault's originals (`(item,
    /// hash)`) to Recently Deleted in one pull and one push. One that changed since it was read stays, and one whose
    /// push doesn't land comes back out, each with why.
    async fn trash_merged_async(&mut self, vault: &Hex, items: &[(Hex, String)]) -> Vec<Result<()>> {
        if let Err(e) = self.pull_async(vault).await.and_then(|()| self.may_write(vault)) {
            return vec![Err(e); items.len()];
        }
        let now = self.clocks_ms().1;
        let v = self.vaults.get_mut(vault).expect("pulled");
        let before = Vault::restore(&self.account, *vault, &v.snapshot(&self.account)).ok();
        for (id, hash) in items {
            if let Some(it) = v.get(id).filter(|it| !it.is_trashed() && item_hash(it) == *hash) {
                let mut it = it.clone();
                it.trash(now);
                v.put(*id, it);
            }
        }
        let r = self.push_async(vault).await;
        let v = self.vaults.get_mut(vault).expect("pulled");
        let mut out = vec![];
        for (id, _) in items {
            if let (Err(_), Some(b)) = (&r, &before)
                && v.changed().any(|(i, _)| i == id)
            {
                v.take_back(*id, b);
            }
            out.push(match (v.get(id).is_none_or(Item::is_trashed), &r) {
                (true, _) => Ok(()),
                (false, Err(e)) => Err(e.clone()),
                (false, Ok(())) => Err(Error::Refused(CHANGED.into())),
            });
        }
        out
    }

    /// The live items that belong with item `id` of `vault` (`related`), among those this account may see.
    pub fn related(&self, vault: &Hex, id: &Hex) -> Vec<(Hex, &Item)> {
        let (p, v) = (self.policy(vault), self.vaults.get(vault));
        let items: Vec<(Hex, &Item)> = v.into_iter().flat_map(|v| v.items()).filter(|(_, i)| p.covers(&i.tags)).map(|(i, it)| (*i, it)).collect();
        related(id, items.into_iter())
    }

    /// `related` for the CLI's and MCP's output: each item's id and title, which any level of access shows.
    pub fn related_shown(&self, vault: &Hex, id: &Hex) -> Value {
        self.related(vault, id).into_iter().map(|(id, it)| json!({"id": id, "title": it.title})).collect()
    }

    /// Link items of one vault to item `id` of it (`on`), or take the links off, whichever end they're saved on, and
    /// push. Like a favorite it makes no version, and offline it waits here for the next sync.
    pub async fn set_related_async(&mut self, vault: &Hex, id: Hex, others: &[Hex], on: bool) -> Result<()> {
        // Only what this account may see, so an agent limited to some tags can't ask which other ids there are.
        let seen = |id: &Hex| self.linked(vault, id).filter(|i| !i.is_trashed()).ok_or(Error::NotFound(format!("item {id} in that vault")));
        let mut it = seen(&id)?.clone();
        let mut edits = vec![];
        for o in others {
            if *o == id {
                return Err(Error::Refused("an item can't be related to itself".into()));
            }
            // One to take off may be in Recently Deleted, or gone.
            let other = if on { Some(seen(o)?) } else { self.linked(vault, o) };
            if !on {
                it.related.retain(|r| r != o);
                if let Some(other) = other.filter(|x| x.related.contains(&id)) {
                    let mut other = other.clone();
                    other.related.retain(|r| *r != id);
                    edits.push((*o, other));
                }
            } else if !it.related.contains(o) && !other.is_some_and(|x| x.related.contains(&id)) {
                it.related.push(*o);
            }
        }
        if self.vaults[vault].get(&id) != Some(&it) {
            edits.push((id, it));
        }
        if edits.is_empty() {
            return Ok(());
        }
        self.change_async(vault, |v| edits.into_iter().for_each(|(id, it)| v.put(id, it))).await
    }

    /// See `set_related_async`.
    pub fn set_related(&mut self, vault: &Hex, id: Hex, others: &[Hex], on: bool) -> Result<()> {
        crate::block_on(self.set_related_async(vault, id, others, on))
    }

    /// The item a link names (`plaintext_core::link`), live or in Recently Deleted, if it's among those this account may see.
    pub fn linked(&self, vault: &Hex, id: &Hex) -> Option<&Item> {
        self.vaults.get(vault)?.get(id).filter(|it| self.policy(vault).covers(&it.tags))
    }

    /// For a merge's dry run where the agent may compare values (`Policy::compare`): for each other item, whether its
    /// password, one-time code and notes, each field keep has a field of the same label for, and each file keep has one
    /// of the same name for, is "identical" to keep's or "differs", where both have one. Compared by value (a file by
    /// its content, downloaded only when the sizes are equal), not by fingerprint, which could collide.
    pub fn merge_compare(&self, vault: &Hex, keep: Hex, others: &[Hex]) -> Result<Value> {
        let k = self.live(vault, &keep)?;
        let is = |same: bool| if same { "identical" } else { "differs" };
        let mut out = vec![];
        for id in others {
            let o = self.live(vault, id)?;
            let mut c = json!({"id": id});
            for (what, a, b) in [("password", &k.password, &o.password), ("one_time_code", &k.totp, &o.totp), ("notes", &k.notes, &o.notes)] {
                if !a.is_empty() && !b.is_empty() {
                    c[what] = json!(is(a == b));
                }
            }
            let mut fields = vec![];
            for f in o.sections.iter().flat_map(|s| &s.fields).filter(|f| !f.value.is_empty()) {
                let mine: Vec<&Field> = k.sections.iter().flat_map(|s| &s.fields).filter(|x| !x.value.is_empty() && x.label.trim().eq_ignore_ascii_case(f.label.trim())).collect();
                if !mine.is_empty() {
                    fields.push(json!({"label": f.label, "is": is(mine.iter().any(|x| x.value == f.value))}));
                }
            }
            let mut files = vec![];
            for f in &o.files {
                let mine: Vec<&FileRef> = k.files.iter().filter(|x| x.name == f.name).collect();
                if mine.is_empty() {
                    continue;
                }
                let mut same = mine.iter().any(|x| x.id == f.id);
                if !same && mine.iter().any(|x| x.size == f.size) {
                    let theirs = zeroize::Zeroizing::new(crate::block_on(self.download_file_async(vault, f))?);
                    for x in mine.iter().filter(|x| x.size == f.size) {
                        same |= *zeroize::Zeroizing::new(crate::block_on(self.download_file_async(vault, x))?) == *theirs;
                    }
                }
                files.push(json!({"name": f.name, "is": is(same)}));
            }
            (c["fields"], c["files"]) = (json!(fields), json!(files));
            out.push(c);
        }
        Ok(json!(out))
    }

    /// The fingerprint of each of `it`'s files (`Vault::fingerprint` of its content) in `vault`, where the agent may
    /// compare values: only for a file another live item's or this one's has the size of (only those can be the
    /// same), downloaded for it; none for the rest, and none for one that couldn't be fetched (a tampered one fails).
    pub fn file_fingerprints(&self, vault: &Hex, it: &Item) -> Result<Vec<Option<String>>> {
        let v = self.vaults.get(vault).ok_or(Error::NotFound("that vault".into()))?;
        // Only items it may see: a size match with one outside its tags would tell it about that one.
        let p = self.policy(vault);
        let all: Vec<&FileRef> = v.items().filter(|(_, i)| !i.is_trashed() && p.covers(&i.tags)).flat_map(|(_, i)| &i.files).collect();
        it.files
            .iter()
            .map(|f| {
                if !all.iter().any(|x| x.id != f.id && x.size == f.size) {
                    return Ok(None);
                }
                // A file that can't be fetched gets none, rather than costing the agent the whole item.
                match crate::block_on(self.download_file_async(vault, f)) {
                    Ok(b) => Ok(v.fingerprint("file", &zeroize::Zeroizing::new(b))),
                    Err(e @ Error::Core(plaintext_core::Error::Tampered)) => Err(e),
                    Err(_) => Ok(None),
                }
            })
            .collect()
    }

    /// Merge `others` into `keep` (`merged`), all live items of one vault, and move the others to Recently Deleted
    /// (`trash`), or else archive them, each a new version marked `MERGED_INTO`, for an agent that may edit but not
    /// delete. In one pull and one push. Returns what was taken from where.
    pub async fn merge_items_async(&mut self, vault: &Hex, keep: Hex, others: &[Hex], trash: bool) -> Result<Vec<String>> {
        let (item, plan) = self.merge_plan(vault, keep, others)?;
        let now = self.clocks_ms().1;
        let gone: Vec<(Hex, Item)> = others
            .iter()
            .map(|id| {
                let mut it = self.vaults[vault].get(id).expect("checked").clone();
                if trash {
                    it.trash(now);
                } else {
                    let mut next = Item { history: vec![], ..it.clone() };
                    next.set_archived(true);
                    next.extra.insert(MERGED_INTO.into(), json!(keep.to_string()));
                    it.edit(next, now);
                }
                (*id, it)
            })
            .collect();
        self.change_async(vault, |v| {
            v.put(keep, item);
            gone.into_iter().for_each(|(id, it)| v.put(id, it));
        })
        .await?;
        Ok(plan)
    }

    /// Tag `from` renamed to `to` (or taken off, `to` None) on every live item that has it, archived ones too, each a new
    /// version of its item, in one pull and one push per vault: in `vault`, or else in every vault where an item has
    /// it. Returns each vault it changed with how many items, and the vaults with the tag where it may not change items.
    pub async fn retag_async(&mut self, vault: Option<&Hex>, from: &str, to: Option<&str>) -> Result<Retagged> {
        let to = to.map(str::trim);
        if to.is_some_and(|t| t.is_empty() || t.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))) {
            return Err(Error::Refused("a tag is one line, and can’t be empty".into()));
        }
        if to == Some(from) {
            return Err(Error::Refused(format!("the tag is already called {from:?}")));
        }
        let vaults: Vec<Hex> = match vault {
            Some(v) => {
                self.need(v, Contents::Names, Changes::Edit)?;
                if !self.items(Some(v), false).any(|(_, _, i)| i.tags.iter().any(|t| t == from)) {
                    return Err(Error::Refused(format!("no item in {} is tagged {from:?}", self.vaults[v].meta.name)));
                }
                vec![*v]
            }
            None => self.items(None, false).filter(|(_, _, i)| i.tags.iter().any(|t| t == from)).map(|(v, _, _)| v).collect::<BTreeSet<_>>().into_iter().collect(),
        };
        let (mine, not): (Vec<Hex>, Vec<Hex>) = vaults.into_iter().partition(|v| self.policy(v).changes >= Changes::Edit);
        if vault.is_none() && mine.is_empty() {
            return Err(Error::Refused(match not.is_empty() {
                true => format!("no item is tagged {from:?}"),
                false => format!("{} may not change items in any vault with items tagged {from:?}", self.username()),
            }));
        }
        let now = self.clocks_ms().1;
        // Every vault's edits made and checked against its tags before any is pushed: a refusal in one (an agent
        // limited to the tag it renames, say) changes none.
        let mut all = vec![];
        for v in mine {
            let p = self.policy(&v);
            let mut edits: Vec<(Hex, Item)> = vec![];
            for (_, id, old) in self.items(Some(&v), false) {
                let Some(tags) = retagged(&old.tags, from, to) else { continue };
                if !p.covers(&tags) {
                    return Err(Error::Refused(format!("{} may only change items tagged {} in {}, and that would take {:?} out of them", self.username(), p.tags.join(", "), self.vaults[&v].meta.name, old.title)));
                }
                let mut next = old.clone();
                next.history.clear();
                next.tags = tags;
                let mut it = old.clone();
                it.edit(next, now);
                edits.push((id, it));
            }
            all.push((v, edits));
        }
        let mut changed = vec![];
        for (v, edits) in all {
            let n = edits.len();
            if n > 0 {
                self.change_async(&v, |x| edits.into_iter().for_each(|(id, it)| x.put(id, it))).await?;
            }
            changed.push((v, n));
        }
        Ok((changed, not))
    }

    /// Watchtower as an agent sees it (DESIGN "Agents"), at every level, names only too: each flagged live item (by
    /// title) with the checks it fails, by name, and the ids of the items it shares its password with. Never a value,
    /// a length, a score or a breach count: the rows are built here from an allowlist, as `blind` is. Reuse is told
    /// only among vaults where its contents level is the same, as `find_duplicates`' is, so a vault where it may see or
    /// use secrets never tells a names-only one's; `vault` narrows what's shown, not what's compared. Expiring,
    /// duplicate and passkey_available look at fields' values, notes and other items' passkeys, so they're told only
    /// where it may see those: elsewhere an agent could rename a field or an item to ask about them (`find_duplicates`
    /// has the duplicates it may know of).
    /// With `breaches` (a transport for `BREACH_API`), "breached" too, one range query per distinct password, never the
    /// account's own (`own_passwords`), and with `sites` (`breached_sites`) "breached_site".
    pub async fn watchtower_async<B: AsyncTransport>(&self, vault: Option<&Hex>, breaches: Option<&B>, sites: &SiteBreaches) -> Result<Vec<Value>> {
        let rows: Vec<(Hex, Hex, &Item)> = self.items(None, false).collect();
        let own = if breaches.is_some() { self.own_passwords() } else { BTreeSet::new() };
        let level: BTreeMap<Hex, Contents> = self.vaults.keys().map(|v| (*v, self.policy(v).contents)).collect();
        let now = tools::Now { ms: self.clocks_ms().1, breaches: sites };
        let mut out = vec![];
        for c in level.values().collect::<BTreeSet<_>>() {
            // Per level, like reuse: one shared with another level would skip a request when a password is the same
            // as one there, which the timing would tell.
            let mut breached: BTreeMap<&str, bool> = BTreeMap::new();
            let mine: Vec<&(Hex, Hex, &Item)> = rows.iter().filter(|(v, _, _)| level[v] == *c).collect();
            let found: BTreeMap<(Hex, Hex), tools::Flagged<()>> = tools::watch(mine.iter().map(|(v, id, it)| ((), *v, *id, *it)), now).into_iter().map(|f| ((f.vault, f.id), f)).collect();
            let mut sharing: BTreeMap<&str, Vec<Hex>> = BTreeMap::new();
            for (_, id, it) in mine.iter().filter(|(_, _, it)| !it.archived && !it.password.is_empty()) {
                sharing.entry(it.password.as_str()).or_default().push(*id);
            }
            for (v, id, it) in mine.into_iter().filter(|(v, _, _)| vault.is_none_or(|w| w == v)) {
                let f = found.get(&(*v, *id));
                let mut finds: Vec<Finding> = f.map(|f| f.findings.clone()).unwrap_or_default();
                finds.retain(|x| *c == Contents::See || !matches!(x, Finding::Expiring | Finding::Duplicate | Finding::PasskeyAvailable));
                let mut flags: Vec<&str> = finds.iter().map(Finding::name).collect();
                if let Some(b) = breaches.filter(|_| !it.archived && !it.password.is_empty() && !own.contains(&it.password)) {
                    let hit = match breached.get(it.password.as_str()) {
                        Some(h) => *h,
                        None => *breached.entry(it.password.as_str()).or_insert(crate::breach_count_async(b, &it.password).await? > 0),
                    };
                    if hit {
                        flags.insert(0, "breached");
                    }
                }
                if flags.is_empty() {
                    continue;
                }
                let reused_with: Vec<&Hex> = match finds.contains(&Finding::Reused) {
                    true => sharing.get(it.password.as_str()).into_iter().flatten().filter(|x| *x != id).collect(),
                    false => vec![],
                };
                let mut row = json!({"id": id, "vault": self.vaults[v].meta.name, "title": it.title, "flags": flags, "reused_with": reused_with});
                let day = |ms: u64| tools::date((ms / plaintext_core::findings::DAY_MS) as i64);
                if let Some(e) = f.and_then(|f| f.expires).filter(|_| finds.contains(&Finding::Expiring)) {
                    row["expires"] = json!(day(e));
                    if f.is_some_and(|f| f.expired(now.ms)) {
                        row["expired"] = json!(true);
                    }
                }
                if let Some(f) = f.filter(|_| finds.contains(&Finding::Duplicate)) {
                    row["duplicate_of"] = json!(f.copies().take(MOST_COPIES).collect::<Vec<_>>());
                }
                if let Some(b) = f.and_then(|f| f.breach.as_ref()).filter(|_| finds.contains(&Finding::BreachedSite)) {
                    row["site_breach"] = json!({"name": b.name, "date": day(b.date)});
                }
                out.push(row);
            }
        }
        out.sort_by_cached_key(|r| (r["title"].as_str().unwrap_or_default().to_lowercase(), r["id"].as_str().unwrap_or_default().to_string()));
        Ok(out)
    }

    /// See `retag_async`.
    pub fn retag(&mut self, vault: Option<&Hex>, from: &str, to: Option<&str>) -> Result<Retagged> {
        crate::block_on(self.retag_async(vault, from, to))
    }

    /// See `watchtower_async`.
    pub fn watchtower<B: AsyncTransport>(&self, vault: Option<&Hex>, breaches: Option<&B>, sites: &SiteBreaches) -> Result<Vec<Value>> {
        crate::block_on(self.watchtower_async(vault, breaches, sites))
    }

    /// Move a live item to another vault as the apps' Move does: a copy (its attachments uploaded again) goes in, then
    /// the original is deleted, unless it changed meanwhile. Needs writer access to both vaults. Returns the copy's id.
    pub async fn move_item_async(&mut self, from: &Hex, id: Hex, to: &Hex) -> Result<Hex> {
        if from == to {
            return Err(Error::Refused("it's in that vault already".into()));
        }
        // Checked first: a reader could copy it out but not delete the original, nor put a copy in.
        self.writable_async(from).await?;
        self.writable_async(to).await?;
        self.need(from, Contents::Names, Changes::Delete)?;
        self.need(to, Contents::Names, Changes::Add)?;
        // Only between vaults where it has the same contents: a move would show a names-only vault's secrets where it
        // may see or use them, or take a value it chose into one where `find_duplicates` and merges compare it.
        let (a, b) = (self.policy(from).contents, self.policy(to).contents);
        // And with the same say on comparing values: a move would fingerprint items of a vault that wasn't opted in.
        if a == b && self.policy(from).compare != self.policy(to).compare {
            let name = |v: &Hex| self.vaults.get(v).map(|v| v.meta.name.clone()).unwrap_or_default();
            let (yes, no) = if self.policy(from).compare { (from, to) } else { (to, from) };
            return Err(Error::Refused(format!("{} may compare values in {} and not in {}, so it may not move items between them", self.username(), name(yes), name(no))));
        }
        if a != b {
            let name = |v: &Hex| self.vaults.get(v).map(|v| v.meta.name.clone()).unwrap_or_default();
            return Err(Error::Refused(format!(
                "{} may only move items between vaults where its access to contents is the same: {} in {}, {} in {}",
                self.username(),
                a.word(),
                name(from),
                b.word(),
                name(to)
            )));
        }
        let mut item = self.live(from, &id)?.clone();
        let hash = item_hash(&item);
        for f in &mut item.files {
            let data = zeroize::Zeroizing::new(self.download_file_async(from, f).await?);
            *f = self.upload_file_async(to, &f.name, &data).await?;
        }
        let nid = plaintext_core::new_item_id();
        carry_related(&mut [(*from, id, nid, &mut item)]);
        self.put_new_async(to, nid, item).await?;
        let (r, gone) = self.delete_originals_async(from, &[(id, hash)]).await;
        if !gone.contains(&id) {
            let why = r.err().map_or("it changed meanwhile".to_string(), |e| e.to_string());
            return Err(Error::Refused(format!("copied to the other vault as {nid}, but the original stayed where it was ({why})")));
        }
        Ok(nid)
    }

    /// `move_item_async` to a vault of another account (`other`, a person's: an agent has one account), its
    /// attachments re-encrypted for it. The copy goes in first, so a failure on the way leaves the original where it
    /// was. Returns the copy's id.
    pub async fn move_to_account_async<U: AsyncTransport>(&mut self, from: &Hex, id: Hex, other: &mut Session<U>, to: &Hex) -> Result<Hex> {
        if self.keyring.owner.is_some() || other.keyring.owner.is_some() {
            return Err(Error::Refused("an agent has one account, so it moves items only between its own vaults".into()));
        }
        self.writable_async(from).await?;
        other.writable_async(to).await?;
        let mut item = self.vaults.get(from).and_then(|v| v.get(&id)).filter(|i| !i.is_trashed()).cloned().ok_or(Error::NotFound("that item".into()))?;
        let hash = item_hash(&item);
        for f in &mut item.files {
            let data = zeroize::Zeroizing::new(self.download_file_async(from, f).await?);
            *f = other.upload_file_async(to, &f.name, &data).await?;
        }
        let nid = plaintext_core::new_item_id();
        carry_related(&mut [(*from, id, nid, &mut item)]);
        other.put_new_async(to, nid, item).await?;
        let (r, gone) = self.delete_originals_async(from, &[(id, hash)]).await;
        if !gone.contains(&id) {
            let why = r.err().map_or("it changed meanwhile".to_string(), |e| e.to_string());
            return Err(Error::Refused(format!("copied to the other account as {nid}, but the original stayed where it was ({why})")));
        }
        Ok(nid)
    }

    /// Move to Recently Deleted (`trashed`), or back, many items (`(vault, item)`) of this account's vaults, as one
    /// change per vault: one pull and one push each (DESIGN "Moving and deleting many items"). Gives each one's result,
    /// in the order given; an item listed again fails, as one it doesn't have does. Every app's batch delete and its
    /// undo are this (ffi `trash_items`, the web app's `trashItems`).
    pub async fn trash_items_async(&mut self, items: &[(Hex, Hex)], trashed: bool) -> Vec<Result<()>> {
        let mut out: Vec<Option<Result<()>>> = vec![None; items.len()];
        for (vid, ids) in by_vault(items, &mut out) {
            let (found, missing): (Vec<_>, Vec<_>) = ids.into_iter().partition(|(_, id)| self.vaults.get(&vid).and_then(|v| v.get(id)).is_some());
            missing.iter().for_each(|(at, _)| out[*at] = Some(Err(Error::NotFound("that item".into()))));
            // Edits to a vault you can only view are refused: they'd never reach the server.
            let r = match self.may_write(&vid) {
                Ok(()) => self.set_trashed_many_async(&vid, &found.iter().map(|(_, id)| *id).collect::<Vec<_>>(), trashed).await,
                Err(e) => Err(e),
            };
            found.iter().for_each(|(at, _)| out[*at] = Some(r.clone()));
        }
        out.into_iter().map(|r| r.unwrap_or(Err(Error::NotFound("that item".into())))).collect()
    }

    /// A batch move's first step (`move_items` in ffi, the web app's `moveItems`): pulls each vault the items
    /// (`(vault, item)`) are in once, which also checks you can still write to it, so a writer removed meanwhile isn't
    /// left with a copy in each place. Gives each item with its `item_hash`, to copy, or why it can't move, in the order
    /// given; an item listed again fails (moved one at a time, it would be gone by then).
    pub async fn moving_async(&mut self, items: &[(Hex, Hex)]) -> Vec<Result<(Item, String)>> {
        let mut out: Vec<Option<Result<(Item, String)>>> = vec![None; items.len()];
        for (vid, ids) in by_vault(items, &mut out) {
            let ok = self.writable_async(&vid).await;
            for (at, id) in ids {
                out[at] = Some(match &ok {
                    Err(e) => Err(e.clone()),
                    Ok(()) => self.vaults.get(&vid).and_then(|v| v.get(&id)).map(|it| (it.clone(), item_hash(it))).ok_or(Error::NotFound("that item".into())),
                });
            }
        }
        out.into_iter().map(|r| r.unwrap_or(Err(Error::NotFound("that item".into())))).collect()
    }

    /// A batch move's last step, once the copies are on the server: delete one vault's originals (`(item, hash)`, as
    /// `moving_async` gave them) in one pull and one push (`delete_originals_async`). Each is Ok once it's gone, or
    /// when another device edited it since it was copied: then it stays, and so does its copy, moved as far as it goes.
    pub async fn remove_moved_async(&mut self, vault: &Hex, items: &[(Hex, String)]) -> Vec<Result<()>> {
        let (r, gone) = self.delete_originals_async(vault, items).await;
        let v = self.vaults.get(vault);
        let edited = |id: &Hex, hash: &str| v.and_then(|v| v.get(id)).is_some_and(|i| item_hash(i) != hash);
        items.iter().map(|(id, hash)| if gone.contains(id) || edited(id, hash) { Ok(()) } else { r.clone() }).collect()
    }

    /// See `trash_items_async`.
    pub fn trash_items(&mut self, items: &[(Hex, Hex)], trashed: bool) -> Vec<Result<()>> {
        crate::block_on(self.trash_items_async(items, trashed))
    }

    /// See `moving_async`.
    pub fn moving(&mut self, items: &[(Hex, Hex)]) -> Vec<Result<(Item, String)>> {
        crate::block_on(self.moving_async(items))
    }

    /// See `remove_moved_async`.
    pub fn remove_moved(&mut self, vault: &Hex, items: &[(Hex, String)]) -> Vec<Result<()>> {
        crate::block_on(self.remove_moved_async(vault, items))
    }

    /// See `move_to_account_async`.
    pub fn move_to_account<U: AsyncTransport>(&mut self, from: &Hex, id: Hex, other: &mut Session<U>, to: &Hex) -> Result<Hex> {
        crate::block_on(self.move_to_account_async(from, id, other, to))
    }

    /// See `merge_items_async`.
    pub fn merge_items(&mut self, vault: &Hex, keep: Hex, others: &[Hex], trash: bool) -> Result<Vec<String>> {
        crate::block_on(self.merge_items_async(vault, keep, others, trash))
    }

    /// See `move_item_async`.
    pub fn move_item(&mut self, from: &Hex, id: Hex, to: &Hex) -> Result<Hex> {
        crate::block_on(self.move_item_async(from, id, to))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plaintext_core::item::{FileRef, Passkey};

    const SENTINEL: &str = "zq-sentinel";

    /// An item with the sentinel in every value of every kind: password, code, notes, every field kind, passkeys,
    /// both histories and data kept from an import.
    fn loaded(kind: &str, n: usize) -> Item {
        let v = |what: &str| format!("{SENTINEL}-{what}-{n}");
        let kinds = ["text", "concealed", "url", "email", "phone", "date", "month_year", "otp", "address", "location", "menu", "card_number", "card_type", "ssh_key", "boolean", "password", "pin", "sign_in"];
        let b = plaintext_core::api::B64(v("bytes").into_bytes());
        Item {
            kind: kind.into(),
            title: format!("Title {n}"),
            username: format!("user{n}"),
            password: v("password"),
            totp: v("totp"),
            notes: v("notes"),
            sections: vec![Section { title: "More".into(), fields: kinds.iter().map(|k| Field { label: format!("{k} label"), kind: (*k).into(), value: v(k), extra: Default::default() }).collect() }],
            passkeys: vec![Passkey { rp_id: v("rp"), credential_id: b.clone(), user_handle: b.clone(), user_name: v("pkuser"), private_key: b.clone(), counter: 0, created: 0, extra: Default::default() }],
            files: vec![FileRef { id: plaintext_core::new_item_id(), name: "scan.pdf".into(), size: 4, key: b.clone(), hash: b }],
            password_history: vec![OldPassword { password: v("oldpw"), changed: 1 }],
            history: vec![json!({"password": v("hist")})],
            extra: [("bitwarden_passkeys".to_string(), json!([v("extra")]))].into_iter().collect(),
            created: 1,
            updated: 2,
            ..Default::default()
        }
    }

    #[test]
    fn blind_shows_no_value() {
        for (n, kind) in ["login", "password", "note", "card", "identity", "document", "bank", "database", "server", "ssh_key", "api_credential", "wifi", "passport", "license", "membership", "crypto_wallet"].iter().enumerate() {
            let it = loaded(kind, n);
            let id = plaintext_core::new_item_id();
            let out = blind(&id, "Work", &it, None).to_string();
            assert!(!out.contains(SENTINEL), "{out}");
            // The base64 of the passkey and file bytes too.
            assert!(!out.contains(&serde_json::to_string(&it.files[0].key).unwrap().trim_matches('"').to_string()));
            assert!(out.contains("concealed label") && out.contains(r#""has_password":true"#) && out.contains(r#""passkeys":1"#) && out.contains("scan.pdf"), "{out}");
            assert!(!matches(&it, SENTINEL) && matches(&it, "otp LABEL") && matches(&it, "title"));
            let shown = blind(&id, "Work", &it, None);
            assert!(shown["has_history"] == true && shown["password_history"] == json!({"count": 1, "changed": [1]}) && out.contains("Passkey added") && !out.contains("Passkey for"), "{out}");
        }
    }

    #[test]
    fn tags_rename_merge_and_count() {
        let v = |t: &[&str]| t.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // Onto a tag it has already: the two become one, where the first of them was.
        assert_eq!(retagged(&v(&["a", "Starter Kit", "b"]), "Starter Kit", Some("a")), Some(v(&["a", "b"])));
        assert_eq!(retagged(&v(&["x", "old"]), "old", Some("new")), Some(v(&["x", "new"])));
        assert_eq!(retagged(&v(&["x", "old"]), "old", None), Some(v(&["x"])));
        assert_eq!(retagged(&v(&["x", "Old"]), "old", None), None, "told apart exactly, as the sidebar does");
        assert_eq!(retagged(&v(&["x"]), "x", Some("x")), None, "nothing changes, so no new version");
        let a = Item { tags: v(&["dev", "dev", "ops"]), ..Default::default() };
        let b = Item { tags: v(&["dev"]), ..Default::default() };
        assert_eq!(tag_counts([&a, &b]).into_iter().collect::<Vec<_>>(), [("dev", 2), ("ops", 1)]);
    }

    #[test]
    fn duplicates_group_with_reasons() {
        let it = |title: &str, user: &str, pw: &str, url: &str| Item { title: title.into(), username: user.into(), password: pw.into(), urls: vec![url.into()], ..Default::default() };
        let ids: Vec<Hex> = (0..7).map(|_| plaintext_core::new_item_id()).collect();
        let items = [
            it("GitHub", "alice", "one", "https://github.com/login"),
            it("github ", "Alice", "two", "https://gist.github.com"),
            it("Bank", "bob", "one", "https://bank.example"),
            it("Mail", "carol", "three", "https://mail.example"),
            it("Gone", "carol", "three", "https://mail.example"),
            it("Mail", "carol", "three", "https://mail.example"),
        ];
        let mut items = items.to_vec();
        items[4].trash(5);
        items[5].archived = true;
        let mut leftover = items[0].clone();
        (leftover.archived, leftover.title) = (true, "Old".into());
        leftover.extra.insert(MERGED_INTO.into(), json!(ids[0].to_string()));
        items.push(leftover);
        let g = duplicates(ids.iter().copied().zip(&items).map(|(id, i)| (id, i, None)));
        let find = |a: usize, b: usize| g.iter().find(|(ids_, _)| ids_.len() == 2 && ids_.contains(&ids[a]) && ids_.contains(&ids[b])).map(|(_, w)| w.clone());
        assert_eq!(find(0, 1), Some(vec!["same title", "same username on the same site"]));
        assert_eq!(find(0, 2), Some(vec!["same password"]));
        assert!(g.iter().all(|(i, _)| !i.contains(&ids[4])), "trashed items are no one's duplicates: {g:?}");
        assert_eq!(find(3, 5), Some(vec!["same password", "same title", "same username on the same site"]), "an archived one is still a duplicate");
        assert!(g.iter().all(|(i, _)| !i.contains(&ids[6])), "but not a copy a merge archived: {g:?}");
        assert!(!format!("{g:?}").contains("one"));
    }

    /// Watchtower's breached sites go by when the password was set, which a merge (`created` is the oldest one's) and the
    /// edits after it leave as it was.
    #[test]
    fn a_merge_says_since_when_the_password_is() {
        let id = plaintext_core::new_item_id();
        let at = |password: &str, day: u64| Item { kind: "login".into(), title: "t".into(), password: password.into(), created: day, updated: day, ..Default::default() };
        let edit = |it: &mut Item, password: &str, now: u64| it.edit(Item { password: password.into(), title: format!("t{now}"), history: vec![], ..it.clone() }, now);
        let (mut m, _) = merged(&at("new", 500), &[(id, &at("old", 100))], 1000);
        assert_eq!((m.created, m.password_set()), (100, 500));
        for now in 1001..1015 {
            edit(&mut m, "new", now);
            assert_eq!(m.password_set(), 500, "after {now}");
        }
        let mut changed = m.clone();
        edit(&mut changed, "newest", 2000);
        assert_eq!((changed.password_set(), changed.password_since), (2000, None));
        // Put back, that password is as old as it was.
        let back = changed.version(0).unwrap();
        changed.edit(back, 3000);
        assert_eq!(changed.password_set(), 500);
        // Changed by an app that keeps the field without knowing it.
        let mut older = m.clone();
        edit(&mut older, "newest", 2000);
        older.password_since = Some(500);
        for now in 2001..2015 {
            assert_eq!(older.password_set(), 2000, "before {now}");
            edit(&mut older, "newest", now);
        }
        // The kept one had none, or the same: the date of the first that had it.
        assert_eq!(merged(&at("", 500), &[(id, &at("old", 100))], 1000).0.password_set(), 100);
        assert_eq!(merged(&at("same", 500), &[(id, &at("same", 100))], 1000).0.password_set(), 100);
        assert_eq!(merged(&at("", 500), &[(id, &at("", 100))], 1000).0.password_since, None);
        // An import without dates: nobody knows, and the other one's date isn't its.
        let csv = Item { created: 0, updated: 0, ..at("new", 0) };
        let (mut m, _) = merged(&csv, &[(id, &at("old", 100))], 1000);
        assert_eq!((m.created, m.password_set()), (100, 0));
        edit(&mut m, "new", 1001);
        assert_eq!(m.password_set(), 0);
    }

    #[test]
    fn merge_keeps_secrets_and_history() {
        let (a, b) = (plaintext_core::new_item_id(), plaintext_core::new_item_id());
        let keep = Item { title: "GitHub".into(), username: "alice".into(), password: "keep-pw".into(), urls: vec!["https://github.com".into()], notes: "same".into(), updated: 10, ..Default::default() };
        let older = Item { title: "GitHub old".into(), password: "old-pw".into(), totp: "OLDTOTP".into(), notes: "old notes".into(), updated: 5, created: 3, ..loaded("login", 1) };
        let newer = Item { title: "GitHub new".into(), totp: "NEWTOTP".into(), notes: "same".into(), tags: vec!["dev".into()], updated: 8, ..Default::default() };
        let (m, plan) = merged(&keep, &[(a, &older), (b, &newer)], 100);
        assert_eq!((m.password.as_str(), m.totp.as_str(), m.username.as_str()), ("keep-pw", "NEWTOTP", "alice"), "keep's, else the newest non-empty");
        assert!(m.urls.len() == 1 && m.tags == ["dev"] && m.passkeys.len() == 1 && m.files.len() == 1);
        assert_eq!(m.sections[0].fields.len(), 18);
        assert_eq!(m.notes, "same\n\nMerged from GitHub old\nusername: user1\nold notes");
        assert!(m.password_history.iter().any(|p| p.password == "old-pw") && m.password_history.iter().any(|p| p.password.contains("oldpw")));
        assert_eq!((m.history.len(), m.history[0]["title"].as_str(), m.created), (1, Some("GitHub"), 3), "keep's earlier version is in its history");
        assert!(!plan.join("\n").contains("NEWTOTP") && !plan.join("\n").contains(SENTINEL), "{plan:?}");
        assert!(m.sections[1].fields.iter().any(|f| f.label == "one-time code (from GitHub old)" && f.value == "OLDTOTP" && f.kind == "otp"));
        assert!(m.sections.iter().flat_map(|s| &s.fields).all(|f| !f.label.starts_with("username")), "a username never becomes a field");
        assert!(m.password_history.windows(2).all(|w| w[0].changed >= w[1].changed), "newest first");

        // Repeated labels all come along; a value keep has differently is kept beside it.
        let field = |label: &str, value: &str| Field { label: label.into(), kind: "text".into(), value: value.into(), extra: Default::default() };
        let keep = Item { sections: vec![Section { title: String::new(), fields: vec![field("PIN", "1111")] }], ..Default::default() };
        let other = Item { title: "Dup".into(), sections: vec![Section { title: String::new(), fields: vec![field("other username", "u1"), field("other username", "u2"), field("pin", "2222"), field("PIN", "1111")] }], ..Default::default() };
        let (m, plan) = merged(&keep, &[(a, &other)], 100);
        let got: Vec<(&str, &str)> = m.sections[0].fields.iter().map(|f| (f.label.as_str(), f.value.as_str())).collect();
        assert_eq!(got, [("PIN", "1111"), ("other username", "u1"), ("other username", "u2"), ("pin (from Dup)", "2222")], "{plan:?}");

        // Keep with a label twice, two untitled others with the same value: one "(from …)" each, none for a value keep
        // has in either field; an empty concealed slot stays concealed; import leftovers are joined.
        let (c, d) = (plaintext_core::new_item_id(), plaintext_core::new_item_id());
        let mut slot = field("Code", "");
        slot.kind = "concealed".into();
        let keep = Item { sections: vec![Section { title: String::new(), fields: vec![field("PIN", "1111"), field("PIN", "2222"), slot] }], extra: [("cxf_credentials".to_string(), json!(["k"]))].into_iter().collect(), ..Default::default() };
        let one = Item { sections: vec![Section { title: String::new(), fields: vec![field("PIN", "2222"), field("PIN", "3333"), field("Code", "9")] }], extra: [("cxf_credentials".to_string(), json!(["o"]))].into_iter().collect(), ..Default::default() };
        let two = Item { notes: "n".into(), sections: vec![Section { title: String::new(), fields: vec![field("PIN", "3333")] }], ..Default::default() };
        let (m, plan) = merged(&keep, &[(c, &one), (d, &two)], 100);
        let got: Vec<(&str, &str, &str)> = m.sections[0].fields.iter().map(|f| (f.label.as_str(), f.value.as_str(), f.kind.as_str())).collect();
        let short = |h: Hex| h.to_string()[..8].to_string();
        assert!(got.contains(&("Code", "9", "concealed")), "{got:?}");
        assert!(got.iter().any(|f| f.0 == format!("PIN (from {})", short(c)) && f.1 == "3333") && !got.iter().any(|f| f.1 == "2222" && f.0 != "PIN"), "{got:?}");
        assert_eq!(m.extra["cxf_credentials"], json!(["k", "o"]));
        let mut hidden = field("PIN", "1111");
        hidden.kind = "concealed".into();
        let (h, _) = merged(&keep, &[(c, &Item { sections: vec![Section { title: String::new(), fields: vec![hidden] }], ..Default::default() })], 100);
        assert_eq!(h.sections[0].fields[0].kind, "concealed", "a value concealed in either stays concealed");
        assert!(m.notes.starts_with(&format!("Merged from {}\nn", short(d))), "{}", m.notes);
        // The same line whether or not keep already had those notes.
        let (_, again) = merged(&Item { notes: "n".into(), ..keep.clone() }, &[(c, &one), (d, &two)], 100);
        // A title and a username reach the notes on one line each, whatever their own lines.
        let (m3, _) = merged(&Item { username: "keep".into(), ..Default::default() }, &[(c, &Item { title: "T\nx".into(), username: "u\nguess\u{2028}".into(), ..Default::default() })], 100);
        assert_eq!(m3.notes, "Merged from T x\nusername: u guess");
        assert_eq!(plan.iter().filter(|l| l.starts_with("notes")).collect::<Vec<_>>(), again.iter().filter(|l| l.starts_with("notes")).collect::<Vec<_>>());

        // The same passkey twice, `keep`'s imported without its PRF secret: it takes the other's.
        let whole = Passkey { extra: [("fido2_extensions".to_string(), json!({ "hmacCredentials": { "credWithUV": "QkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkI" } }))].into_iter().collect(), ..loaded("login", 1).passkeys.remove(0) };
        let holds = |p: Passkey| Item { passkeys: vec![p], ..Default::default() };
        let (m, _) = merged(&holds(Passkey { extra: Default::default(), ..whole.clone() }), &[(a, &holds(whole.clone()))], 100);
        assert_eq!(m.passkeys, [whole]);

        // What a card's number said its Type is doesn't end up on a card with another number, which says its own.
        let card = |title: &str, kind: &str, number: &str| {
            let mut it = plaintext_core::item::template("card");
            it.title = title.into();
            it.sections[0].fields[1].value = kind.into();
            it.sections[0].fields[2].value = number.into();
            it
        };
        let mut told = card("Dup", "", "4242424242424242");
        plaintext_core::card::fill_type("card", &mut told.sections);
        let types = |m: &Item| m.sections[0].fields.iter().filter(|f| f.label.starts_with("Type")).map(|f| f.value.clone()).collect::<Vec<_>>();
        let (m, _) = merged(&card("Mine", "", "5555555555554444"), &[(a, &told)], 100);
        assert_eq!((types(&m), m.subtitle()), (vec![String::new()], "Mastercard •••• 4444".into()));
        let (m, _) = merged(&card("Mine", "", ""), &[(a, &told)], 100);
        assert_eq!(m.subtitle(), "Visa •••• 4242");
        // Nor from one whose number a share left out.
        let mut part = told.clone();
        part.sections[0].fields[2].value.clear();
        let (m, _) = merged(&card("Mine", "", "5555555555554444"), &[(a, &part)], 100);
        assert_eq!(m.subtitle(), "Mastercard •••• 4444");
        // Somebody's own word does.
        let (m, _) = merged(&card("Mine", "", "5555555555554444"), &[(a, &card("Dup", "Company card", "4242424242424242"))], 100);
        assert_eq!(types(&m), ["Company card"]);

        // The whole plan is the same whether values are equal, different or empty: no comparison of secrets.
        let with = |v: &str| Item { title: "Dup".into(), password: format!("pw{v}"), totp: format!("T{v}"), sections: vec![Section { title: String::new(), fields: vec![field("PIN", v), field("New", v)] }], ..Default::default() };
        let keep = Item { password: "pw1".into(), totp: "T1".into(), sections: vec![Section { title: String::new(), fields: vec![field("PIN", "1")] }], ..Default::default() };
        let plans: Vec<Vec<String>> = ["1", "2", ""].iter().map(|v| merged(&keep, &[(a, &with(v))], 100).1).collect();
        assert!(plans.windows(2).all(|w| w[0] == w[1]), "{plans:?}");
    }
}

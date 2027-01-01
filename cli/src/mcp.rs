//! `plaintext mcp`: a Model Context Protocol server on stdio.
//!
//! Safe by default: the model can search, read non-secret fields, and run commands
//! with secrets injected as environment variables (scrubbed from the output), but
//! it never sees a secret unless `PLAINTEXT_MCP_REVEAL=1` is set. What it can reach
//! at all is decided by the agent account's vault access, enforced by keys.

use std::io::{BufRead, Write};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use plaintext_client::plaintext_core::Content;
use plaintext_client::plaintext_core::findings::SiteBreaches;
use plaintext_client::plaintext_core::item::{Item, Passkey, template};
use plaintext_client::plaintext_core::passkey::assertion;
use plaintext_client::plaintext_core::tools::{self, Recipe};
use plaintext_client::plaintext_core::new_item_id as new_id;
use plaintext_client::plaintext_core::api::{Changes, Contents, Hex, Policy};
use plaintext_client::{now, now_ms, organize, ssh};
use serde_json::{Value, json};

use crate::mask;
use crate::state::{self, Res, S};

fn reveal() -> bool {
    std::env::var("PLAINTEXT_MCP_REVEAL").is_ok_and(|v| v == "1")
}

/// The tools an agent's policies allow in some vault (DESIGN "Agents"); each call checks its own vault again.
/// `children`: whether this account may make child agents (`makes_children`).
fn tools_list(pols: &[Policy], children: bool, vaults: bool) -> Value {
    let o = |props: Value, required: &[&str]| json!({"type": "object", "properties": props, "required": required});
    let id = json!({"type": "string", "description": "An item's id, as list_items, search_items and find_duplicates give it"});
    let cursor = json!({"type": "string", "description": "next_cursor of the answer before, for the next page"});
    let some = |f: &dyn Fn(&Policy) -> bool| pols.iter().any(f);
    let mut tools = vec![
        json!({"name": "list_vaults", "description": "Vaults this account can use, with what it may do in each.", "inputSchema": {"type": "object", "properties": {}}}),
        json!({"name": "list_items", "description": "A vault's items, 100 at a time: id, title, kind, username, URLs, tags, field labels and kinds, attachment names and sizes, whether it has a password, one-time code, notes or passkeys, and its history with every value left out: has_history, password_history (how many earlier passwords, and the date of each) and versions (each save, newest first, the first being the item as it is now: when, and what it changed, by name or label). Never a secret or a field's value. An item with no password, fields or notes isn't empty when password_history.count is above 0 or versions say Password removed or LABEL removed: it had a password or values once. Pages are positions in the list, so after a change, list again from the start.",
            "inputSchema": o(json!({"vault": {"type": "string"}, "cursor": cursor}), &["vault"])}),
        json!({"name": "search_items", "description": "Items whose title, username, URL, tag or field label contains the query, shown as list_items shows them.",
            "inputSchema": o(json!({"query": {"type": "string"}, "vault": {"type": "string"}, "cursor": cursor}), &[])}),
        json!({"name": "get_item", "description": "One item, by id (or by title, with vault). Its history as list_items shows it, values left out at every level. Where you may use secrets, non-secret field values too, and pt:// references for the secrets, to use with run_with_secrets.",
            "inputSchema": o(json!({"id": id, "item": {"type": "string", "description": "A title, when you have no id"}, "vault": {"type": "string"}}), &[])}),
        json!({"name": "find_duplicates", "description": "Groups of items that look like duplicates, with why: the same password, the same username on the same site, or the same title. Worked out without showing you any value.",
            "inputSchema": o(json!({"vault": {"type": "string"}, "cursor": cursor}), &[])}),
        json!({"name": "list_tags", "description": "Each tag with how many items in each vault have it (archived ones too, not Recently Deleted). Tags are told apart exactly: \"Work\" and \"work\" are two.",
            "inputSchema": o(json!({"vault": {"type": "string"}}), &[])}),
        json!({"name": "watchtower", "description": "Items Watchtower flags, 100 at a time, by id and title, with only the names of the checks each fails: weak (an easily guessed password), reused (its password is another item's too; reused_with lists their ids), unsecured (an http:// address), no_two_factor (a login with a website and no one-time code saved; the site may not offer one) and, with breaches=true, breached (its password is in Have I Been Pwned; only a 5-character hash prefix leaves this computer, one request per distinct password, so it's slower, and each page asks again: narrow it to a vault) and breached_site (its site had a data breach, site_breach, after the password was set). In vaults whose contents you see, also expiring (a date that's past or close, expires), duplicate (it looks like a copy of the items in duplicate_of, 20 at most; elsewhere find_duplicates has what you may know) and passkey_available (the site takes passkeys and none is saved). Never a value, length or score. Reuse is told only among vaults where your access to contents is the same. Findings the owner dismissed and archived items are left out.",
            "inputSchema": o(json!({"vault": {"type": "string"}, "breaches": {"type": "boolean"}, "cursor": cursor}), &[])}),
    ];
    if some(&|p| p.compare) {
        // Where it may compare values (DESIGN "Agents"): what the fingerprints are, said where they show.
        const FP: &str = " Where you may compare values, each value also as a fingerprint: 10 hex digits that are the same for the same value of one kind (password, one-time code, notes, a field's value, a file's content) within one vault, and say nothing about the value. They change when the vault gets a new key, so compare ones from one session; two values with the same fingerprint are almost surely the same (merge_items' dry_run settles it).";
        for (t, extra) in tools.iter_mut().zip(["", FP, "", " Where you may compare values, fingerprints as list_items shows them, and each file's too if another file in the vault has its size (only those can be the same).", " Where you may compare values, also the same one-time code, notes or value in a field, within one vault."]) {
            let d = format!("{}{extra}", t["description"].as_str().unwrap_or_default());
            t["description"] = json!(d);
        }
    }
    if some(&|p| p.contents >= Contents::Use) {
        tools.push(json!({"name": "run_with_secrets", "description": "Run a command (argv, no shell) with environment variables set from pt://Vault/Item/field references. Secret values are scrubbed from the output, so you can use credentials without ever seeing them.",
            "inputSchema": {"type": "object", "properties": {
                "command": {"type": "array", "items": {"type": "string"}},
                "env": {"type": "object", "additionalProperties": {"type": "string"}, "description": "VAR → pt://Vault/Item/field"},
                "cwd": {"type": "string"}}, "required": ["command", "env"]}}));
        tools.push(json!({"name": "sign_in_with_passkey", "description": "Sign in to a website with an item's passkey, in your own browser (a Chromium with its DevTools port open). Open the site's sign-in page, call this, then within two minutes press the page's passkey button, or reload the page if it has none: Plaintext answers that one request, on the passkey's site only. You never see the key. The page shows whether it worked; call this again for another try.",
            "inputSchema": o(json!({"id": id, "user": {"type": "string", "description": "The passkey's user name, when the item has several for one site"}}), &["id"])}));
    }
    if reveal() && some(&|p| p.contents == Contents::See) {
        tools.push(json!({"name": "read_secret", "description": "The value of one pt://Vault/Item/field reference (one-time codes too: field totp).",
            "inputSchema": {"type": "object", "properties": {"reference": {"type": "string"}}, "required": ["reference"]}}));
    }
    tools.push(json!({"name": "generate_password", "description": "A strong random password (or memorable words).",
        "inputSchema": {"type": "object", "properties": {"length": {"type": "integer"}, "words": {"type": "integer"}}}}));
    if some(&|p| p.changes >= Changes::Add) {
        tools.push(json!({"name": "create_item", "description": "Save a new login (for example, an account you just created). Set generate=true to have a strong password made and stored without you seeing it; it's returned as a pt:// reference.",
            "inputSchema": {"type": "object", "properties": {
                "title": {"type": "string"}, "username": {"type": "string"}, "password": {"type": "string"}, "generate": {"type": "boolean"},
                "url": {"type": "string"}, "notes": {"type": "string"}, "vault": {"type": "string"}}, "required": ["title"]}}));
        tools.push(json!({"name": "create_ssh_key", "description": "Make a new SSH key and save it in a vault. You get its public key, to add to a server or a Git host, its fingerprint and a pt:// reference to the private key, never the key itself: hand it to a command with run_with_secrets, or use it through `plaintext ssh-agent`.",
            "inputSchema": o(json!({
                "title": {"type": "string"}, "vault": {"type": "string"},
                "type": {"type": "string", "enum": ["ed25519", "rsa-3072", "rsa-4096"], "description": "ed25519 by default; RSA only for a server that doesn't take it"}
            }), &["title"])}));
        tools.push(json!({"name": "create_wallet", "description": "Make a new crypto wallet and save it in a vault. You get its addresses and a pt:// reference, never the recovery phrase or a key: hand those to a command with run_with_secrets (fields \"Recovery phrase\" and \"Private key\"). evm is one key for Ethereum and every EVM chain.",
            "inputSchema": o(json!({
                "chain": {"type": "string", "enum": crate::wallet::CHAINS.iter().map(|c| c.id).collect::<Vec<_>>()},
                "vault": {"type": "string"}, "title": {"type": "string"}, "purpose": {"type": "string", "description": "What it's for, kept with it"},
                "count": {"type": "integer", "description": "Addresses (accounts of the same phrase) to keep; 1 by default"},
                "prefix": {"type": "string", "description": "Cosmos only: the address prefix of another chain on coin type 118", "enum": crate::wallet::COSMOS_PREFIXES}
            }), &["chain"])}));
    }
    if some(&|p| p.changes >= Changes::Edit) {
        tools.extend([
            json!({"name": "rename_tag", "description": "Rename a tag on every item that has it, archived ones too; renaming onto a tag that exists merges the two (an item with both keeps one). In vault, or else in every vault where you may change items (the answer names those you may not). Each item's earlier version stays in its history. Tags are matched exactly, as list_tags shows them.",
                "inputSchema": o(json!({"from": {"type": "string"}, "to": {"type": "string"}, "vault": {"type": "string"}}), &["from", "to"])}),
            json!({"name": "remove_tag", "description": "Take a tag off every item that has it, archived ones too, in vault, or else in every vault where you may change items. The items stay; each one's earlier version stays in its history.",
                "inputSchema": o(json!({"tag": {"type": "string"}, "vault": {"type": "string"}}), &["tag"])}),
        ]);
        tools.push(json!({"name": "update_item", "description": "Change an item's title, username, URLs, tags, favorite or archived, or rename its fields (rename_fields: {\"old label\": \"new label\"}; not to a label another field has or will have, so no swaps in one call). Never a secret or a field's value. The earlier version stays in the item's history. Scripts may name items and fields in pt://Vault/Title/label references, which a new title or label breaks.",
            "inputSchema": o(json!({"id": id, "title": {"type": "string"}, "username": {"type": "string"}, "urls": {"type": "array", "items": {"type": "string"}}, "tags": {"type": "array", "items": {"type": "string"}},
                "favorite": {"type": "boolean"}, "archived": {"type": "boolean"}, "rename_fields": {"type": "object", "additionalProperties": {"type": "string"}}}), &["id"])}));
        tools.push(json!({"name": "merge_items", "description": "Make one item of duplicates in one vault (they must all be in it, and of one kind). It keeps keep's password, one-time code and username, or where keep's is empty the newest of the others'; the URLs, tags, fields (by label), passkeys and attachments of all; and the others' different notes, appended. The others' different passwords go into its password history, their different one-time codes and field values into fields labelled \"<label> (from <title>)\", their different usernames into the notes. The others go to Recently Deleted where you may delete items, or else to the archive, where they keep their titles (so a pt:// reference by that title then matches more than one). dry_run shows the plan without saving (to_recently_deleted or to_archive), without the fields or history, which depend on which values are equal.",
            "inputSchema": o(json!({"keep": id, "others": {"type": "array", "items": {"type": "string"}}, "dry_run": {"type": "boolean"}}), &["keep", "others"])}));
    }
    if some(&|p| p.changes == Changes::Delete) {
        tools.extend([
            json!({"name": "move_item", "description": "Move an item to another vault (you need to be allowed to delete in this one and add in that one). It gets a new id there, which this returns.",
                "inputSchema": o(json!({"id": id, "to_vault": {"type": "string"}}), &["id", "to_vault"])}),
            json!({"name": "delete_item", "description": "Move an item to Recently Deleted, where its owner can restore it for 30 days.", "inputSchema": o(json!({"id": id}), &["id"])}),
        ]);
    }
    if children {
    tools.push(json!({"name": "create_child_key", "description": "Make a child agent key for an automation that needs only some of your items: it can read only those (copies, kept current), at no higher a level than yours, until your own access ends at the latest. The key is saved where save_to says and never shown to you: don't try to read or print it; point the automation at where it is.",
        "inputSchema": o(json!({
            "name": {"type": "string", "description": "A short name; the agent is called YOURNAME.NAME"},
            "items": {"type": "array", "items": {"type": "string"}, "description": "Items as pt://Vault/Item, or ids"},
            "level": {"type": "string", "enum": ["names", "use", "see"], "description": "names: titles and such only; use: secrets go into commands, never shown; see: everything. At most, and by default, what you may"},
            "expires": {"type": "string", "description": "Such as 30d or 12h; at most, and by default, when your own access ends"},
            "save_to": {"type": "string", "description": "keychain:SERVICE/ACCOUNT (the OS keychain) or file:PATH (a new file only you can read)"}
        }), &["name", "items", "save_to"])}));
    }
    if vaults {
        tools.push(json!({"name": "create_vault", "description": "Make a vault to move items into. It's your owner's too: they see it and can manage it. level is your own access there (names, use or see, then none, add, edit or delete, joined by +, such as names+delete; by default all, or names+delete as an organizer). You can only move items between vaults where your access to contents is the same, and you can never raise your access there later, only lower it or leave.",
            "inputSchema": o(json!({"name": {"type": "string"}, "level": {"type": "string"}}), &["name"])}));
    }
    tools.push(json!({"name": "request_access", "description": "Ask a human (usually your owner) for access to something you can't reach. They see it in their Plaintext inbox.",
        "inputSchema": {"type": "object", "properties": {"to": {"type": "string"}, "text": {"type": "string"}}, "required": ["to", "text"]}}));
    json!({ "tools": tools })
}

fn arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str)
}

use plaintext_client::plaintext_core::item::SECRET_KINDS;

fn hide(item: &Item, vault: &str) -> Value {
    let reference = |f: &str| format!("pt://{vault}/{}/{f}", item.title);
    let mut fields = vec![];
    // A card's network isn't a secret, though its number is.
    for s in &plaintext_client::plaintext_core::card::shown_sections(&item.kind, &item.sections) {
        for f in &s.fields {
            let v = if SECRET_KINDS.contains(&f.kind.as_str()) { json!({"secret": reference(&f.label)}) } else { json!(f.value) };
            fields.push(json!({"label": f.label, "value": v}));
        }
    }
    if let Some(k) = ssh::shown(item) {
        fields.extend(k.public.map(|v| json!({"label": "Public key", "value": v})));
        fields.extend(k.fingerprint.map(|v| json!({"label": "Fingerprint", "value": v})));
    }
    // Notes hold recovery codes, keys and the like as often as not, and are the
    // whole secret of a secure note: a reference too.
    json!({
        "title": item.title, "kind": item.kind, "vault": vault, "username": item.username, "urls": item.urls,
        "password": (!item.password.is_empty()).then(|| reference("password")),
        "one_time_code": (!item.totp.is_empty()).then(|| reference("totp")),
        "fields": fields, "tags": item.tags,
        "passkeys": item.passkeys.len(),
        "notes": (!item.notes.is_empty()).then(|| reference("notes")),
        "files": item.files.iter().map(|f| &f.name).collect::<Vec<_>>(),
    })
}

/// Save a new item.
fn add(s: &mut S, vid: &Hex, item: Item) -> Res<Hex> {
    let iid = new_id();
    if let Err(e) = s.put_item(vid, iid, item) {
        // Take a refused item back out, or a retry would queue it twice (as the app does).
        if let Some(v) = s.vaults.get_mut(vid)
            && v.get(&iid).is_some()
        {
            v.delete(iid);
        }
        return Err(e.into());
    }
    state::save(s)?;
    Ok(iid)
}

fn call(s: &mut S, name: &str, a: &Value) -> Res<String> {
    let vault = arg(a, "vault").map(|v| s.vault(v)).transpose()?;
    Ok(match name {
        "list_vaults" => {
            let me = s.username().to_string();
            let v: Vec<Value> = s
                .vaults
                .values()
                .map(|v| json!({"name": v.meta.name, "role": v.role(&me, now()), "access": s.policy(&v.id).summary(), "items": s.items(Some(&v.id), false).count()}))
                .collect();
            let mut out = serde_json::to_string_pretty(&v)?;
            for p in &s.problems {
                out.push_str(&format!("\nwarning: {}", crate::clean(p)));
            }
            out
        }
        "get_item" => {
            let (vid, id, it) = match arg(a, "id") {
                Some(_) => by_id(s, a, "id")?,
                // By its whole title only: a search would match notes and fields it may not see.
                None => {
                    let t = arg(a, "item").ok_or("id is required")?;
                    let hits: Vec<(Hex, Hex, &Item)> = s.items(vault.as_ref(), false).filter(|(_, _, i)| i.title.to_lowercase() == t.trim().to_lowercase()).collect();
                    match hits.as_slice() {
                        [(v, i, it)] => (*v, *i, (*it).clone()),
                        [] => return Err(format!("no item titled {t:?}; search_items finds them").into()),
                        _ => return Err(format!("{} items are titled {t:?}: name it by id", hits.len()).into()),
                    }
                }
            };
            crate::used(vid, Some(id));
            let name = &s.vaults[&vid].meta.name;
            let p = s.policy(&vid);
            if p.contents == Contents::Names {
                let mut shown = organize::blind(&id, name, &it, p.compare.then(|| &s.vaults[&vid]));
                if p.compare {
                    for (f, x) in shown["files"].as_array_mut().into_iter().flatten().zip(s.file_fingerprints(&vid, &it)?) {
                        f["fingerprint"] = json!(x);
                    }
                }
                shown["related"] = s.related_shown(&vid, &id);
                shown.to_string()
            } else {
                // Secret values come back as pt:// references (`hide`).
                let mut shown = organize::with_history(hide(&it, name), &it);
                shown["id"] = json!(id);
                shown["related"] = s.related_shown(&vid, &id);
                serde_json::to_string_pretty(&shown)?
            }
        }
        "read_secret" if reveal() => crate::resolve(s, arg(a, "reference").ok_or("reference is required")?, Contents::See)?,
        "run_with_secrets" => {
            // It runs any command, so only once a vault that lets secrets be used is open: while one waits for its
            // owner every tool is listed (clients read them once), and a names-only agent mustn't get a command
            // line, and with it this process's key, out of that.
            if !s.vaults.keys().any(|v| s.policy(v).contents >= Contents::Use) {
                return Err("run_with_secrets needs a vault where you may use secrets, and none is open to this session yet".into());
            }
            let argv: Vec<String> = serde_json::from_value(a.get("command").cloned().unwrap_or_default())?;
            let env: std::collections::BTreeMap<String, String> = serde_json::from_value(a.get("env").cloned().unwrap_or_default())?;
            let (prog, rest) = argv.split_first().ok_or("command is empty")?;
            let mut c = std::process::Command::new(prog);
            c.args(rest).env_remove("PLAINTEXT_AGENT_KEY").stdin(std::process::Stdio::null());
            if let Some(d) = arg(a, "cwd") {
                if !std::path::Path::new(d).is_dir() {
                    return Err(format!("{d} isn't a folder Plaintext can see").into());
                }
                c.current_dir(d);
            }
            let mut secrets = Vec::new();
            for (k, r) in env {
                let v = crate::resolve(s, &r, Contents::Use)?;
                secrets.extend(mask::hidden(s, &r, &v));
                c.env(k, v);
            }
            let out = c.output().map_err(|e| crate::spawn_error(prog, e))?;
            let shown = |b: &[u8]| String::from_utf8_lossy(&mask::mask(b, &secrets)).into_owned();
            let text = format!("exit code {}\n{}{}", out.status.code().unwrap_or(-1), shown(&out.stdout), shown(&out.stderr));
            text.chars().take(20_000).collect()
        }
        "sign_in_with_passkey" => {
            let (vid, id, mut it) = by_id(s, a, "id")?;
            s.need(&vid, Contents::Use, Changes::None)?;
            if it.passkeys.iter().any(|p| p.counter != 0) {
                s.pull(&vid)?;
                it = by_id(s, a, "id")?.2;
            }
            let user = arg(a, "user");
            let fits = |p: &Passkey| user.is_none_or(|u| p.user_name == u);
            let chosen: Vec<Passkey> = it.passkeys.iter().filter(|p| fits(p)).cloned().collect();
            if chosen.is_empty() {
                return Err(format!("{} has no passkey{}", it.title, user.map_or(String::new(), |u| format!(" for {u}"))).into());
            }
            if let Some(p) = chosen.iter().find(|p| chosen.iter().any(|q| q.rp_id == p.rp_id && q.user_name != p.user_name)) {
                let users: Vec<&str> = chosen.iter().filter(|q| q.rp_id == p.rp_id).map(|q| q.user_name.as_str()).collect();
                return Err(format!("{} has passkeys for several users of {}: name one in user ({})", it.title, p.rp_id, users.join(", ")).into());
            }
            if chosen.iter().any(|p| assertion(&mut p.clone(), b"", &Value::Null).is_err()) {
                return Err(format!("Plaintext can't read the key of the passkey on {}", it.title).into());
            }
            let before = crate::browser::last().map_or(String::new(), |l| format!("The call before: {l}.\n"));
            let b = crate::browser::Browser::connect()?;
            crate::used(vid, Some(id));
            // One that keeps a sign count (some imported ones do) has the next saved first, where we may: the site takes
            // one that's past its own.
            if chosen.iter().any(|p| p.counter != 0) && s.need(&vid, Contents::Use, Changes::Edit).is_ok() {
                let mut next = it.clone();
                next.passkeys.iter_mut().filter(|p| p.counter != 0 && fits(p)).for_each(|p| p.counter = p.counter.saturating_add(1));
                sent(s.put_item(&vid, id, next))?;
            }
            let sites: std::collections::BTreeSet<String> = chosen.iter().map(|p| p.rp_id.clone()).collect();
            let sites = sites.into_iter().collect::<Vec<_>>().join(", ");
            crate::browser::sign_in(b, chosen, it.title);
            format!("{before}Ready for {} seconds, for one sign-in on {sites}. Press the page's passkey button in your browser now, or reload the page if it has none.", crate::browser::WAIT.as_secs())
        }
        "generate_password" => match a.get("words").and_then(Value::as_u64) {
            Some(w) => tools::generate(&Recipe::Memorable { words: w as u32, separator: "-".into(), capitalize: false, number: false }),
            None => tools::generate(&Recipe::Random { length: a.get("length").and_then(Value::as_u64).unwrap_or(20) as u32, digits: true, symbols: true }),
        },
        "create_item" => {
            let vid = match vault {
                Some(v) => v,
                None => s.default_vault()?,
            };
            let generated = a.get("generate").and_then(Value::as_bool).unwrap_or(false);
            // With names only, a value it chose could be compared with the others' (find_duplicates, merges).
            // Notes too: a merge compares them with ones it can't see.
            let chose = (!generated && arg(a, "password").is_some_and(|p| !p.is_empty())) || arg(a, "notes").is_some_and(|n| !n.is_empty());
            if s.policy(&vid).contents == Contents::Names && chose {
                return Err(format!("{} sees names only in {}: leave out notes, and set generate=true so the password is made without you seeing it", s.username(), s.vaults[&vid].meta.name).into());
            }
            let mut item = Item {
                kind: "login".into(),
                title: arg(a, "title").ok_or("title is required")?.into(),
                username: arg(a, "username").unwrap_or_default().into(),
                password: if generated { tools::generate(&Recipe::default()) } else { arg(a, "password").unwrap_or_default().into() },
                urls: arg(a, "url").map(|u| vec![u.to_string()]).unwrap_or_default(),
                notes: arg(a, "notes").unwrap_or_default().into(),
                created: now_ms(),
                updated: now_ms(),
                ..Default::default()
            };
            s.within_tags(&vid, &mut item);
            let reference = format!("pt://{}/{}/password", s.vaults[&vid].meta.name, item.title);
            add(s, &vid, item)?;
            format!("Saved. The password is available as {reference}")
        }
        "create_ssh_key" => {
            let vid = match vault {
                Some(v) => v,
                None => s.default_vault()?,
            };
            s.need(&vid, Contents::Names, Changes::Add)?;
            let title = arg(a, "title").map(str::trim).filter(|t| !t.is_empty()).ok_or("title is required")?;
            let key = ssh::generate(match a.get("type").filter(|t| !t.is_null()).map(|t| t.as_str().unwrap_or_default()) {
                None | Some("ed25519") => ssh::Kind::Ed25519,
                Some("rsa-3072") => ssh::Kind::Rsa3072,
                Some("rsa-4096") => ssh::Kind::Rsa4096,
                Some(_) => return Err("type is ed25519, rsa-3072 or rsa-4096".into()),
            });
            let mut item = Item { title: title.into(), created: now_ms(), updated: now_ms(), ..template("ssh_key") };
            ssh::fill(&mut item, None, &key);
            s.within_tags(&vid, &mut item);
            let reference = format!("pt://{}/{title}/Private key", s.vaults[&vid].meta.name);
            let id = add(s, &vid, item)?;
            json!({"saved": id, "public_key": key.public_line(), "fingerprint": key.fingerprint(), "private_key": reference}).to_string()
        }
        "create_wallet" => {
            let chain = crate::wallet::chain(arg(a, "chain").ok_or("chain is required")?)?;
            let count = match a.get("count") {
                None | Some(Value::Null) => 1,
                Some(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or("count is a whole number from 1 to 100")?,
            };
            let m = crate::wallet::make(s, chain, vault, arg(a, "title"), arg(a, "purpose"), count, arg(a, "prefix"))?;
            let mut out = json!({
                "saved": m.reference, "chain": m.chain.id, "recovery_phrase": format!("{}/Recovery phrase", m.reference),
                "private_key": m.has_key.then(|| format!("{}/Private key", m.reference)),
                "addresses": m.accounts.iter().map(|(address, path)| json!({"address": address, "path": path})).collect::<Vec<_>>(),
            });
            if let Some((label, address)) = m.also {
                out[label] = json!(address);
            }
            out.to_string()
        }
        "create_child_key" => {
            // Never standard output: that's this protocol, read by the model.
            let d = crate::child::dest(arg(a, "save_to").ok_or("save_to is required")?, false)?;
            let items: Vec<String> = a.get("items").and_then(Value::as_array).ok_or("items is required")?.iter().filter_map(|v| v.as_str().map(String::from)).collect();
            let (name, went) = crate::child::create(s, arg(a, "name").ok_or("name is required")?, &items, arg(a, "level"), arg(a, "expires"), &d)?;
            format!("Made {name}. Its key is in the {went}; don't print or read it. Give the automation PLAINTEXT_SERVER and the key as PLAINTEXT_AGENT_KEY.")
        }
        "create_vault" => {
            let name = arg(a, "name").ok_or("name is required")?;
            let level = match arg(a, "level") {
                Some(l) => Some(Policy::parse(l)?),
                None if s.keyring.organizer => Some(Policy::parse("names+delete")?),
                None => None,
            };
            s.create_agent_vault(name, level)?;
            format!("Made {name}. It's your owner's too. You can lower your access there or leave it, never raise it.")
        }
        "request_access" => {
            let to = arg(a, "to").ok_or("to is required")?;
            s.send(to, &Content::Request(arg(a, "text").ok_or("text is required")?.into()), Some(now() + 7 * 86400))?;
            format!("Asked {to}. They'll see it in their Plaintext inbox.")
        }
        _ => return blind_call(s, name, a, vault),
    })
}

// ----- Organizer agents (DESIGN "Agents"): only these tools, and none of them shows a value -----

const PAGE: usize = 100;

/// One page of `all` under `key`, from the offset in `cursor`.
fn paged<T>(key: &str, all: Vec<T>, a: &Value, show: impl Fn(T) -> Value) -> Res<Value> {
    let at: usize = arg(a, "cursor").map(str::parse).transpose().map_err(|_| "cursor is an answer's next_cursor")?.unwrap_or(0);
    let total = all.len();
    let next = (at.saturating_add(PAGE) < total).then(|| (at + PAGE).to_string());
    Ok(json!({ key: all.into_iter().skip(at).take(PAGE).map(show).collect::<Vec<_>>(), "total": total, "next_cursor": next }))
}

/// A change that didn't reach the server stays queued in memory (only a refusal is undone; an agent keeps nothing on
/// disk) and goes with the next call's sync: said so,
/// or a retry would fail on its own earlier, still pending change.
fn sent<T>(r: plaintext_client::Result<T>) -> Res<T> {
    r.map_err(|e| match e {
        // Refused (read-only, or past the agent's access there): undone, nothing waits.
        plaintext_client::Error::Core(plaintext_client::plaintext_core::Error::ReadOnly) | plaintext_client::Error::Refused(_) => e.into(),
        e => format!("{e}. The change waits in this session and goes with your next tool call: list the items again before trying it again").into(),
    })
}

/// A live item by its full id, in any vault: titles may repeat or hold a slash, ids don't.
fn by_id(s: &S, a: &Value, key: &str) -> Res<(Hex, Hex, Item)> {
    let id: Hex = arg(a, key).ok_or(format!("{key} is required"))?.parse().map_err(|_| format!("{key} is an item's id, as list_items gives it"))?;
    let (v, i, it) = s.items(None, false).find(|(_, i, _)| *i == id).ok_or(format!("no item {id} (one in Recently Deleted can't be changed)"))?;
    Ok((v, i, it.clone()))
}

/// Items in list order, shown (`organize::blind`) a page at a time: their histories take some working out.
fn shown_rows(s: &S, rows: Vec<(Hex, Hex, &Item)>, a: &Value) -> Res<Value> {
    let mut rows = rows;
    rows.sort_by_key(|(_, id, i)| (i.title.to_lowercase(), *id));
    paged("items", rows, a, |(v, id, i)| organize::blind(&id, &s.vaults[&v].meta.name, i, s.policy(&v).compare.then(|| &s.vaults[&v])))
}

/// Whether this account may make child agents (DESIGN "Agents"): an agent, not an organizer (it never sees what it
/// would hand on), nor a child itself, named PARENT.NAME after the agent that owns it (a person's agent that happens to
/// be named like that just isn't offered the tool; the server decides either way).
/// Any agent but a child makes vaults that are its owner's too (DESIGN "Agents").
fn makes_vaults(s: &S) -> bool {
    s.keyring.owner.as_ref().is_some_and(|o| !s.username().starts_with(&format!("{o}.")))
}

fn makes_children(s: &S) -> bool {
    s.keyring.owner.as_ref().is_some_and(|o| !s.username().starts_with(&format!("{o}."))) && !s.keyring.organizer
}

/// The tools that never show a value, as #1551's organizers have them; the client checks each change.
fn blind_call(s: &mut S, name: &str, a: &Value, vault: Option<Hex>) -> Res<String> {
    let out = match name {
        "list_items" => {
            let v = vault.ok_or("vault is required")?;
            shown_rows(s, s.items(Some(&v), false).collect(), a)?
        }
        "search_items" => {
            let q = arg(a, "query").unwrap_or_default();
            shown_rows(s, s.items(vault.as_ref(), false).filter(|(_, _, i)| organize::matches(i, q)).collect(), a)?
        }
        "find_duplicates" => {
            let rows: Vec<(Hex, Hex, &Item)> = s.items(vault.as_ref(), false).collect();
            let at: std::collections::BTreeMap<Hex, (Hex, &Item)> = rows.iter().map(|(v, id, i)| (*id, (*v, *i))).collect();
            // Grouped only within vaults of one contents level: a "same password" match across
            // them would tell a names-only vault's secret by a vault where it may see or use them.
            let class = |v: &Hex| s.policy(v).contents;
            let classes: std::collections::BTreeSet<Contents> = rows.iter().map(|(v, _, _)| class(v)).collect();
            let groups = classes
                .into_iter()
                .flat_map(|c| organize::duplicates(rows.iter().filter(|(v, _, _)| class(v) == c).map(|(v, id, i)| (*id, *i, s.policy(v).compare.then_some(*v)))))
                .map(|(ids, why)| json!({"reasons": why, "items": ids.iter().map(|id| json!({"id": id, "title": at[id].1.title, "vault": s.vaults[&at[id].0].meta.name})).collect::<Vec<_>>()}))
                .collect();
            paged("groups", groups, a, |g| g)?
        }
        "list_tags" => {
            let mut rows = vec![];
            for v in s.vaults.keys().filter(|v| vault.is_none_or(|w| w == **v)) {
                let name = &s.vaults[v].meta.name;
                for (tag, n) in organize::tag_counts(s.items(Some(v), false).map(|(_, _, i)| i)) {
                    rows.push(json!({"tag": tag, "vault": name, "items": n}));
                }
            }
            rows.sort_by_cached_key(|r| (r["tag"].as_str().unwrap_or_default().to_lowercase(), r["tag"].as_str().unwrap_or_default().to_string(), r["vault"].as_str().unwrap_or_default().to_string()));
            json!({ "tags": rows })
        }
        "rename_tag" | "remove_tag" => {
            let (from, to) = match name {
                "rename_tag" => (arg(a, "from").ok_or("from is required")?, Some(arg(a, "to").ok_or("to is required")?)),
                _ => (arg(a, "tag").ok_or("tag is required")?, None),
            };
            let (changed, not) = sent(s.retag(vault.as_ref(), from, to))?;
            let name = |v: &Hex| s.vaults[v].meta.name.clone();
            json!({
                "items_changed": changed.iter().map(|(v, n)| (name(v), json!(n))).collect::<serde_json::Map<_, _>>(),
                "not_changed": not.iter().map(name).collect::<Vec<_>>(),
            })
        }
        "watchtower" => {
            let breaches = a.get("breaches").and_then(Value::as_bool).unwrap_or(false).then(|| plaintext_client::Http::new(plaintext_client::BREACH_API));
            // The passwords are checked all the same without the list of sites.
            // One list a day for all the pages.
            static SITES: Mutex<Option<(Instant, SiteBreaches)>> = Mutex::new(None);
            let mut sites = SITES.lock().expect("lock");
            if breaches.is_some() && sites.as_ref().is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(24 * 3600)) {
                *sites = plaintext_client::breached_sites(&plaintext_client::Http::new(plaintext_client::SITES_API)).ok().map(|l| (Instant::now(), l));
            }
            let none = SiteBreaches::default();
            let known = sites.as_ref().filter(|_| breaches.is_some()).map(|(_, l)| l);
            let mut r = paged("items", s.watchtower(vault.as_ref(), breaches.as_ref(), known.unwrap_or(&none))?, a, |w| w)?;
            if breaches.is_some() && known.is_none() {
                r["breached_sites_unchecked"] = json!("Have I Been Pwned's list of breached sites didn't come: no breached_site here means nothing");
            }
            r
        }
        "update_item" => {
            const KNOWN: &[&str] = &["id", "title", "username", "urls", "tags", "favorite", "archived", "rename_fields"];
            if let Some(k) = a.as_object().into_iter().flat_map(|o| o.keys()).find(|k| !KNOWN.contains(&k.as_str())) {
                return Err(format!("update_item can't change {k}: only the title, username, URLs, tags, favorite, archived and field labels").into());
            }
            let (vid, id, old) = by_id(s, a, "id")?;
            let mut next = old.clone();
            next.history.clear();
            // One line each, as the apps take them: a merge writes them into notes, which would let text the model
            // chose line up with notes it can't see.
            for (k, v) in [("title", &mut next.title), ("username", &mut next.username)] {
                let Some(t) = a.get(k) else { continue };
                let t = t.as_str().ok_or(format!("{k} is text"))?;
                if t.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
                    return Err(format!("a {k} is one line, without control characters").into());
                }
                if k == "title" && t.trim().is_empty() {
                    return Err("a title can't be empty".into());
                }
                *v = t.trim().into();
            }
            // Trimmed, without empty ones, as the apps save them.
            let list = |v: &Value| -> Res<Vec<String>> { Ok(serde_json::from_value::<Vec<String>>(v.clone())?.iter().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()) };
            if let Some(u) = a.get("urls") {
                next.urls = list(u)?;
            }
            if let Some(t) = a.get("tags") {
                next.tags = list(t)?;
            }
            if let Some(f) = a.get("favorite") {
                next.favorite = f.as_bool().ok_or("favorite is true or false")?;
            }
            if let Some(x) = a.get("archived") {
                next.set_archived(x.as_bool().ok_or("archived is true or false")?);
            }
            let renames: std::collections::BTreeMap<String, String> = serde_json::from_value(a.get("rename_fields").cloned().unwrap_or(json!({})))?;
            let was: Vec<String> = next.sections.iter().flat_map(|s| &s.fields).map(|f| f.label.clone()).collect();
            // Labels as they'll be. pt:// references find a field by label, ignoring case, after the built-in names.
            let fin: Vec<String> = was.iter().map(|w| renames.get(w).map_or(w.clone(), |t| t.trim().to_string())).collect();
            for (from, to) in &renames {
                if !was.contains(from) {
                    return Err(format!("no field labelled {from:?} on that item").into());
                }
                let low = to.trim().to_lowercase();
                // Nor one another field has now: a swap ({"a": "b", "b": "a"}) would show in the item's history as
                // "Edited" when the two values are equal and "a changed", "b changed" when not (`organize::with_history`).
                let taken = fin.iter().chain(&was).zip(was.iter().chain(&was)).any(|(f, w)| f.to_lowercase() == low && w != from);
                if low.is_empty() || taken || to.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) || ["title", "username", "password", "notes", "url", "totp", "otp"].contains(&low.as_str()) {
                    return Err(format!("can't rename {from:?} to {to:?}: a label can't be empty, the name of a built-in part of an item, or one another field has or will have").into());
                }
            }
            for (f, w) in next.sections.iter_mut().flat_map(|s| s.fields.iter_mut()).zip(&was) {
                if let Some(to) = renames.get(w) {
                    f.label = to.trim().to_string();
                }
            }
            if next == (Item { history: vec![], ..old.clone() }) {
                return Ok(json!({"unchanged": id}).to_string());
            }
            let mut it = old;
            it.edit(next, now_ms());
            sent(s.put_item(&vid, id, it))?;
            json!({"saved": id})
        }
        "move_item" => {
            let (from, id, _) = by_id(s, a, "id")?;
            let to = s.vault(arg(a, "to_vault").ok_or("to_vault is required")?)?;
            let nid = s.move_item(&from, id, &to)?;
            json!({"moved": id, "new_id": nid, "vault": s.vaults[&to].meta.name})
        }
        "delete_item" => {
            let (vid, id, _) = by_id(s, a, "id")?;
            sent(s.set_trashed(&vid, id, true))?;
            json!({"in_recently_deleted": id})
        }
        "merge_items" => {
            let (vid, keep, _) = by_id(s, a, "keep")?;
            let mut others = vec![];
            for o in a.get("others").and_then(Value::as_array).ok_or("others is required: the ids to merge into keep")? {
                let (v, id, _) = by_id(s, &json!({"id": o}), "id")?;
                if v != vid {
                    return Err(format!("{id} is in {}, keep in {}: merge items of one vault", s.vaults[&v].meta.name, s.vaults[&vid].meta.name).into());
                }
                others.push(id);
            }
            let (merged, plan) = s.merge_plan(&vid, keep, &others)?;
            // Where it may edit but not delete, the others go to the archive instead (merge_items_async checks it may edit).
            let trash = s.policy(&vid).changes == Changes::Delete;
            if a.get("dry_run").and_then(Value::as_bool).unwrap_or(false) {
                // Without its fields: how many there'd be depends on which values are equal.
                let mut would_be = organize::blind(&keep, &s.vaults[&vid].meta.name, &merged, None);
                // Its history too: which passwords and values go in depends on which are equal.
                for k in ["fields", "has_history", "password_history", "versions"] {
                    would_be.as_object_mut().map(|o| o.remove(k));
                }
                let mut out = json!({"would_be": would_be, "taken": plan, (if trash { "to_recently_deleted" } else { "to_archive" }): others});
                // Where it may compare values: which of the others' are the same as keep's (DESIGN "Agents").
                if s.policy(&vid).compare {
                    out["compared"] = s.merge_compare(&vid, keep, &others)?;
                }
                out
            } else {
                let plan = sent(s.merge_items(&vid, keep, &others, trash))?;
                json!({"merged_into": keep, "taken": plan, (if trash { "in_recently_deleted" } else { "in_archive" }): others})
            }
        }
        _ => return Err(format!("unknown tool {name}").into()),
    };
    Ok(out.to_string())
}

const NO_KEY: &str = "plaintext mcp runs as an agent: set PLAINTEXT_SERVER and PLAINTEXT_AGENT_KEY (make a key with `plaintext agent create NAME --vault VAULT`, or on the Agents page of the Plaintext app)";

/// JSON-RPC over stdio, one message a line: `answer` gives a request's result, or None for a method it doesn't know.
/// Notifications need no answer.
fn rpc(mut answer: impl FnMut(&str, &Value) -> Res<Option<Value>>) -> Res<()> {
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = req.get("id").cloned() else { continue };
        let method = req.get("method").and_then(Value::as_str).unwrap_or_default();
        let msg = match answer(method, &req)? {
            Some(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            None => json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "method not found"}}),
        };
        writeln!(out, "{msg}")?;
        out.flush()?;
    }
    Ok(())
}

fn initialize(req: &Value, instructions: &str) -> Value {
    json!({
        "protocolVersion": req["params"].get("protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
        "capabilities": {"tools": {}},
        "serverInfo": {"name": "plaintext", "version": env!("CARGO_PKG_VERSION")},
        "instructions": instructions
    })
}

/// With no agent key: every tool is listed, so a client (or a directory that checks servers) sees what it offers, and
/// each call says how to set it up. Nothing is signed in to, so nothing can be reached.
fn unconfigured(method: &str, req: &Value) -> Option<Value> {
    Some(match method {
        "initialize" => initialize(req, NO_KEY),
        "ping" => json!({}),
        "tools/list" => tools_list(&[Policy::default()], true, true),
        "tools/call" => json!({"content": [{"type": "text", "text": NO_KEY}], "isError": true}),
        _ => return None,
    })
}

pub fn serve() -> Res<()> {
    // Only ever as an agent: a person's own session would hand the model every
    // vault they have, so it isn't offered here (it's tied to a terminal anyway).
    if std::env::var("PLAINTEXT_AGENT_KEY").map_or(true, |k| k.is_empty()) {
        eprintln!("{NO_KEY}");
        return rpc(|method, req| Ok(unconfigured(method, req)));
    }
    // Not waiting for its owner's approval here (`state::open_blind`): the client would give up on starting it.
    let mut s = state::open_now()?;
    // A vault still waiting for its owner may allow anything once let in, and clients read the tools only once: so
    // while one waits, every tool is listed (each call still checks its vault's policy).
    let pols = |s: &S| -> Vec<Policy> {
        let mut p: Vec<Policy> = s.vaults.keys().map(|v| s.policy(v)).collect();
        if !s.waiting.is_empty() {
            // An organizer's tools never show a value, whatever its vault allows.
            p.push(Policy { contents: if s.keyring.organizer { Contents::Names } else { Contents::See }, compare: true, ..Policy::default() });
        }
        p
    };
    // A vault still waiting counts as one that may show contents, as in the tools listed.
    let first = pols(&s);
    let blind = s.keyring.organizer || (!first.is_empty() && first.iter().all(|p| p.contents == Contents::Names));
    // Every way out takes this session's unanswered requests back: nothing waits on them any more. (One killed outright
    // leaves them to fade within the hour.)
    let r = rpc(|method, req| {
        Ok(Some(match method {
            "initialize" => initialize(req, if blind {
                "Plaintext password manager, as an organizer: you tidy vaults without seeing contents. You see titles, usernames, URLs, tags and field labels, and each item's history as dates, counts and what changed, never a password, one-time code, note or field value: an item with no password but an earlier one in its history isn't empty. find_duplicates groups likely duplicates; merge_items and update_item tidy them, and move_item and delete_item where you may delete (deleted items stay restorable for 30 days; where you may not, a merge archives the others). list_tags, rename_tag and remove_tag tidy tags; watchtower names the items with weak, reused or breached passwords, http addresses or no one-time code, so you can tidy those or tell your owner. Scripts may use items through pt://Vault/Title/label references, which renaming, moving or merging breaks: ask your owner before you change an item that looks used that way. create_vault makes a vault that's your owner's too, where you see names only, to move items into."
            } else {
                "Plaintext password manager. Use run_with_secrets to use credentials without seeing them, and sign_in_with_passkey to sign in to a website with a passkey in your own browser. If you lack access, use request_access."
            }),
            "ping" => json!({}),
            "tools/list" => tools_list(&pols(&s), makes_children(&s), makes_vaults(&s)),
            "tools/call" => {
                let p = &req["params"];
                let name = p.get("name").and_then(Value::as_str).unwrap_or_default();
                let a = p.get("arguments").unwrap_or(&json!({})).clone();
                // A change held back (a full account, a race) waits, as in the CLI; the rest still work.
                // Synced first, so access the owner narrowed (or a vault let in) since the start counts at once.
                let synced = match s.sync() {
                    Err(e) if e.held_back() => Ok(()),
                    r => r,
                };
                // Only what tools/list offers now: the others are refused before they're looked at.
                let offered = tools_list(&pols(&s), makes_children(&s), makes_vaults(&s))["tools"].as_array().is_some_and(|t| t.iter().any(|t| t["name"] == name));
                // Listings read whole vaults: `vault`, or every one.
                if ["list_items", "search_items", "find_duplicates", "watchtower", "list_tags"].contains(&name) {
                    let v = a.get("vault").and_then(Value::as_str).and_then(|v| s.vault(v).ok());
                    crate::used_vaults(&s, v.as_ref());
                }
                let r = synced.map_err(Into::into).and_then(|()| if offered { call(&mut s, name, &a) } else { Err(format!("unknown tool {name}").into()) });
                // What it read, in its vaults' logs for its owner (DESIGN "Agents").
                crate::report(&s, &if r.is_ok() { format!("mcp:{name}") } else { String::new() });
                // Its owner hasn't let this session into a vault yet (DESIGN "Agents"): said with every answer, so
                // the model knows why that vault's missing and that asking again later may work.
                let note = state::waiting(&s).map_or(String::new(), |w| format!("\n\nNote: {w}. Try again once they have."));
                match r {
                    Ok(text) => json!({"content": [{"type": "text", "text": text + &note}]}),
                    Err(e) => json!({"content": [{"type": "text", "text": e.to_string() + &note}], "isError": true}),
                }
            }
            _ => return Ok(None),
        }))
    });
    state::done(&s);
    r
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn unconfigured_lists_every_tool_and_refuses_calls() {
        let req = json!({"params": {"protocolVersion": "2025-11-25"}});
        let init = super::unconfigured("initialize", &req).unwrap();
        assert_eq!(init["protocolVersion"], "2025-11-25");
        assert_eq!(init["instructions"], super::NO_KEY);
        let tools = super::unconfigured("tools/list", &req).unwrap();
        let names: Vec<_> = tools["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        for t in ["run_with_secrets", "sign_in_with_passkey", "create_item", "create_ssh_key", "create_wallet", "delete_item", "create_child_key", "request_access"] {
            assert!(names.contains(&t), "{t} missing from {names:?}");
        }
        let call = super::unconfigured("tools/call", &json!({"params": {"name": "list_vaults"}})).unwrap();
        assert_eq!(call["isError"], true);
        assert_eq!(call["content"][0]["text"], super::NO_KEY);
        assert!(super::unconfigured("resources/list", &req).is_none());
    }
}

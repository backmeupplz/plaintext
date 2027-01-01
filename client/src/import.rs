//! Importers for 1Password (.1pux), Bitwarden/Vaultwarden (unencrypted .json, or the
//! .zip with attachments), Credential Exchange (FIDO CXF, which the apps receive from
//! other apps) and CSV (1Password, Bitwarden, Chrome, Firefox, Safari, LastPass, Dashlane,
//! Keeper, KeePass, generic), plus a Bitwarden JSON exporter. Pure parsing on the device: nothing here touches the network.
//!
//! 1Password's .1pux and CSV exports carry no passkeys (support.1password.com/export:
//! it moves them only through Credential Exchange on iOS and Android), so passkeys
//! come from the Bitwarden and Credential Exchange imports.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use base64::Engine;
use plaintext_core::address::{self, Address};
use plaintext_core::api::{B64, Hex};
use plaintext_core::item::{Field, Item, OldPassword, Passkey, Section, safe_file_name};
use plaintext_core::{new_item_id, signin};
use serde_json::{Value, json};

/// One vault's worth of imported items, with attachment bytes to upload.
pub struct Imported {
    /// The source vault's name, or empty to use the default vault.
    pub name: String,
    /// Each with the id it's saved under, which `Item::related` of the others names.
    pub items: Vec<(Item, Vec<Attachment>, Hex)>,
    /// Another app handed these over (Credential Exchange), often after a file from the same app, which can't hold
    /// passkeys: one that's already here joins the item it is (`joined`) and isn't added a second time. Not for a file.
    pub handed: bool,
}

/// What an import says about the items that were already here (`joined`).
pub const JOINED: &str = /* i18n */ "Items you already had weren't added a second time.";
/// The same when passkeys came with them.
pub const JOINED_PASSKEYS: &str = /* i18n */ "Items you already had weren't added a second time. Their passkeys are now in the ones you had.";

/// Whether `x`, handed over by another app, is the item `have`: `None` if it isn't, `Some(None)` if it is and brings
/// nothing `have` lacks, else what `have` becomes with what it brings, as a merge adds it (`organize::merged`).
///
/// A login is when its title, username, password and a site are the same, and it has no passkey of another account for
/// the same site. One without a username, which nothing then tells from another account's, also has to hold just what
/// `x` does but for the passkey. Any other item is only when it has everything `x` holds, under whatever names (each app
/// names a card's fields its own way). `x`'s tags, which are also the other app's vaults and folders, and whether it's
/// a favorite stay as they are in `have`.
pub fn joined(have: &Item, x: &Item, id: Hex, now_ms: u64) -> Option<Option<Item>> {
    if have.title.trim() != x.title.trim() || have.password != x.password {
        return None;
    }
    // The same address, whatever way it's written; another port or path is another.
    let url = |u: &str| u.trim().trim_start_matches("https://").trim_end_matches('/').to_string();
    let urls = |i: &Item| i.urls.iter().map(|u| url(u)).collect::<BTreeSet<_>>();
    let mut new = x.clone();
    new.tags.clear();
    new.favorite = false;
    new.urls.retain(|u| !urls(have).contains(&url(u)));
    // The same one-time code, as an address in one export and as the bare secret in the other.
    let code = |v: &str, t: u64| plaintext_core::tools::totp(v, t).map(|c| c.0);
    if [59, 1_111_111_109, 2_000_000_000].iter().all(|t| code(&have.totp, *t).is_some_and(|c| code(&x.totp, *t) == Some(c))) {
        new.totp.clear();
    }
    // Whole lines, so "1234" isn't found in "12345".
    if new.notes.trim().is_empty() || format!("\n{}\n", have.notes.trim()).contains(&format!("\n{}\n", new.notes.trim())) {
        new.notes.clear();
    }
    let all = |i: &Item| i.sections.iter().flat_map(|s| &s.fields).filter(|f| !f.value.is_empty()).map(|f| f.value.trim().to_string()).collect::<Vec<_>>();
    let extra = x.extra.iter().all(|(k, v)| match (have.extra.get(k), v) {
        (Some(Value::Array(h)), Value::Array(l)) => l.iter().all(|c| h.contains(c)),
        (h, v) => h == Some(v),
    });
    if x.kind != "login" || !matches!(have.kind.as_str(), "login" | "password") {
        // One for one, so a value that's there once doesn't stand for two.
        let mut left = all(have);
        let there = all(x).iter().all(|v| left.iter().position(|h| h == v).map(|at| left.swap_remove(at)).is_some());
        let some = !(x.password.is_empty() && x.notes.trim().is_empty() && all(x).is_empty());
        let same = have.kind == x.kind && have.username == x.username && some && there && new.urls.is_empty() && new.totp.is_empty() && new.notes.is_empty();
        return (same && x.passkeys.is_empty() && extra).then_some(None);
    }
    let hosts = |i: &Item| i.urls.iter().filter_map(|u| plaintext_core::site::host(u)).collect::<BTreeSet<_>>();
    let known = |p: &Passkey| have.passkeys.iter().any(|h| h.credential_id == p.credential_id);
    let other = |p: &Passkey| !known(p) && have.passkeys.iter().any(|h| h.rp_id == p.rp_id && h.user_handle.0 != p.user_handle.0);
    // With no site on either, the username and password say it.
    let nowhere = have.urls.is_empty() && x.urls.is_empty() && !x.username.is_empty() && !x.password.is_empty();
    if (hosts(have).is_disjoint(&hosts(x)) && !nowhere) || x.passkeys.iter().any(other) {
        return None;
    }
    if have.username.is_empty() {
        let fields = |i: &Item| {
            let mut l: Vec<_> = i.sections.iter().flat_map(|s| &s.fields).filter(|f| !f.value.is_empty()).map(|f| (f.label.to_lowercase(), f.value.clone())).collect();
            l.sort();
            l
        };
        let there = urls(have) == urls(x) && new.totp.is_empty() && have.totp.is_empty() == x.totp.is_empty() && have.notes.trim() == x.notes.trim() && fields(have) == fields(x) && have.files.is_empty() && extra;
        // A passkey's user name stands in for the username the other app has none for either (`cxf_item`).
        if !there || !(x.username.is_empty() || x.passkeys.iter().any(|p| p.user_name == x.username)) {
            return None;
        }
    } else if have.username != x.username {
        return None;
    }
    let mut next = crate::organize::merged(have, &[(id, &new)], now_ms).0;
    // It's still the item it was, with the same password since the same day.
    (next.created, next.password_since) = (have.created, have.password_since);
    let mut was = next.clone();
    (was.history, was.updated) = (have.history.clone(), have.updated);
    Some((was != *have).then_some(next))
}

/// How many credentials an import couldn't read: CXF's, Bitwarden's passkeys and its
/// items of a type we don't know, kept as they were in their items' `extra`, where the
/// apps don't show them.
pub fn unread(v: &[Imported]) -> usize {
    v.iter()
        .flat_map(|v| &v.items)
        .filter_map(|(i, ..)| i.extra.get("cxf_credentials").or_else(|| i.extra.get("bitwarden_passkeys")).or_else(|| i.extra.get("bitwarden_item")))
        .filter_map(|x| x.as_array().map(Vec::len))
        .sum()
}

/// The kinds of file every app imports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    OnePux,
    Bitwarden,
    Csv,
    /// Credential Exchange (FIDO CXF 1.0) JSON (`cxf`).
    Cxf,
}

impl Format {
    /// By the names the CLI and the web app use: `1pux`, `bitwarden`, `csv`, `cxf`.
    pub fn named(name: &str) -> Option<Format> {
        Some(match name {
            "1pux" => Format::OnePux,
            "bitwarden" => Format::Bitwarden,
            "csv" => Format::Csv,
            "cxf" => Format::Cxf,
            _ => return None,
        })
    }

    /// The file's items, split into its vaults.
    pub fn parse(self, data: &[u8]) -> Result<Vec<Imported>, ImportError> {
        match self {
            Format::OnePux => onepux(data),
            Format::Bitwarden => bitwarden(data),
            Format::Csv => csv(&zeroize::Zeroizing::new(String::from_utf8_lossy(data).into_owned())),
            Format::Cxf => cxf(data),
        }
    }
}

/// An attachment's file name and bytes.
pub type Attachment = (String, Vec<u8>);

#[derive(Debug)]
pub struct ImportError(pub String);

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "couldn't import: {}", self.0)
    }
}
impl std::error::Error for ImportError {}

fn err(s: impl Into<String>) -> ImportError {
    ImportError(s.into())
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn field(label: &str, kind: &str, value: impl Into<String>) -> Field {
    Field { label: label.into(), kind: kind.into(), value: value.into(), ..Default::default() }
}

/// A label from the file, unless `Item::field` takes it for one of the item's own
/// (`password`, …), which would hide the field: that one becomes `other password`.
fn own_label(l: &str) -> String {
    let lower = l.to_lowercase();
    if ["title", "username", "password", "notes", "url", "totp", "otp"].contains(&lower.as_str()) { format!("other {lower}") } else { l.into() }
}

// ---------- 1Password 1PUX ----------

/// 1Password's category ids, mapped to our item kinds.
fn category(uuid: &str) -> &'static str {
    match uuid {
        "001" => "login",
        "002" => "card",
        "003" => "note",
        "004" => "identity",
        "005" => "password",
        "006" => "document",
        "100" => "software_license",
        "101" => "bank",
        "102" => "database",
        "103" => "driver_license",
        "104" => "outdoor_license",
        "105" => "membership",
        "106" => "passport",
        "107" => "reward_program",
        "108" => "ssn",
        "109" => "wifi",
        "110" => "server",
        "111" => "email",
        "112" => "api_credential",
        "113" => "medical_record",
        "114" => "ssh_key",
        "115" => "crypto_wallet",
        _ => "login",
    }
}

pub use plaintext_core::findings::iso_ms;
pub use plaintext_core::tools::date as days_to_date;

/// A 1PUX field value (`{"concealed": "…"}`, `{"email": {"email_address": …}}`, …)
/// as (our field type, text).
fn onepux_value(v: &Value) -> Option<(&'static str, String)> {
    let (k, x) = v.as_object()?.iter().next()?;
    let text = |x: &Value| x.as_str().map(String::from).unwrap_or_else(|| if x.is_null() { String::new() } else { x.to_string() });
    Some(match k.as_str() {
        "concealed" => ("concealed", text(x)),
        "totp" => ("otp", text(x)),
        "url" => ("url", text(x)),
        "phone" => ("phone", text(x)),
        "menu" => ("menu", text(x)),
        "creditCardNumber" => ("card_number", text(x)),
        "creditCardType" => ("card_type", text(x)),
        "email" => ("email", x.get("email_address").map(text).unwrap_or_else(|| text(x))),
        "date" => ("date", x.as_i64().map(|t| days_to_date(t.div_euclid(86400))).unwrap_or_else(|| text(x))),
        "monthYear" => ("month_year", x.as_i64().map(|n| format!("{:04}-{:02}", n / 100, n % 100)).unwrap_or_else(|| text(x))),
        "address" => (
            "address",
            ["street", "city", "state", "zip", "country"].iter().filter_map(|f| x.get(f).and_then(Value::as_str)).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "),
        ),
        // metadata.privateKey is PKCS#8 PEM; the top-level one varies in format.
        "sshKey" => ("ssh_key", x.pointer("/metadata/privateKey").or_else(|| x.get("privateKey")).map(text).unwrap_or_default()),
        // Which other account signs in there (`onepux` takes the login of that account, which it may name).
        "ssoLogin" => signin::exported(x).map_or_else(|| ("text", text(x)), |p| (signin::KIND, p)),
        // `onepux` takes these.
        "file" => return None,
        "reference" if x.is_string() => return None,
        _ => ("text", text(x)),
    })
}

fn onepux_item(it: &Value) -> Item {
    let ov = &it["overview"];
    let d = &it["details"];
    let mut item = Item {
        kind: category(it.get("categoryUuid").and_then(Value::as_str).unwrap_or("001")).into(),
        title: s(ov, "title"),
        notes: s(d, "notesPlain"),
        favorite: it.get("favIndex").and_then(Value::as_i64).is_some_and(|i| i > 0),
        archived: s(it, "state") == "archived",
        created: it.get("createdAt").and_then(Value::as_u64).unwrap_or_default().saturating_mul(1000),
        updated: it.get("updatedAt").and_then(Value::as_u64).unwrap_or_default().saturating_mul(1000),
        tags: ov.get("tags").and_then(Value::as_array).map(|t| t.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
        ..Default::default()
    };
    let mut urls: Vec<String> = ov.get("urls").and_then(Value::as_array).map(|u| u.iter().map(|x| s(x, "url")).filter(|u| !u.is_empty()).collect()).unwrap_or_default();
    let main = s(ov, "url");
    if !main.is_empty() && !urls.contains(&main) {
        urls.insert(0, main);
    }
    item.urls = urls;
    let mut extra_login = Vec::new();
    for f in d.get("loginFields").and_then(Value::as_array).into_iter().flatten() {
        match s(f, "designation").as_str() {
            "username" => item.username = s(f, "value"),
            "password" => item.password = s(f, "value"),
            _ if !s(f, "value").is_empty() => {
                let kind = if s(f, "fieldType") == "P" { "concealed" } else { "text" };
                extra_login.push(field(&s(f, "name"), kind, s(f, "value")));
            }
            _ => {}
        }
    }
    if let Some(p) = d.get("password").and_then(Value::as_str).filter(|p| !p.is_empty()) {
        item.password = p.into();
    }
    if !extra_login.is_empty() {
        item.sections.push(Section { title: String::new(), fields: extra_login });
    }
    for sec in d.get("sections").and_then(Value::as_array).into_iter().flatten() {
        let mut fields = Vec::new();
        let mut addresses = Vec::new();
        for f in sec.get("fields").and_then(Value::as_array).into_iter().flatten() {
            // A card keeps its address in separate fields, as 1Password does.
            if let Some(a) = f.pointer("/value/address").filter(|a| item.kind == "card" && a.is_object()) {
                let street = s(a, "street").replace('\r', "");
                let (street, line2) = street.split_once('\n').map_or((street.clone(), String::new()), |(s, l)| (s.into(), l.trim().replace('\n', ", ")));
                let a = Address { street, line2, city: s(a, "city"), state: s(a, "state"), postal: s(a, "zip"), country: s(a, "country"), ..Default::default() };
                let mut own = address::section(Some(s(f, "title")).filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("address")).as_deref().unwrap_or(address::SECTION), &a);
                own.fields.retain(|f| !f.value.is_empty());
                addresses.extend((!own.fields.is_empty()).then_some(own));
                continue;
            }
            let Some((kind, value)) = f.get("value").and_then(onepux_value) else { continue };
            if value.is_empty() {
                continue;
            }
            // The first one-time code becomes the item's TOTP, so it shows up everywhere.
            if kind == "otp" && item.totp.is_empty() {
                item.totp = value;
                continue;
            }
            let mut label = s(f, "title");
            if label.is_empty() {
                label = if kind == signin::KIND { signin::LABEL.into() } else { kind.replace('_', " ") };
            }
            fields.push(field(&label, kind, value));
        }
        if !fields.is_empty() {
            item.sections.push(Section { title: s(sec, "title"), fields });
        }
        item.sections.append(&mut addresses);
    }
    item.password_history = d
        .get("passwordHistory")
        .and_then(Value::as_array)
        .map(|h| h.iter().map(|p| OldPassword { password: s(p, "value"), changed: p.get("time").and_then(Value::as_u64).unwrap_or_default().saturating_mul(1000) }).collect())
        .unwrap_or_default();
    item
}

const MAX_EXPORT_DATA: u64 = 256 << 20;
const MAX_ATTACHMENT: u64 = 64_000_000;
// (small in tests, so the cap is cheap to exercise)
const MAX_ATTACHMENTS_TOTAL: u64 = if cfg!(test) { 8 << 20 } else { 512 << 20 };

/// An attachment out of an export's zip, capped, as the `total` of them all is.
fn zip_attachment(f: impl Read, name: &str, total: &mut u64) -> Result<Attachment, ImportError> {
    let mut bytes = Vec::new();
    f.take(MAX_ATTACHMENT + 1).read_to_end(&mut bytes).map_err(|e| err(e.to_string()))?;
    if bytes.len() as u64 > MAX_ATTACHMENT {
        return Err(err(format!("{name} is larger than 64 MB, the most an attachment can be")));
    }
    *total += bytes.len() as u64;
    if *total > MAX_ATTACHMENTS_TOTAL {
        return Err(err("the attachments add up to more than 512 MB; import them in smaller exports"));
    }
    Ok((safe_file_name(name), bytes))
}

/// A 1Password export (.1pux: a zip with export.data and files/).
pub fn onepux(zip_bytes: &[u8]) -> Result<Vec<Imported>, ImportError> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).map_err(|e| err(format!("not a .1pux file ({e})")))?;
    // Reads are capped, so a crafted zip can't inflate into all of memory.
    let mut data = String::new();
    zip.by_name("export.data")
        .map_err(|_| err("no export.data in the .1pux file"))?
        .take(MAX_EXPORT_DATA + 1)
        .read_to_string(&mut data)
        .map_err(|e| err(e.to_string()))?;
    if data.len() as u64 > MAX_EXPORT_DATA {
        return Err(err("export.data is larger than 256 MB"));
    }
    let export: Value = serde_json::from_str(&data).map_err(|e| err(format!("export.data isn't valid JSON ({e})")))?;
    let mut files: BTreeMap<String, (String, Vec<u8>)> = BTreeMap::new();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let f = zip.by_index(i).map_err(|e| err(e.to_string()))?;
        let Some(name) = f.name().ok().and_then(|n| n.strip_prefix("files/").map(String::from)) else { continue };
        if let Some((doc_id, file_name)) = name.split_once("__") {
            files.insert(doc_id.to_string(), zip_attachment(f, file_name.trim_start_matches('_'), &mut total)?);
        }
    }
    let mut out = Vec::new();
    for account in export.get("accounts").and_then(Value::as_array).into_iter().flatten() {
        // The ids its items get, by their uuids. A linked item that isn't in the file gets one too, which then names
        // nothing: the import drops and counts it like a link into another vault (`Session::import_async`).
        let (mut ids, mut taken) = (BTreeMap::<String, Hex>::new(), BTreeSet::new());
        // Each item's username by its uuid, and the logins that say they sign in with another's account (`signin`) but not
        // as whom: `out`'s vault, the item in it, and the other's uuid.
        let (mut names, mut nameless) = (BTreeMap::<String, String>::new(), vec![]);
        for vault in account.get("vaults").and_then(Value::as_array).into_iter().flatten() {
            let mut items = Vec::new();
            for it in vault.get("items").and_then(Value::as_array).into_iter().flatten() {
                if s(it, "state") == "deleted" {
                    continue;
                }
                let mut item = onepux_item(it);
                let mut attached = Vec::new();
                let mut doc_ids: Vec<String> = it["details"].get("documentAttributes").map(|a| s(a, "documentId")).into_iter().collect();
                for sec in it["details"].get("sections").and_then(Value::as_array).into_iter().flatten() {
                    for f in sec.get("fields").and_then(Value::as_array).into_iter().flatten() {
                        if let Some(file) = f.get("value").and_then(|v| v.get("file")) {
                            doc_ids.push(s(file, "documentId"));
                        }
                        if let Some(other) = f.pointer("/value/reference").and_then(Value::as_str).filter(|r| !r.is_empty()) {
                            item.related.push(*ids.entry(other.into()).or_insert_with(new_item_id));
                        }
                        if let Some(other) = f.pointer("/value/ssoLogin/item/itemUuid").and_then(Value::as_str).filter(|_| item.username.is_empty()) {
                            nameless.push((out.len(), items.len(), other.to_string()));
                        }
                    }
                }
                for id in doc_ids.iter().filter(|i| !i.is_empty()) {
                    if let Some(f) = files.get(id) {
                        attached.push(f.clone());
                    }
                }
                // A uuid twice in the file is two items all the same: the second can't have the first's id.
                let uuid = s(it, "uuid");
                names.entry(uuid.clone()).or_insert_with(|| item.username.clone());
                let id = if !uuid.is_empty() && taken.insert(uuid.clone()) { *ids.entry(uuid).or_insert_with(new_item_id) } else { new_item_id() };
                items.push((item, attached, id));
            }
            out.push(Imported { name: s(&vault["attrs"], "name"), items, handed: false });
        }
        // The other account's username is whom it signs in as, which tells it apart in a list and in the provider's own.
        for (vault, item, other) in nameless {
            let it = &mut out[vault].items[item].0;
            if it.username.is_empty() {
                it.username = names.get(&other).cloned().unwrap_or_default();
            }
        }
    }
    if out.is_empty() {
        return Err(err("the export has no vaults"));
    }
    Ok(out)
}

// ---------- Bitwarden JSON ----------

/// A Bitwarden/Vaultwarden export: the unencrypted JSON, or the zip that holds it
/// with the attachments.
pub fn bitwarden(bytes: &[u8]) -> Result<Vec<Imported>, ImportError> {
    if bytes.starts_with(b"PK\x03\x04") { bitwarden_zip(bytes) } else { bitwarden_json(bytes) }
}

/// Bitwarden's zip: `data.json`, the JSON export, which doesn't mention attachments, and
/// each item's in `attachments/<its name>/`. Of items with one name, the second with
/// attachments gets `<its name>_1`, and so on. Where that doesn't say whose they are,
/// they come in as a document of their own rather than on the wrong item.
fn bitwarden_zip(bytes: &[u8]) -> Result<Vec<Imported>, ImportError> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| err(format!("not a .zip file ({e})")))?;
    let mut data = Vec::new();
    zip.by_name("data.json")
        .map_err(|_| err("no data.json in the .zip file"))?
        .take(MAX_EXPORT_DATA + 1)
        .read_to_end(&mut data)
        .map_err(|e| err(e.to_string()))?;
    if data.len() as u64 > MAX_EXPORT_DATA {
        return Err(err("data.json is larger than 256 MB"));
    }
    let mut out = bitwarden_json(&data)?;
    let items = &mut out[0].items;
    // Folders are listed on their own too, so one whose attachments Bitwarden couldn't download still counts.
    let mut folders: BTreeMap<String, Vec<Attachment>> = BTreeMap::new();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let f = zip.by_index(i).map_err(|e| err(e.to_string()))?;
        let Some(path) = f.name().ok().and_then(|n| n.strip_prefix("attachments/").map(String::from)).filter(|p| !p.is_empty()) else { continue };
        let (folder, name) = path.split_once('/').unwrap_or(("", &path));
        let files = folders.entry(folder.into()).or_default();
        if !name.is_empty() && !name.ends_with('/') {
            files.push(zip_attachment(f, name, &mut total)?);
        }
    }
    let mut titles: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, (it, ..)) in items.iter().enumerate() {
        titles.entry(bitwarden_folder(&it.title)).or_default().push(i);
    }
    // The item each folder belongs to, or None where it could be another's.
    let mut owners: BTreeMap<String, Option<usize>> = BTreeMap::new();
    for (title, of) in &titles {
        let nth = |n: usize| if n == 0 { title.clone() } else { format!("{title}_{n}") };
        let found = (0..of.len()).take_while(|n| folders.contains_key(&nth(*n))).count();
        // As many folders as items of that name: one each, in the file's order. One more is an item's that Bitwarden
        // left out of data.json (a kind its organization doesn't allow), and it could be any of them.
        let more = nth(of.len());
        let sure = found == of.len() && (1..found).all(|n| !titles.contains_key(&nth(n))) && (titles.contains_key(&more) || !folders.contains_key(&more));
        for (n, i) in of.iter().enumerate().take(found) {
            owners.entry(nth(n)).and_modify(|o| *o = None).or_insert(sure.then_some(*i));
        }
    }
    for (folder, files) in folders.into_iter().filter(|(_, f)| !f.is_empty()) {
        match owners.get(&folder) {
            Some(Some(i)) => items[*i].1.extend(files),
            _ => items.push((Item { kind: "document".into(), title: folder, ..Default::default() }, files, new_item_id())),
        }
    }
    Ok(out)
}

/// The folder Bitwarden's zip puts the attachments of an item called `title` in.
fn bitwarden_folder(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars().map(|c| if "/\\><:\"|?*".contains(c) { '_' } else { c }) {
        if c != '_' || !out.ends_with('_') {
            out.push(c);
        }
    }
    out
}

/// A Bitwarden/Vaultwarden unencrypted JSON export. Folders become tags.
fn bitwarden_json(bytes: &[u8]) -> Result<Vec<Imported>, ImportError> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| err(format!("not JSON ({e})")))?;
    if v.get("encrypted").and_then(Value::as_bool) == Some(true) {
        return Err(err("this is an encrypted Bitwarden export; export again as unencrypted JSON"));
    }
    let folders: BTreeMap<String, String> =
        v.get("folders").and_then(Value::as_array).into_iter().flatten().map(|f| (s(f, "id"), s(f, "name"))).collect();
    // Passports and driver's licenses have one name field in Plaintext.
    let full_name = |x: &Value, parts: &[&str]| json!({"name": parts.iter().map(|k| s(x, k)).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ")});
    let mut items = Vec::new();
    for b in v.get("items").and_then(Value::as_array).into_iter().flatten() {
        let mut it = Item {
            title: s(b, "name"),
            notes: s(b, "notes"),
            favorite: b.get("favorite").and_then(Value::as_bool).unwrap_or(false),
            archived: !s(b, "archivedDate").is_empty(),
            created: iso_ms(&s(b, "creationDate")).unwrap_or_default(),
            updated: iso_ms(&s(b, "revisionDate")).unwrap_or_default(),
            ..Default::default()
        };
        if let Some(f) = b.get("folderId").and_then(Value::as_str).and_then(|id| folders.get(id)) {
            it.tags.push(f.clone());
        }
        let mut fields = Vec::new();
        let mut put = |label: &str, kind: &str, x: &Value, key: &str| {
            let val = s(x, key);
            if !val.is_empty() {
                fields.push(field(label, kind, val));
            }
        };
        match b.get("type").and_then(Value::as_u64).unwrap_or(1) {
            1 => {
                let l = &b["login"];
                it.kind = "login".into();
                it.username = s(l, "username");
                it.password = s(l, "password");
                it.totp = s(l, "totp");
                it.urls = l.get("uris").and_then(Value::as_array).map(|u| u.iter().map(|x| s(x, "uri")).filter(|u| !u.is_empty()).collect()).unwrap_or_default();
                let mut unreadable = Vec::new();
                for c in l.get("fido2Credentials").and_then(Value::as_array).into_iter().flatten() {
                    match bitwarden_passkey(c) {
                        Some(p) => it.passkeys.push(p),
                        None => unreadable.push(c.clone()),
                    }
                }
                // Kept as they were rather than lost (the export gets deleted after
                // importing), and in `extra`, which share links leave out.
                if !unreadable.is_empty() {
                    it.extra.insert("bitwarden_passkeys".into(), Value::Array(unreadable));
                }
            }
            2 => it.kind = "note".into(),
            3 => {
                let c = &b["card"];
                it.kind = "card".into();
                put("cardholder name", "text", c, "cardholderName");
                put("type", "card_type", c, "brand");
                put("number", "card_number", c, "number");
                put("verification number", "concealed", c, "code");
                let (m, y) = (s(c, "expMonth"), s(c, "expYear"));
                if !y.is_empty() {
                    fields.push(field("expiry date", "month_year", format!("{y}-{m:0>2}")));
                }
            }
            4 => {
                let i = &b["identity"];
                it.kind = "identity".into();
                for (label, key) in [
                    ("title", "title"), ("first name", "firstName"), ("middle name", "middleName"), ("last name", "lastName"),
                    ("company", "company"), ("email", "email"), ("phone", "phone"), ("username", "username"),
                    ("address", "address1"), ("address 2", "address2"), ("address 3", "address3"), ("city", "city"),
                    ("state", "state"), ("postal code", "postalCode"), ("country", "country"),
                    ("passport number", "passportNumber"), ("license number", "licenseNumber"),
                ] {
                    put(label, "text", i, key);
                }
                put("social security number", "concealed", i, "ssn");
            }
            5 => {
                let k = &b["sshKey"];
                it.kind = "ssh_key".into();
                put("private key", "ssh_key", k, "privateKey");
                put("public key", "text", k, "publicKey");
                put("fingerprint", "text", k, "keyFingerprint");
            }
            6 => {
                let a = &b["bankAccount"];
                it.kind = "bank".into();
                for (label, kind, key) in [
                    ("bank name", "text", "bankName"), ("name on account", "text", "nameOnAccount"), ("type", "menu", "accountType"),
                    ("routing number", "text", "routingNumber"), ("branch number", "text", "branchNumber"), ("account number", "concealed", "accountNumber"),
                    ("SWIFT", "text", "swiftCode"), ("IBAN", "concealed", "iban"), ("PIN", "concealed", "pin"), ("branch phone", "phone", "bankContactPhone"),
                ] {
                    put(label, kind, a, key);
                }
            }
            7 => {
                let d = &b["driversLicense"];
                it.kind = "driver_license".into();
                put("full name", "text", &full_name(d, &["firstName", "middleName", "lastName"]), "name");
                for (label, kind, key) in [
                    ("number", "text", "licenseNumber"), ("license class", "text", "licenseClass"), ("state", "text", "issuingState"), ("country", "text", "issuingCountry"),
                    ("issuing authority", "text", "issuingAuthority"), ("date of birth", "date", "dateOfBirth"), ("issued on", "date", "issueDate"), ("expiry date", "date", "expirationDate"),
                ] {
                    put(label, kind, d, key);
                }
            }
            8 => {
                let p = &b["passport"];
                it.kind = "passport".into();
                put("full name", "text", &full_name(p, &["givenName", "surname"]), "name");
                for (label, kind, key) in [
                    ("number", "text", "passportNumber"), ("type", "text", "passportType"),
                    ("issuing country", "text", "issuingCountry"), ("nationality", "text", "nationality"), ("national ID number", "concealed", "nationalIdentificationNumber"),
                    ("date of birth", "date", "dateOfBirth"), ("place of birth", "text", "birthPlace"), ("sex", "text", "sex"),
                    ("issuing authority", "text", "issuingAuthority"), ("issued on", "date", "issueDate"), ("expiry date", "date", "expirationDate"),
                ] {
                    put(label, kind, p, key);
                }
            }
            // A type from a later version: its details are kept as they were and counted (`unread`).
            _ => {
                it.kind = "note".into();
                it.extra.insert("bitwarden_item".into(), json!([b]));
            }
        }
        for f in b.get("fields").and_then(Value::as_array).into_iter().flatten() {
            let kind = match f.get("type").and_then(Value::as_u64) {
                Some(1) => "concealed",
                Some(2) => "boolean",
                _ => "text",
            };
            let val = f.get("value").map(|x| x.as_str().map(String::from).unwrap_or_else(|| if x.is_null() { String::new() } else { x.to_string() })).unwrap_or_default();
            fields.push(field(&s(f, "name"), kind, val));
        }
        if !fields.is_empty() {
            it.sections.push(Section { title: String::new(), fields });
        }
        it.password_history = b
            .get("passwordHistory")
            .and_then(Value::as_array)
            .map(|h| h.iter().map(|p| OldPassword { password: s(p, "password"), changed: 0 }).collect())
            .unwrap_or_default();
        items.push((it, vec![], new_item_id()));
    }
    Ok(vec![Imported { name: String::new(), items, handed: false }])
}

/// Bitwarden's base64url (it also reads standard base64, padded or not).
fn b64url(v: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(v.trim_end_matches('=').replace('+', "-").replace('/', "_")).ok()
}

/// One of Bitwarden's `login.fido2Credentials`: a credential id that is a UUID
/// or `b64.` + base64url, a base64url PKCS#8 key and user handle, and the
/// counter as a string.
fn bitwarden_passkey(c: &Value) -> Option<Passkey> {
    let id = s(c, "credentialId");
    let credential_id = match id.strip_prefix("b64.") {
        Some(b) => b64url(b)?,
        None if id.len() == 36 && [8, 13, 18, 23].iter().all(|&i| id.as_bytes()[i] == b'-') => {
            hex::decode(id.replace('-', "")).ok().filter(|b| b.len() == 16)?
        }
        None => return None,
    };
    let rp_id = s(c, "rpId");
    let private_key = b64url(&s(c, "keyValue"))?;
    if rp_id.is_empty() || credential_id.is_empty() || private_key.is_empty() {
        return None;
    }
    let counter = match c.get("counter") {
        Some(Value::String(n)) if !n.is_empty() => n.parse().ok()?,
        Some(Value::Number(n)) => u32::try_from(n.as_u64()?).ok()?,
        _ => 0,
    };
    Some(Passkey {
        rp_id,
        credential_id: B64(credential_id),
        user_handle: B64(b64url(&s(c, "userHandle"))?),
        user_name: s(c, "userName"),
        private_key: B64(private_key),
        counter,
        created: iso_ms(&s(c, "creationDate")).unwrap_or_default(),
        // Everything else (rpName, userDisplayName, discoverable, keyType, …), in our naming.
        extra: c
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| !v.is_null())
            .map(|(k, v)| {
                let snake: String = k.chars().flat_map(|c| if c.is_ascii_uppercase() { vec!['_', c.to_ascii_lowercase()] } else { vec![c] }).collect();
                let v = match (snake.as_str(), v.as_str()) {
                    ("discoverable", Some(b)) => Value::Bool(b.eq_ignore_ascii_case("true")),
                    _ => v.clone(),
                };
                (snake, v)
            })
            // Mapped above, or a Passkey field: a duplicate key would make the item unreadable.
            .filter(|(k, _)| !["credential_id", "key_value", "rp_id", "user_handle", "user_name", "private_key", "counter", "created", "creation_date"].contains(&k.as_str()))
            .collect(),
    })
}

// ---------- Credential Exchange (FIDO CXF 1.0) ----------

/// Our item kind for a CXF credential type; `None` for those that don't say
/// what the item is (notes, custom fields, …).
fn cxf_kind(t: &str) -> Option<&'static str> {
    Some(match t {
        "basic-auth" | "passkey" | "totp" => "login",
        "generated-password" => "password",
        "credit-card" => "card",
        "address" | "person-name" | "identity-document" => "identity",
        "api-key" => "api_credential",
        "ssh-key" => "ssh_key",
        "wifi" => "wifi",
        "passport" => "passport",
        "drivers-license" => "driver_license",
        _ => return None,
    })
}

/// The EditableField members of each credential type, in display order, with our labels.
const CXF_FIELDS: &[(&str, &[(&str, &str)])] = &[
    ("credit-card", &[("fullName", "cardholder name"), ("cardType", "type"), ("number", "number"), ("verificationNumber", "verification number"), ("pin", "PIN"), ("expiryDate", "expiry date"), ("validFrom", "valid from")]),
    ("address", &[("streetAddress", "address"), ("city", "city"), ("territory", "state"), ("postalCode", "postal code"), ("country", "country"), ("tel", "phone")]),
    ("person-name", &[("title", "honorific"), ("given", "first name"), ("givenInformal", "nickname"), ("given2", "middle name"), ("surnamePrefix", "surname prefix"), ("surname", "last name"), ("surname2", "second last name"), ("credentials", "credentials"), ("generation", "generation")]),
    ("api-key", &[("username", "other username"), ("key", "key"), ("keyType", "type"), ("url", "url"), ("validFrom", "valid from"), ("expiryDate", "expiry date")]),
    ("ssh-key", &[("creationDate", "created"), ("expiryDate", "expiry date"), ("keyGenerationSource", "generated by")]),
    ("wifi", &[("ssid", "network name"), ("passphrase", "wireless network password"), ("networkSecurityType", "security"), ("hidden", "hidden")]),
    ("drivers-license", &[("fullName", "full name"), ("licenseNumber", "number"), ("licenseClass", "class"), ("issuingAuthority", "issuing authority"), ("territory", "state"), ("country", "country"), ("birthDate", "date of birth"), ("issueDate", "issued on"), ("expiryDate", "expiry date")]),
    ("passport", &[("fullName", "full name"), ("passportNumber", "number"), ("passportType", "type"), ("issuingCountry", "issuing country"), ("nationality", "nationality"), ("nationalIdentificationNumber", "national ID number"), ("birthDate", "date of birth"), ("birthPlace", "place of birth"), ("sex", "sex"), ("issuingAuthority", "issuing authority"), ("issueDate", "issued on"), ("expiryDate", "expiry date")]),
    ("identity-document", &[("fullName", "full name"), ("documentNumber", "document number"), ("identificationNumber", "ID number"), ("issuingCountry", "issuing country"), ("nationality", "nationality"), ("birthDate", "date of birth"), ("birthPlace", "place of birth"), ("sex", "sex"), ("issuingAuthority", "issuing authority"), ("issueDate", "issued on"), ("expiryDate", "expiry date")]),
];

/// An EditableField (`{"fieldType": …, "value": …, "label": …}`) as a field,
/// or `None` when it's empty. Its own label wins over `label`.
fn cxf_field(x: &Value, label: &str) -> Option<Field> {
    let value = s(x, "value");
    if value.is_empty() {
        return None;
    }
    let kind = match s(x, "fieldType").as_str() {
        "concealed-string" => "concealed",
        "email" => "email",
        "date" => "date",
        "year-month" => "month_year",
        "boolean" => "boolean",
        _ => "text",
    };
    let own = own_label(&s(x, "label"));
    Some(field(if own.is_empty() { label } else { &own }, kind, value))
}

/// Percent-encoding for an `otpauth://` label or parameter.
fn pct(v: &str) -> String {
    v.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Unix milliseconds from CXF's Unix seconds. Google Password Manager writes a
/// negative time when it has none.
fn cxf_ms(x: &Value, k: &str) -> u64 {
    x.get(k).and_then(Value::as_f64).filter(|t| *t > 0.0).map(|t| (t * 1000.0) as u64).unwrap_or_default()
}

/// A CXF `passkey`: base64url credential id, user handle and PKCS#8 key. CXF
/// passkeys carry no counter (exporters leave out any with one), so it starts at 0.
fn cxf_passkey(c: &Value, created: u64) -> Option<Passkey> {
    let rp_id = s(c, "rpId");
    let credential_id = b64url(&s(c, "credentialId"))?;
    let private_key = b64url(&s(c, "key"))?;
    if rp_id.is_empty() || credential_id.is_empty() || private_key.is_empty() {
        return None;
    }
    let mut extra = serde_json::Map::new();
    if let Some(n) = c.get("userDisplayName").and_then(Value::as_str).filter(|n| !n.is_empty()) {
        extra.insert("user_display_name".into(), n.into());
    }
    if let Some(x) = c.get("fido2Extensions").filter(|x| !x.is_null()) {
        extra.insert("fido2_extensions".into(), x.clone());
    }
    // WebAuthn's user handle is 1 to 64 bytes.
    let user_handle = b64url(&s(c, "userHandle")).filter(|h| (1..=64).contains(&h.len()))?;
    Some(Passkey {
        rp_id,
        credential_id: B64(credential_id),
        user_handle: B64(user_handle),
        user_name: s(c, "username"),
        private_key: B64(private_key),
        counter: 0,
        created,
        extra,
    })
}

/// A CXF `totp` as a bare base32 secret, or an `otpauth://` URI when it isn't
/// SHA-1, 6 digits, 30 seconds or names an issuer or account. `None` for one
/// core can't compute (an unknown algorithm, 0 seconds, digits outside 6 to 10,
/// a number written `8.0` or `"8"`, a secret that isn't base32).
fn cxf_totp(c: &Value) -> Option<String> {
    // Spacing and padding go; anything else makes it another secret (or, as `&`, cuts the URI's).
    let secret: String = s(c, "secret").chars().filter(|c| !c.is_whitespace() && !matches!(c, '-' | '=')).collect::<String>().to_ascii_uppercase();
    if !secret.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let num = |k: &str, d: u64| match c.get(k) {
        None | Some(Value::Null) => Some(d),
        Some(v) => v.as_u64(),
    };
    let (digits, period) = (num("digits", 6)?, num("period", 30)?);
    let algo = match s(c, "algorithm").to_lowercase().as_str() {
        "" | "sha1" => "SHA1",
        "sha256" => "SHA256",
        "sha512" => "SHA512",
        _ => return None,
    };
    if secret.is_empty() {
        return None;
    }
    let (issuer, user) = (s(c, "issuer"), s(c, "username"));
    let spec = if (algo, digits, period, issuer.as_str(), user.as_str()) == ("SHA1", 6, 30, "", "") {
        secret
    } else {
        let label = [issuer.as_str(), user.as_str()].iter().filter(|x| !x.is_empty()).map(|x| pct(x)).collect::<Vec<_>>().join(":");
        let issuer = if issuer.is_empty() { String::new() } else { format!("&issuer={}", pct(&issuer)) };
        format!("otpauth://totp/{label}?secret={secret}&digits={digits}&period={period}&algorithm={algo}{issuer}")
    };
    // Digits, period or secret the item's code can't come from: kept unread instead.
    plaintext_core::tools::totp(&spec, 0).map(|_| spec)
}

/// A Credential Exchange Format export (FIDO CXF 1.0): the header with its
/// accounts, as Android's Credential Manager hands it over and the Apple apps
/// encode `ASExportedCredentialData`, or one account on its own (the shape
/// Bitwarden's importer reads, so files saved that way work too).
/// Everything goes into one vault; collections become tags. Credentials it
/// can't read (a passkey missing its key, a file, whose bytes CXF leaves out)
/// are kept as they were in the item's `extra.cxf_credentials`.
pub fn cxf(bytes: &[u8]) -> Result<Vec<Imported>, ImportError> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| err(format!("not JSON ({e})")))?;
    if let Some(major) = v.pointer("/version/major").and_then(Value::as_u64)
        && major != 1
    {
        return Err(err(format!("this is Credential Exchange version {major}, and only version 1 is supported")));
    }
    let accounts: Vec<&Value> = match v.get("accounts").and_then(Value::as_array) {
        Some(a) => a.iter().collect(),
        None if v.get("items").is_some_and(Value::is_array) => vec![&v],
        None => return Err(err("this isn't a Credential Exchange export")),
    };
    // (account id, item id) → the collections that list it, nested ones as
    // `Parent/Child`. A link can name an item in another account, so all of them first.
    let mut tags: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    // An account without an id (against the spec) keeps its links to itself.
    let id = |i: usize, a: &Value| match s(a, "id") {
        x if x.is_empty() => format!("\0{i}"),
        x => x,
    };
    for (i, a) in accounts.iter().enumerate() {
        let own = id(i, a);
        let mut stack: Vec<(&Value, String)> =
            a.get("collections").and_then(Value::as_array).into_iter().flatten().map(|c| (c, String::new())).collect();
        while let Some((c, parent)) = stack.pop() {
            let title = match s(c, "title") {
                t if t.is_empty() || parent.is_empty() => t,
                t => format!("{parent}/{t}"),
            };
            // Apple encodes it `subcollections`, the spec `subCollections`.
            let subs = c.get("subCollections").or_else(|| c.get("subcollections"));
            stack.extend(subs.and_then(Value::as_array).into_iter().flatten().map(|sc| (sc, if title.is_empty() { parent.clone() } else { title.clone() })));
            for l in c.get("items").and_then(Value::as_array).into_iter().flatten().filter(|l| !title.is_empty() && !s(l, "item").is_empty()) {
                let account = l.get("account").and_then(Value::as_str).map_or_else(|| own.clone(), String::from);
                tags.entry((account, s(l, "item"))).or_default().push(title.clone());
            }
        }
    }
    let mut items = Vec::new();
    for (i, a) in accounts.iter().enumerate() {
        let own = id(i, a);
        for x in a.get("items").and_then(Value::as_array).into_iter().flatten() {
            let mut it = cxf_item(x);
            if let Some(e) = a.get("extensions").filter(|e| e.as_array().is_some_and(|e| !e.is_empty())) {
                it.extra.insert("cxf_account_extensions".into(), e.clone());
            }
            // `get`, not `remove`: two items with one id (against the spec) both keep their tags.
            for t in tags.get(&(own.clone(), s(x, "id"))).into_iter().flatten() {
                if !it.tags.contains(t) {
                    it.tags.push(t.clone());
                }
            }
            items.push((it, vec![], new_item_id()));
        }
    }
    Ok(vec![Imported { name: String::new(), items, handed: false }])
}

fn cxf_item(x: &Value) -> Item {
    let mut creds: Vec<&Value> = x.get("credentials").and_then(Value::as_array).into_iter().flatten().collect();
    let mut it = Item {
        title: s(x, "title"),
        favorite: x.get("favorite").and_then(Value::as_bool).unwrap_or(false),
        created: cxf_ms(x, "creationAt"),
        updated: cxf_ms(x, "modifiedAt"),
        tags: x.get("tags").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter(|t| !t.is_empty()).map(String::from).collect(),
        ..Default::default()
    };
    let scope = x.get("scope");
    it.urls = scope.and_then(|s| s.get("urls")).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter(|u| !u.is_empty()).map(String::from).collect();
    for app in scope.and_then(|s| s.get("androidApps")).and_then(Value::as_array).into_iter().flatten() {
        let id = s(app, "bundleId");
        if !id.is_empty() {
            it.urls.push(format!("androidapp://{id}"));
        }
    }
    // Kept as written: what CXF has that our fields don't hold.
    if let Some(e) = x.get("extensions").filter(|e| e.as_array().is_some_and(|e| !e.is_empty())) {
        it.extra.insert("cxf_extensions".into(), e.clone());
    }
    if let Some(apps) = scope.and_then(|s| s.get("androidApps")).filter(|a| a.as_array().is_some_and(|a| a.iter().any(|app| app.as_object().is_some_and(|o| o.keys().any(|k| k != "bundleId"))))) {
        it.extra.insert("cxf_android_apps".into(), apps.clone());
    }
    // The first credential with a kind says what the item is.
    it.kind = creds.iter().find_map(|c| cxf_kind(&s(c, "type"))).unwrap_or("note").into();
    // Basic-auth first, so its username and password are the item's own
    // whatever the order; other secrets take the password only when it's free.
    creds.sort_by_key(|c| s(c, "type") != "basic-auth");
    // One with neither a username nor a password counts as absent.
    let basic = creds.iter().any(|c| s(c, "type") == "basic-auth" && ["username", "password"].iter().any(|k| c.get(*k).is_some_and(|f| !s(f, "value").is_empty())));
    let mut fields = Vec::new();
    let mut notes = Vec::new();
    let mut kept = Vec::new();
    for &c in &creds {
        let t = s(c, "type");
        match t.as_str() {
            "basic-auth" => {
                let get = |k: &str| c.get(k).map(|f| s(f, "value")).unwrap_or_default();
                let (u, p) = (get("username"), get("password"));
                if it.username.is_empty() && it.password.is_empty() {
                    (it.username, it.password) = (u, p);
                } else {
                    // Not "username" and "password", which name the item's own (`Item::field`).
                    fields.extend(c.get("username").and_then(|f| cxf_field(f, "")).map(|f| Field { label: "other username".into(), ..f }));
                    fields.extend(c.get("password").and_then(|f| cxf_field(f, "")).map(|f| Field { label: "other password".into(), kind: "concealed".into(), ..f }));
                }
            }
            "passkey" => match cxf_passkey(c, it.created) {
                Some(p) => it.passkeys.push(p),
                None => kept.push(c.clone()),
            },
            "totp" => match cxf_totp(c) {
                Some(t) if it.totp.is_empty() => it.totp = t,
                Some(t) => fields.push(field("one-time password", "otp", t)),
                None => kept.push(c.clone()),
            },
            "note" => notes.extend(c.get("content").map(|f| s(f, "value")).filter(|n| !n.is_empty())),
            "generated-password" => match s(c, "password") {
                p if p.is_empty() => {}
                p if it.password.is_empty() => it.password = p,
                p => fields.push(field("generated password", "concealed", p)),
            },
            "custom-fields" => {
                let list: Vec<Field> = c.get("fields").and_then(Value::as_array).into_iter().flatten().filter_map(|f| cxf_field(f, "field")).collect();
                if !list.is_empty() {
                    it.sections.push(Section { title: s(c, "label"), fields: list });
                }
            }
            _ => match CXF_FIELDS.iter().find(|(k, _)| *k == t) {
                Some((_, members)) => {
                    if t == "ssh-key" {
                        // CXF holds the PKCS#8 key as DER; the ssh_key field holds PEM, as 1Password's.
                        let Some(der) = b64url(&s(c, "privateKey")).filter(|d| !d.is_empty()) else {
                            kept.push(c.clone());
                            continue;
                        };
                        let b64 = base64::engine::general_purpose::STANDARD.encode(der);
                        let lines: Vec<&str> = b64.as_bytes().chunks(64).map(|l| std::str::from_utf8(l).expect("base64")).collect();
                        fields.push(field("private key", "ssh_key", format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", lines.join("\n"))));
                        for (k, label) in [("keyType", "key type"), ("keyComment", "comment")] {
                            fields.extend(Some(s(c, k)).filter(|v| !v.is_empty()).map(|v| field(label, "text", v)));
                        }
                    }
                    for (k, label) in members.iter() {
                        let Some(mut f) = c.get(*k).and_then(|f| cxf_field(f, label)) else { continue };
                        // Concealed in the spec, whatever the exporter wrote.
                        if matches!((t.as_str(), *k), ("credit-card", "verificationNumber" | "pin") | ("wifi", "passphrase") | ("api-key", "key")) {
                            f.kind = "concealed".into();
                        }
                        // The item's own username, password and URL where they're free.
                        match (t.as_str(), *k) {
                            ("credit-card", "number") => f.kind = "card_number".into(),
                            ("credit-card", "cardType") => f.kind = "card_type".into(),
                            // Not as a basic-auth login's password, even one it left empty.
                            ("wifi", "passphrase") | ("api-key", "key") if it.password.is_empty() && !basic => {
                                it.password = f.value;
                                continue;
                            }
                            // Not beside a basic-auth credential, which belongs to another login.
                            ("api-key", "username") if it.username.is_empty() && it.password.is_empty() && !basic => {
                                it.username = f.value;
                                continue;
                            }
                            ("api-key", "url") => {
                                it.urls.push(f.value);
                                continue;
                            }
                            _ => {}
                        }
                        fields.push(f);
                    }
                }
                // A file (its bytes aren't in CXF), a link to another item, or a type from a later version.
                None => kept.push(c.clone()),
            },
        }
    }
    if it.username.is_empty()
        && let Some(p) = it.passkeys.first()
    {
        it.username = p.user_name.clone();
    }
    // Apple's subtitle is the username; keep one that says more.
    if let Some(sub) = x.get("subtitle").and_then(Value::as_str).filter(|v| !v.is_empty() && *v != it.username) {
        it.extra.insert("cxf_subtitle".into(), sub.into());
    }
    it.notes = notes.join("\n\n");
    if !fields.is_empty() {
        it.sections.insert(0, Section { title: String::new(), fields });
    }
    // Kept rather than lost (the source may delete them after the move), and in
    // `extra`, which share links leave out.
    if !kept.is_empty() {
        it.extra.insert("cxf_credentials".into(), Value::Array(kept));
    }
    it
}

/// Items as an unencrypted Bitwarden JSON export, for leaving to any other manager.
pub fn to_bitwarden(items: &[&Item]) -> Value {
    let list: Vec<Value> = items
        .iter()
        .map(|i| {
            let fields: Vec<Value> = i
                .sections
                .iter()
                .flat_map(|s| &s.fields)
                // Hidden in Bitwarden, as these field types are in Plaintext.
                .map(|f| json!({"name": f.label, "value": f.value, "type": if matches!(f.kind.as_str(), "concealed" | "card_number" | "ssh_key") { 1 } else { 0 }}))
                .collect();
            // A note with login details goes out as a login, or they'd be lost.
            let note = i.kind == "note" && i.username.is_empty() && i.password.is_empty() && i.urls.is_empty() && i.totp.is_empty();
            let mut v = json!({"type": if note { 2 } else { 1 }, "name": i.title, "notes": i.notes, "favorite": i.favorite, "fields": fields});
            if !note {
                v["login"] = json!({"username": i.username, "password": i.password, "totp": i.totp, "uris": i.urls.iter().map(|u| json!({"uri": u, "match": null})).collect::<Vec<_>>()});
            }
            v
        })
        .collect();
    json!({"encrypted": false, "folders": [], "items": list})
}

// ---------- CSV ----------

/// RFC 4180 rows: quoted fields may hold commas, quotes ("") and newlines. A
/// quote inside an unquoted field is just a character (as most exporters mean
/// it), so one stray quote can't swallow the rows after it into one password.
fn csv_rows(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut cell) = (Vec::new(), Vec::new(), String::new());
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            (true, '"') => quoted = false,
            (true, c) => cell.push(c),
            (false, '"') if cell.is_empty() => quoted = true,
            (false, ',') => row.push(std::mem::take(&mut cell)),
            (false, '\r') => {}
            (false, '\n') => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            (false, c) => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
    rows
}

/// Whether `p` starts like an address: with a scheme, or with a host (a domain, an IPv4
/// address, `localhost`, or any name with a port).
fn is_address(p: &str) -> bool {
    let p = p.trim();
    if let Some((scheme, _)) = p.split_once("://") {
        return !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    }
    let host = p.split(['/', '?', '#']).next().unwrap_or_default();
    let (host, port) = match host.rsplit_once(':') {
        Some((h, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => (h, true),
        _ => (host, false),
    };
    if host.is_empty() || !host.chars().all(|c| c.is_alphanumeric() || "-._".contains(c)) {
        return false;
    }
    // `a,b.html` is a page of the address before it, not a site.
    let tld = |t: &str| t.starts_with("xn--") || (t.chars().count() > 1 && t.chars().all(char::is_alphabetic) && !["html", "htm", "php", "asp", "aspx", "jsp", "pdf", "jpg", "png"].contains(&t));
    let domain = host.rsplit_once('.').is_some_and(|(name, t)| !name.is_empty() && tld(t));
    port || domain || host == "localhost" || host.parse::<std::net::Ipv4Addr>().is_ok()
}

/// Bitwarden's `login_uri`: an item's addresses joined with commas, which an address may
/// hold itself. What follows a comma is the next one when it starts like one.
fn bitwarden_uris(cell: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for piece in cell.split(',') {
        match out.last_mut() {
            Some(last) if !is_address(piece) => {
                last.push(',');
                last.push_str(piece);
            }
            _ => out.push(piece.trim().into()),
        }
    }
    out.retain(|u| !u.is_empty());
    out
}

const HTML: [(&str, &str); 3] = [("&lt;", "<"), ("&gt;", ">"), ("&amp;", "&")];

/// Whether LastPass wrote the file as HTML does, with `&amp;`, `&lt;` and `&gt;` for `&`,
/// `<` and `>`, which its browser extension did for years. One that has any of them as it
/// is wasn't written that way, so what looks like HTML in it is somebody's password.
fn is_html(text: &str) -> bool {
    let rest = HTML.iter().fold(text.to_string(), |t, (html, _)| t.replace(html, ""));
    rest.len() < text.len() && !rest.contains(['&', '<', '>'])
}

/// The package in the address Chrome saves an Android app's password under,
/// `android://<hash>@<package>/`.
fn android_package(url: &str) -> Option<&str> {
    url.strip_prefix("android://")?.split_once('@')?.1.split('/').next().filter(|p| !p.is_empty())
}

/// A password as the file has it: spaces around one are part of it.
fn secret(cell: Option<&String>) -> String {
    cell.filter(|c| !c.trim().is_empty()).cloned().unwrap_or_default()
}

/// Milliseconds from a CSV's date: ISO 8601, or Unix seconds or milliseconds.
fn csv_ms(v: &str) -> u64 {
    iso_ms(v).or_else(|| v.parse::<u64>().ok().map(|n| if n < 100_000_000_000 { n * 1000 } else { n })).unwrap_or_default()
}

/// Keeper's CSV, which has no header: folder, title, login, password, website, notes and
/// shared folder, then a label and a value per custom field, so an odd number of cells.
/// Enpass's has none either, but a title and then a label and a value per field, with a
/// `*` before the secret ones, and mSecure's has `<label>|<number>|<value>`: read as
/// Keeper's, their passwords would end up as tags.
fn is_keeper(rows: &[Vec<String>]) -> bool {
    let secret_label = |c: &String| c.strip_prefix('*').is_some_and(|l| l.starts_with(char::is_alphabetic));
    let coded = |c: &String| c.split('|').nth(1).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let others = rows.iter().filter(|r| r.iter().skip(1).step_by(2).any(secret_label) || r.iter().any(coded)).count();
    let site = |c: &str| is_address(c) || (c.contains('/') && !c.contains('|') && !c.trim().contains(char::is_whitespace));
    let sites: Vec<&str> = rows.iter().filter_map(|r| r.get(4)).map(String::as_str).filter(|c| !c.trim().is_empty()).collect();
    rows.iter().all(|r| r.len() >= 7 && r.len() % 2 == 1)
        && others * 2 < rows.len()
        // A header we don't know has a name there, where the rows under it may have addresses.
        && rows.first().is_some_and(|r| r[4].trim().is_empty() || site(&r[4]))
        && sites.iter().filter(|c| site(c)).count() * 2 >= sites.len()
}

fn keeper(rows: &[Vec<String>]) -> Vec<Imported> {
    let items = rows.iter().map(|r| {
        let get = |i: usize| r.get(i).map(|c| c.trim().to_string()).unwrap_or_default();
        let mut it = Item { title: get(1), username: get(2), password: secret(r.get(3)), notes: get(5), ..Default::default() };
        it.kind = if it.username.is_empty() && it.password.is_empty() { "note".into() } else { "login".into() };
        it.urls.extend(Some(get(4)).filter(|u| !u.is_empty()));
        for folder in [get(0), get(6)].map(|f| f.replace('\\', "/")) {
            if !folder.is_empty() && !it.tags.contains(&folder) {
                it.tags.push(folder);
            }
        }
        let mut fields = Vec::new();
        for pair in r.get(7..).unwrap_or_default().chunks(2) {
            let (label, value) = match pair {
                [l, v] => (l.trim(), v.trim()),
                _ => ("", pair[0].trim()),
            };
            if value.is_empty() {
                continue;
            }
            let otp = label == "TFC:Keeper" || value.starts_with("otpauth://");
            if otp && it.totp.is_empty() {
                it.totp = value.into();
            } else {
                let label = if label.is_empty() { "field".into() } else { own_label(label) };
                fields.push(field(&label, if otp { "otp" } else { "concealed" }, value));
            }
        }
        if !fields.is_empty() {
            it.sections.push(Section { title: String::new(), fields });
        }
        (it, vec![], new_item_id())
    });
    vec![Imported { name: String::new(), items: items.collect(), handed: false }]
}

/// A CSV export from 1Password, Bitwarden, Chrome, Firefox, Safari, LastPass, Dashlane,
/// Keeper, KeePass, KeePassXC or anything with recognizable headers (title/name,
/// username, password, url, notes, totp). What's in any other column becomes a field of
/// its item, concealed, since the CSV doesn't say which are secret.
pub fn csv(text: &str) -> Result<Vec<Imported>, ImportError> {
    let rows = csv_rows(text);
    let (header, body) = rows.split_first().ok_or_else(|| err("the file is empty"))?;
    let h: Vec<String> = header.iter().map(|c| c.trim().to_lowercase().replace([' ', '-'], "_")).collect();
    let col = |names: &[&str]| names.iter().find_map(|n| h.iter().position(|c| c == n));
    // KeePass 2's own CSV says Account, Login Name, Web Site and Comments.
    let title = col(&["title", "name", "account"]);
    // Dashlane's cards often have only the holder's name.
    let holder = col(&["account_name"]);
    let user = col(&["username", "login_username", "user", "login", "email", "login_name"]);
    let pass = col(&["password", "login_password", "pwd"]);
    let url = col(&["url", "login_uri", "website", "uri", "origin_url", "web_site", "website_address"]);
    let notes = col(&["notes", "note", "extra", "comment", "comments"]);
    let totp = col(&["otpauth", "totp", "login_totp", "otp", "otp_auth", "otpurl", "otpsecret"]);
    let tags = col(&["tags", "folder", "grouping", "category", "collections"]);
    // KeePassXC's Group is the path from the database's root group ("Root/Work/Email"), whatever it's called:
    // what's below the root is the tag, so entries in the root itself get none.
    let group = col(&["group"]);
    // Bitwarden's custom fields: "name: value" lines. The CSV doesn't say which
    // are secret, so they all come in concealed.
    let custom = col(&["fields"]);
    let fav = col(&["favorite", "fav"]);
    let archived = col(&["archived", "archiveddate"]);
    let created = col(&["created", "timecreated", "createtime"]);
    let updated = col(&["last_modified", "timepasswordchanged", "modifytime"]);
    let used = [title, user, pass, url, notes, totp, tags, group, custom, fav, archived, created, updated];
    // A cell of an item called Password isn't a header: one has two names we know, or it isn't Keeper's.
    let found = pass.is_some() || notes.is_some();
    if !(found && used.iter().flatten().filter(|i| **i < 7).count() > 1) && is_keeper(&rows) {
        return Ok(keeper(&rows));
    }
    if !found {
        return Err(err("couldn't find a password or notes column in the header"));
    }
    // LastPass's own: nothing else calls them these.
    let lastpass = h.iter().any(|c| c == "grouping") && h.iter().any(|c| c == "extra");
    let html = lastpass && is_html(text);
    let plain = |cell: String| if html { HTML.iter().fold(cell, |c, (html, is)| c.replace(html, is)) } else { cell };
    let bitwarden = url.is_some_and(|i| h[i] == "login_uri");
    // Typed by hand with a space after each comma, which then belongs to no password.
    let spaced = header.len() > 1 && header[1..].iter().all(|c| c.starts_with(' '));
    let get = |r: &Vec<String>, i: Option<usize>| plain(i.and_then(|i| r.get(i)).map(|s| s.trim().to_string()).unwrap_or_default());
    let yes = |v: String| !matches!(v.to_lowercase().as_str(), "" | "0" | "false" | "no");
    let mut items = Vec::new();
    for r in body {
        let mut title_v = get(r, title);
        let url_v = get(r, url);
        // What LastPass writes for a secure note.
        let mut urls = if url_v.is_empty() || (lastpass && url_v == "http://sn") { vec![] } else if bitwarden { bitwarden_uris(&url_v) } else { vec![url_v] };
        for u in &mut urls {
            if let Some(app) = android_package(u).map(String::from) {
                // Chrome names it after the address, hash and all.
                if title_v.contains(&format!("@{app}")) {
                    title_v.clear();
                }
                *u = format!("androidapp://{app}");
            }
        }
        let mut tags_v = get(r, tags);
        if lastpass {
            tags_v = if tags_v == "(none)" { String::new() } else { tags_v.replace('\\', "/") };
        }
        let mut it = Item {
            kind: if get(r, pass).is_empty() && get(r, user).is_empty() { "note".into() } else { "login".into() },
            title: title_v,
            username: get(r, user),
            password: if spaced { get(r, pass) } else { plain(secret(pass.and_then(|i| r.get(i)))) },
            notes: get(r, notes),
            totp: get(r, totp),
            favorite: matches!(get(r, fav).to_lowercase().as_str(), "1" | "true" | "yes"),
            // Bitwarden's is a date, 1Password's true or false.
            archived: yes(get(r, archived)),
            created: csv_ms(&get(r, created)),
            updated: csv_ms(&get(r, updated)),
            urls,
            tags: tags_v.split([',', ';']).map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect(),
            ..Default::default()
        };
        if let Some((_, g)) = get(r, group).split_once('/')
            && !g.trim().is_empty()
            && !it.tags.iter().any(|t| t == g.trim())
        {
            it.tags.push(g.trim().to_string());
        }
        if it.title.is_empty() {
            it.title = get(r, holder);
        }
        if it.title.is_empty() {
            let url_v = it.urls.first().map_or("", String::as_str);
            it.title = url_v.split("//").nth(1).unwrap_or(url_v).split('/').next().unwrap_or_default().to_string();
        }
        let mut fields: Vec<Field> = get(r, custom)
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                let (k, v) = l.split_once(':').unwrap_or(("field", l));
                field(k.trim(), "concealed", v.trim().to_string())
            })
            .collect();
        for i in (0..r.len()).filter(|i| !used.contains(&Some(*i))) {
            let (name, value) = (h.get(i).map_or("", String::as_str), get(r, Some(i)));
            let kind = match name {
                // The exporter's own bookkeeping.
                "reprompt" | "icon" | "guid" | "httprealm" | "formactionorigin" | "timelastused" => continue,
                "type" if ["login", "note", "password"].contains(&value.as_str()) => continue,
                "username2" | "username3" => "text",
                "email" => "email",
                _ => "concealed",
            };
            if !value.is_empty() {
                fields.push(field(&if name.is_empty() { "field".into() } else { own_label(header[i].trim()) }, kind, value));
            }
        }
        if !fields.is_empty() {
            it.sections.push(Section { title: String::new(), fields });
        }
        items.push((it, vec![], new_item_id()));
    }
    Ok(vec![Imported { name: String::new(), items, handed: false }])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn csv_stray_quotes_and_bitwarden_fields() {
        // A quote in an unquoted cell is just a character, not the start of a
        // quoted run that swallows the next rows into one password.
        let t = "name,url,username,password\nA,https://a.example,alice,pa\"ss1\nB,https://b.example,bob,secret-b\nC,,carol,\"ok,2\"\n";
        let items = &csv(t).unwrap()[0].items;
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].0.password, "pa\"ss1");
        assert_eq!(items[2].0.password, "ok,2");
        let bw = "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\n,,login,Bank PIN,,\"PIN: 4831\nSecurity answer: tuesday\",0,https://bank.example,me,pw,\n";
        let it = &csv(bw).unwrap()[0].items[0].0;
        assert_eq!(it.field("PIN"), Some("4831"));
        assert_eq!(it.field("Security answer"), Some("tuesday"));
        assert_eq!(it.sections[0].fields[0].kind, "concealed");
    }

    #[test]
    fn csv_from_keepassxc() {
        // KeePassXC's "Export to CSV" header, which the apps offer for KeePass.
        let t = "\"Group\",\"Title\",\"Username\",\"Password\",\"URL\",\"Notes\",\"TOTP\",\"Icon\",\"Last Modified\",\"Created\"\n\"Root\",\"Mail\",\"me@example.com\",\"s3cret\",\"https://mail.example\",\"a note\",\"otpauth://totp/x?secret=JBSWY3DPEHPK3PXP\",\"0\",\"2026-01-01T00:00:00Z\",\"2026-01-01T00:00:00Z\"\n";
        let it = &csv(t).unwrap()[0].items[0].0;
        assert_eq!((it.title.as_str(), it.username.as_str(), it.password.as_str()), ("Mail", "me@example.com", "s3cret"));
        assert_eq!(it.urls, ["https://mail.example"]);
        assert_eq!(it.notes, "a note");
        assert!(it.totp.starts_with("otpauth://"));
        assert!(it.tags.is_empty(), "the root group is no tag");
        let nested = format!("{}\"Passwords/Work/Ops\",\"VPN\",\"me\",\"pw\",\"\",\"\",\"\",\"0\",\"\",\"\"\n", t);
        assert_eq!(csv(&nested).unwrap()[0].items[1].0.tags, ["Work/Ops"], "below a renamed root, as a nested tag");
    }

    #[test]
    fn csv_from_keepass2() {
        // KeePass 2's own "KeePass CSV (1.x)" export.
        let t = "\"Account\",\"Login Name\",\"Password\",\"Web Site\",\"Comments\"\n\"Mail\",\"me@example.com\",\"s3cret\",\"https://mail.example\",\"a note\"\n";
        let it = &csv(t).unwrap()[0].items[0].0;
        assert_eq!((it.title.as_str(), it.username.as_str(), it.password.as_str()), ("Mail", "me@example.com", "s3cret"));
        assert_eq!(it.urls, ["https://mail.example"]);
        assert_eq!(it.notes, "a note");
    }

    #[test]
    fn csv_from_bitwarden() {
        let t = "folder,favorite,type,name,notes,fields,reprompt,archivedDate,login_uri,login_username,login_password,login_totp\n\
                 ,,login,Two sites,,,0,2026-01-02T03:04:05.000Z,\"https://a.example/x,y?q=1,2,https://b.example,c.example/login,android://h@com.d/,192.168.1.1:8006,localhost/a,b.html, b c\",me,pw,\n\
                 ,,note,Kept,hello,,0,,,,,\n";
        let items = &csv(t).unwrap()[0].items;
        assert_eq!(items[0].0.urls, ["https://a.example/x,y?q=1,2", "https://b.example", "c.example/login", "androidapp://com.d", "192.168.1.1:8006", "localhost/a,b.html, b c"], "a comma in an address stays in it");
        assert!(items[0].0.archived && !items[1].0.archived);
        assert!(items.iter().all(|(i, ..)| i.sections.is_empty()), "nothing of its own bookkeeping");
        assert_eq!((items[1].0.kind.as_str(), items[1].0.urls.len()), ("note", 0));
        let op = "Title,Url,Username,Password,OTPAuth,Favorite,Archived,Tags,Notes\nA,,me,pw,,false,true,,\nB,,me,pw,,false,false,,\n";
        assert_eq!(csv(op).unwrap()[0].items.iter().map(|(i, ..)| i.archived).collect::<Vec<_>>(), [true, false]);
    }

    /// The header and the first row are a real export's (Proton Pass's importer test data).
    #[test]
    fn csv_from_dashlane() {
        let t = "username,username2,username3,title,password,note,url,category,otpUrl\n\
                 john,john2,,With a code,pass,,,Finance,otpauth://totp/?secret=RL3FRZ5V3EBM7T4ZMGJWGO43MQSTTMIT&algorithm=SHA1&digits=6&period=30&lock=false\n";
        let it = &csv(t).unwrap()[0].items[0].0;
        assert_eq!((it.username.as_str(), it.field("username2"), it.tags[0].as_str()), ("john", Some("john2"), "Finance"));
        assert_eq!((it.sections[0].fields.len(), it.sections[0].fields[0].kind.as_str()), (1, "text"));
        assert!(plaintext_core::tools::totp(&it.totp, 59).is_some(), "core computes the code");
        let card = csv("type,account_name,account_holder,cc_number,code,expiration_month,expiration_year,routing_number,account_number,country,issuing_bank,note,name\npayment_card,JOHN DOE,,4111111111111111,100,03,2023,,,US,,,\n").unwrap();
        let card = &card[0].items[0].0;
        assert_eq!((card.kind.as_str(), card.title.as_str(), card.field("cc_number")), ("note", "JOHN DOE", Some("4111111111111111")));
        assert!(card.sections[0].fields.iter().all(|f| f.kind == "concealed"));
        let old = csv(&t.replace("otpUrl", "otpSecret")).unwrap();
        assert!(old[0].items[0].0.totp.starts_with("otpauth://"));
    }

    #[test]
    fn csv_keeps_columns_it_doesnt_know() {
        let t = "Name,Password,Email,Username,PIN Code,Title,Icon,,Password\nn,pw,a@b.example,me,1234,Bank,7,loose,second,past the header\n";
        let it = &csv(t).unwrap()[0].items[0].0;
        assert_eq!((it.title.as_str(), it.username.as_str(), it.password.as_str()), ("Bank", "me", "pw"));
        let fields: Vec<_> = it.sections[0].fields.iter().map(|f| (f.label.as_str(), f.kind.as_str(), f.value.as_str())).collect();
        assert_eq!(fields, [("Name", "concealed", "n"), ("Email", "email", "a@b.example"), ("PIN Code", "concealed", "1234"), ("field", "concealed", "loose"), ("other password", "concealed", "second"), ("field", "concealed", "past the header")]);
        let ff = "\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\",\"guid\",\"timeCreated\",\"timeLastUsed\",\"timePasswordChanged\"\n\"https://a.example\",\"me\",\"pw\",,\"https://a.example\",\"{29b6}\",\"1679064121003\",\"1683045281725\",\"1679064140519\"\n";
        let it = &csv(ff).unwrap()[0].items[0].0;
        assert_eq!((it.sections.len(), it.created, it.updated), (0, 1_679_064_121_003, 1_679_064_140_519));
    }

    /// Rows as Keeper writes them (Bitwarden's importer test data).
    #[test]
    fn csv_from_keeper() {
        let t = r#""","Plain","john@example.com","pw","","These are some notes.",""
"Foo\Baz","Bar 2","john2@example.com","pw2","https://another.example.com/","","","Account ID","23456","TFC:Keeper","otpauth://totp/Amazon:me@company.com?secret=JBSWY3DPEHPK3PXP&issuer=Amazon&algorithm=SHA1&digits=6&period=30","Password","other one"
"","Passport","","","","","Shared\Ids","Passport Number","1234567890","Empty",""
"#;
        let v = csv(t).unwrap();
        let items: Vec<&Item> = v[0].items.iter().map(|(i, ..)| i).collect();
        assert_eq!((items[0].title.as_str(), items[0].username.as_str(), items[0].password.as_str(), items[0].notes.as_str()), ("Plain", "john@example.com", "pw", "These are some notes."), "the first row is an item");
        assert!(items[0].tags.is_empty() && items[0].urls.is_empty() && items[0].sections.is_empty());
        assert_eq!((items[1].tags[0].as_str(), items[1].urls[0].as_str(), items[1].field("Account ID")), ("Foo/Baz", "https://another.example.com/", Some("23456")));
        assert!(plaintext_core::tools::totp(&items[1].totp, 59).is_some());
        assert_eq!((items[1].password.as_str(), items[1].field("other password")), ("pw2", Some("other one")));
        assert_eq!((items[2].kind.as_str(), items[2].tags[0].as_str(), items[2].field("Passport Number"), items[2].sections[0].fields.len()), ("note", "Shared/Ids", Some("1234567890"), 1));
        assert!(csv("a,b,c,d,e,f,g\n1,2,3,4,5,6,7\n").is_err(), "another file whose header says nothing isn't Keeper's");
        assert!(csv("Site,Label,User,Secret,Link,Memo,X\nA,B,me,pw,https://a.example,,\n").is_err(), "nor one with addresses under it");
        // Whatever the first row holds: an address on the network, or a name a header has.
        let first = csv("Work,Password,admin, pw ,intranet/login,,\n,Mail,me,pw2,https://b.example,,\n").unwrap();
        assert_eq!((first[0].items.len(), first[0].items[0].0.title.as_str(), first[0].items[0].0.password.as_str()), (2, "Password", " pw "));
        assert_eq!(csv("Title,Username,Password,Notes,E.mail,Url,Tags\nA,me,pw,,a@b.example,https://a.example,\n").unwrap()[0].items[0].0.password, "pw");
    }

    /// Enpass's and mSecure's CSVs have no header either (Bitwarden's importer test data).
    #[test]
    fn csv_not_keepers() {
        for t in [
            "Amazon,Username,bob,E-mail,,*Password,hunter2,Website,https://www.amazon.com,One-time code,\n",
            "Booking,Username,,E-mail,rwilson@gmail.example,*Password,MyPassWordHere,Website,https://account.booking.com\nVisa,Cardholder,John Doe,*Number,,Type,Visa\n",
            "SomeSite,Username,someuser,*Password,somepass,One-time code,TOTP_SEED_VALUE\n",
            "Amazon,Username,bob,E-mail,,*Password,hunter2,Website,https://www.amazon.com\nMe,First name,Bob,Last name,,Phone,555,Fax,\n",
            "Bank|1,Login,,,Website|2|https://bank.com/login,Username|7|bob,Password|8|hunter2\n",
            "Bank|1,Login,,,,Username|7|bob,Password|8|hunter2\n",
            "Bitwarden|810974637,Login,,,Website|2|bitwarden.com,Username|7|bitwarden user,Password|8|bitpassword\n",
        ] {
            assert!(csv(t).is_err(), "{t}");
        }
    }

    #[test]
    fn csv_from_lastpass() {
        let t = "url,username,password,totp,extra,name,grouping,fav\n\
                 https://a.example/?a=1&amp;b=2,me, a&amp;b&lt;c&gt;&amp;lt; ,,,A,Work\\Ops,1\n\
                 http://sn,,,,R&amp;D,A note,(none),0\n";
        let items = &csv(t).unwrap()[0].items;
        let (a, n) = (&items[0].0, &items[1].0);
        assert_eq!((a.password.as_str(), a.urls[0].as_str(), a.tags[0].as_str(), a.favorite), (" a&b<c>&lt; ", "https://a.example/?a=1&b=2", "Work/Ops", true));
        assert_eq!((n.kind.as_str(), n.title.as_str(), n.notes.as_str(), n.urls.len(), n.tags.len()), ("note", "A note", "R&D", 0, 0));
        let raw = csv("url,username,password,totp,extra,name,grouping,fav\nhttps://a.example/?a=1&b=2,me,x&lt;y,,,A,,0\n").unwrap();
        assert_eq!(raw[0].items[0].0.password, "x&lt;y", "the file has a & as it is, so it isn't written as HTML");
        assert_eq!(csv("name,url,username,password\nx,http://sn,me,a&amp;b\n").unwrap()[0].items[0].0.password, "a&amp;b", "only LastPass's");
        assert_eq!(csv("Title, Username, Password\nA, me, pw\n").unwrap()[0].items[0].0.password, "pw", "spaces after every comma");
    }

    #[test]
    fn csv_android_apps_from_chrome() {
        let t = "name,url,username,password,note\n,android://N2H9Mnd-_w==@com.xyz.app/,me,pw,\nN2H9Mnd-_w==@com.xyz.app,android://N2H9Mnd-_w==@com.xyz.app/,me,pw,\nMy app,android://N2H9Mnd-_w==@com.xyz.app,me,pw,\nodd,android://com.xyz.app,me,pw,\n";
        let got: Vec<_> = csv(t).unwrap()[0].items.iter().map(|(i, ..)| (i.title.clone(), i.urls[0].clone())).collect();
        let want = [("com.xyz.app", "androidapp://com.xyz.app"), ("com.xyz.app", "androidapp://com.xyz.app"), ("My app", "androidapp://com.xyz.app"), ("odd", "android://com.xyz.app")];
        assert_eq!(got, want.map(|(a, b)| (a.to_string(), b.to_string())));
    }

    /// Bitwarden's own templates for its newer kinds of item, and one from a later version.
    #[test]
    fn bitwarden_newer_items() {
        let json = r#"{"encrypted":false,"items":[
          {"type":6,"name":"Acme","archivedDate":"2026-01-02T03:04:05.000Z","notes":"n","bankAccount":{"bankName":"Acme Bank","nameOnAccount":"John Doe","accountType":"checking","accountNumber":"000123456789","routingNumber":"000000000","branchNumber":"000","pin":"1234","swiftCode":"ACMEUS33","iban":"GB00ACME12345600000001","bankContactPhone":"1-800-123-4567"}},
          {"type":7,"name":"License","archivedDate":null,"driversLicense":{"firstName":"Jane","middleName":"A.","lastName":"Smith","dateOfBirth":"1990-01-15","licenseNumber":"D12345678","issuingCountry":"US","issuingState":"CA","issueDate":"2020-06-01","expirationDate":"2028-06-01","issuingAuthority":"California DMV","licenseClass":"C"}},
          {"type":8,"name":"Passport","passport":{"surname":"Smith","givenName":"Jane","dateOfBirth":"1990-01-15","sex":"F","birthPlace":"Los Angeles, CA","nationality":"USA","issuingCountry":"US","passportNumber":"A12345678","passportType":"P","nationalIdentificationNumber":"123-45-6789","issuingAuthority":"U.S. Department of State","issueDate":"2020-06-01","expirationDate":"2030-06-01"}},
          {"type":9,"name":"Later","spaceship":{"key":"secret"}}]}"#;
        let v = bitwarden(json.as_bytes()).unwrap();
        let items: Vec<&Item> = v[0].items.iter().map(|(i, ..)| i).collect();
        assert_eq!(items.iter().map(|i| i.kind.as_str()).collect::<Vec<_>>(), ["bank", "driver_license", "passport", "note"]);
        assert_eq!(items.iter().map(|i| i.archived).collect::<Vec<_>>(), [true, false, false, false]);
        assert_eq!((items[0].field("account number"), items[0].field("IBAN"), items[0].sections[0].fields.len()), (Some("000123456789"), Some("GB00ACME12345600000001"), 10));
        assert_eq!((items[1].field("full name"), items[1].field("number"), items[1].sections[0].fields.len()), (Some("Jane A. Smith"), Some("D12345678"), 9));
        assert_eq!((items[2].field("full name"), items[2].field("expiry date"), items[2].sections[0].fields.len()), (Some("Jane Smith"), Some("2030-06-01"), 12));
        assert_eq!((unread(&v), items[3].extra["bitwarden_item"][0]["spaceship"]["key"].as_str()), (1, Some("secret")), "kept, and counted");
        assert!(items[3].shareable().extra.is_empty(), "never in share links");
    }

    #[test]
    fn bitwarden_zip_with_attachments() {
        let zip = |titles: &[&str], files: &[&str]| {
            let mut buf = std::io::Cursor::new(Vec::new());
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            let items: Vec<Value> = titles.iter().map(|t| json!({"type": 2, "name": t})).collect();
            z.start_file("data.json", o).unwrap();
            z.write_all(json!({"encrypted": false, "items": items}).to_string().as_bytes()).unwrap();
            z.add_directory("attachments/", o).unwrap();
            for f in files {
                if f.ends_with('/') {
                    z.add_directory(format!("attachments/{f}"), o).unwrap();
                } else {
                    z.start_file(format!("attachments/{f}"), o).unwrap();
                    z.write_all(f.as_bytes()).unwrap();
                }
            }
            z.finish().unwrap();
            buf.into_inner()
        };
        // Each item as its title, kind and files.
        let read = |titles: &[&str], files: &[&str]| -> Vec<(String, String, Vec<String>)> {
            let v = Format::Bitwarden.parse(&zip(titles, files)).unwrap();
            v[0].items.iter().map(|(i, f, _)| (i.title.clone(), i.kind.clone(), f.iter().map(|(n, b)| format!("{n}={}", String::from_utf8_lossy(b))).collect())).collect()
        };
        let row = |t: &str, k: &str, f: &[&str]| (t.to_string(), k.to_string(), f.iter().map(|f| f.to_string()).collect::<Vec<_>>());
        assert_eq!(
            read(&["A: \"b\"", "Plain", ""], &["A_ _b_/", "A_ _b_/x.txt", "A_ _b_/y.txt", "/z.txt"]),
            [row("A: \"b\"", "note", &["x.txt=A_ _b_/x.txt", "y.txt=A_ _b_/y.txt"]), row("Plain", "note", &[]), row("", "note", &["z.txt=/z.txt"])]
        );
        assert_eq!(read(&["X", "X"], &["X/a", "X_1/b"]), [row("X", "note", &["a=X/a"]), row("X", "note", &["b=X_1/b"])], "both have some: in order");
        assert_eq!(read(&["X", "X"], &["X/", "X_1/b"])[1], row("X", "note", &["b=X_1/b"]), "the first's couldn't be downloaded");
        assert_eq!(read(&["X", "X"], &["X/a"])[2], row("X", "document", &["a=X/a"]), "either's, so neither");
        assert_eq!(read(&["X"], &["X/a", "X_1/b"])[1..], [row("X", "document", &["a=X/a"]), row("X_1", "document", &["b=X_1/b"])], "one of them is an item that isn't in the file");
        assert_eq!(read(&["X", "X_1"], &["X/a", "X_1/", "X_1/b", "X_1/dir.d/"]), [row("X", "note", &["a=X/a"]), row("X_1", "note", &["b=X_1/b"])]);
        assert_eq!(read(&["X", "X", "X_1"], &["X/a", "X_1/b"])[3..], [row("X", "document", &["a=X/a"]), row("X_1", "document", &["b=X_1/b"])]);
        assert_eq!(read(&["Y"], &["Gone/a"])[1], row("Gone", "document", &["a=Gone/a"]), "never lost");
        assert_eq!(bitwarden(&onepux_zip("{}")).err().unwrap().0, "no data.json in the .zip file");
    }

    #[test]
    fn onepux_is_capped_and_names_are_safe() {
        use std::io::Write;
        let mut buf = Vec::new();
        {
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("export.data", o).unwrap();
            z.write_all(br#"{"accounts":[{"vaults":[{"attrs":{"name":"V"},"items":[{"createdAt":18446744073709551615,"overview":{"title":"t"},"details":{"documentAttributes":{"documentId":"d1"}}}]}]}]}"#).unwrap();
            z.start_file("files/d1__../../evil.plist", o).unwrap();
            z.write_all(b"x").unwrap();
            z.finish().unwrap();
        }
        let got = onepux(&buf).unwrap();
        let (it, files, _) = &got[0].items[0];
        assert_eq!(it.created, u64::MAX, "no overflow panic");
        assert_eq!(files[0].0, "evil.plist");
        // Many big entries add up: refused before they fill memory.
        let mut big = Vec::new();
        {
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut big));
            let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            z.start_file("export.data", o).unwrap();
            z.write_all(b"{}").unwrap();
            let chunk = vec![0u8; 1 << 20];
            for n in 0..3 {
                z.start_file(format!("files/d{n}__f{n}"), o).unwrap();
                for _ in 0..4 {
                    z.write_all(&chunk).unwrap();
                }
            }
            z.finish().unwrap();
        }
        assert!(onepux(&big).is_err());
    }

    #[test]
    fn csv_formats() {
        let chrome = "name,url,username,password,note\nexample.com,https://example.com/login,me@x.com,\"p,a\"\"ss\",\"multi\nline\"\n";
        let v = csv(chrome).unwrap();
        let it = &v[0].items[0].0;
        assert_eq!((it.title.as_str(), it.password.as_str(), it.notes.as_str()), ("example.com", "p,a\"ss", "multi\nline"));
        let op = "Title,Url,Username,Password,OTPAuth,Favorite,Archived,Tags,Notes\nGitHub,https://github.com,me,pw,otpauth://totp/x?secret=ABC,true,false,\"dev,work\",\n";
        let it = &csv(op).unwrap()[0].items[0].0;
        assert_eq!((it.totp.as_str(), it.favorite, it.tags.len()), ("otpauth://totp/x?secret=ABC", true, 2));
        let bw = "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\nWork,1,login,Jira,,,0,https://jira.example,me,secret,\n";
        let it = &csv(bw).unwrap()[0].items[0].0;
        assert_eq!((it.title.as_str(), it.username.as_str(), it.tags[0].as_str()), ("Jira", "me", "Work"));
        assert!(csv("a,b\n1,2\n").is_err());
    }

    #[test]
    fn bitwarden_json_roundtrip() {
        let json = r#"{"encrypted":false,"folders":[{"id":"f1","name":"Work"}],"items":[
          {"type":1,"name":"GitHub","folderId":"f1","favorite":true,"notes":"n","login":{"username":"me","password":"pw","totp":"JBSWY3DPEHPK3PXP","uris":[{"uri":"https://github.com","match":null}]},
           "fields":[{"name":"recovery","value":"abc","type":1}],"passwordHistory":[{"password":"old","lastUsedDate":"2024-01-01T00:00:00Z"}]},
          {"type":3,"name":"Visa","card":{"cardholderName":"A B","brand":"Visa","number":"4111111111111111","expMonth":"3","expYear":"2030","code":"123"}},
          {"type":2,"name":"Note","notes":"hello","secureNote":{"type":0}}]}"#;
        let v = bitwarden(json.as_bytes()).unwrap();
        let items: Vec<&Item> = v[0].items.iter().map(|(i, ..)| i).collect();
        assert_eq!((items[0].password.as_str(), items[0].tags[0].as_str(), items[0].favorite), ("pw", "Work", true));
        assert_eq!(items[0].sections[0].fields[0].kind, "concealed");
        assert_eq!(items[0].password_history[0].password, "old");
        assert_eq!(items[1].field("expiry date"), Some("2030-03"));
        assert_eq!(items[2].kind, "note");
        let back = to_bitwarden(&items);
        assert_eq!(bitwarden(back.to_string().as_bytes()).unwrap()[0].items[0].0.password, "pw");
        let number = back["items"][1]["fields"].as_array().unwrap().iter().find(|f| f["value"] == "4111111111111111").unwrap();
        assert_eq!(number["type"], 1, "a card number stays hidden");
        assert_eq!(back["items"][2]["type"], 2);
        let mut note = items[2].clone();
        note.password = "pw".into();
        assert_eq!(to_bitwarden(&[&note])["items"][0]["login"]["password"], "pw", "a note's password isn't dropped");
        assert!(bitwarden(br#"{"encrypted":true}"#).is_err());
    }

    #[test]
    fn a_handed_over_item_is_only_the_same_one() {
        let pk = |id: u8, who: u8| Passkey { rp_id: "x.example".into(), credential_id: B64(vec![id]), user_handle: B64(vec![who]), user_name: format!("u{who}"), private_key: B64(vec![id]), counter: 0, created: 0, extra: Default::default() };
        let base = Item { kind: "login".into(), title: "X".into(), username: "u1".into(), password: "p".into(), urls: vec!["https://x.example:5000/a".into()], notes: "Recovery 12345678".into(), created: 5, ..Default::default() };
        let join = |have: &Item, x: &Item| joined(have, x, new_item_id(), 9);
        let with = |f: &dyn Fn(&mut Item)| {
            let mut i = base.clone();
            f(&mut i);
            i
        };
        assert_eq!(join(&base, &base), Some(None));
        // It gains what it lacks, and keeps what it has: how old its password is too.
        let have = with(&|i| i.password_history = vec![OldPassword { password: "old".into(), changed: 7 }]);
        let x = with(&|i| {
            (i.created, i.notes) = (1, "Recovery 1234".into());
            i.passkeys = vec![pk(1, 1)];
            i.urls = vec!["https://x.example:8443".into()];
            i.sections = vec![Section { title: String::new(), fields: vec![field("maiden name", "text", "u1")] }];
            i.extra.insert("cxf_subtitle".into(), "s".into());
        });
        let next = join(&have, &x).unwrap().unwrap();
        assert_eq!((next.passkeys.len(), next.urls.len(), next.field("maiden name"), next.extra.len()), (1, 2, Some("u1"), 1));
        assert!(next.notes.starts_with("Recovery 12345678\n") && next.notes.ends_with("\nRecovery 1234"));
        assert_eq!((next.created, next.password_set(), &next.password_history), (5, have.password_set(), &have.password_history));
        assert_eq!(join(&next, &x), Some(None), "twice changes nothing");
        // Another account's.
        for x in [with(&|i| i.password = "q".into()), with(&|i| i.username = "u2".into()), with(&|i| i.urls = vec!["https://y.example".into()]), with(&|i| i.title = "Y".into()), with(&|i| i.kind = "card".into())] {
            assert_eq!(join(&base, &x), None);
        }
        assert_eq!(join(&with(&|i| i.passkeys = vec![pk(1, 1)]), &with(&|i| i.passkeys = vec![pk(2, 2)])), None);
        // Without a username, only when nothing else differs.
        let bare = with(&|i| (i.username, i.password) = (String::new(), String::new()));
        let mut x = Item { username: "u1".into(), passkeys: vec![pk(1, 1)], ..bare.clone() };
        assert_eq!(join(&bare, &x).unwrap().unwrap().username, "u1");
        assert_eq!(join(&with(&|i| (i.username, i.password, i.totp) = (String::new(), String::new(), "JBSWY3DP".into())), &x), None, "it holds what the other doesn't");
        x.notes = "the other account".into();
        assert_eq!(join(&bare, &x), None);
        // Without a site, the username and password say it. Two accounts' passkeys in one login are still that login.
        let (have, x) = (with(&|i| i.urls = vec![]), with(&|i| (i.urls, i.passkeys) = (vec![], vec![pk(1, 1), pk(2, 2)])));
        let next = join(&have, &x).unwrap().unwrap();
        assert_eq!((next.passkeys.len(), join(&next, &x)), (2, Some(None)));
        // A card: each app names its fields its own way.
        let card = |fields: &[(&str, &str)]| Item { kind: "card".into(), title: "Chase".into(), urls: vec!["https://chase.com".into()], sections: vec![Section { title: String::new(), fields: fields.iter().map(|(l, v)| field(l, "text", *v)).collect() }], ..Default::default() };
        let have = card(&[("number", "4111"), ("type", "visa"), ("on", "true")]);
        assert_eq!(join(&have, &card(&[("card number", "4111"), ("on", "true")])), Some(None));
        assert_eq!(join(&have, &card(&[("card number", "5555")])), None);
        let mut x = have.clone();
        x.extra.insert("cxf_credentials".into(), json!([{"type": "file"}]));
        assert_eq!((join(&have, &x), join(&x, &x)), (None, Some(None)), "kept once");
        assert_eq!(join(&have, &card(&[("on", "true"), ("2FA on", "true")])), None, "one value doesn't stand for two");
    }

    /// Bitwarden keeps Steam Guard as `steam://<secret>`; the item shows its code, and an export gives the same back.
    #[test]
    fn bitwarden_steam_guard() {
        let json = r#"{"encrypted":false,"items":[{"type":1,"name":"Steam","login":{"username":"ann","password":"pw","totp":"steam://HXDMVJECJJWSRB3HWIZR4IFUGFTMXBOZ","uris":[]}}]}"#;
        let v = bitwarden(json.as_bytes()).unwrap();
        let it = &v[0].items[0].0;
        assert_eq!(plaintext_core::tools::totp(&it.totp, 1_672_531_200), Some(("7W6CJ".into(), 30)));
        assert_eq!(to_bitwarden(&[it])["items"][0]["login"]["totp"], "steam://HXDMVJECJJWSRB3HWIZR4IFUGFTMXBOZ");
    }

    /// The fixture is a real Bitwarden export with passkeys from webauthn.io
    /// (SpecterOps/pass-the-passkey's sample), unedited. Its MIT notice is in
    /// tests/fixtures/bitwarden-passkeys.LICENSE.
    #[test]
    fn bitwarden_passkeys() {
        let v = bitwarden(include_bytes!("../tests/fixtures/bitwarden-passkeys.json")).unwrap();
        let (it, ..) = &v[0].items[0];
        assert_eq!(it.username, "johndoe");
        let p = &it.passkeys[0];
        assert_eq!((p.rp_id.as_str(), p.user_name.as_str(), p.counter), ("webauthn.io", "johndoe", 3));
        assert_eq!(hex::encode(&p.credential_id.0), "76c3b5c8d88046e69f57ced060607557");
        assert_eq!(p.user_handle.0, b"rq3h\xd1\xd6q\x82\xb7r\x85\x99\x8e\xfa\x1aWQ\xe3\xf6\t\xc8\xd7i\x8a{gK\xd8vU\x16V");
        assert_eq!((p.private_key.0.len(), &p.private_key.0[..2]), (138, &[0x30, 0x81][..]), "PKCS#8 DER");
        // The apps sign in with it as it was imported.
        let (ad, _) = plaintext_core::passkey::assert(&mut p.clone(), &[0; 32]).expect("a usable key");
        assert_eq!(&ad[..32], &plaintext_core::crypto::sha256(p.rp_id.as_bytes())[..]);
        assert!(plaintext_core::passkey::attestation(p).is_ok());
        assert_eq!(v[0].items[1].0.passkeys[0].user_handle.0, b"janeSmithUserHandle");
        assert_eq!((p.created, it.created, it.updated), (1_776_780_213_011, 1_776_780_212_740, 1_776_780_213_030));
        assert_eq!((p.extra["rp_name"].as_str(), p.extra["user_display_name"].as_str(), p.extra["key_curve"].as_str()), (Some("webauthn.io"), Some("John Doe"), Some("P-256")));
        assert_eq!(p.extra["discoverable"], Value::Bool(true));
        assert_eq!((iso_ms("1999-12-31T23:59:59Z"), iso_ms("1970-01-01T00:00:00.5Z"), iso_ms("2024-03-01T00:00:00.123456+00:00")), (Some(946_684_799_000), Some(500), Some(1_709_251_200_123)));
        for bad in ["soon", "2024-13-01T00:00:00Z", "2024-01-01T24:00:00Z", "2024-+1-01T00:00:00Z", "2024-00-10T00:00:00Z", "1969-12-31T23:59:59Z"] {
            assert_eq!(iso_ms(bad), None, "{bad}");
        }
        // A `b64.` credential id and a numeric counter; ones that can't be read
        // are kept in the item's extra map instead of being dropped.
        let json = r#"{"items":[{"type":1,"name":"x","login":{"fido2Credentials":[
          {"credentialId":"b64.AQID","keyValue":"MIGHAgEA","rpId":"a.example","userHandle":"YWxpY2U","counter":7},
          {"credentialId":"not-an-id","keyValue":"MIGHAgEA","rpId":"b.example"},
          {"credentialId":"76c3b5c8-d880-46e6-9f57-ced06060755-","keyValue":"MIGHAgEA","rpId":"c.example"},
          {"credentialId":"b64.AQID","keyValue":"MIGHAgEA","rpId":"d.example","counter":"abc"},
          {"credentialId":"b64.AQID","keyValue":"MIGHAgEA","rpId":"e.example","created":5,"privateKey":"x","rp_id":"y","userDisplayName":"false"}]}}]}"#;
        let it = &bitwarden(json.as_bytes()).unwrap()[0].items[0].0;
        assert_eq!((it.passkeys.len(), &it.passkeys[0].credential_id.0[..], it.passkeys[0].counter), (2, &[1u8, 2, 3][..], 7));
        let odd = &it.passkeys[1];
        assert_eq!((odd.rp_id.as_str(), odd.created, odd.extra.len(), odd.extra["user_display_name"].as_str()), ("e.example", 0, 1, Some("false")));
        let kept: Vec<&str> = it.extra["bitwarden_passkeys"].as_array().unwrap().iter().map(|c| c["rpId"].as_str().unwrap()).collect();
        assert_eq!(kept, ["b.example", "c.example", "d.example"]);
        assert!(it.sections.is_empty() && it.shareable().extra.is_empty(), "never in share links");
        let json = serde_json::to_string(it).unwrap();
        assert_eq!(&serde_json::from_str::<Item>(&json).unwrap(), it, "the item reads back");
    }

    /// The fixture is what Apple's own `ASExportedCredentialData` encodes to
    /// (JSONEncoder, dates as Unix seconds), so it has Apple's quirks: null
    /// dates, and a padded standard-base64 SSH key next to base64url ids.
    #[test]
    fn cxf_apple_fixture_imports() {
        let v = cxf(include_bytes!("../tests/fixtures/cxf-apple.json")).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].name, "");
        let by = |t: &str| &v[0].items.iter().find(|(i, ..)| i.title == t).unwrap().0;
        let login = by("Example");
        assert_eq!((login.kind.as_str(), login.username.as_str(), login.password.as_str()), ("login", "alice", "hunter2"));
        assert_eq!(login.urls, ["https://example.com", "androidapp://com.example.app"]);
        assert_eq!((login.created, login.updated, login.favorite), (1_700_000_000_000, 1_700_000_100_000, true));
        assert_eq!(login.totp, "otpauth://totp/Example:alice?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&digits=8&period=30&algorithm=SHA256&issuer=Example");
        assert!(plaintext_core::tools::totp(&login.totp, 59).is_some(), "core computes the code");
        assert_eq!(login.notes, "Security questions are in the safe.");
        assert_eq!(login.tags, ["web"]);
        let p = &login.passkeys[0];
        assert_eq!((p.rp_id.as_str(), p.user_name.as_str(), p.counter, p.created), ("example.com", "alice", 0, 1_700_000_000_000));
        assert_eq!((&p.credential_id.0[..], &p.user_handle.0[..], &p.private_key.0[..]), (&[0xfb, 0xef, 0xff, 1][..], &[9u8, 9, 9][..], &[0x30, 0x81, 0x87, 2][..]));
        assert_eq!(p.extra["user_display_name"], "Alice Liddell");
        assert!(login.sections.is_empty());
        assert_eq!(login.extra.keys().collect::<Vec<_>>(), ["cxf_android_apps"], "the app's name is kept; the subtitle is the username");
        let card = by("Visa");
        assert_eq!((card.kind.as_str(), card.created), ("card", 0));
        assert_eq!(card.tags, ["Family"], "from its collection");
        assert_eq!((card.field("number"), card.field("expiry date"), card.field("verification number")), (Some("4111111111111111"), Some("2030-01"), Some("123")));
        let kinds: Vec<&str> = card.sections[0].fields.iter().map(|f| f.kind.as_str()).collect();
        assert_eq!(kinds, ["text", "card_type", "card_number", "concealed", "month_year"]);
        let wifi = by("Home");
        assert_eq!((wifi.kind.as_str(), wifi.field("network name"), wifi.password.as_str(), wifi.field("security")), ("wifi", Some("home-net"), "correct horse", Some("wpa2-personal")));
        assert_eq!(wifi.tags, ["Family/Home"], "from a nested collection in Apple's spelling");
        let ssh = by("Server key");
        assert_eq!((ssh.kind.as_str(), ssh.field("private key")), ("ssh_key", Some("-----BEGIN PRIVATE KEY-----\nMC4CAQA=\n-----END PRIVATE KEY-----\n")));
        assert_eq!((ssh.field("key type"), ssh.field("comment"), ssh.field("created")), (Some("ssh-ed25519"), Some("alice@laptop"), Some("2024-05-01")));
        let me = by("Me");
        assert_eq!((me.kind.as_str(), me.field("first name"), me.field("last name"), me.field("city"), me.field("phone")), ("identity", Some("Alice"), Some("Liddell"), Some("Oxford"), Some("+44 1865 000000")));
        assert_eq!((me.sections[1].title.as_str(), me.field("cat"), me.sections[1].fields[1].kind.as_str()), ("Other", Some("Cheshire"), "concealed"));
        let note = by("Wi-Fi at the office");
        assert_eq!((note.kind.as_str(), note.notes.as_str()), ("note", "Ask reception."));
    }

    #[test]
    fn cxf_basic_auth_wins_whatever_the_order() {
        let json = r#"{"id":"YQ","username":"","email":"","extensions":[{"name":"shared","accessors":[]}],
          "collections":[{"id":"Yw","title":"Home","items":[{"item":"aQ","account":null}]}],
          "items":[{"id":"aQ","title":"Router","subtitle":"Office","extensions":[{"name":"x"}],
            "scope":{"urls":[],"androidApps":[{"bundleId":"com.x","certificate":{"fingerprint":"AA","hashAlgorithm":"sha256"},"name":"X"}]},
            "credentials":[
            {"type":"generated-password","password":"gen"},
            {"type":"wifi","passphrase":{"fieldType":"concealed-string","value":"wifi"}},
            {"type":"api-key","key":{"fieldType":"concealed-string","value":"key"},"username":{"fieldType":"string","value":"api"}},
            {"type":"basic-auth","username":{"fieldType":"string","value":"me"},"password":{"fieldType":"concealed-string","value":"pw"}},
            {"type":"passkey","credentialId":"AQ","rpId":"x.example","username":"me","userDisplayName":"","userHandle":"","key":"Aw"}]}]}"#;
        let it = &cxf(json.as_bytes()).unwrap()[0].items[0].0;
        assert_eq!((it.kind.as_str(), it.username.as_str(), it.password.as_str()), ("password", "me", "pw"));
        assert_eq!((it.field("generated password"), it.field("wireless network password"), it.field("key"), it.field("other username")), (Some("gen"), Some("wifi"), Some("key"), Some("api")));
        assert!(it.passkeys.is_empty(), "an empty user handle isn't a valid passkey");
        assert_eq!(it.extra["cxf_credentials"][0]["type"], "passkey");
        assert_eq!(it.tags, ["Home"], "a null account is this one");
        assert_eq!((&it.extra["cxf_subtitle"], &it.extra["cxf_extensions"][0]["name"], &it.extra["cxf_account_extensions"][0]["name"]), (&json!("Office"), &json!("x"), &json!("shared")));
        assert_eq!(it.extra["cxf_android_apps"][0]["certificate"]["fingerprint"], "AA");
        assert_eq!(it.urls, ["androidapp://com.x"]);
    }

    /// What the fixture can't show: a bare account (Bitwarden's shape), and what
    /// is kept, renamed or refused.
    #[test]
    fn cxf_keeps_what_it_cant_read() {
        let json = r#"{"id":"YQ","username":"","email":"","collections":[{"id":"Yw","title":"Work","items":[],"subCollections":[{"id":"ZA","title":"Ops","items":[{"item":"aQ"}]}]}],
          "items":[{"id":"aQ","title":"Two logins","creationAt":-11644473600,"credentials":[
            {"type":"basic-auth","username":{"fieldType":"string","value":"a"},"password":{"fieldType":"concealed-string","value":"1"}},
            {"type":"basic-auth","username":{"fieldType":"string","value":"b"},"password":{"fieldType":"concealed-string","value":"2"}},
            {"type":"passkey","credentialId":"AQ","rpId":"x.example","username":"a","userDisplayName":"","userHandle":"Ag","key":"","fido2Extensions":{"credBlob":"AQ"}},
            {"type":"passkey","credentialId":"AQ","rpId":"x.example","username":"a","userDisplayName":"","userHandle":"Ag","key":"Aw","fido2Extensions":{"payments":true,"hmacCredentials":{"algorithm":"hmac-sha256","credWithUV":"j3N5T9qLpWz2rYf4vS6lDn1KpQx8E0fRc2a7Bm5nUsw","credWithoutUV":"y2R8tL3eWf5qBz0sK4hHn9rVgX7pD1cQm6uTj2aP8Fs"}}},
            {"type":"totp","secret":"jbsw y3dp","period":30,"digits":6,"algorithm":"sha1"},
            {"type":"totp","secret":"JBSWY3DP","period":30,"digits":6,"algorithm":"md5"},
            {"type":"totp","secret":"JBSWY3DP","period":0,"digits":6,"algorithm":"sha1"},
            {"type":"totp","secret":"JBSWY3DP","period":30,"digits":4,"algorithm":"sha256"},
            {"type":"file","id":"Zg","name":"scan.pdf","decryptedSize":3,"integrityHash":"AA"}]},
          {"id":"ag","title":"Passkey only","credentials":[{"type":"passkey","credentialId":"AQ","rpId":"y.example","username":"carol","userDisplayName":"Carol","userHandle":"Ag","key":"Aw"},
            {"type":"totp","secret":"JBSWY3DP","period":30,"digits":6,"algorithm":"sha1","issuer":"Y & Co"}]},
          {"id":"aw","title":"Fields only","credentials":[{"type":"custom-fields","fields":[{"fieldType":"string","value":"x","label":"Password"}]}]},
          {"id":"bA","title":"Card","credentials":[{"type":"credit-card","pin":{"fieldType":"string","value":"1234"}}]}]}"#;
        let v = cxf(json.as_bytes()).unwrap();
        let it = &v[0].items[0].0;
        assert_eq!((it.username.as_str(), it.password.as_str(), it.field("other username"), it.field("other password")), ("a", "1", Some("b"), Some("2")));
        assert_eq!(it.sections[0].fields[1].kind, "concealed");
        assert_eq!((it.created, it.tags.as_slice()), (0, &["Work/Ops".to_string()][..]));
        assert_eq!(it.totp, "JBSWY3DP");
        assert_eq!((it.passkeys.len(), it.passkeys[0].extra.len(), &it.passkeys[0].extra["fido2_extensions"]["payments"]), (1, 1, &Value::Bool(true)));
        assert_eq!(it.passkeys[0].prf(&[0; 32]).map(hex::encode).as_deref(), Some("7efd7625ffd33a143b19409b3d97ff5ee7b1d598873917fc49018c8af72ecf21"), "its PRF secret works on");
        let kept: Vec<&str> = it.extra["cxf_credentials"].as_array().unwrap().iter().map(|c| c["type"].as_str().unwrap()).collect();
        assert_eq!(kept, ["passkey", "totp", "totp", "totp", "file"]);
        assert!(it.shareable().extra.is_empty(), "never in share links");
        let json = serde_json::to_string(it).unwrap();
        assert_eq!(&serde_json::from_str::<Item>(&json).unwrap(), it, "the item reads back");

        let by = |t: &str| &v[0].items.iter().find(|(i, ..)| i.title == t).unwrap().0;
        let pk = by("Passkey only");
        assert_eq!((pk.kind.as_str(), pk.username.as_str()), ("login", "carol"), "the passkey's user name");
        assert_eq!(pk.totp, "otpauth://totp/Y%20%26%20Co?secret=JBSWY3DP&digits=6&period=30&algorithm=SHA1&issuer=Y%20%26%20Co");
        assert!(plaintext_core::tools::totp(&pk.totp, 59).is_some());
        let fo = by("Fields only");
        assert_eq!((fo.kind.as_str(), fo.field("other password"), fo.password.as_str()), ("note", Some("x"), ""), "not hidden behind the item's own password");
        assert_eq!(by("Card").sections[0].fields[0].kind, "concealed", "a PIN is concealed even when sent as a string");

        // A collection in one account can list an item in another.
        let two = br#"{"accounts":[{"id":"QQ","collections":[{"id":"Yw","title":"Shared","items":[{"item":"aQ","account":"Qg"},{"item":"aQ","account":null}]}],"items":[{"id":"aQ","title":"A's","credentials":[]}]},
          {"id":"Qg","collections":[],"items":[{"id":"aQ","title":"B's","credentials":[]}]}]}"#;
        let v2 = cxf(two).unwrap();
        assert!(v2[0].items.len() == 2 && v2[0].items.iter().all(|(i, ..)| i.tags == ["Shared"]), "both tagged, by account");

        assert!(cxf(br#"{"version":{"major":2,"minor":0},"accounts":[]}"#).err().unwrap().0.contains("version 2"));
        assert!(cxf(br#"{"version":{"major":1,"minor":0},"exporterRpId":"x","exporterDisplayName":"x","timestamp":1,"accounts":[]}"#).unwrap()[0].items.is_empty());
        assert!(cxf(br#"{"items":{}}"#).is_err());
        assert!(cxf(b"[]").is_err());
    }

    /// Off-spec input that used to import as something wrong rather than kept unread.
    #[test]
    fn cxf_off_spec_input() {
        let totp = |extra: &str| format!(r#"{{"type":"totp","secret":"JBSWY3DP"{extra}}}"#);
        let json = format!(
            r#"{{"items":[{{"id":"aQ","title":"Codes","credentials":[{},{},{},{},{},{{"type":"totp","secret":"JBSWY3DPß"}}]}},
              {{"id":"ag","title":"Login","credentials":[{{"type":"api-key","key":{{"fieldType":"concealed-string","value":"sk"}}}},{{"type":"basic-auth","username":{{"fieldType":"string","value":"me"}}}}]}},
              {{"id":"ag","title":"Twin","credentials":[]}},
              {{"title":"Key","credentials":[{{"type":"basic-auth"}},{{"type":"basic-auth","username":{{"fieldType":"string","value":""}}}},{{"type":"api-key","key":{{"fieldType":"concealed-string","value":"sk"}},"username":{{"fieldType":"string","value":"bot"}}}}]}}],
              "collections":[{{"title":"Work","items":[{{"item":"ag"}},{{}}]}}]}}"#,
            totp(r#","digits":8.0"#),
            totp(r#","period":"60""#),
            r#"{"type":"totp","secret":"ab+c/d=="}"#,
            totp(r#","digits":null"#),
            r#"{"type":"totp","secret":"jbsw-y3dp==\n","digits":8}"#,
        );
        let v = cxf(json.as_bytes()).unwrap();
        let by = |t: &str| &v[0].items.iter().find(|(i, ..)| i.title == t).unwrap().0;
        let codes = by("Codes");
        let kept: Vec<&Value> = codes.extra["cxf_credentials"].as_array().unwrap().iter().collect();
        assert_eq!((kept[0]["digits"].as_f64(), kept[1]["period"].as_str(), kept[2]["secret"].as_str()), (Some(8.0), Some("60"), Some("ab+c/d==")), "unreadable, so kept");
        assert_eq!(kept[3]["secret"].as_str(), Some("JBSWY3DPß"), "ß doesn't uppercase to SS");
        assert_eq!(kept.len(), 4);
        assert_eq!(codes.totp, "JBSWY3DP", "null is the default");
        assert_eq!(codes.field("one-time password"), Some("otpauth://totp/?secret=JBSWY3DP&digits=8&period=30&algorithm=SHA1"));
        let login = by("Login");
        assert_eq!((login.username.as_str(), login.password.as_str(), login.field("key")), ("me", "", Some("sk")), "the key isn't the login's password");
        assert_eq!(login.sections[0].fields[0].kind, "concealed");
        assert!(login.tags == ["Work"] && by("Twin").tags == ["Work"], "both items with the id");
        let key = by("Key");
        assert_eq!((key.username.as_str(), key.password.as_str()), ("bot", "sk"), "an empty basic-auth doesn't block the api-key");
        assert!(key.tags.is_empty(), "a link without an item tags no item without an id");
    }

    pub fn onepux_fixture() -> Vec<u8> {
        onepux_zip(include_str!("../tests/fixtures/export.data"))
    }

    pub fn onepux_zip(data: &str) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("export.attributes", o).unwrap();
        z.write_all(br#"{"version":3,"description":"1Password Unencrypted Export","createdAt":1700000000}"#).unwrap();
        z.start_file("files/oakiw7lqbp53fgqrxrk63su2gu__keepassxc.png", o).unwrap();
        z.write_all(b"\x89PNG logo").unwrap();
        z.start_file("export.data", o).unwrap();
        z.write_all(data.as_bytes()).unwrap();
        z.finish().unwrap();
        buf.into_inner()
    }

    /// The fixture is assembled from real 1PUX exports (KeePassXC's and Proton
    /// Pass's importer test data), values unedited.
    #[test]
    fn onepux_fixture_imports() {
        let v = onepux(&onepux_fixture()).unwrap();
        assert_eq!(v.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Personal", "Shared"]);
        let by = |t: &str| v.iter().flat_map(|x| &x.items).find(|(i, ..)| i.title == t).unwrap();
        let (login, ..) = by("Login");
        assert_eq!((login.username.as_str(), login.password.as_str()), ("team@keepassxc.org", "password"));
        assert_eq!(login.urls, ["https://keepassxc.org", "https://twitter.com"]);
        assert_eq!(login.totp, "DFDFDEF");
        assert_eq!(login.field("one-time password"), Some("DFDFDEFDEF"), "the second TOTP stays a field");
        assert_eq!(login.field("email"), Some("team@keepassxc.org"));
        assert_eq!(login.tags, ["website"]);
        let (card, ..) = by("Credit Card");
        assert_eq!(card.kind, "card");
        assert_eq!((card.field("number"), card.field("expiry date"), card.field("type")), (Some("1234567890"), Some("2022-06"), Some("mc")));
        assert!(card.field("PIN").is_none(), "empty template fields are skipped");
        // A card's address comes into its separate fields.
        let data = r#"{"accounts":[{"vaults":[{"items":[{"categoryUuid":"002","overview":{"title":"Visa"},"details":{"sections":[{"title":"More","fields":[
          {"title":"address","value":{"address":{"street":"1 Main St\nApt 4","city":"Springfield","country":"us","zip":"62701","state":"IL"}}},{"title":"note","value":{"string":"x"}}]}]}}]}]}]}"#;
        let it = onepux(&onepux_zip(data)).unwrap().remove(0).items.remove(0).0;
        assert_eq!(it.sections.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["More", "Billing address"]);
        assert_eq!(it.sections[1].fields.iter().map(|f| f.value.as_str()).collect::<Vec<_>>(), ["1 Main St", "Apt 4", "Springfield", "IL", "62701", "us"]);
        let (doc, files, _) = by("KeePassXC Logo");
        assert_eq!((doc.kind.as_str(), files[0].0.as_str()), ("document", "keepassxc.png"));
        assert_eq!(by("Login item with Password only").0.password, "f@LGRHG7BEcByVy--xTV8X4U");
        let (archived, ..) = by("Login item archived");
        assert!(archived.archived);
        assert_eq!(archived.password_history.len(), 2);
        assert_eq!(by("Identity").0.kind, "identity");
        assert_eq!(days_to_date(1451649660 / 86400), "2016-01-01");
    }

    /// 1Password's *Sign in with*: the provider as the field's value, and whom it signs in as from the login it names.
    #[test]
    fn onepux_sign_in_with() {
        let sso = |uuid: &str, user: &str, value: &str| {
            format!(
                r#"{{"uuid":"{uuid}","categoryUuid":"001","overview":{{"title":"{uuid}"}},"details":{{"loginFields":[{{"designation":"username","value":"{user}"}}],"sections":[{{"title":"","fields":[{{"title":"","id":"sso","value":{{"ssoLogin":{value}}}}}]}}]}}}}"#
            )
        };
        let google = r#"{"uuid":"g","categoryUuid":"001","overview":{"title":"Google"},"details":{"loginFields":[{"designation":"username","value":"al@gmail.com"}]}}"#;
        let to = r#"{"provider":"google","item":{"itemUuid":"g","vaultUuid":"v2"}}"#;
        let items = [
            sso("notion", "", to),
            sso("named", "me", to),
            sso("gone", "", r#"{"provider":"github","item":{"itemUuid":"nope","vaultUuid":"v1"}}"#),
            sso("alone", "", r#"{"provider":"acme_corp","item":null}"#),
            sso("odd", "", r#"{"new":1}"#),
        ];
        // The login it names comes later, in another vault.
        let data = format!(r#"{{"accounts":[{{"vaults":[{{"items":[{}]}},{{"items":[{google}]}}]}}]}}"#, items.join(","));
        let v = onepux(&onepux_zip(&data)).unwrap();
        let got: Vec<_> = v[0].items.iter().map(|(i, ..)| (i.title.as_str(), i.username.as_str(), i.sections[0].fields[0].label.as_str(), i.sections[0].fields[0].kind.as_str(), i.sections[0].fields[0].value.as_str())).collect();
        assert_eq!(
            got,
            [
                ("notion", "al@gmail.com", "Sign in with", "sign_in", "Google"),
                ("named", "me", "Sign in with", "sign_in", "Google"),
                ("gone", "", "Sign in with", "sign_in", "GitHub"),
                ("alone", "", "Sign in with", "sign_in", "Acme corp"),
                ("odd", "", "text", "text", r#"{"new":1}"#),
            ]
        );
        assert!(v[0].items.iter().all(|(i, ..)| i.related.is_empty()));
    }
}

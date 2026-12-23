//! Item templates people make themselves, next to the built-in kinds (DESIGN "Item templates"). They live in a vault's
//! sealed details (`VaultMeta::extra`), so everyone in the vault has them and apps from before them keep them as an
//! unknown field. Anyone who can write to the vault wrote them, so what's read is limited and shown as text.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::api::{Hex, safe_text};
use crate::item::{Field, Item, KINDS, Section, kind_called};
use crate::vault::VaultMeta;

/// In `VaultMeta::extra`: id → template. By id, so changes made on two devices at once merge (`VaultMeta::merge`).
pub const KEY: &str = "templates";
/// How many templates a vault may have, and how many fields one has.
pub const MAX: usize = 100;
pub const MAX_FIELDS: usize = 100;
/// How long a template's name, and a section's or field's, can be, in characters.
pub const NAME_MAX: usize = 60;
pub const LABEL_MAX: usize = 100;
/// All of a vault's templates together, as JSON: they go out with every change to the vault.
pub const MAX_BYTES: usize = 64 << 10;

/// The pictures a template can have, which each app draws with its own icons. "" is the kind's own.
pub const ICONS: &[(&str, &str)] = &[
    ("key", "Key"),
    ("home", "Home"),
    ("heart", "Heart"),
    ("star", "Star"),
    ("people", "People"),
    ("phone", "Phone"),
    ("mail", "Mail"),
    ("calendar", "Calendar"),
    ("clock", "Clock"),
    ("camera", "Camera"),
    ("computer", "Computer"),
    ("document", "Document"),
    ("game", "Game"),
    ("music", "Music"),
    ("plane", "Plane"),
    ("place", "Place"),
];

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Template {
    #[serde(default)]
    pub name: String,
    /// The kind its items are, for a template made from an item of a built-in one (`KINDS`), so a card is still filled as
    /// a card, or of one known by an id (`own_kind`). "": a kind of their own, called what the template is called.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// One of `ICONS`, or "".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// Its fields, whose values are always empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<Section>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn builtin(kind: &str) -> bool {
    KINDS.iter().any(|(id, ..)| *id == kind)
}

impl Template {
    /// The fields of `it`, never what's in them. An item of a kind without the login fields that has some anyway gets
    /// them as fields of its own.
    pub fn of(it: &Item) -> Template {
        // Called what its kind is, unless that's built in. An import's or a newer app's kind keeps its id, so what's made
        // from the template is of the same one.
        let own = own_kind(&it.kind);
        let mut lead = vec![];
        if !["login", "password"].contains(&it.kind.as_str()) {
            let had = [
                ("Username", "text", !it.username.is_empty()),
                ("Password", "concealed", !it.password.is_empty()),
                ("Website", "url", !it.urls.is_empty()),
                ("One-time code", "otp", !it.totp.is_empty()),
            ];
            lead.extend(had.into_iter().filter(|(.., had)| *had).map(|(label, kind, _)| Field { label: label.into(), kind: kind.into(), ..Default::default() }));
        }
        let mut t = Template {
            kind: if own.as_ref() == Some(&it.kind) { String::new() } else { it.kind.clone() },
            name: own.unwrap_or_else(|| it.title.clone()),
            icon: it.icon.clone(),
            sections: it.sections.clone(),
            extra: Map::new(),
        };
        if !lead.is_empty() {
            match t.sections.first_mut().filter(|s| s.title.is_empty()) {
                Some(s) => drop(s.fields.splice(0..0, lead)),
                None => t.sections.insert(0, Section { title: String::new(), fields: lead }),
            }
        }
        // What an import kept next to a value may tell it too.
        t.sections.iter_mut().flat_map(|s| &mut s.fields).for_each(|f| f.extra.clear());
        t.tidy()
    }

    /// Without values, its names as plain text and within the limits, but for how many fields it has (`problem`).
    fn tidy(mut self) -> Template {
        self.name = safe_text(&self.name, NAME_MAX, false);
        self.kind = safe_text(&self.kind, NAME_MAX, false);
        self.icon = safe_text(&self.icon, NAME_MAX, false);
        for s in &mut self.sections {
            s.title = safe_text(&s.title, LABEL_MAX, false);
            for f in &mut s.fields {
                f.label = safe_text(&f.label, LABEL_MAX, false);
                f.kind = safe_text(&f.kind, NAME_MAX, false);
                f.value.clear();
            }
        }
        self.sections.retain(|s| !s.fields.is_empty());
        self
    }

    /// What its items' `kind` is.
    pub fn item_kind(&self) -> &str {
        if self.kind.is_empty() { &self.name } else { &self.kind }
    }

    /// A new item from it, empty: of a field, only its name and type, whatever else someone's app kept with it. A login
    /// fills on its own subdomain as the built-in kind's do, even from a template that only took that name.
    pub fn item(&self) -> Item {
        let mut sections = self.sections.clone();
        sections.iter_mut().flat_map(|s| &mut s.fields).for_each(|f| f.extra.clear());
        Item { kind: self.item_kind().into(), icon: self.icon.clone(), sections, exact_host: self.item_kind() == "login" && crate::item::new_logins_exact(), ..Default::default() }
    }

    fn fields(&self) -> usize {
        self.sections.iter().map(|s| s.fields.len()).sum()
    }
}

/// Takes `v`'s size, at most what it is as JSON, off `left`. False once that's used up, so a huge one costs no more to
/// find out than a full one.
fn fits(v: &Value, left: &mut usize) -> bool {
    let own = match v {
        Value::String(s) => s.len() + 2,
        Value::Object(o) => 2 + o.keys().map(|k| k.len() + 3).sum::<usize>(),
        _ => 1,
    };
    *left = left.saturating_sub(own);
    *left > 0
        && match v {
            Value::Array(a) => a.iter().all(|v| fits(v, left)),
            Value::Object(o) => o.values().all(|v| fits(v, left)),
            _ => true,
        }
}

/// The templates in a vault's details, by name. Whatever isn't one is passed over, and what's past the limits left out.
pub fn list(meta: &VaultMeta) -> Vec<(Hex, Template)> {
    let all = meta.extra.get(KEY).and_then(Value::as_object);
    // Twice what a device saves, in bytes and in number: two adding some at once can come to more than one may.
    let mut left = 2 * MAX_BYTES;
    let mut out: Vec<(Hex, Template)> = all
        .into_iter()
        .flatten()
        .take_while(|(_, v)| fits(v, &mut left))
        .filter_map(|(id, v)| Some((id.parse().ok()?, Template::deserialize(v).ok()?.tidy())))
        .filter(|(_, t)| !t.name.is_empty())
        .take(2 * MAX)
        .collect();
    for (_, t) in &mut out {
        let mut left = MAX_FIELDS;
        t.sections.retain_mut(|s| {
            s.fields.truncate(left);
            left -= s.fields.len();
            !s.fields.is_empty()
        });
    }
    out.sort_by_cached_key(|(id, t)| (t.name.to_lowercase(), *id));
    out
}

/// Put `t` in `meta` as `id`, keeping what a newer app saved with it. Refused, in words, when it can't be one.
pub fn put(meta: &mut VaultMeta, id: Hex, t: Template) -> Result<(), &'static str> {
    let mut t = t.tidy();
    let same = |a: &str| a.to_lowercase() == t.name.to_lowercase();
    if t.name.is_empty() {
        return Err("a template needs a name");
    }
    if kind_called(&t.name).is_some() {
        return Err("a built-in kind of item has that name");
    }
    if t.fields() > MAX_FIELDS {
        return Err("a template can have up to 100 fields");
    }
    let there = list(meta);
    if there.iter().any(|(i, o)| *i != id && same(&o.name)) {
        return Err("this vault already has a template with that name");
    }
    let mut all = meta.extra.get(KEY).and_then(Value::as_object).cloned().unwrap_or_default();
    if let Some(old) = all.get(&id.to_string()).and_then(|v| Template::deserialize(v).ok()) {
        for (k, v) in old.extra {
            t.extra.entry(k).or_insert(v);
        }
    }
    let size = |all: &Map<String, Value>| (all.len(), serde_json::to_string(all).map_or(0, |s| s.len()));
    let was = size(&all);
    all.insert(id.to_string(), serde_json::to_value(&t).expect("serializable"));
    let now = size(&all);
    // Over the limits already (two devices added some at once), a change that adds nothing is still fine.
    if now.0 > MAX.max(was.0) || now.1 > MAX_BYTES.max(was.1) {
        return Err("this vault has no room for more templates");
    }
    meta.extra.insert(KEY.into(), Value::Object(all));
    Ok(())
}

/// Take `id` out of `meta`. Items made from it stay as they are.
pub fn remove(meta: &mut VaultMeta, id: &Hex) -> bool {
    let Some(all) = meta.extra.get_mut(KEY).and_then(Value::as_object_mut) else { return false };
    let had = all.remove(&id.to_string()).is_some();
    if all.is_empty() {
        meta.extra.remove(KEY);
    }
    had
}

/// The name of a kind that isn't built in, as shown: a template's own as it was typed, an id as words, whether an
/// import's (`outdoor_license`) or a newer app's. None for a built-in one, whose name the apps translate.
pub fn own_kind(kind: &str) -> Option<String> {
    if builtin(kind) {
        return None;
    }
    let k = safe_text(kind, NAME_MAX, false);
    // What a 1Password import calls these, whose ids don't look like one.
    match k.as_str() {
        "ssn" => return Some("Social Security Number".into()),
        "email" => return Some("Email".into()),
        _ => {}
    }
    if !k.contains('_') || !k.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
        return Some(k);
    }
    let k = k.replace('_', " ");
    Some(k[..1].to_uppercase() + &k[1..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn id(n: u8) -> Hex {
        Hex([n; 16])
    }

    fn named(name: &str) -> Template {
        Template { name: name.into(), ..Default::default() }
    }

    #[test]
    fn from_an_item_takes_fields_and_no_value() {
        let secret = |label: &str, kind: &str, v: &str| Field { label: label.into(), kind: kind.into(), value: v.into(), extra: [("was".to_string(), json!(v))].into_iter().collect() };
        let mut card = crate::item::template("card");
        card.title = "Amex".into();
        card.notes = "s3cret note".into();
        card.password = "s3cret pin".into();
        card.tags = vec!["s3cret tag".into()];
        card.sections[0].fields[2].value = "s3cret number".into();
        card.sections.push(Section { title: "Work".into(), fields: vec![secret("Cost center", "text", "s3cret 4411")] });
        let t = Template::of(&card);
        assert!(!serde_json::to_string(&t).unwrap().contains("s3cret"), "{t:?}");
        assert_eq!((t.name.as_str(), t.kind.as_str(), t.item_kind()), ("Amex", "card", "card"));
        assert_eq!((t.sections[0].fields[0].label.as_str(), t.sections[0].fields[0].kind.as_str()), ("Password", "concealed"));
        assert_eq!((t.sections[1].title.as_str(), t.sections[1].fields[0].label.as_str()), ("Work", "Cost center"));
        let it = t.item();
        assert_eq!((it.kind.as_str(), it.title.as_str(), it.exact_host), ("card", "", false));
        // A login keeps its own fields by its kind, and one of a person's own kinds makes more of that kind.
        let mut login = crate::item::template("login");
        login.username = "me".into();
        let t = Template::of(&login);
        assert!(t.sections.is_empty() && t.item().exact_host && t.item().kind == "login");
        let own = Template::of(&Item { kind: "Gym locker".into(), icon: "key".into(), title: "Downtown".into(), ..Default::default() });
        assert_eq!((own.name.as_str(), own.kind.as_str(), own.item_kind(), own.icon.as_str()), ("Gym locker", "", "Gym locker", "key"));
        // One of an import's kinds makes more of that kind, called what the apps call it.
        let t = Template::of(&Item { kind: "outdoor_license".into(), title: "Fishing".into(), ..Default::default() });
        assert_eq!((t.name.as_str(), t.item_kind()), ("Outdoor license", "outdoor_license"));
    }

    #[test]
    fn put_list_remove() {
        let mut m = VaultMeta { name: "Family".into(), ..Default::default() };
        put(&mut m, id(2), Template { sections: vec![Section { title: "A".into(), fields: vec![Field { label: "Code".into(), kind: "concealed".into(), value: "x".into(), ..Default::default() }] }], ..named("  zoo\u{202e}  ") }).unwrap();
        put(&mut m, id(1), named("Alarm")).unwrap();
        let l = list(&m);
        assert_eq!(l.iter().map(|(i, t)| (*i, t.name.as_str())).collect::<Vec<_>>(), [(id(1), "Alarm"), (id(2), "zoo")]);
        assert_eq!(l[1].1.sections[0].fields[0].value, "");
        for (n, t, why) in [(3, " \u{200b}", "needs a name"), (3, "ALARM", "already has"), (3, "Payment card", "built-in"), (3, "Credit card", "built-in"), (3, "ssh_key", "built-in")] {
            assert!(put(&mut m, id(n), named(t)).unwrap_err().contains(why), "{t}");
        }
        put(&mut m, id(1), named("alarm")).unwrap();
        // What a newer app saved with one stays through an older one's edit.
        m.extra[KEY][id(1).to_string()]["color"] = json!("red");
        put(&mut m, id(1), named("Alarms")).unwrap();
        assert_eq!(m.extra[KEY][id(1).to_string()]["color"], "red");
        assert!(remove(&mut m, &id(1)) && !remove(&mut m, &id(1)) && remove(&mut m, &id(2)));
        assert!(m.extra.is_empty());
    }

    #[test]
    fn limits_and_junk() {
        let mut m = VaultMeta::default();
        let many = |n: usize| Template { sections: vec![Section { title: String::new(), fields: vec![Field { label: "x".repeat(50), kind: "text".into(), ..Default::default() }; n] }], ..named("Big") };
        assert!(put(&mut m, id(1), many(MAX_FIELDS + 1)).unwrap_err().contains("100 fields"));
        let mut n = 0u8;
        while put(&mut m, id(n), Template { name: format!("t{n}"), ..many(MAX_FIELDS) }).is_ok() {
            n += 1;
        }
        assert!((3..20).contains(&n) && list(&m).len() == n as usize, "{n}");
        // Written by someone else's app: read as far as it makes sense, and never in full past the limits.
        let mut all = Map::new();
        for i in 0..2000u32 {
            all.insert(format!("{:032x}", 2 * i), json!({"name": "n".repeat(100), "kind": 5}));
            all.insert(format!("{:032x}", 2 * i + 1), json!({"name": "n".repeat(100), "sections": [{"fields": vec![json!({"label": "l\n".repeat(60), "value": "v"}); 300]}, {"title": "t", "fields": [{"label": "z"}]}]}));
        }
        all.insert("nope".into(), json!({"name": "a"}));
        m.extra.insert(KEY.into(), Value::Object(all));
        let l = list(&m);
        assert!((2..10).contains(&l.len()), "{}", l.len());
        assert!(l.iter().all(|(_, t)| t.name.len() == NAME_MAX && t.fields() == MAX_FIELDS && t.sections.len() == 1));
        assert!(l.iter().flat_map(|(_, t)| &t.sections[0].fields).all(|f| f.value.is_empty() && f.label.len() <= LABEL_MAX && !f.label.contains('\n')));
        // Nameless ones and what's kept beside a field don't get in the way, nor does taking a built-in kind's name.
        let mut all = Map::new();
        for i in 0..150u32 {
            all.insert(format!("{i:032x}"), json!({"name": " "}));
        }
        all.insert("f".repeat(32), json!({"name": "login", "sections": [{"fields": [{"label": "a", "huge": "x".repeat(1000)}]}]}));
        m.extra.insert(KEY.into(), Value::Object(all.clone()));
        let it = list(&m)[0].1.item();
        assert_eq!((it.kind.as_str(), it.exact_host, it.sections[0].fields[0].extra.len()), ("login", true, 0));
        for i in 0..250u32 {
            all.insert(format!("{i:032x}"), json!({"name": format!("t{i}")}));
        }
        m.extra.insert(KEY.into(), Value::Object(all.clone()));
        assert_eq!(list(&m).len(), 2 * MAX);
        // Past the limits, one that's there can still be changed, not a new one added.
        put(&mut m, Hex([255; 16]), named("ok")).unwrap();
        assert!(put(&mut m, id(1), named("new")).unwrap_err().contains("no room"));
        // Megabytes are read no further than the limit.
        all.insert("0".repeat(32), json!({"name": "a", "x": vec!["y"; 1 << 20]}));
        m.extra.insert(KEY.into(), Value::Object(all));
        assert!(list(&m).is_empty());
        for junk in [json!(5), json!([1]), json!(null), json!({"x": 1})] {
            m.extra.insert(KEY.into(), junk);
            assert!(list(&m).is_empty() && !remove(&mut m, &id(1)));
            put(&mut m, id(1), named("ok")).unwrap();
            assert_eq!(list(&m).len(), 1);
        }
    }

    #[test]
    fn kinds_shown() {
        assert_eq!(own_kind("login"), None);
        assert_eq!(own_kind("Gym locker").unwrap(), "Gym locker");
        assert_eq!(own_kind("gym").unwrap(), "gym");
        assert_eq!(own_kind("ssn").unwrap(), "Social Security Number");
        assert_eq!(own_kind("boarding_pass").unwrap(), "Boarding pass");
        assert_eq!(own_kind("__").unwrap(), "  ".to_string());
        assert_eq!(own_kind("").unwrap(), "");
    }
}

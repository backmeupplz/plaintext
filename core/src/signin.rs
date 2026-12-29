//! *Sign in with*: a login's field that says which other account signs in there (Google, Apple, GitHub), as 1Password
//! keeps it. Its value is the provider's name as shown, one of `PROVIDERS` or whatever somebody typed.

use serde_json::Value;

use crate::item::{Field, Item, Section};

/// The field's type (`Field::kind`), and the name it starts with.
pub const KIND: &str = "sign_in";
pub const LABEL: &str = "Sign in with";

/// The ones the editors suggest, and whose buttons the extension knows on a page (`WAYS` in `extension/lib/fields.js`).
pub const PROVIDERS: &[&str] = &["Google", "Apple", "GitHub", "Microsoft", "Amazon", "Discord", "Facebook", "GitLab", "LinkedIn", "Okta", "Slack", "X"];

/// A provider's name as shown: one of `PROVIDERS` however it's written ("github"), any other as it is.
pub fn named(name: &str) -> String {
    let name = name.trim();
    let name = if name.eq_ignore_ascii_case("twitter") { "X" } else { name };
    PROVIDERS.iter().find(|p| p.eq_ignore_ascii_case(name)).map_or_else(|| name.into(), |p| (*p).into())
}

/// The provider in what a 1Password export says of such a field, `{"provider": "google", "item": {…}}`.
pub fn exported(v: &Value) -> Option<String> {
    let p = named(v.get("provider")?.as_str()?);
    // An id this app doesn't know ("some_company"), in words.
    let known = PROVIDERS.contains(&p.as_str());
    let words = p.replace('_', " ");
    let mut c = words.chars();
    Some(if known { p } else { c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default() }).filter(|p| !p.is_empty())
}

/// A field somebody named *Sign in with* themselves, or another app's export did.
fn called(f: &Field) -> bool {
    matches!(f.kind.as_str(), "text" | "menu") && f.label.trim().eq_ignore_ascii_case(LABEL)
}

/// Whether the field says which provider signs in.
pub fn says(f: &Field) -> bool {
    f.kind == KIND || called(f)
}

/// What a field an import before this type left as text says: 1Password's JSON, under the name "text".
fn left_as_text(f: &Field) -> Option<String> {
    (f.kind == "text" && (f.label == "text" || called(f)) && f.value.starts_with('{')).then(|| serde_json::from_str(&f.value).ok().as_ref().and_then(exported)).flatten()
}

/// Such fields as *Sign in with*, to show and to edit: an app that reads items through this saves them so with the next
/// edit. Never as an item is read from its vault, where an older app's copy for an agent (`Item::child_copy`) would
/// differ and be written over in turn.
pub fn tidy(sections: &mut [Section]) {
    for f in sections.iter_mut().flat_map(|s| &mut s.fields) {
        if let Some(p) = left_as_text(f) {
            (f.label, f.kind, f.value) = (LABEL.into(), KIND.into(), p);
        }
    }
}

/// Which provider signs in to this login, or "".
pub fn provider(it: &Item) -> String {
    if it.kind != "login" {
        return String::new();
    }
    let name = |f: &Field| left_as_text(f).or_else(|| says(f).then(|| named(&f.value)));
    it.sections.iter().flat_map(|s| &s.fields).filter_map(name).find(|p| !p.is_empty()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(fields: &[(&str, &str, &str)]) -> Item {
        let fields = fields.iter().map(|(label, kind, value)| Field { label: (*label).into(), kind: (*kind).into(), value: (*value).into(), ..Default::default() }).collect();
        Item { kind: "login".into(), sections: vec![Section { title: String::new(), fields }], ..Default::default() }
    }

    #[test]
    fn whichever_way_it_was_saved() {
        let json = r#"{"item":{"itemUuid":"a","vaultUuid":"b"},"provider":"github"}"#;
        for (fields, want) in [
            (vec![("Sign in with", KIND, "Google")], "Google"),
            (vec![("Work", KIND, " google ")], "Google"),
            (vec![("Work", KIND, "Acme SSO")], "Acme SSO"),
            (vec![("Work", KIND, ""), ("x", KIND, "Apple")], "Apple"),
            (vec![("sign in with", "text", "Twitter")], "X"),
            (vec![("text", "text", json)], "GitHub"),
            (vec![("Sign In With", "text", json)], "GitHub"),
            (vec![("text", "text", "Google")], ""),
            (vec![("text", "text", r#"{"name":"google"}"#)], ""),
            (vec![("text", "text", "{")], ""),
            (vec![("sign in with", "concealed", "Google")], ""),
            (vec![], ""),
        ] {
            assert_eq!(provider(&login(&fields)), want, "{fields:?}");
        }
        assert_eq!(provider(&Item { kind: "note".into(), ..login(&[("a", KIND, "Google")]) }), "");
        // Shown and saved as the field from now on, and nothing else is touched.
        let mut it = login(&[("text", "text", json), ("text", "text", "{}"), ("Room", "text", json)]);
        let was = it.clone();
        tidy(&mut it.sections);
        let f = &it.sections[0].fields;
        assert_eq!((f[0].label.as_str(), f[0].kind.as_str(), f[0].value.as_str()), (LABEL, KIND, "GitHub"));
        assert_eq!(f[1..], was.sections[0].fields[1..]);
    }

    #[test]
    fn exported_names() {
        for (json, want) in [(r#"{"provider":"google"}"#, Some("Google")), (r#"{"provider":"acme_corp"}"#, Some("Acme corp")), (r#"{"provider":""}"#, None), (r#"{"provider":5}"#, None), ("[]", None)] {
            assert_eq!(exported(&serde_json::from_str(json).unwrap()).as_deref(), want, "{json}");
        }
    }
}

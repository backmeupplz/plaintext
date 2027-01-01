//! A vault's activity in the apps' languages (UI.md "Languages"): each audit entry becomes a `Line`, a sentence
//! template and its values, which `Line::say` puts in a language. The templates are the `/* i18n */` literals in
//! this file; tools/i18n.py writes their translations to i18n/<lang>.json here from the shared memory. The CLI and
//! the MCP server stay English (`describe`, `activity`).

use std::collections::HashMap;
use std::sync::OnceLock;

use plaintext_core::Vault;
use plaintext_core::api::{Hex, safe_text};
use serde_json::Value;

/// A sentence before it's put in a language: its English template and the values of its `{name}`s.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub tpl: &'static str,
    pub vars: Vec<(&'static str, Val)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    /// Said as it is: a username, a title, a tool's name.
    Text(String),
    /// A count; as `n`, it picks the plural form.
    N(u64),
    /// A part of the sentence in the same language ("“GitHub” and 2 more").
    Line(Line),
}

fn line(tpl: &'static str, vars: Vec<(&'static str, Val)>) -> Line {
    Line { tpl, vars }
}

fn text(s: &str) -> Val {
    Val::Text(s.to_string())
}

impl Line {
    /// The sentence in `lang` (`de`, `pt-BR`, `zh-Hant`; one Plaintext doesn't speak is English), for the apps. Each
    /// value is isolated (FSI…PDI), so two Arabic titles in an English list keep their order; Arabic's sentence also
    /// starts with a right-to-left mark, so a Latin username first doesn't turn the line left to right.
    pub fn say(&self, lang: &str) -> String {
        let s = self.fill(lang, true);
        if lang == "ar" { format!("\u{200f}{s}") } else { s }
    }

    /// The English after the name ("saved 2 items"), without marks, for the CLI and the MCP server.
    pub fn predicate(&self) -> String {
        let mut l = self.clone();
        for v in &mut l.vars {
            if v.0 == "who" {
                v.1 = Val::Text(String::new());
            }
        }
        let s = l.fill("en", false);
        s.strip_prefix(' ').map(str::to_string).unwrap_or(s)
    }

    fn fill(&self, lang: &str, isolate: bool) -> String {
        let n = self.vars.iter().find_map(|(k, v)| match v {
            Val::N(n) if *k == "n" => Some(*n),
            _ => None,
        });
        let tpl = match table(lang).get(self.tpl) {
            Some(Value::String(s)) => s.as_str(),
            Some(Value::Object(forms)) => forms.get(plural(lang, n.unwrap_or(0))).or_else(|| forms.get("other")).and_then(Value::as_str).unwrap_or(self.tpl),
            _ => self.tpl,
        };
        // One pass, so a value with braces in it (an item titled "{who}") stays as it is.
        let mut out = String::with_capacity(tpl.len());
        let mut rest = tpl;
        while let Some(i) = rest.find('{') {
            out.push_str(&rest[..i]);
            let after = &rest[i + 1..];
            match after.find('}').and_then(|e| self.vars.iter().find(|v| v.0 == &after[..e]).map(|v| (e, &v.1))) {
                Some((e, v)) => {
                    match v {
                        // Titles and names are other people's: their own bidi controls go (`safe_text`), so only
                        // the isolates added here steer the line.
                        Val::Text(s) if isolate => out.push_str(&format!("\u{2068}{}\u{2069}", safe_text(s, 200, false))),
                        Val::Text(s) => out.push_str(&safe_text(s, 200, false)),
                        Val::N(k) => out.push_str(&k.to_string()),
                        Val::Line(l) => out.push_str(&l.fill(lang, isolate)),
                    }
                    rest = &after[e + 1..];
                }
                None => {
                    out.push('{');
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        out
    }
}

/// The translations, by language (English: only its plural forms).
fn table(lang: &str) -> &'static HashMap<String, Value> {
    static TABLES: OnceLock<HashMap<&'static str, HashMap<String, Value>>> = OnceLock::new();
    let all = TABLES.get_or_init(|| {
        [
            ("en", include_str!("i18n/en.json")),
            ("ar", include_str!("i18n/ar.json")),
            ("de", include_str!("i18n/de.json")),
            ("es", include_str!("i18n/es.json")),
            ("fr", include_str!("i18n/fr.json")),
            ("hi", include_str!("i18n/hi.json")),
            ("id", include_str!("i18n/id.json")),
            ("it", include_str!("i18n/it.json")),
            ("ja", include_str!("i18n/ja.json")),
            ("ko", include_str!("i18n/ko.json")),
            ("nl", include_str!("i18n/nl.json")),
            ("pl", include_str!("i18n/pl.json")),
            ("pt-BR", include_str!("i18n/pt-BR.json")),
            ("pt-PT", include_str!("i18n/pt-PT.json")),
            ("ru", include_str!("i18n/ru.json")),
            ("sv", include_str!("i18n/sv.json")),
            ("th", include_str!("i18n/th.json")),
            ("tr", include_str!("i18n/tr.json")),
            ("uk", include_str!("i18n/uk.json")),
            ("vi", include_str!("i18n/vi.json")),
            ("zh-Hans", include_str!("i18n/zh-Hans.json")),
            ("zh-Hant", include_str!("i18n/zh-Hant.json")),
        ]
        .into_iter()
        .map(|(l, src)| (l, serde_json::from_str(src).unwrap_or_default()))
        .collect()
    });
    all.get(lang).unwrap_or(&all["en"])
}

/// The CLDR plural category of a whole number in `lang` (tools/i18n.py PLURALS says which each language gives); the
/// same rules as the Linux app's l10n.rs.
fn plural(lang: &str, n: u64) -> &'static str {
    let (n10, n100) = (n % 10, n % 100);
    match lang {
        "ar" => match n {
            0 => "zero",
            1 => "one",
            2 => "two",
            _ if (3..=10).contains(&n100) => "few",
            _ if (11..=99).contains(&n100) => "many",
            _ => "other",
        },
        "ru" | "uk" | "pl" => match () {
            _ if n == 1 || (lang != "pl" && n10 == 1 && n100 != 11) => "one",
            _ if (2..=4).contains(&n10) && !(12..=14).contains(&n100) => "few",
            _ => "many",
        },
        "fr" | "pt-BR" | "hi" => if n <= 1 { "one" } else { "other" },
        "ja" | "ko" | "th" | "vi" | "id" | "zh-Hans" | "zh-Hant" => "other",
        _ => if n == 1 { "one" } else { "other" },
    }
}

/// An audit entry by `who` (`Session::describe_line`), with the titles of the items it names where `vault` (this
/// device's copy) has them: "alice saved “GitHub” and “AWS”", "bot used “Deploy token” with run_with_secrets (MCP)".
pub(crate) fn describe(vault: Option<&Vault>, who: &str, action: &str, items: &[Hex], deleted: &[Hex]) -> Line {
    let who = || ("who", text(who));
    let quoted = |t: &str| if safe_text(t, 200, false).trim().is_empty() { line(/* i18n */ "an untitled item", vec![]) } else { line(/* i18n */ "“{title}”", vec![("title", text(t))]) };
    let title = |id: &Hex| vault.and_then(|v| v.get(id)).map(|i| Val::Line(quoted(&i.title)));
    // Up to three titles, then how many more (items deleted for good since have none here).
    let names = |ids: &[Hex], total: u64| -> Option<Val> {
        let known: Vec<Val> = ids.iter().filter_map(title).take(3).collect();
        let more = total.saturating_sub(known.len() as u64);
        let mut k = known.into_iter();
        let (a, b, c) = (k.next()?, k.next(), k.next());
        let l = match (b, c, more) {
            (None, _, 0) => return Some(a),
            (Some(b), None, 0) => line(/* i18n */ "{a} and {b}", vec![("a", a), ("b", b)]),
            (Some(b), Some(c), 0) => line(/* i18n */ "{a}, {b} and {c}", vec![("a", a), ("b", b), ("c", c)]),
            (None, _, n) => line(/* i18n */ "{a} and {n} more", vec![("a", a), ("n", Val::N(n))]),
            (Some(b), None, n) => line(/* i18n */ "{a}, {b} and {n} more", vec![("a", a), ("b", b), ("n", Val::N(n))]),
            (Some(b), Some(c), n) => line(/* i18n */ "{a}, {b}, {c} and {n} more", vec![("a", a), ("b", b), ("c", c), ("n", Val::N(n))]),
        };
        Some(Val::Line(l))
    };
    let count = |k: u64| Val::Line(line(/* i18n */ "{n} items", vec![("n", Val::N(k))]));
    let n = |s: &str| s.trim().parse::<u64>().ok();
    if let Some((w, d)) = action.strip_prefix("write ").and_then(|r| r.split_once(" items, delete "))
        && let (Some(w), Some(d)) = (n(w), n(d))
    {
        let (sw, sd) = (names(items, w).unwrap_or_else(|| count(w)), names(deleted, d).unwrap_or_else(|| count(d)));
        return match (w, d) {
            // A rename, say.
            (0, 0) => line(/* i18n */ "{who} updated the vault", vec![who()]),
            (_, 0) => line(/* i18n */ "{who} saved {items}", vec![who(), ("items", sw)]),
            (0, _) => line(/* i18n */ "{who} deleted {items}", vec![who(), ("items", sd)]),
            _ => line(/* i18n */ "{who} saved {items} and deleted {deleted}", vec![who(), ("items", sw), ("deleted", sd)]),
        };
    }
    if action == "read file"
        && let Some(f) = items.first()
        && let Some(it) = vault.and_then(|v| v.items().find(|(_, i)| i.files.iter().any(|x| x.id == *f)))
    {
        return line(/* i18n */ "{who} downloaded an attachment of {item}", vec![who(), ("item", Val::Line(quoted(&it.1.title)))]);
    }
    if let Some(tool) = action.strip_prefix("use ") {
        // (what it's called, the line with the items it names, the line without).
        let (via, with, without) = match tool {
            "cli:run" => ("plaintext run", /* i18n */ "{who} used {items} with {tool}", /* i18n */ "{who} used {tool}"),
            "cli:inject" => ("plaintext inject", "{who} used {items} with {tool}", "{who} used {tool}"),
            "cli:get" => ("plaintext get", /* i18n */ "{who} looked at {items} with {tool}", /* i18n */ "{who} looked at items with {tool}"),
            "cli:read" => ("plaintext read", /* i18n */ "{who} read {items} with {tool}", /* i18n */ "{who} read items with {tool}"),
            "cli:totp" => ("plaintext totp", /* i18n */ "{who} read the one-time code of {items} with {tool}", /* i18n */ "{who} read a one-time code with {tool}"),
            "cli:download" => ("plaintext download", /* i18n */ "{who} downloaded an attachment of {items} with {tool}", /* i18n */ "{who} downloaded an attachment with {tool}"),
            "cli:ssh-agent" => ("plaintext ssh-agent", "{who} used {items} with {tool}", "{who} used {tool}"),
            "cli:ls" => ("plaintext ls", /* i18n */ "{who} listed items with {tool}", "{who} listed items with {tool}"),
            "mcp:run_with_secrets" => ("run_with_secrets (MCP)", "{who} used {items} with {tool}", "{who} used {tool}"),
            "mcp:sign_in_with_passkey" => ("sign_in_with_passkey (MCP)", "{who} used {items} with {tool}", "{who} used {tool}"),
            "mcp:read_secret" => ("read_secret (MCP)", "{who} read {items} with {tool}", "{who} read items with {tool}"),
            "mcp:get_item" => ("get_item (MCP)", "{who} looked at {items} with {tool}", "{who} looked at items with {tool}"),
            "mcp:list_items" => ("list_items (MCP)", "{who} listed items with {tool}", "{who} listed items with {tool}"),
            "mcp:search_items" => ("search_items (MCP)", /* i18n */ "{who} searched items with {tool}", "{who} searched items with {tool}"),
            "mcp:find_duplicates" => ("find_duplicates (MCP)", /* i18n */ "{who} looked for duplicates with {tool}", "{who} looked for duplicates with {tool}"),
            "mcp:watchtower" => ("watchtower (MCP)", /* i18n */ "{who} checked items with {tool}", "{who} checked items with {tool}"),
            "mcp:list_tags" => ("list_tags (MCP)", /* i18n */ "{who} listed tags with {tool}", "{who} listed tags with {tool}"),
            t => (t, "{who} used {items} with {tool}", "{who} used {tool}"),
        };
        let what = match names(items, items.len() as u64) {
            Some(v) => Some(v),
            None if items.is_empty() => None,
            None if items.len() == 1 => Some(Val::Line(line(/* i18n */ "an item no longer here", vec![]))),
            None => Some(Val::Line(line(/* i18n */ "{n} items no longer here", vec![("n", Val::N(items.len() as u64))]))),
        };
        return match what {
            Some(v) => line(with, vec![who(), ("items", v), ("tool", text(via))]),
            None => line(without, vec![who(), ("tool", text(via))]),
        };
    }
    if action.starts_with("roster v") {
        return line(/* i18n */ "{who} changed who has access", vec![who()]);
    }
    if let Some(agent) = action.strip_prefix("clear ") {
        return line(/* i18n */ "{who} cleared {agent}'s activity", vec![who(), ("agent", text(agent))]);
    }
    let tpl = match action {
        // A pull: every item it may have, which is all the server can tell (what it used is `use TOOL`).
        "read" => /* i18n */ "{who} opened the vault",
        "read file" => /* i18n */ "{who} downloaded an attachment",
        "staging a big push" => /* i18n */ "{who} started saving a large change",
        "left" => /* i18n */ "{who} left the vault",
        "account deleted" => /* i18n */ "{who} deleted their account",
        // A newer server's: as it says it.
        other => return line("{who} {action}", vec![who(), ("action", Val::Text(other.replace('_', " ")))]),
    };
    line(tpl, vec![who()])
}

/// Where an agent's event happened when this device doesn't have that vault (`AgentEvent::vault_name`).
pub const NO_VAULT: &str = /* i18n */ "a vault not on this device";

/// `NO_VAULT` or another text the apps' activity shows by itself, in `lang`.
pub fn lookup(s: &str, lang: &str) -> String {
    match table(lang).get(s) {
        Some(Value::String(t)) if lang == "ar" => format!("\u{200f}{t}"),
        Some(Value::String(t)) => t.clone(),
        _ => s.to_string(),
    }
}

// Last in the file: tools/i18n.py reads the templates only up to here.
#[cfg(test)]
mod tests {
    use super::*;

    fn quoted_for_test(t: &str) -> Line {
        line("“{title}”", vec![("title", text(t))])
    }

    #[test]
    fn lines_in_every_language() {
        let saved = describe(None, "alice", "write 2 items, delete 1", &[], &[]);
        assert_eq!(saved.say("en"), "\u{2068}alice\u{2069} saved 2 items and deleted 1 item");
        assert_eq!(saved.predicate(), "saved 2 items and deleted 1 item");
        assert_eq!(describe(None, "bot", "use cli:get", &[], &[]).predicate(), "looked at items with plaintext get");
        assert_eq!(describe(None, "bot", "use cli:get", &[], &[]).say("xx"), describe(None, "bot", "use cli:get", &[], &[]).say("en"));
        // A value with braces stays as it is; Arabic starts right to left.
        assert_eq!(describe(None, "{who}", "read", &[], &[]).say("en"), "\u{2068}{who}\u{2069} opened the vault");
        assert!(describe(None, "alice", "read", &[], &[]).say("ar").starts_with("\u{200f}\u{2068}alice\u{2069}"));
        let one = line("{a} and {n} more", vec![("a", Val::Line(quoted_for_test("GitHub"))), ("n", Val::N(2))]);
        for lang in ["de", "ru", "ja", "zh-Hans", "hi", "pl"] {
            let s = describe(None, "alice", "write 3 items, delete 0", &[], &[]).say(lang);
            assert!(s.contains("alice") && s.contains('3') && !s.contains('{') && !s.contains("saved"), "{lang}: {s}");
            let l = Line { tpl: "{who} saved {items}", vars: vec![("who", text("alice")), ("items", Val::Line(one.clone()))] }.say(lang);
            assert!(l.contains("GitHub") && l.contains('2') && !l.contains('{'), "{lang}: {l}");
        }
        // A title's own bidi controls go; only the isolates added here stay. One of nothing but them is untitled.
        let evil = Line { tpl: "{who} saved {items}", vars: vec![("who", text("a\u{202e}b")), ("items", Val::Line(quoted_for_test("x\u{2066}y")))] };
        assert_eq!(evil.predicate(), "saved “xy”");
        assert_eq!(evil.say("en"), "\u{2068}ab\u{2069} saved “\u{2068}xy\u{2069}”");
        let mut v = Vault::new(plaintext_core::new_item_id());
        let blank = plaintext_core::new_item_id();
        v.put(blank, plaintext_core::item::Item { title: "\u{200b}\u{202e}".into(), ..Default::default() });
        assert_eq!(describe(Some(&v), "", "write 1 items, delete 0", &[blank], &[]).predicate(), "saved an untitled item");
        assert_eq!(lookup(NO_VAULT, "en"), NO_VAULT);
        assert_ne!(lookup(NO_VAULT, "de"), NO_VAULT);
    }

    /// Every template `describe` can make, nested ones too, is translated (one left unmarked would stay English), but
    /// for the `{who} {action}` fallback, which says a newer server's action as the server does.
    #[test]
    fn every_line_is_translated() {
        let mut v = Vault::new(plaintext_core::new_item_id());
        let ids: Vec<Hex> = (0..4).map(|_| plaintext_core::new_item_id()).collect();
        let file = plaintext_core::new_item_id();
        for (i, id) in ids.iter().enumerate() {
            let mut it = plaintext_core::item::Item { title: if i == 3 { String::new() } else { format!("t{i}") }, ..Default::default() };
            if i == 0 {
                it.files.push(plaintext_core::item::FileRef { id: file, name: "a".into(), size: 1, key: Default::default(), hash: Default::default() });
            }
            v.put(*id, it);
        }
        let gone = [plaintext_core::new_item_id(), plaintext_core::new_item_id()];
        let mut lines = vec![];
        for (k, w, d) in [(0, 0, 0), (1, 1, 0), (2, 2, 0), (2, 0, 2), (3, 3, 1), (1, 5, 0), (2, 6, 0), (3, 7, 0)] {
            lines.push(describe(Some(&v), "a", &format!("write {w} items, delete {d}"), &ids[..k], &ids[3..3 + d.min(1)]));
            lines.push(describe(None, "a", &format!("write {w} items, delete {d}"), &[], &[]));
        }
        lines.push(describe(Some(&v), "a", "read file", &[file], &[]));
        for a in ["read", "read file", "staging a big push", "left", "account deleted", "roster v2", "clear bot"] {
            lines.push(describe(None, "a", a, &[], &[]));
        }
        for tool in plaintext_core::api::AUDIT_TOOLS {
            for items in [&ids[..1], &[][..], &gone[..1], &gone[..]] {
                lines.push(describe(Some(&v), "a", &format!("use {tool}"), items, &[]));
            }
        }
        fn walk(l: &Line, out: &mut Vec<&'static str>) {
            out.push(l.tpl);
            for (_, v) in &l.vars {
                if let Val::Line(n) = v {
                    walk(n, out);
                }
            }
        }
        let mut tpls = vec![];
        lines.iter().for_each(|l| walk(l, &mut tpls));
        for t in tpls {
            assert!(table("de").contains_key(t), "{t} isn't translated: mark it /* i18n */");
        }
    }
}

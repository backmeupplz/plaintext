//! Cards and identities for the system's Autofill (Android's; the Apple apps can call the same): what of an item goes
//! into a field, in what format. A port of the extension's `extension/lib/fields.js` (`profile`, `value`, `option`),
//! which keeps the same rules; its tests are mirrored here. Never a card's PIN.

use std::collections::HashMap;

use plaintext_client::plaintext_core::{card, dates, item::Item};

use crate::{ItemSummary, PlaintextApp, PlaintextError, Res, not_found, summary};

/// A field Autofill fills from a card or an identity: its token (an html `autocomplete` value, such as `cc-number` or
/// `postal-code`; Android's hints map to them) and what shapes the text (as `fields.js`'s `value` reads a field).
#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct ProfileField {
    pub token: String,
    /// `input`, `textarea` (a box for several lines) or `select`.
    pub tag: String,
    /// An input's html type (`month` takes `YYYY-MM`), else empty.
    pub input_type: String,
    pub placeholder: String,
    /// The most characters it takes; 0 or less for no limit.
    pub max_length: i32,
    /// A list's choices, as shown: the one to pick is `ProfileFill::option`.
    pub options: Vec<String>,
}

/// What goes into a `ProfileField`: `text`, or for a list the index of its option (-1: none). Empty text: nothing.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ProfileFill {
    pub text: String,
    pub option: i32,
}

const CARD: &[&str] = &["cc-name", "cc-given-name", "cc-family-name", "cc-number", "cc-csc", "cc-exp", "cc-exp-month", "cc-exp-year", "cc-type"];
const IDENTITY: &[&str] = &[
    "name", "given-name", "additional-name", "family-name", "email", "tel", "organization", "street-address", "address-line1", "address-line2", "address-level2",
    "address-level1", "postal-code", "country", "country-name",
];

/// What a card fills besides its own fields (`CARD`): its holder's name and its billing address (`fields.js`'s `BILLING`).
const BILLING: &[&str] =
    &["name", "given-name", "family-name", "street-address", "address-line1", "address-line2", "address-level2", "address-level1", "postal-code", "country", "country-name"];

/// `card` or `identity`, the kind of item that fills a field of `token`; None for any other token.
pub fn token_kind(token: &str) -> Option<&'static str> {
    if CARD.contains(&token) {
        Some("card")
    } else if IDENTITY.contains(&token) {
        Some("identity")
    } else {
        None
    }
}

#[uniffi::export]
impl PlaintextApp {
    /// Every card (`kind` "card") or identity ("identity") that Autofill can fill, favorites first. Archived and
    /// deleted items are left out.
    pub fn autofill_profiles(&self, kind: String) -> Vec<ItemSummary> {
        let rows = self.rows.read().expect("lock");
        let mut out: Vec<ItemSummary> = rows.iter().filter(|r| r.item.kind == kind && !r.item.archived && !r.item.is_trashed()).map(summary).collect();
        out.sort_by_key(|i| (!i.favorite, i.title.to_lowercase()));
        out
    }

    /// What the card or identity fills into each of `fields`, in order: a field for another kind of item (a card's
    /// field for an identity) gets nothing, but a card has its holder's name and address too. Never a card's PIN.
    pub fn fill_profile(&self, account: String, vault: String, id: String, fields: Vec<ProfileField>) -> Res<Vec<ProfileFill>> {
        let rows = self.rows.read().expect("lock");
        let r = rows
            .iter()
            .find(|r| r.account == account && r.vault.to_string() == vault && r.id.to_string() == id && !r.item.archived && !r.item.is_trashed())
            .ok_or_else(|| not_found("that item"))?;
        let v = profile(&r.item).ok_or_else(|| PlaintextError::Invalid { message: format!("{} isn't a card or an identity", r.item.title) })?;
        Ok(fields
            .iter()
            .map(|f| {
                let text = if fills(&r.item.kind, &f.token) { value(&f.token, &v, f) } else { String::new() };
                let option = if f.tag != "select" || text.is_empty() { -1 } else { option(&f.token, &text, &f.options) };
                ProfileFill { text, option }
            })
            .collect())
    }
}

/// Whether an item of `kind` fills a field of `token`.
fn fills(kind: &str, token: &str) -> bool {
    token_kind(token) == Some(kind) || (kind == "card" && BILLING.contains(&token))
}

/// `fields.js`'s `words`: camelCase split, lower case, `_-.[]` runs as one space.
fn words(s: &str) -> String {
    let mut spaced = String::new();
    let mut prev_lower = false;
    for c in s.chars() {
        if prev_lower && c.is_ascii_uppercase() {
            spaced.push(' ');
        }
        prev_lower = c.is_ascii_lowercase();
        spaced.push(c);
    }
    let mut out = String::new();
    let mut run = false;
    for c in spaced.to_lowercase().chars() {
        if matches!(c, '_' | '-' | '.' | '[' | ']') {
            if !run {
                out.push(' ');
            }
            run = true;
        } else {
            out.push(c);
            run = false;
        }
    }
    out.trim().to_string()
}

/// What an item fills, keyed as `value` takes them (`fields.js`'s `profile`). None for other kinds. Never a card's PIN.
fn profile(item: &Item) -> Option<HashMap<&'static str, String>> {
    let mut by: HashMap<String, String> = HashMap::new();
    let mut typed: HashMap<&str, String> = HashMap::new();
    for f in item.sections.iter().flat_map(|s| &s.fields) {
        let v = f.value.trim();
        if v.is_empty() {
            continue;
        }
        by.entry(words(&f.label)).or_insert_with(|| v.to_string());
        typed.entry(f.kind.as_str()).or_insert_with(|| v.to_string());
    }
    let get = |names: &[&str]| names.iter().find_map(|n| by.get(*n).filter(|v| !v.is_empty()).cloned()).unwrap_or_default();
    let typed = |k: &str| typed.get(k).cloned().unwrap_or_default();
    let or = |a: String, b: String| if a.is_empty() { b } else { a };
    let mut v = HashMap::new();
    if !matches!(item.kind.as_str(), "card" | "identity") {
        return None;
    }
    let separate = !or(get(&["city", "town"]), get(&["postal code", "zip", "zip code", "postcode"])).is_empty();
    let a = address(&or(get(&["address", "address 1", "street", "street address", "billing address"]), typed("address")), separate);
    v.insert("line2", or(get(&["address 2", "address line 2"]), a.line2));
    v.insert("city", or(get(&["city", "town"]), a.city));
    v.insert("state", or(get(&["state", "province", "region", "county"]), a.state));
    v.insert("postal", or(get(&["postal code", "zip", "zip code", "postcode"]), a.postal));
    v.insert("country", or(get(&["country"]), a.country));
    v.insert("street", a.street);
    v.insert("full", a.full);
    match item.kind.as_str() {
        "card" => {
            let (year, month) = expiry(&get(&["expiry date", "expiration date", "expiry", "expires", "exp date"]));
            let name = get(&["cardholder name", "name on card", "cardholder", "name"]);
            let (given, family) = name.split_once(' ').unwrap_or((&name, ""));
            v.insert("given", given.to_string());
            v.insert("family", family.to_string());
            v.insert("name", name);
            v.insert("number", or(get(&["number", "card number"]), typed("card_number")).chars().filter(|c| !c.is_whitespace() && *c != '-').collect());
            v.insert("csc", get(&["verification number", "cvv", "cvc", "security code", "csc"]));
            v.insert("month", month);
            v.insert("year", year);
            v.insert("type", card::shown_type(&item.kind, &item.sections));
        }
        _ => {
            let given = get(&["first name", "given name"]);
            let middle = get(&["middle name"]);
            let family = get(&["last name", "family name", "surname"]);
            let full_name = [&given, &middle, &family].into_iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" ");
            v.insert("name", or(get(&["full name", "name"]), full_name));
            v.insert("email", or(get(&["email", "e mail", "email address"]), typed("email")));
            v.insert("tel", or(get(&["phone", "telephone", "mobile", "phone number"]), typed("phone")));
            v.insert("organization", get(&["company", "organization", "organisation"]));
            v.insert("given", given);
            v.insert("middle", middle);
            v.insert("family", family);
        }
    }
    Some(v)
}

#[derive(Default, Debug, PartialEq)]
struct Address {
    street: String,
    full: String,
    line2: String,
    city: String,
    state: String,
    postal: String,
    country: String,
}

/// `fields.js`'s `address`: the street, the whole address, and, when the item keeps no city or postcode of its own
/// (`separate`), what a later line that reads as a town gives (see there).
fn address(text: &str, separate: bool) -> Address {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.len() < 2 {
        let one = !separate && text.contains(',');
        return Address {
            street: if one { text.split(',').next().unwrap_or_default().trim().to_string() } else { text.trim().to_string() },
            full: if one { text.trim().to_string() } else { String::new() },
            ..Default::default()
        };
    }
    let mut out = Address { street: lines[0].to_string(), full: lines.join("\n"), ..Default::default() };
    let last = lines.len() - 1;
    let at = if lines[last].chars().any(|c| c.is_ascii_digit()) { last } else { last - 1 };
    let towns = lines.iter().skip(1).filter(|l| town(l).is_some()).count();
    let Some((city, state, postal)) = (if separate || at < 1 || towns != 1 { None } else { town(lines[at]) }) else { return out };
    out.city = city;
    out.state = state;
    out.postal = postal;
    out.line2 = lines[1..at].join(", ");
    out.country = if at < last { lines[last].to_string() } else { String::new() };
    out
}

/// `fields.js`'s `town`: "Springfield, IL 62701", "Springfield, 62701-1234", "10115 Berlin", "D-10115 Berlin" or
/// "1015 CJ Amsterdam" → (city, state, postcode), else None.
fn town(l: &str) -> Option<(String, String, String)> {
    let digit = |c: char| c.is_ascii_digit();
    // City, [state] postcode.
    if let Some((city, rest)) = l.split_once(',') {
        let rest = rest.trim_start();
        let at = rest.find(digit);
        if !city.is_empty() && !city.contains(digit) && let Some(at) = at {
            let (state, postal) = rest.split_at(at);
            let state_ok = state.is_empty() || (state.ends_with(char::is_whitespace) && !state.trim().is_empty() && !state.contains(','));
            let p: Vec<char> = postal.chars().collect();
            let postal_ok = (4..=10).contains(&p.len()) && p[p.len() - 1].is_ascii_digit() && p.iter().all(|c| c.is_ascii_digit() || *c == ' ' || *c == '-');
            if state_ok && postal_ok {
                return Some((city.trim().to_string(), state.trim().to_string(), postal.to_string()));
            }
        }
    }
    // [A-] postcode city: "1015 CJ" or four or five digits.
    let s = match l.split_once('-') {
        Some((p, rest)) if (1..=2).contains(&p.len()) && p.chars().all(|c| c.is_ascii_uppercase()) => rest,
        _ => l,
    };
    let n = s.chars().take_while(|c| c.is_ascii_digit()).count();
    let city_of = |rest: &str| -> Option<String> {
        let t = rest.trim_start();
        (t.len() < rest.len() && !t.is_empty() && !t.contains(digit) && !t.contains(',')).then(|| t.to_string())
    };
    let b = s.as_bytes();
    let mut found = None;
    if n == 4 {
        let letters = if b.get(4) == Some(&b' ') { 5 } else { 4 };
        if b.len() >= letters + 2 && b[letters..letters + 2].iter().all(u8::is_ascii_uppercase) {
            found = city_of(&s[letters + 2..]).map(|c| (s[..letters + 2].to_string(), c));
        }
    }
    if found.is_none() && (n == 4 || n == 5) {
        found = city_of(&s[n..]).map(|c| (s[..n].to_string(), c));
    }
    let (postal, city) = found?;
    let city = city.trim().to_string();
    // "1200 Market Street" is a street with its number, not a postcode and a town.
    let end = city.to_lowercase();
    let end = end.strip_suffix('.').unwrap_or(&end);
    let last = end.rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).next().unwrap_or_default();
    let streets = ["st", "street", "ave", "avenue", "rd", "road", "blvd", "boulevard", "pkwy", "parkway", "dr", "drive", "ln", "lane", "way", "hwy", "highway", "broadway"];
    if streets.contains(&last) {
        return None;
    }
    Some((city, String::new(), postal))
}

/// A card's expiry → (YYYY, MM), else empty: `YYYY-MM` (as the apps keep it), a whole date's, or `MM/YY` or `MM/YYYY`,
/// with any separator.
fn expiry(s: &str) -> (String, String) {
    let starts = |n: &usize| s.bytes().take(*n).enumerate().all(|(i, c)| if i == 4 { c == b'-' } else { c.is_ascii_digit() }) && s.as_bytes().get(*n).is_some_and(|c| !c.is_ascii_digit());
    let date = [6, 7].into_iter().find(starts).and_then(|n| s.get(..n));
    dates::month(date.unwrap_or(s)).map(|(y, m)| (y.to_string(), format!("{m:02}"))).unwrap_or_default()
}

/// The text for a field of `token`, from `profile`'s values, shaped by the field (`fields.js`'s `value`). Empty when
/// the item has nothing for it.
fn value(token: &str, v: &HashMap<&'static str, String>, f: &ProfileField) -> String {
    let get = |k: &str| v.get(k).cloned().unwrap_or_default();
    let ph = f.placeholder.as_str();
    let ph_lower = ph.to_lowercase();
    let short = f.max_length == 2 || ph.trim().eq_ignore_ascii_case("yy");
    let (year, month) = (get("year"), get("month"));
    match token {
        "cc-name" | "name" => get("name"),
        "cc-given-name" => get("name").split(' ').next().unwrap_or_default().to_string(),
        "cc-family-name" => get("name").split(' ').skip(1).collect::<Vec<_>>().join(" "),
        "cc-number" => get("number"),
        "cc-csc" => get("csc"),
        "cc-type" => get("type"),
        "cc-exp-month" => month,
        "cc-exp-year" if year.len() > 2 && short => year[2..].to_string(),
        "cc-exp-year" => year,
        "cc-exp" => {
            if year.len() < 4 || month.is_empty() {
                return String::new();
            }
            if f.input_type == "month" {
                return format!("{year}-{month}");
            }
            let long = ph_lower.contains("yyyy") || (f.max_length >= 7 && !ph_lower.contains("yy"));
            let c: Vec<char> = ph.chars().collect();
            let spaced = (1..c.len().saturating_sub(1)).any(|i| c[i] == '/' && c[i - 1].is_whitespace() && c[i + 1].is_whitespace());
            let sep = if spaced { " / " } else if ph.contains('-') { "-" } else { "/" };
            let out = format!("{month}{sep}{}", if long { &year[..] } else { &year[2..] });
            // A spaced "MM / YY" longer than its box takes no spaces, or the page cuts it short.
            if f.max_length > 0 && out.chars().count() > f.max_length as usize { out.replace(' ', "") } else { out }
        }
        "given-name" => get("given"),
        "additional-name" => get("middle"),
        "family-name" => get("family"),
        "email" => get("email"),
        "tel" => get("tel"),
        "organization" => get("organization"),
        "street-address" => {
            // A box for the whole address takes all of it; a one-line street box only the street (and line 2).
            let area = f.tag == "textarea";
            if area && !get("full").is_empty() {
                return get("full");
            }
            [get("street"), get("line2")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(if area { "\n" } else { ", " })
        }
        "address-line1" => get("street"),
        "address-line2" => get("line2"),
        "address-level2" => get("city"),
        "address-level1" => get("state"),
        "postal-code" => get("postal"),
        "country" | "country-name" => get("country"),
        _ => String::new(),
    }
}

const MONTHS: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];

/// Which of a list's `options` to pick for `text` of `token`, or -1 (`fields.js`'s `option`, by the shown text only:
/// Android's lists give no values).
fn option(token: &str, text: &str, options: &[String]) -> i32 {
    let norm = |s: &str| s.trim().to_lowercase();
    let mut want = vec![norm(text)];
    let n: Option<usize> = text.trim().parse().ok();
    if token == "cc-exp-month"
        && let Some(n) = n
    {
        want.push(n.to_string());
        if let Some(m) = n.checked_sub(1).and_then(|i| MONTHS.get(i)) {
            want.push(m.to_string());
            want.push(m[..3].to_string());
        }
    }
    if token == "cc-exp-year" {
        want.push(if text.len() == 4 { text[2..].to_string() } else { format!("20{text}") });
    }
    let index = |i: Option<usize>| i.map_or(-1, |i| i as i32);
    if token == "cc-type" {
        return index(card::option(text, options));
    }
    let exact = options.iter().position(|o| want.contains(&norm(o)));
    if exact.is_some() || token != "cc-exp-month" {
        return index(exact);
    }
    // "01 - January" and the like.
    let Some(n) = n else { return -1 };
    let n = n.to_string();
    index(options.iter().position(|o| {
        let o = norm(o);
        let o = o.strip_prefix('0').filter(|r| r.starts_with(&n)).unwrap_or(&o);
        o.strip_prefix(&n).is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use plaintext_client::plaintext_core::item::{Field, Section};

    fn item(kind: &str, fields: &[(&str, &str, &str)]) -> Item {
        let mut i = Item { kind: kind.into(), ..Default::default() };
        i.sections = vec![Section { title: String::new(), fields: fields.iter().map(|(l, t, v)| Field { label: l.to_string(), kind: t.to_string(), value: v.to_string(), ..Default::default() }).collect() }];
        i
    }
    fn f(o: impl FnOnce(&mut ProfileField)) -> ProfileField {
        let mut f = ProfileField { tag: "input".into(), ..Default::default() };
        o(&mut f);
        f
    }
    fn vals(pairs: &[(&'static str, &str)]) -> HashMap<&'static str, String> {
        pairs.iter().map(|(k, v)| (*k, v.to_string())).collect()
    }
    fn multi(text: &str) -> HashMap<&'static str, String> {
        profile(&item("identity", &[("Address", "address", text)])).unwrap()
    }
    fn parts(v: &HashMap<&'static str, String>, keys: &[&str]) -> Vec<String> {
        keys.iter().map(|k| v[k].clone()).collect()
    }

    #[test]
    fn card_values_never_the_pin() {
        let card = item(
            "card",
            &[
                ("Cardholder name", "text", "Alice Example"),
                ("Type", "card_type", "Visa"),
                ("Number", "card_number", "4111 1111-1111 1111"),
                ("Verification number", "concealed", "123"),
                ("Expiry date", "month_year", "2029-07"),
                ("Valid from", "month_year", "2024-01"),
                ("PIN", "concealed", "9876"),
                ("Address", "address", "1 Main St\nSpringfield, IL 62701\nUSA"),
            ],
        );
        let p = profile(&card).unwrap();
        let own = [("name", "Alice Example"), ("number", "4111111111111111"), ("csc", "123"), ("month", "07"), ("year", "2029"), ("type", "Visa")];
        // Its holder and billing address, for the form around the card's fields.
        let holder = [("given", "Alice"), ("family", "Example"), ("street", "1 Main St"), ("line2", ""), ("city", "Springfield"), ("state", "IL"), ("postal", "62701"), ("country", "USA")];
        assert_eq!(p, vals(&[&own[..], &holder, &[("full", "1 Main St\nSpringfield, IL 62701\nUSA")]].concat()));
        assert!(fills("card", "postal-code") && fills("card", "name") && !fills("card", "email") && !fills("card", "tel") && !fills("identity", "cc-number"));
        assert!(!p.values().any(|v| v.contains("9876")), "never the PIN");
        // In any style a card or a person writes one, as older apps kept what was typed.
        for s in ["7/31", "07/31", "07 / 2031", "7.2031", "07-31", "2031-07", "2031/7", "2031-07-31", "2031-7-31", "2031-07-31T00:00:00Z", " 07/2031 ", "07,31", "2031年7月", "２０３１-０７", "०७/३१", "٠٧/٢٠٣١"] {
            assert_eq!(expiry(s), ("2031".into(), "07".into()), "{s}");
        }
        // A type nobody filled in is the number's network, by the name the site's menu has for it.
        let amex = profile(&item("card", &[("Type", "card_type", ""), ("Number", "card_number", "3782 822463 10005")])).unwrap();
        assert_eq!(amex["type"], "American Express");
        assert_eq!(option("cc-type", &amex["type"], &["Card type", "Visa", "AMEX"].map(String::from)), 2);
        assert_eq!(option("cc-type", "Visa", &["Visa credit", "Visa debit"].map(String::from)), -1);
        // Text that isn't a date gives none, wherever its characters' bytes fall.
        for s in ["七月 2029", "２０２９x０７", "12/2029x", "2029-", "13/29", "31/07/2031", "0731", "2031-071", "12/9999", "7/2/31"] {
            assert_eq!(expiry(s), (String::new(), String::new()), "{s}");
        }
        assert_eq!(profile(&item("login", &[])), None);
        assert_eq!(profile(&item("passport", &[])), None);
    }

    #[test]
    fn identity_values_and_addresses() {
        let id = profile(&item(
            "identity",
            &[
                ("First name", "", "Alice"),
                ("Last name", "", "Example"),
                ("Address", "address", "1 Main St"),
                ("City", "", "Springfield"),
                ("Postal code", "", "62701"),
                ("Email", "email", "alice@example.com"),
                ("Phone", "phone", "+1 555 0100"),
            ],
        ))
        .unwrap();
        assert_eq!(parts(&id, &["name", "street", "city", "tel"]), ["Alice Example", "1 Main St", "Springfield", "+1 555 0100"]);
        let input = f(|_| {});
        let area = f(|f| f.tag = "textarea".into());

        let line = multi("1 Main St, Springfield, IL, 62701, US");
        assert_eq!(line["street"], "1 Main St");
        assert_eq!(value("street-address", &line, &input), "1 Main St");
        assert_eq!(value("street-address", &line, &area), "1 Main St, Springfield, IL, 62701, US");
        assert_eq!(value("address-line1", &line, &input), "1 Main St");

        let keys = ["street", "line2", "city", "state", "postal", "country"];
        let us = multi("1 Main St\nSpringfield, IL 62701\nUSA");
        assert_eq!(parts(&us, &keys), ["1 Main St", "", "Springfield", "IL", "62701", "USA"]);
        assert_eq!(value("street-address", &us, &input), "1 Main St");
        assert_eq!(value("street-address", &us, &area), "1 Main St\nSpringfield, IL 62701\nUSA");
        let de = multi("2 Work Rd\r\nApt 4\r\n62702 Springfield\r\nGermany");
        assert_eq!(parts(&de, &keys), ["2 Work Rd", "Apt 4", "Springfield", "", "62702", "Germany"]);
        assert_eq!(value("street-address", &de, &input), "2 Work Rd, Apt 4");
        let uk = multi("10 Downing St\nLondon\nSW1A 2AA");
        assert_eq!(parts(&uk, &["street", "line2", "city", "postal", "country"]), ["10 Downing St", "", "", "", ""]);
        let acme = multi("Acme Inc\n1600 Amphitheatre Pkwy\nMountain View, CA 94043\nUSA");
        assert_eq!(parts(&acme, &["street", "line2", "city", "postal", "country"]), ["Acme Inc", "1600 Amphitheatre Pkwy", "Mountain View", "94043", "USA"]);
        assert_eq!(multi("1 Main St\n10115 Berlin\n80331 Munich")["city"], "");
        assert_eq!(parts(&multi("Keizersgracht 1\n1015 CJ Amsterdam\nNetherlands"), &["city", "postal", "country"]), ["Amsterdam", "1015 CJ", "Netherlands"]);
        assert_eq!(parts(&multi("Hauptstr. 5\nD-10115 Berlin"), &["city", "postal", "country"]), ["Berlin", "10115", ""]);
        assert_eq!(multi("Unit 5\n1200 Market Street\nUSA")["city"], "");
        assert_eq!(multi("1 Main St\n1234 NE Broadway")["city"], "");
        assert_eq!(multi("1 Main St\nSpringfield, 62701\nIllinois\nUSA")["country"], "");
        assert_eq!(multi("1 Main St\nSpringfield, 62701-1234")["postal"], "62701-1234");
        let own = profile(&item("identity", &[("Address", "", "1 Main St\nSpringfield, IL 62701"), ("City", "", "Shelbyville")])).unwrap();
        assert_eq!(parts(&own, &["street", "city", "postal", "state"]), ["1 Main St", "Shelbyville", "", ""]);
    }

    #[test]
    fn values_take_the_fields_shape() {
        let v = vals(&[("month", "07"), ("year", "2029"), ("name", "Alice B Example"), ("street", "1 Main St"), ("line2", "Apt 2")]);
        let exp = |o: fn(&mut ProfileField)| value("cc-exp", &v, &f(o));
        assert_eq!(exp(|f| f.placeholder = "MM/YY".into()), "07/29");
        assert_eq!(exp(|f| f.placeholder = "MM / YYYY".into()), "07 / 2029");
        assert_eq!(exp(|f| f.max_length = 7), "07/2029");
        assert_eq!(
            exp(|f| {
                f.placeholder = "MM / YY".into();
                f.max_length = 5
            }),
            "07/29"
        );
        assert_eq!(
            exp(|f| {
                f.placeholder = "MM / YY".into();
                f.max_length = -1
            }),
            "07 / 29"
        );
        assert_eq!(
            exp(|f| {
                f.placeholder = "MM / YYYY".into();
                f.max_length = 7
            }),
            "07/2029"
        );
        assert_eq!(exp(|f| f.placeholder = "MM-YY".into()), "07-29");
        assert_eq!(exp(|f| f.input_type = "month".into()), "2029-07");
        assert_eq!(value("cc-exp-year", &v, &f(|f| f.max_length = 2)), "29");
        assert_eq!(value("cc-exp-year", &v, &f(|_| {})), "2029");
        assert_eq!(value("cc-given-name", &v, &f(|_| {})), "Alice");
        assert_eq!(value("cc-family-name", &v, &f(|_| {})), "B Example");
        assert_eq!(value("street-address", &v, &f(|f| f.tag = "textarea".into())), "1 Main St\nApt 2");
        assert_eq!(value("cc-exp", &vals(&[("month", ""), ("year", "")]), &f(|_| {})), "");
        assert_eq!(value("cc-pin", &vals(&[("csc", "123")]), &f(|_| {})), "", "no token for a PIN");
    }

    #[test]
    fn list_options() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let abbr = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let months: Vec<String> = std::iter::once("Month".to_string()).chain((1..=12).map(|i| format!("{i:02} - {}", abbr[i - 1]))).collect();
        assert_eq!(option("cc-exp-month", "07", &months), 7);
        assert_eq!(option("cc-exp-month", "07", &s(&["January", "July"])), 1);
        assert_eq!(option("cc-exp-month", "07", &s(&["Month", "6", "7"])), 2);
        assert_eq!(option("cc-exp-month", "07", &s(&["1 Jan", "10 Oct", "7 Jul"])), 2);
        assert_eq!(option("cc-exp-year", "2029", &s(&["28", "29"])), 1);
        assert_eq!(option("country", "Germany", &s(&["Germany"])), 0);
        assert_eq!(option("country", "Narnia", &s(&["Germany"])), -1);
    }

    #[test]
    fn camel_and_punctuation_words() {
        assert_eq!(words("Expiry date"), "expiry date");
        assert_eq!(words("cardholderName"), "cardholder name");
        assert_eq!(words("address_line-2"), "address line 2");
    }
}

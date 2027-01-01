//! Password generator, one-time codes and Watchtower checks. All local: the only
//! network checks are the breached passwords, which send just 5 hex chars of a SHA-1
//! hash, and the list of breached sites, downloaded whole.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::api::Hex;
use crate::findings::{self, DAY_MS, SiteBreach, SiteBreaches};
use crate::item::Item;

const WORDS: &str = include_str!("eff_words.txt");

/// A uniformly random index below `n` (rejection sampling, no modulo bias).
fn below(n: u32) -> u32 {
    let zone = u32::MAX - (u32::MAX % n);
    loop {
        let r = u32::from_le_bytes(crate::crypto::random());
        if r < zone {
            return r % n;
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Recipe {
    Random { length: u32, digits: bool, symbols: bool },
    /// Words from the EFF large list (12.9 bits each). `number` puts a digit
    /// after one of the words (absent in older recipes, so it defaults to off).
    Memorable {
        words: u32,
        separator: String,
        capitalize: bool,
        #[serde(default)]
        number: bool,
    },
    Pin { length: u32 },
    /// A username: two words and two digits, 8 to 20 lowercase letters and digits starting with a letter, which about
    /// every site takes. Nothing to choose: a separator or a longer one is what a site would refuse.
    Username,
}

impl Default for Recipe {
    fn default() -> Self {
        Recipe::Random { length: 20, digits: true, symbols: true }
    }
}

pub fn generate(r: &Recipe) -> String {
    match r {
        Recipe::Random { length, digits, symbols } => {
            // Look-alikes (0/O, 1/l/I) left out so passwords can be read aloud and typed.
            let mut sets = vec!["abcdefghijkmnopqrstuvwxyz", "ABCDEFGHJKLMNPQRSTUVWXYZ"];
            if *digits {
                sets.push("23456789");
            }
            if *symbols {
                sets.push("!@#$%^&*-_=+?");
            }
            let all: Vec<char> = sets.concat().chars().collect();
            let length = (*length).clamp(sets.len() as u32, 128);
            loop {
                let pw: String = (0..length).map(|_| all[below(all.len() as u32) as usize]).collect();
                // Every chosen class appears at least once (re-roll otherwise; rare).
                if sets.iter().all(|s| pw.chars().any(|c| s.contains(c))) {
                    return pw;
                }
            }
        }
        Recipe::Memorable { words, separator, capitalize, number } => {
            let list: Vec<&str> = WORDS.lines().collect();
            let mut out: Vec<String> = (0..(*words).clamp(3, 20))
                .map(|_| {
                    let w = list[below(list.len() as u32) as usize];
                    if *capitalize {
                        let mut c = w.chars();
                        c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
                    } else {
                        w.to_string()
                    }
                })
                .collect();
            if *number {
                let i = below(out.len() as u32) as usize;
                out[i].push(char::from(b'0' + below(10) as u8));
            }
            out.join(separator)
        }
        Recipe::Pin { length } => (0..(*length).clamp(4, 32)).map(|_| char::from(b'0' + below(10) as u8)).collect(),
        Recipe::Username => {
            let list: Vec<&str> = WORDS.lines().collect();
            let word = || list[below(list.len() as u32) as usize];
            format!("{}{}{}", word(), word(), 10 + below(90))
        }
    }
}

/// Rough guessing entropy in bits: character-class size × length, minus
/// repeats and runs. ponytail: no dictionary, so "Password1!" scores higher than
/// it should; swap in a zxcvbn-style estimator if Watchtower needs to be sharper.
pub fn strength_bits(pw: &str) -> f64 {
    let pool: u32 = [
        (pw.chars().any(|c| c.is_ascii_lowercase()), 26),
        (pw.chars().any(|c| c.is_ascii_uppercase()), 26),
        (pw.chars().any(|c| c.is_ascii_digit()), 10),
        (pw.chars().any(|c| c.is_ascii_punctuation() || c == ' '), 33),
        (!pw.is_ascii(), 100),
    ]
    .iter()
    .filter(|(has, _)| *has)
    .map(|(_, n)| n)
    .sum();
    let chars: Vec<char> = pw.chars().collect();
    let mut effective = 0.0;
    for (i, c) in chars.iter().enumerate() {
        let repeat = i > 0 && chars[i - 1] == *c;
        let run = i > 0 && (*c as i64 - chars[i - 1] as i64).abs() == 1;
        effective += if repeat || run { 0.25 } else { 1.0 };
    }
    if pool == 0 { 0.0 } else { effective * (pool as f64).log2() }
}

// ---------- One-time codes ----------

fn base32_rfc4648(s: &str) -> Option<Vec<u8>> {
    let (mut acc, mut n, mut out) = (0u32, 0, Vec::new());
    for c in s.chars().filter(|c| !matches!(c, ' ' | '-' | '=')) {
        let v = match c.to_ascii_uppercase() {
            c @ 'A'..='Z' => c as u32 - 'A' as u32,
            c @ '2'..='7' => c as u32 - '2' as u32 + 26,
            _ => return None,
        };
        acc = (acc << 5) | v;
        n += 5;
        if n >= 8 {
            n -= 8;
            out.push((acc >> n) as u8);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The current code for an `otpauth://totp/…` URI, a bare base32 secret or a Steam Guard
/// one (`steam://<secret>` as Bitwarden keeps it, or KeePassXC's `encoder=steam` in the
/// URI), and the seconds it stays valid.
pub fn totp(spec: &str, now: u64) -> Option<(String, u64)> {
    let (mut secret, mut digits, mut period, mut algo) = (spec.trim().to_string(), 6u32, 30u64, "SHA1".to_string());
    let t = spec.trim();
    let mut steam = false;
    if t.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("steam://")) {
        (secret, steam) = (t[8..].to_string(), true);
    }
    let uri = t.get(..15).is_some_and(|p| p.eq_ignore_ascii_case("otpauth://totp/"));
    if let Some((_, q)) = uri.then(|| t[15..].split_once('?')).flatten() {
        for kv in q.split('&') {
            let Some((k, v)) = kv.split_once('=') else { continue };
            let v = v.replace("%3D", "=");
            match k.to_lowercase().as_str() {
                "secret" => secret = v,
                "digits" => digits = v.parse().ok()?,
                "period" => period = v.parse().ok()?,
                "algorithm" => algo = v.to_uppercase(),
                "encoder" => steam = v.eq_ignore_ascii_case("steam"),
                _ => {}
            }
        }
    }
    if steam {
        (digits, period, algo) = (6, 30, "SHA1".into()); // whatever the URI says; the code's own five characters are below
    }
    if !(6..=10).contains(&digits) || period == 0 {
        return None;
    }
    let key = base32_rfc4648(&secret)?;
    let counter = (now / period).to_be_bytes();
    use hmac::{Hmac, KeyInit, Mac};
    let mac = match algo.as_str() {
        "SHA1" => <Hmac<sha1::Sha1> as KeyInit>::new_from_slice(&key).ok()?.chain_update(counter).finalize().into_bytes().to_vec(),
        "SHA256" => <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(&key).ok()?.chain_update(counter).finalize().into_bytes().to_vec(),
        "SHA512" => <Hmac<sha2::Sha512> as KeyInit>::new_from_slice(&key).ok()?.chain_update(counter).finalize().into_bytes().to_vec(),
        _ => return None,
    };
    let off = (mac[mac.len() - 1] & 0xf) as usize;
    let bin = u32::from_be_bytes(mac[off..off + 4].try_into().ok()?) & 0x7fff_ffff;
    let left = period - now % period;
    if steam {
        const ALPHABET: &[u8; 26] = b"23456789BCDFGHJKMNPQRTVWXY";
        return Some(((0..5).map(|i| ALPHABET[(bin / 26u32.pow(i) % 26) as usize] as char).collect(), left));
    }
    let code = bin as u64 % 10u64.pow(digits);
    Some((format!("{code:0width$}", width = digits as usize), left))
}

/// Who an `otpauth://totp/…` link sets up a code for, as the link says it: the site and the username there, each "" when
/// it doesn't say.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeSetup {
    pub issuer: String,
    pub account: String,
}

/// Reads a link a site's *Open in authenticator app* opens (DESIGN "One-time code links"). None for anything no code comes
/// from. Any page or program can open one, so what it says is only shown and offered, never saved by itself.
pub fn code_setup(link: &str) -> Option<CodeSetup> {
    const SCHEME: &str = "otpauth://totp/";
    let link = link.trim();
    if link.len() > 4096 || !link.get(..SCHEME.len())?.eq_ignore_ascii_case(SCHEME) {
        return None;
    }
    totp(link, 0)?;
    let (label, query) = link[SCHEME.len()..].split_once('?')?;
    let label = percent_decode(label);
    let (before, account) = label.split_once(':').unwrap_or(("", &label));
    let issuer = query.split('&').filter_map(|kv| kv.split_once('=')).find(|(k, _)| k.eq_ignore_ascii_case("issuer")).map(|(_, v)| percent_decode(&v.replace('+', " ")));
    let say = |s: &str| crate::api::safe_text(s, 100, false);
    Some(CodeSetup { issuer: say(&issuer.filter(|i| !i.trim().is_empty()).unwrap_or_else(|| before.into())), account: say(account) })
}

fn percent_decode(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::with_capacity(s.len()), 0);
    while i < b.len() {
        let hex = |at: usize| b.get(at).and_then(|c| (*c as char).to_digit(16));
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(hi), Some(lo)) => {
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// How well a login suits a code, 0 best: the site's with that username, the site's, one with that username, any other.
pub fn code_fit(it: &Item, setup: &CodeSetup) -> u8 {
    let key = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let site = key(&setup.issuer);
    // "GitHub" is in "github.com", and an issuer may be the whole host. One letter ("X") would be in everything.
    let named = |s: &str| {
        let s = key(s);
        s == site || (site.chars().count() > 1 && s.contains(&site)) || (s.chars().count() > 1 && site.starts_with(&s))
    };
    let here = !site.is_empty() && (named(&it.title) || crate::findings::web_hosts(it).iter().any(|h| named(h)));
    let user = !setup.account.is_empty() && it.username.trim().to_lowercase() == setup.account.to_lowercase();
    match (here, user) {
        (true, true) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (false, false) => 3,
    }
}

// ---------- Watchtower ----------

/// The first 5 hex chars go to the breach service; the rest stays here.
pub fn breach_prefix(password: &str) -> (String, String) {
    use sha1::Digest;
    let h = hex::encode_upper(sha1::Sha1::digest(password.as_bytes()));
    (h[..5].to_string(), h[5..].to_string())
}

/// Whether a Have I Been Pwned range response (`SUFFIX:COUNT` lines) lists our suffix.
pub fn breach_count(range_response: &str, suffix: &str) -> u64 {
    range_response
        .lines()
        .filter_map(|l| l.trim().split_once(':'))
        .find(|(s, _)| s.eq_ignore_ascii_case(suffix))
        .and_then(|(_, n)| n.trim().parse().ok())
        .unwrap_or(0)
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Finding {
    /// A login's site had a data breach after its password was set (`SiteBreaches`, once the person turned the breach
    /// check on).
    BreachedSite,
    Weak,
    Reused,
    /// A login on a plain `http://` address.
    Unsecured,
    /// A field that says when it runs out has a date that's past or close (`findings::expiring`).
    Expiring,
    /// Another item in its vault looks like a copy of it (`findings::copies`).
    Duplicate,
    /// No one-time code saved for a login (2FA may be available).
    NoTwoFactor,
    /// A login on a site that takes passkeys to sign in, with none saved.
    PasskeyAvailable,
}

impl Finding {
    pub const ALL: [Finding; 8] = [
        Finding::BreachedSite,
        Finding::Weak,
        Finding::Reused,
        Finding::Unsecured,
        Finding::Expiring,
        Finding::Duplicate,
        Finding::NoTwoFactor,
        Finding::PasskeyAvailable,
    ];

    /// Its name in `Item::watchtower_exclusions` (and in JSON).
    pub fn name(&self) -> &'static str {
        match self {
            Finding::BreachedSite => "breached_site",
            Finding::Weak => "weak",
            Finding::Reused => "reused",
            Finding::Unsecured => "unsecured",
            Finding::Expiring => "expiring",
            Finding::Duplicate => "duplicate",
            Finding::NoTwoFactor => "no_two_factor",
            Finding::PasskeyAvailable => "passkey_available",
        }
    }

    /// Whether the apps offer *Dismiss* on it.
    pub fn dismissible(&self) -> bool {
        !matches!(self, Finding::Weak | Finding::Reused | Finding::Unsecured)
    }
}

/// What dismissing `finding` on an item writes in `Item::watchtower_exclusions`: its name, which leaves it out for good,
/// or for one that can come true again what it was about: `expiring:2027-03-31` (the next card's date is another one)
/// and `breached_site:<Unix ms>` (when Have I Been Pwned listed the newest of the breaches here). Empty when there's
/// nothing of that to dismiss.
pub fn dismissal(it: &Item, finding: &Finding, now: Now) -> Vec<String> {
    let name = finding.name();
    match finding {
        Finding::Expiring => findings::expiring(it, now.ms).into_iter().map(|d| format!("{name}:{}", date(d))).collect(),
        Finding::BreachedSite => now.breaches.since_password(it).iter().map(|b| b.added).max().map(|a| format!("{name}:{a}")).into_iter().collect(),
        _ => vec![name.to_string()],
    }
}

/// `2027-03-31` for days from 1970 (Howard Hinnant's civil-from-days).
pub fn date(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// A day (Unix ms anywhere in it, UTC) as a time that's in that day on the clocks from Hawaii to New Zealand's summer,
/// for the apps to write in the person's own time: 10:00 UTC.
pub fn on_the_day(ms: u64) -> u64 {
    ms / DAY_MS * DAY_MS + 36_000_000
}

/// Whether a last good day (days from 1970) is over: everywhere, so nothing is called expired on its last evening.
pub fn expired(day: i64, now_ms: u64) -> bool {
    day < (now_ms.saturating_sub(DAY_MS / 2) / DAY_MS) as i64
}

/// What Watchtower needs besides the items.
#[derive(Clone, Copy)]
pub struct Now<'a> {
    pub ms: u64,
    /// Empty while the breach check is off, or its list isn't here yet.
    pub breaches: &'a SiteBreaches,
}

/// What `check` says of one item.
#[derive(Default)]
struct Found {
    findings: Vec<Finding>,
    dismissed: Vec<Finding>,
    expires: Option<i64>,
    breach: Option<SiteBreach>,
    group: Option<Rc<[Hex]>>,
}

/// Local Watchtower checks over items by their vault and id (archived ones skipped), without the findings an item
/// dismissed (`Item::watchtower_exclusions`).
pub fn watchtower<'a>(items: impl IntoIterator<Item = ((Hex, Hex), &'a Item)>, now: Now) -> BTreeMap<(Hex, Hex), Vec<Finding>> {
    check(items, now).into_iter().filter(|(_, f)| !f.findings.is_empty()).map(|(id, f)| (id, f.findings)).collect()
}

/// Each flagged item's findings, and apart from them the ones it dismissed. By the vault and the id, since a writer of
/// one vault can give an item any id.
fn check<'a>(items: impl IntoIterator<Item = ((Hex, Hex), &'a Item)>, now: Now) -> BTreeMap<(Hex, Hex), Found> {
    let items: Vec<((Hex, Hex), &Item)> = items.into_iter().filter(|(_, i)| !i.archived).collect();
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    let mut have_passkeys = BTreeSet::new();
    for (_, i) in &items {
        if !i.password.is_empty() {
            *seen.entry(i.password.as_str()).or_default() += 1;
        }
        if !i.passkeys.is_empty() {
            have_passkeys.extend(findings::site_users(i));
        }
    }
    // Copies, unless everyone in the group said it isn't one: a new copy brings the group back.
    let mut copies: BTreeMap<usize, (Rc<[Hex]>, bool)> = BTreeMap::new();
    let off = |i: &Item, f: Finding| i.watchtower_exclusions.iter().any(|x| x == f.name());
    for g in findings::copies(&items.iter().map(|((v, _), i)| (*v, *i)).collect::<Vec<_>>()) {
        let all_off = g.iter().all(|&i| off(items[i].1, Finding::Duplicate));
        let ids: Rc<[Hex]> = g.iter().map(|&i| items[i].0.1).collect();
        copies.extend(g.iter().map(|&i| (i, (ids.clone(), all_off))));
    }
    let mut out = BTreeMap::new();
    for (at, (id, i)) in items.iter().enumerate() {
        let mut f = Found::default();
        let mut add = |x: Finding, dismissed: bool| if dismissed || off(i, x) { f.dismissed.push(x) } else { f.findings.push(x) };
        // The values after the colon in the dismissals of one finding (`dismissal`).
        let of = |x: Finding| i.watchtower_exclusions.iter().filter_map(move |e| e.strip_prefix(x.name())?.strip_prefix(':'));

        let breaches = now.breaches.since_password(i);
        let known = of(Finding::BreachedSite).filter_map(|e| e.parse::<u64>().ok()).max();
        let fresh = breaches.iter().find(|b| known.is_none_or(|k| b.added > k));
        if let Some(b) = fresh.or(breaches.first()) {
            f.breach = Some((*b).clone());
            add(Finding::BreachedSite, fresh.is_none());
        }
        if !i.password.is_empty() && strength_bits(&i.password) < 50.0 {
            add(Finding::Weak, false);
        }
        if seen.get(i.password.as_str()).is_some_and(|n| *n > 1) {
            add(Finding::Reused, false);
        }
        if i.urls.iter().any(|u| u.starts_with("http://")) {
            add(Finding::Unsecured, false);
        }
        let dates = findings::expiring(i, now.ms);
        let fresh = dates.iter().find(|d| !of(Finding::Expiring).any(|e| e == date(**d)));
        if let Some(d) = fresh.or(dates.first()) {
            f.expires = Some(*d);
            add(Finding::Expiring, fresh.is_none());
        }
        if let Some((group, all_off)) = copies.remove(&at) {
            f.group = Some(group);
            // Not `add`, which goes by this item's word alone.
            if all_off { f.dismissed.push(Finding::Duplicate) } else { f.findings.push(Finding::Duplicate) }
        }
        let mut add = |x: Finding| if off(i, x) { f.dismissed.push(x) } else { f.findings.push(x) };
        if i.kind == "login" && i.totp.is_empty() && !i.urls.is_empty() {
            add(Finding::NoTwoFactor);
        }
        if i.kind == "login"
            && i.passkeys.is_empty()
            && i.unreadable_passkeys() == 0
            && findings::takes_passkeys(i)
            && findings::site_users(i).is_disjoint(&have_passkeys)
        {
            add(Finding::PasskeyAvailable);
        }
        if !f.findings.is_empty() || !f.dismissed.is_empty() {
            out.insert(*id, f);
        }
    }
    out
}

/// An item Watchtower flags, from `watch`.
pub struct Flagged<'a, K> {
    pub key: K,
    pub vault: Hex,
    pub id: Hex,
    pub item: &'a Item,
    pub findings: Vec<Finding>,
    /// What the item dismissed and would show otherwise. An item with only
    /// these (and no `findings`) is here too.
    pub dismissed: Vec<Finding>,
    /// For a reused password: how many other items share it.
    pub reused_with: u32,
    /// For `Expiring`: the last day it's good (Unix ms, `on_the_day`).
    pub expires: Option<u64>,
    /// For `BreachedSite`: the breach it's about, the newest one.
    pub breach: Option<SiteBreach>,
    /// For `Duplicate`: its group, itself too, all in this item's vault. One list for all of them.
    group: Option<Rc<[Hex]>>,
}

impl<K> Flagged<'_, K> {
    /// Whether `expires` is past.
    pub fn expired(&self, now_ms: u64) -> bool {
        self.expires.is_some_and(|e| expired((e / DAY_MS) as i64, now_ms))
    }

    /// For `Duplicate`: the other items of its group.
    pub fn copies(&self) -> impl Iterator<Item = Hex> {
        self.group.iter().flat_map(|g| g.iter()).filter(|i| **i != self.id).copied()
    }

    /// How many `copies` there are.
    pub fn copy_count(&self) -> usize {
        self.group.as_ref().map_or(0, |g| g.len() - 1)
    }
}

/// Watchtower over several accounts' items (`key` says whose): an item two of
/// them see (the same vault and id, a vault they share) counts once, as the
/// first one's, so it isn't "reused" with itself, nor its own copy. By title.
pub fn watch<'a, K>(rows: impl IntoIterator<Item = (K, Hex, Hex, &'a Item)>, now: Now) -> Vec<Flagged<'a, K>> {
    let mut seen = BTreeSet::new();
    let rows: Vec<_> = rows.into_iter().filter(|(_, v, i, _)| seen.insert((*v, *i))).collect();
    let mut found = check(rows.iter().map(|(_, v, i, it)| ((*v, *i), *it)), now);
    // Each password's items (not archived), by id.
    let mut sharing: BTreeMap<&str, BTreeSet<Hex>> = BTreeMap::new();
    for (_, _, id, it) in &rows {
        if !it.archived && !it.password.is_empty() {
            sharing.entry(it.password.as_str()).or_default().insert(*id);
        }
    }
    let mut out: Vec<_> = rows
        .into_iter()
        .filter_map(|(key, vault, id, item)| {
            let f = found.remove(&(vault, id))?;
            let reused_with = sharing.get(item.password.as_str()).map_or(0, |s| s.len() as u32 - 1);
            let expires = f.expires.map(|d| on_the_day(d.max(0) as u64 * DAY_MS));
            Some(Flagged { key, vault, id, item, findings: f.findings, dismissed: f.dismissed, reused_with, expires, breach: f.breach, group: f.group })
        })
        .collect();
    out.sort_by_cached_key(|f| f.item.title.to_lowercase());
    out
}

/// The groups of copies among what `watch` flagged (`Finding::Duplicate`), each with the item to keep first: the one
/// changed last.
pub fn duplicate_groups<'f, 'a, K>(flagged: &'f [Flagged<'a, K>]) -> Vec<Vec<&'f Flagged<'a, K>>> {
    let mut groups: BTreeMap<(Hex, Hex), Vec<&Flagged<K>>> = BTreeMap::new();
    let mut order = vec![];
    for f in flagged.iter().filter(|f| f.findings.contains(&Finding::Duplicate)) {
        let key = (f.vault, f.group.as_ref().map_or(f.id, |g| g[0]));
        if !groups.contains_key(&key) {
            order.push(key);
        }
        groups.entry(key).or_default().push(f);
    }
    order
        .into_iter()
        .filter_map(|k| groups.remove(&k))
        .map(|mut g| {
            g.sort_by_key(|f| std::cmp::Reverse(f.item.updated));
            g
        })
        .collect()
}

/// The items among what `watch` flagged that share one password (`Finding::Reused`).
pub struct ReusedGroup<'f, 'a, K> {
    /// By title.
    pub items: Vec<&'f Flagged<'a, K>>,
    /// Those of them that are one login saved more than once, whichever vaults they're in (`findings::copies`), the one
    /// changed last first; empty when each is a login of its own, which wants a new password and not a merge.
    /// ponytail: only the biggest such set; merging it shows the next.
    pub same: Vec<&'f Flagged<'a, K>>,
}

/// Every password more than one item has, each with its items, in the order of their first title.
pub fn reused_groups<'f, 'a, K>(flagged: &'f [Flagged<'a, K>]) -> Vec<ReusedGroup<'f, 'a, K>> {
    let mut groups: BTreeMap<&str, Vec<&Flagged<K>>> = BTreeMap::new();
    let mut order = vec![];
    for f in flagged.iter().filter(|f| f.findings.contains(&Finding::Reused)) {
        let g = groups.entry(f.item.password.as_str()).or_default();
        if g.is_empty() {
            order.push(f.item.password.as_str());
        }
        g.push(f);
    }
    order
        .into_iter()
        .filter_map(|p| groups.remove(p))
        .map(|items| {
            // As if in one vault: `copies` looks within each.
            let rows: Vec<_> = items.iter().map(|f| (Hex([0; 16]), f.item)).collect();
            let of_one_kind = |g: &Vec<usize>| g.iter().all(|i| items[*i].item.kind == items[g[0]].item.kind);
            let mut same: Vec<_> = findings::copies(&rows).into_iter().filter(of_one_kind).max_by_key(Vec::len).unwrap_or_default().into_iter().map(|i| items[i]).collect();
            same.sort_by_key(|f| std::cmp::Reverse(f.item.updated));
            ReusedGroup { items, same }
        })
        .collect()
}

/// How many tags `suggest_tags` offers at most.
const TAG_SUGGESTIONS: usize = 6;

/// The tags to offer under a field of tags separated by commas, for the last one in it: with nothing typed there, the
/// ones on the most items; else those that begin with what's typed, then those that hold it, whatever the case. Not the
/// ones the field has already. `tags`: every tag in use, once per item that has it.
/// ponytail: the last tag, not the one the caret is in; the fields would have to say where that is.
pub fn suggest_tags<'a>(typed: &str, tags: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let (before, last) = typed.rsplit_once(',').unwrap_or(("", typed));
    let typed_last = last.trim();
    let last = typed_last.to_lowercase();
    let have: BTreeSet<&str> = before.split(',').map(str::trim).chain([typed_last]).collect();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for t in tags {
        *counts.entry(t).or_default() += 1;
    }
    let mut found: Vec<_> = counts
        .into_iter()
        // One with a comma (the CLI takes those) would come out of the field as two.
        .filter(|(t, _)| !t.is_empty() && !t.contains(',') && !have.contains(t))
        .filter_map(|(t, n)| {
            let low = t.to_lowercase();
            low.contains(&last).then(|| (!low.starts_with(&last), std::cmp::Reverse(n), low, t))
        })
        .collect();
    found.sort();
    found.into_iter().take(TAG_SUGGESTIONS).map(|(.., t)| t.to_string()).collect()
}

/// The field's text once `tag` (from `suggest_tags`) is picked: it takes the place of the last one, ready for the next.
pub fn pick_tag(typed: &str, tag: &str) -> String {
    match typed.rsplit_once(',') {
        Some((before, _)) => format!("{}, {tag}, ", before.trim_end()),
        None => format!("{tag}, "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: Hex = Hex([9; 16]);

    fn now(ms: u64) -> Now<'static> {
        static NONE: std::sync::OnceLock<SiteBreaches> = std::sync::OnceLock::new();
        Now { ms, breaches: NONE.get_or_init(SiteBreaches::default) }
    }

    #[test]
    fn generator_recipes() {
        let pw = generate(&Recipe::default());
        assert_eq!(pw.chars().count(), 20);
        assert!(strength_bits(&pw) > 100.0);
        let m = generate(&Recipe::Memorable { words: 5, separator: "-".into(), capitalize: true, number: false });
        assert_eq!(m.split('-').count(), 5);
        assert!(m.split('-').all(|w| w.chars().next().unwrap().is_uppercase()));
        let n = generate(&Recipe::Memorable { words: 4, separator: " ".into(), capitalize: false, number: true });
        assert_eq!(n.split(' ').count(), 4);
        assert_eq!(n.chars().filter(char::is_ascii_digit).count(), 1);
        assert!(n.split(' ').any(|w| w.ends_with(|c: char| c.is_ascii_digit())));
        // The extension's older recipes, without `number`, still parse.
        let old: Recipe = serde_json::from_str(r#"{"type":"memorable","words":4,"separator":"-","capitalize":false}"#).unwrap();
        assert_eq!(old, Recipe::Memorable { words: 4, separator: "-".into(), capitalize: false, number: false });
        let p = generate(&Recipe::Pin { length: 6 });
        assert!(p.len() == 6 && p.chars().all(|c| c.is_ascii_digit()));
        assert_ne!(generate(&Recipe::default()), generate(&Recipe::default()));
        assert_eq!(WORDS.lines().count(), 7776);
        // Plain unique words only: a separator inside a word would blur the word count.
        assert!(WORDS.lines().all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase())));
        assert_eq!(WORDS.lines().collect::<std::collections::BTreeSet<_>>().len(), 7776);
    }

    #[test]
    fn strength_orders_sensibly() {
        assert!(strength_bits("aaaaaaaa") < strength_bits("password"));
        assert!(strength_bits("123456") < 30.0);
        assert!(strength_bits("correct-horse-battery-staple") > 100.0);
    }

    /// RFC 6238 appendix B vectors (SHA-1 and SHA-256, 8 digits).
    #[test]
    fn code_links() {
        let read = |l: &str| code_setup(l).map(|c| (c.issuer, c.account));
        let said = |i: &str, a: &str| Some((i.to_string(), a.to_string()));
        assert_eq!(read("otpauth://totp/ClearScore:ann%40example.com?secret=JBSWY3DPEHPK3PXP&issuer=ClearScore"), said("ClearScore", "ann@example.com"));
        assert_eq!(read(" OTPAUTH://TOTP/ACME%20Co%3A%20ann?secret=jbswy3dpehpk3pxp\n"), said("ACME Co", "ann"), "the site from the label");
        assert_eq!(read("otpauth://totp/ann?secret=JBSWY3DPEHPK3PXP&issuer=ACME+Co"), said("ACME Co", "ann"));
        assert_eq!(read("otpauth://totp/?secret=JBSWY3DPEHPK3PXP"), said("", ""));
        assert_eq!(read("otpauth://totp/%E2%80%AEx%0A%zz%?secret=JBSWY3DPEHPK3PXP"), said("", "x%zz%"), "nothing that hides or turns text");
        let long = format!("otpauth://totp/{}?secret=JBSWY3DPEHPK3PXP", "a".repeat(5000));
        for bad in ["", "JBSWY3DPEHPK3PXP", "otpauth://totp/x", "otpauth://totp/x?issuer=y", "otpauth://totp/x?secret=1", "otpauth://hotp/x?secret=JBSWY3DPEHPK3PXP&counter=1", "otpauth-migration://offline?data=x", "https://totp/x?secret=JBSWY3DPEHPK3PXP", "é", &long] {
            assert_eq!(read(bad), None, "{bad:.60}");
        }
        let fit = |title: &str, url: &str, user: &str, issuer: &str| {
            let it = Item { kind: "login".into(), title: title.into(), username: user.into(), urls: vec![url.into()], ..Default::default() };
            code_fit(&it, &CodeSetup { issuer: issuer.into(), account: "Ann@example.com".into() })
        };
        assert_eq!(fit("Credit", "https://app.clearscore.com/login", "ann@example.com", "ClearScore"), 0);
        assert_eq!(fit("Clear Score", "", "bob", "ClearScore"), 1);
        assert_eq!(fit("GitHub", "", "", "github.com"), 1);
        assert_eq!(fit("Bank", "https://bank.example", "ann@example.com", "ClearScore"), 2);
        assert_eq!((fit("Xbox", "", "", "X"), fit("X", "", "", "X"), fit("Bank", "", "", "")), (3, 1, 3));
    }

    #[test]
    fn totp_rfc6238() {
        let sha1 = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"; // "12345678901234567890"
        let uri = |algo: &str, secret: &str| format!("otpauth://totp/x?secret={secret}&digits=8&algorithm={algo}");
        assert_eq!(totp(&uri("SHA1", sha1), 59).unwrap().0, "94287082");
        assert_eq!(totp(&uri("SHA1", sha1), 1111111109).unwrap().0, "07081804");
        let sha256 = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZA"; // 32 bytes
        assert_eq!(totp(&uri("SHA256", sha256), 59).unwrap().0, "46119246");
        let (code, left) = totp(sha1, 59).unwrap();
        assert_eq!((code.as_str(), left), ("287082", 1));
        // A trailing `&`, a bare flag and an upper-case scheme still parse.
        assert_eq!(totp(&format!("OTPAuth://TOTP/x?secret={sha1}&flag&"), 59).unwrap().0, "287082");
    }

    /// Steam Guard: Bitwarden's `steam://` and KeePassXC's `encoder=steam`, the same secret either way.
    #[test]
    fn steam_codes() {
        // Bitwarden's own test vector, then values computed apart from this code (Python's hmac).
        assert_eq!(totp("steam://HXDMVJECJJWSRB3HWIZR4IFUGFTMXBOZ", 1_672_531_200), Some(("7W6CJ".into(), 30)));
        let secret = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        for (at, code, left) in [(59, "PV9M4", 1), (1_111_111_109, "PY4YB", 1), (2_000_000_000, "9N776", 10)] {
            let keepass = format!("otpauth://totp/Steam:ann?secret={secret}&period=30&digits=5&issuer=Steam&encoder=steam");
            for spec in [format!("steam://{secret}"), format!(" Steam://{}\n", secret.to_lowercase()), keepass] {
                assert_eq!(totp(&spec, at), Some((code.into(), left)), "{spec}");
            }
        }
        for bad in ["steam://", "steam://not base32!", "steam:/GEZDGNBV", "otpauth://totp/x?encoder=steam"] {
            assert_eq!(totp(bad, 59), None, "{bad}");
        }
    }

    #[test]
    fn breach_check_shape() {
        let (prefix, suffix) = breach_prefix("password");
        assert_eq!(prefix, "5BAA6");
        assert_eq!(breach_count(&format!("0018A45C4D1DEF81644B54AB7F969B88D65:1\r\n{suffix}:9659365\r\n"), &suffix), 9659365);
    }

    #[test]
    fn watchtower_flags() {
        let a = Item { kind: "login".into(), password: "hunter2".into(), urls: vec!["http://old.example".into()], ..Default::default() };
        let b = Item { kind: "login".into(), password: "hunter2".into(), ..Default::default() };
        let c = Item { kind: "login".into(), password: generate(&Recipe::default()), totp: "X".into(), urls: vec!["https://ok".into()], ..Default::default() };
        let r = watchtower([((V, Hex([1; 16])), &a), ((V, Hex([2; 16])), &b), ((V, Hex([3; 16])), &c)], now(0));
        assert_eq!(r[&(V, Hex([1; 16]))], vec![Finding::Weak, Finding::Reused, Finding::Unsecured, Finding::NoTwoFactor]);
        assert_eq!(r[&(V, Hex([2; 16]))], vec![Finding::Weak, Finding::Reused]);
        assert!(!r.contains_key(&(V, Hex([3; 16]))));
    }

    #[test]
    fn watch_counts_a_shared_item_once() {
        let a = Item { kind: "login".into(), title: "b".into(), password: "hunter2".into(), ..Default::default() };
        let b = Item { title: "A".into(), ..a.clone() };
        let c = Item { title: "c".into(), archived: true, ..a.clone() };
        let (v, w) = (Hex([9; 16]), Hex([8; 16]));
        // `a` through two accounts (a vault both see), `b` in another vault, `c` archived.
        let r = watch([("one", v, Hex([1; 16]), &a), ("two", v, Hex([1; 16]), &a), ("two", w, Hex([2; 16]), &b), ("two", w, Hex([3; 16]), &c)], now(0));
        assert_eq!(r.iter().map(|f| (f.key, f.id, f.reused_with)).collect::<Vec<_>>(), [("two", Hex([2; 16]), 1), ("one", Hex([1; 16]), 1)]);
        assert_eq!(r[0].findings, [Finding::Weak, Finding::Reused]);
        // Alone, it isn't reused.
        assert_eq!(watch([("one", v, Hex([1; 16]), &a), ("two", v, Hex([1; 16]), &a)], now(0))[0].findings, [Finding::Weak]);
    }

    #[test]
    fn reused_passwords_by_password() {
        let login = |title: &str, pw: &str, url: &str, updated: u64| Item { kind: "login".into(), title: title.into(), username: "ann".into(), password: pw.into(), urls: vec![url.into()], updated, ..Default::default() };
        let (v, w) = (Hex([9; 16]), Hex([8; 16]));
        // One login in two vaults and another site with its password; two sites with another; one alone.
        let all = [
            (v, login("Amex", "hunter2", "https://amex.example", 1)),
            (w, login("American Express", "hunter2", "https://www.amex.example/in", 2)),
            (v, login("Zoo", "hunter2", "https://zoo.example", 3)),
            (v, login("Bank", "swordfish", "https://bank.example", 1)),
            (v, login("Cafe", "swordfish", "https://cafe.example", 1)),
            (v, login("Alone", "only-here", "https://alone.example", 1)),
        ];
        let found = watch(all.iter().enumerate().map(|(i, (v, it))| ((), *v, Hex([i as u8; 16]), it)), now(0));
        let titles = |l: &[&Flagged<()>]| l.iter().map(|f| f.item.title.clone()).collect::<Vec<_>>();
        let r: Vec<_> = reused_groups(&found).iter().map(|g| (titles(&g.items), titles(&g.same))).collect();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0], (vec!["American Express".into(), "Amex".into(), "Zoo".into()], vec!["American Express".into(), "Amex".into()]));
        assert_eq!(r[1], (vec!["Bank".into(), "Cafe".into()], vec![]));
    }

    #[test]
    fn tags_as_you_type() {
        let tags = ["Work", "work", "Work", "homework", "Travel", "family", "a,b", ""];
        let s = |typed: &str| suggest_tags(typed, tags);
        assert_eq!(s(""), ["Work", "family", "homework", "Travel", "work"], "the most used first");
        assert_eq!(s("wo"), ["Work", "work", "homework"], "what begins so, then what holds it");
        assert_eq!(s("Travel, WO"), ["Work", "work", "homework"]);
        assert_eq!(s("Work, "), ["family", "homework", "Travel", "work"], "not one it has");
        assert_eq!(s("Work"), ["work", "homework"], "nor the one typed out");
        assert!(s("zzz").is_empty());
        assert_eq!(suggest_tags("", ["a", "b", "c", "d", "e", "f", "g"]).len(), TAG_SUGGESTIONS);
        assert_eq!(pick_tag("", "Work"), "Work, ");
        assert_eq!(pick_tag("wo", "Work"), "Work, ");
        assert_eq!(pick_tag("Travel,wo", "Work"), "Travel, Work, ");
    }

    #[test]
    fn a_dismissed_finding_is_left_out() {
        for f in Finding::ALL {
            assert_eq!(serde_json::to_value(f).unwrap(), f.name());
        }
        let mut a = Item { kind: "login".into(), title: "a".into(), password: "hunter2".into(), urls: vec!["https://a.example".into()], ..Default::default() };
        let mut b = Item { kind: "login".into(), title: "b".into(), password: generate(&Recipe::default()), urls: vec!["https://b.example".into()], ..Default::default() };
        a.exclude(&Finding::NoTwoFactor, true, now(0));
        b.exclude(&Finding::NoTwoFactor, true, now(0));
        b.exclude(&Finding::NoTwoFactor, true, now(0));
        assert_eq!(b.watchtower_exclusions, ["no_two_factor"]);
        let (ia, ib) = (Hex([1; 16]), Hex([2; 16]));
        // `a` keeps its other finding; `b` had only that one, so it's off the list.
        let r = watchtower([((V, ia), &a), ((V, ib), &b)], now(0));
        assert_eq!(r[&(V, ia)], [Finding::Weak]);
        assert!(!r.contains_key(&(V, ib)));
        // `watch` says what each dismissed, and lists one with only that.
        let w = watch([("k", Hex([9; 16]), ia, &a), ("k", Hex([9; 16]), ib, &b)], now(0));
        assert_eq!(w.iter().map(|f| (f.id, f.findings.clone(), f.dismissed.clone())).collect::<Vec<_>>(), [
            (ia, vec![Finding::Weak], vec![Finding::NoTwoFactor]),
            (ib, vec![], vec![Finding::NoTwoFactor]),
        ]);
        // Fixed since (a one-time code saved): nothing left to dismiss, so it's gone.
        b.totp = "JBSWY3DPEHPK3PXP".into();
        assert!(watch([("k", Hex([9; 16]), ib, &b)], now(0)).is_empty());
        // Shown again.
        a.exclude(&Finding::NoTwoFactor, false, now(0));
        assert!(a.watchtower_exclusions.is_empty());
        assert_eq!(watchtower([((V, ia), &a)], now(0))[&(V, ia)], [Finding::Weak, Finding::NoTwoFactor]);
    }
}

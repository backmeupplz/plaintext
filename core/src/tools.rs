//! Password generator, one-time codes and Watchtower checks. All local: the only
//! network check (breached passwords) sends just 5 hex chars of a SHA-1 hash.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::api::Hex;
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

/// The current code for an `otpauth://totp/…` URI or a bare base32 secret, and
/// the seconds it stays valid.
pub fn totp(spec: &str, now: u64) -> Option<(String, u64)> {
    let (mut secret, mut digits, mut period, mut algo) = (spec.trim().to_string(), 6u32, 30u64, "SHA1".to_string());
    let t = spec.trim();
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
                _ => {}
            }
        }
    }
    if !(6..=10).contains(&digits) || period == 0 {
        return None;
    }
    let key = base32_rfc4648(&secret)?;
    let counter = (now / period).to_be_bytes();
    use hmac::{Hmac, Mac};
    let mac = match algo.as_str() {
        "SHA1" => <Hmac<sha1::Sha1> as Mac>::new_from_slice(&key).ok()?.chain_update(counter).finalize().into_bytes().to_vec(),
        "SHA256" => <Hmac<sha2::Sha256> as Mac>::new_from_slice(&key).ok()?.chain_update(counter).finalize().into_bytes().to_vec(),
        "SHA512" => <Hmac<sha2::Sha512> as Mac>::new_from_slice(&key).ok()?.chain_update(counter).finalize().into_bytes().to_vec(),
        _ => return None,
    };
    let off = (mac[mac.len() - 1] & 0xf) as usize;
    let bin = u32::from_be_bytes(mac[off..off + 4].try_into().ok()?) & 0x7fff_ffff;
    let code = bin as u64 % 10u64.pow(digits);
    Some((format!("{code:0width$}", width = digits as usize), period - now % period))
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

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Finding {
    Weak,
    Reused,
    /// A login on a plain `http://` address.
    Unsecured,
    /// No one-time code saved for a login (2FA may be available).
    NoTwoFactor,
}

impl Finding {
    /// Its name in `Item::watchtower_exclusions` (and in JSON).
    pub fn name(&self) -> &'static str {
        match self {
            Finding::Weak => "weak",
            Finding::Reused => "reused",
            Finding::Unsecured => "unsecured",
            Finding::NoTwoFactor => "no_two_factor",
        }
    }
}

/// Local Watchtower checks over items (archived ones skipped), without the
/// findings an item dismissed (`Item::watchtower_exclusions`).
pub fn watchtower<'a, K: Ord>(items: impl IntoIterator<Item = (K, &'a Item)>) -> BTreeMap<K, Vec<Finding>> {
    check(items).into_iter().filter(|(_, (f, _))| !f.is_empty()).map(|(id, (f, _))| (id, f)).collect()
}

/// Each flagged item's findings, and apart from them the ones it dismissed. By whatever key tells the items apart:
/// with several vaults that's the vault and the id, since a writer of one vault can give an item any id.
fn check<'a, K: Ord>(items: impl IntoIterator<Item = (K, &'a Item)>) -> BTreeMap<K, (Vec<Finding>, Vec<Finding>)> {
    let items: Vec<(K, &Item)> = items.into_iter().filter(|(_, i)| !i.archived).collect();
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, i) in &items {
        if !i.password.is_empty() {
            *seen.entry(i.password.as_str()).or_default() += 1;
        }
    }
    let mut out = BTreeMap::new();
    for (id, i) in items {
        let mut f = Vec::new();
        if !i.password.is_empty() && strength_bits(&i.password) < 50.0 {
            f.push(Finding::Weak);
        }
        if seen.get(i.password.as_str()).is_some_and(|n| *n > 1) {
            f.push(Finding::Reused);
        }
        if i.urls.iter().any(|u| u.starts_with("http://")) {
            f.push(Finding::Unsecured);
        }
        if i.kind == "login" && i.totp.is_empty() && !i.urls.is_empty() {
            f.push(Finding::NoTwoFactor);
        }
        if !f.is_empty() {
            out.insert(id, f.into_iter().partition(|f| !i.watchtower_exclusions.iter().any(|x| x == f.name())));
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
}

/// Watchtower over several accounts' items (`key` says whose): an item two of
/// them see (the same vault and id, a vault they share) counts once, as the
/// first one's, so it isn't "reused" with itself. By title.
pub fn watch<'a, K>(rows: impl IntoIterator<Item = (K, Hex, Hex, &'a Item)>) -> Vec<Flagged<'a, K>> {
    let mut seen = std::collections::BTreeSet::new();
    let rows: Vec<_> = rows.into_iter().filter(|(_, v, i, _)| seen.insert((*v, *i))).collect();
    let found = check(rows.iter().map(|(_, v, i, it)| ((*v, *i), *it)));
    // Each password's items (not archived), by id.
    let mut sharing: BTreeMap<&str, std::collections::BTreeSet<Hex>> = BTreeMap::new();
    for (_, _, id, it) in &rows {
        if !it.archived && !it.password.is_empty() {
            sharing.entry(it.password.as_str()).or_default().insert(*id);
        }
    }
    let mut out: Vec<_> = rows
        .into_iter()
        .filter_map(|(key, vault, id, item)| {
            let (findings, dismissed) = found.get(&(vault, id))?.clone();
            let reused_with = sharing.get(item.password.as_str()).map_or(0, |s| s.len() as u32 - 1);
            Some(Flagged { key, vault, id, item, findings, dismissed, reused_with })
        })
        .collect();
    out.sort_by_cached_key(|f| f.item.title.to_lowercase());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let r = watchtower([(Hex([1; 16]), &a), (Hex([2; 16]), &b), (Hex([3; 16]), &c)]);
        assert_eq!(r[&Hex([1; 16])], vec![Finding::Weak, Finding::Reused, Finding::Unsecured, Finding::NoTwoFactor]);
        assert_eq!(r[&Hex([2; 16])], vec![Finding::Weak, Finding::Reused]);
        assert!(!r.contains_key(&Hex([3; 16])));
    }

    #[test]
    fn watch_counts_a_shared_item_once() {
        let a = Item { kind: "login".into(), title: "b".into(), password: "hunter2".into(), ..Default::default() };
        let b = Item { title: "A".into(), ..a.clone() };
        let c = Item { title: "c".into(), archived: true, ..a.clone() };
        let (v, w) = (Hex([9; 16]), Hex([8; 16]));
        // `a` through two accounts (a vault both see), `b` in another vault, `c` archived.
        let r = watch([("one", v, Hex([1; 16]), &a), ("two", v, Hex([1; 16]), &a), ("two", w, Hex([2; 16]), &b), ("two", w, Hex([3; 16]), &c)]);
        assert_eq!(r.iter().map(|f| (f.key, f.id, f.reused_with)).collect::<Vec<_>>(), [("two", Hex([2; 16]), 1), ("one", Hex([1; 16]), 1)]);
        assert_eq!(r[0].findings, [Finding::Weak, Finding::Reused]);
        // Alone, it isn't reused.
        assert_eq!(watch([("one", v, Hex([1; 16]), &a), ("two", v, Hex([1; 16]), &a)])[0].findings, [Finding::Weak]);
    }

    #[test]
    fn a_dismissed_finding_is_left_out() {
        for f in [Finding::Weak, Finding::Reused, Finding::Unsecured, Finding::NoTwoFactor] {
            assert_eq!(serde_json::to_value(&f).unwrap(), f.name());
        }
        let mut a = Item { kind: "login".into(), title: "a".into(), password: "hunter2".into(), urls: vec!["https://a.example".into()], ..Default::default() };
        let mut b = Item { kind: "login".into(), title: "b".into(), password: generate(&Recipe::default()), urls: vec!["https://b.example".into()], ..Default::default() };
        a.exclude("no_two_factor", true);
        b.exclude("no_two_factor", true);
        b.exclude("no_two_factor", true);
        assert_eq!(b.watchtower_exclusions, ["no_two_factor"]);
        let (ia, ib) = (Hex([1; 16]), Hex([2; 16]));
        // `a` keeps its other finding; `b` had only that one, so it's off the list.
        let r = watchtower([(ia, &a), (ib, &b)]);
        assert_eq!(r[&ia], [Finding::Weak]);
        assert!(!r.contains_key(&ib));
        // `watch` says what each dismissed, and lists one with only that.
        let w = watch([("k", Hex([9; 16]), ia, &a), ("k", Hex([9; 16]), ib, &b)]);
        assert_eq!(w.iter().map(|f| (f.id, f.findings.clone(), f.dismissed.clone())).collect::<Vec<_>>(), [
            (ia, vec![Finding::Weak], vec![Finding::NoTwoFactor]),
            (ib, vec![], vec![Finding::NoTwoFactor]),
        ]);
        // Fixed since (a one-time code saved): nothing left to dismiss, so it's gone.
        b.totp = "JBSWY3DPEHPK3PXP".into();
        assert!(watch([("k", Hex([9; 16]), ib, &b)]).is_empty());
        // Shown again.
        a.exclude("no_two_factor", false);
        assert!(a.watchtower_exclusions.is_empty());
        assert_eq!(watchtower([(ia, &a)])[&ia], [Finding::Weak, Finding::NoTwoFactor]);
    }
}

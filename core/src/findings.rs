//! Watchtower's rules that need more than the item in hand: a date that runs out, a site's data breach, a site that
//! takes passkeys, and items that are copies of each other (DESIGN "Watchtower"). All of it is worked out on the
//! device: the breaches come from a list downloaded whole, the passkey sites from one that ships with the app.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::OnceLock;

use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

use crate::api::Hex;
use crate::item::{Item, SECRET_KINDS};
use crate::{site, tools};

pub const DAY_MS: u64 = 86_400_000;

/// Days from 1970-01-01 to a date (Howard Hinnant's days-from-civil), None for one that doesn't exist.
pub(crate) fn days(y: i64, m: i64, d: i64) -> Option<i64> {
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let last = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31].get(usize::try_from(m - 1).ok()?).copied()?;
    if !(1..=last).contains(&d) {
        return None;
    }
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    Some(era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468)
}

/// Unix milliseconds of an ISO 8601 UTC time such as `2026-04-21T14:03:33.011Z`.
pub fn iso_ms(t: &str) -> Option<u64> {
    let n = |r: std::ops::Range<usize>, max: i64| t.get(r).filter(|x| x.bytes().all(|b| b.is_ascii_digit()))?.parse::<i64>().ok().filter(|&v| v <= max);
    let secs = n(11..13, 23)? * 3600 + n(14..16, 59)? * 60 + n(17..19, 60)?;
    let ms = match t.get(19..).and_then(|f| f.strip_prefix('.')) {
        Some(f) => f.get(..f.find(|c: char| !c.is_ascii_digit()).unwrap_or(f.len()).min(3)).and_then(|f| format!("{f:0<3}").parse::<i64>().ok())?,
        None => 0,
    };
    u64::try_from((days(n(0..4, 9999)?, n(5..7, 12)?, n(8..10, 31)?)? * 86_400 + secs) * 1000 + ms).ok()
}

// ---------- Expiring ----------

/// What a label that names an expiry has in it, in the languages the apps speak: imports bring labels in the language
/// of the app they came from.
#[rustfmt::skip]
const EXPIRY: &[&str] = &[
    "expir", "valid until", "valid till", "valid thru", "valid through", "good thru", "good through", "exp date", "exp. date", "exp month", "exp. month", "date of exp",
    "caduc", "vencim", "vence", "válido hasta", "válida hasta", "valido hasta", "valida hasta",
    "validade", "válido até", "válida até", "valido ate",
    "valable jusqu", "valide jusqu", "fin de valid", "échéance",
    "ablauf", "läuft ab", "gültig bis", "verfall", "verfällt",
    "scaden", "scade", "valido fino", "valida fino", "valido al", "valida al",
    "verval", "verloopt", "verloopdatum", "geldig tot",
    "utgång", "går ut", "giltig till", "giltigt till", "giltig t.o.m", "giltigt t.o.m", "upphör",
    "ważnoś", "ważny do", "ważna do", "ważne do", "wygas", "wygaś",
    "срок действия", "срока действия", "действителен до", "действительна до", "действительно до", "действует до", "годен до", "годна до", "истека", "истеч", "окончани",
    "термін дії", "дійсний до", "дійсна до", "дійсне до", "діє до", "закінчен", "закінчу", "спливає",
    "son kullanma", "geçerlilik", "sona er", "bitiş",
    "kedaluwarsa", "kadaluarsa", "kadaluwarsa", "berlaku hingga", "berlaku sampai", "masa berlaku",
    "hết hạn", "hạn sử dụng", "hết hiệu lực", "có giá trị đến",
    "หมดอายุ", "ใช้ได้ถึง", "สิ้นสุด",
    "समाप्ति", "समाप्त", "तक मान्य", "वैधता",
    "انتهاء", "تنتهي", "ينتهي", "صالح حتى", "صالحة حتى", "الصلاحية",
    "期限", "満了", "失効", "만료", "유효기간", "유효 기간", "유효기한", "유효 기한", "만기",
    "有效期", "有效日期", "到期", "失效", "过期", "過期", "届满", "屆滿", "截止",
];

/// More of them, which other words end or begin with ("send date", "valid token").
const EXPIRY_WORDS: &[&str] = &["valid to", "use by", "end date"];

/// What a label that names another date has in it: a birth, the day it was issued or starts to count. It wins over
/// `EXPIRY` ("Срок действия с", "有效期起"). "from" also leaves out the values a merge kept beside the current one,
/// "Expiry date (from Old card)".
#[rustfmt::skip]
const NOT_EXPIRY: &[&str] = &[
    "birth", "born", "from", "issue", "since", "start", "begin",
    "nacim", "desde", "emisi", "expedi", "inicio", "nascim", "emiss", "início", "naissance", "partir", "délivr", "depuis", "début", "émis",
    "geburt", "ausgestellt", "ausstell", "beginn", "seit", "nascita", "rilasci", "inizio", "geboort", "afgegeven", "afgifte", "vanaf", "ingang", "sinds",
    "födel", "utfärd", "från", "sedan", "urodz", "wydan", "wystaw", "początk", "рожден", "выдан", "выдач", "начал", "народж", "видан", "видач", "почат",
    "doğum", "veriliş", "düzenle", "başlan", "lahir", "terbit", "mulai", "sejak", "ngày sinh", "ngày cấp", "bắt đầu", "เกิด", "ที่ออก", "ตั้งแต่", "เริ่ม",
    "जन्म", "जारी", "शुरू", "प्रारंभ", "कब से", "ميلاد", "إصدار", "اصدار", "بداية", "بدء", "منذ",
    "生年", "誕生", "開始", "発行", "продлен", "продлё", "생년", "생일", "발급", "시작", "부터", "出生", "生日", "签发", "簽發", "發照", "发证", "发行", "开始", "起",
];

/// The same, as whole words: too short to look for inside others.
const NOT_EXPIRY_WORDS: &[&str] = &["ab", "von", "od", "с", "з", "від", "dal", "từ", "من", "से"];

/// Whether a field's label says it holds when something runs out.
pub fn expiry_label(label: &str) -> bool {
    // Composed: an app may write "ü" as two characters.
    let l = label.trim().trim_end_matches(':').trim_end().nfc().collect::<String>().to_lowercase();
    // "Läuft ab", which ends in the word for "from".
    let words = l.replace("läuft ab", "ablauf");
    if NOT_EXPIRY.iter().any(|w| l.contains(w)) || words.split(|c: char| !c.is_alphanumeric()).any(|w| !w.is_empty() && NOT_EXPIRY_WORDS.contains(&w)) {
        return false;
    }
    let spaced = format!(" {} ", l.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "));
    l.trim_end_matches('.') == "exp" || EXPIRY.iter().any(|w| l.contains(w)) || EXPIRY_WORDS.iter().any(|w| spaced.contains(&format!(" {w} ")))
}

/// The last day a value names, as days from 1970: `2027-03-31`, `20270331`, `31.03.2027`, `03/31/27`, or for a month
/// (`2027-03`, `03/2027`, `03/27`) its last day. A date that could be read two ways (`04/05/2027`) is the later one, so
/// it never warns too early.
fn last_day(value: &str) -> Option<i64> {
    let v = value.trim();
    // A time after the date changes nothing.
    let v = v.split(['T', ' ']).next().filter(|d| d.len() == 10).unwrap_or(v);
    if v.len() == 8 && v.bytes().all(|b| b.is_ascii_digit()) {
        let y = v[..4].parse().ok().filter(|y| (1900..=2200).contains(y))?;
        return days(y, v[4..6].parse().ok()?, v[6..].parse().ok()?);
    }
    let parts: Vec<&str> = v.split(['-', '/', '.']).map(str::trim).collect();
    if parts.iter().any(|p| p.is_empty() || p.len() > 4 || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let n: Vec<i64> = parts.iter().filter_map(|p| p.parse().ok()).collect();
    let year = |i: usize| match parts[i].len() {
        4 => Some(n[i]).filter(|y| (1900..=2200).contains(y)),
        2 => Some(2000 + n[i]),
        _ => None,
    };
    // The day before the next month's first.
    let month_end = |y: i64, m: i64| (1..=12).contains(&m).then(|| if m == 12 { days(y + 1, 1, 1) } else { days(y, m + 1, 1) })?.map(|d| d - 1);
    match parts.len() {
        2 if parts[0].len() == 4 => month_end(year(0)?, n[1]),
        2 if parts[0].len() <= 2 => month_end(year(1)?, n[0]),
        3 if parts[0].len() == 4 => days(year(0)?, n[1], n[2]),
        // Dots are only written day first; slashes and dashes either way.
        3 if v.contains('.') => days(year(2)?, n[1], n[0]),
        3 => days(year(2)?, n[1], n[0]).max(days(year(2)?, n[0], n[1])),
        _ => None,
    }
}

/// How long before the day an item's expiry shows up: a passport takes months to renew and many countries want six
/// left on it, a card comes in the post, and an API credential is made anew in a minute (and may only live for 30 days).
fn lead_days(kind: &str) -> i64 {
    match kind {
        "passport" => 180,
        "api_credential" => 14,
        _ => 60,
    }
}

/// The last good days (from 1970) of what's expired or about to on `it`, soonest first: fields labelled as an expiry
/// (`expiry_label`) with a date in them, whatever their type, except hidden ones.
pub fn expiring(it: &Item, now_ms: u64) -> Vec<i64> {
    let until = (now_ms / DAY_MS) as i64 + lead_days(&it.kind);
    let fields = it.sections.iter().flat_map(|s| &s.fields).filter(|f| !SECRET_KINDS.contains(&f.kind.as_str()));
    // The label last: it's the slow part, and the apps look at every field each time they reload.
    let dates = fields.filter_map(|f| last_day(&f.value).filter(|d| *d <= until && expiry_label(&f.label)));
    dates.collect::<BTreeSet<_>>().into_iter().collect()
}

// ---------- Breached sites ----------

/// A site's data breach that gave passwords away, from Have I Been Pwned's list.
#[derive(Clone, Debug, PartialEq)]
pub struct SiteBreach {
    /// What people call it: "Adobe".
    pub name: String,
    /// The day it happened, and when Have I Been Pwned added it (Unix ms).
    pub date: u64,
    pub added: u64,
}

/// The list, by domain.
#[derive(Clone, Debug, Default)]
pub struct SiteBreaches(HashMap<String, Vec<SiteBreach>>);

impl SiteBreaches {
    /// Have I Been Pwned's `/api/v3/breaches`, or None when it isn't one. Only what makes a new password worth it: a
    /// verified breach of the site itself, with passwords in it, that Have I Been Pwned still stands behind.
    pub fn parse(json: &[u8]) -> Option<SiteBreaches> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase", default)]
        #[derive(Default)]
        struct Row {
            title: String,
            domain: String,
            breach_date: String,
            added_date: String,
            data_classes: Vec<String>,
            is_verified: bool,
            is_fabricated: bool,
            is_retired: bool,
            is_spam_list: bool,
            is_malware: bool,
            is_stealer_log: bool,
        }
        let rows: Vec<serde_json::Value> = serde_json::from_slice(json).ok()?;
        let mut by: HashMap<String, Vec<SiteBreach>> = HashMap::new();
        for r in rows {
            // One row that isn't as it should be says nothing about the others.
            let Ok(r) = serde_json::from_value::<Row>(r) else { continue };
            let bad = !r.is_verified || r.is_fabricated || r.is_retired || r.is_spam_list || r.is_malware || r.is_stealer_log;
            if bad || r.domain.is_empty() || !r.data_classes.iter().any(|c| c == "Passwords") {
                continue;
            }
            let Some(date) = iso_ms(&format!("{}T00:00:00Z", r.breach_date)) else { continue };
            let added = iso_ms(&r.added_date).unwrap_or(date);
            by.entry(r.domain.to_ascii_lowercase()).or_default().push(SiteBreach { name: r.title, date, added });
        }
        Some(SiteBreaches(by))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The breaches of the sites `it` is for that happened after its password was set, newest first. A breach of
    /// `forum.example.com` is about that host and those under it, not all of `example.com`. None when it isn't known
    /// since when the password is the current one (`Item::password_set`).
    pub fn since_password(&self, it: &Item) -> Vec<&SiteBreach> {
        if self.0.is_empty() || it.password.is_empty() {
            return vec![];
        }
        let mut hit: Vec<&SiteBreach> = vec![];
        for host in web_hosts(it) {
            for d in and_above(&host).filter(|d| self.0.contains_key(*d)) {
                // Not past the host's own site: looked up only here, as it's the slow part.
                if d.len() >= site::site(&host).len() {
                    hit.extend(&self.0[d]);
                }
            }
        }
        let set = if hit.is_empty() { 0 } else { it.password_set() };
        let mut out: Vec<_> = hit.into_iter().filter(|b| set > 0 && b.date > set).collect();
        out.sort_by_key(|b| std::cmp::Reverse((b.date, b.added)));
        out
    }
}

/// A host and each domain above it: `a.b.com`, `b.com`, `com`.
fn and_above(host: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(host), |h| h.split_once('.').map(|(_, up)| up))
}

/// The hosts of an item's websites (`www.` aside), each once: not apps' addresses nor other schemes'.
pub fn web_hosts(it: &Item) -> BTreeSet<String> {
    it.urls.iter().filter(|u| site::parts(u).is_some_and(|(s, _, _)| matches!(s.as_str(), "http" | "https"))).filter_map(|u| site::host(u)).collect()
}

// ---------- Passkeys ----------

static PASSKEY_SITES: &str = include_str!("passkey_sites.txt");

/// Whether one of an item's websites takes a passkey to sign in (`tools/passkeys.py`), matched as autofill matches one:
/// the directory names a site by one of its hosts.
pub fn takes_passkeys(it: &Item) -> bool {
    static SITES: OnceLock<HashMap<String, Vec<&'static str>>> = OnceLock::new();
    let sites = SITES.get_or_init(|| {
        let mut by: HashMap<String, Vec<&str>> = HashMap::new();
        for d in PASSKEY_SITES.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
            by.entry(site::site(d)).or_default().push(d);
        }
        by
    });
    // The site of a host is one of the names above it: only a host under one in the list needs its own worked out.
    let near = |h: &str| and_above(h).any(|d| sites.contains_key(d));
    it.urls.iter().any(|u| site::parts(u).filter(|(_, h, _)| near(&h.to_ascii_lowercase())).and_then(|(_, h, _)| sites.get(&site::site(&h))).is_some_and(|ds| ds.iter().any(|d| site::matches(u, &format!("https://{d}"), false))))
}

/// A username as its site knows it, in any case. Google takes the part before `@gmail.com` alone, and its sign-up asks
/// for just that, but names a new passkey by the whole address.
fn known_as(site: &str, user: &str) -> String {
    let u = user.trim().to_lowercase();
    if site == "google.com" && !u.is_empty() && !u.contains('@') { u + "@gmail.com" } else { u }
}

/// Whether two usernames are one person's at `rp_id`.
pub fn same_user(rp_id: &str, a: &str, b: &str) -> bool {
    let s = site::site(rp_id);
    known_as(&s, a) == known_as(&s, b)
}

/// Who an item is on which sites, to find the passkey another one has for it: its username on its websites and its
/// passkeys' sites, and there each passkey's own too, and nobody, for a login saved with no username.
pub fn site_users(it: &Item) -> BTreeSet<(String, String)> {
    let at = |s: String, u: &str| {
        let u = known_as(&s, u);
        (s, u)
    };
    let mut out: BTreeSet<_> = web_hosts(it).iter().map(|h| at(site::site(h), &it.username)).collect();
    for p in &it.passkeys {
        let s = site::site(&p.rp_id);
        out.extend([at(s.clone(), &p.user_name), at(s.clone(), &it.username), (s, String::new())]);
    }
    out
}

// ---------- Duplicates ----------

/// Where a login's host is one place: its site, or the host itself where a site's hosts are each someone's own (a
/// tailnet's machines, `.lan`).
fn place(host: &str) -> String {
    let (site, own) = site::split(host);
    if own { host.to_string() } else { site }
}

/// An item's one-time code at one moment, which tells two apart however each is written (a URI or its secret alone).
fn one_time(it: &Item) -> String {
    tools::totp(&it.totp, 0).map_or_else(|| it.totp.trim().to_string(), |(code, _)| code)
}

/// What an item holds, by name, to tell whether another could be a copy of it: they aren't when both have something
/// under one name and nothing of it is the same.
type Holds = BTreeMap<String, BTreeSet<String>>;

fn holds(it: &Item) -> Holds {
    let mut h = Holds::new();
    let mut add = |k: &str, v: &str| {
        if !v.trim().is_empty() {
            h.entry(k.to_string()).or_default().insert(v.trim().to_string());
        }
    };
    for s in web_hosts(it) {
        add("site", &place(&s));
    }
    add("notes", &it.notes);
    add("totp", &one_time(it));
    // The same person on the same site with two passwords is an old and a new one; two nameless passwords are two things.
    if it.username.trim().is_empty() {
        add("password", &it.password);
    }
    for f in it.sections.iter().flat_map(|s| &s.fields) {
        add(&format!("field {}", f.label.trim().to_lowercase()), &f.value);
    }
    for f in &it.files {
        add("file", &format!("{} {}", f.size, f.name));
    }
    for p in &it.passkeys {
        add("passkey", &p.user_name);
    }
    h
}

/// The title a sync conflict's second copy keeps (`Vault::merge`), without what it adds.
const CONFLICT: &str = " (conflict)";

/// Which of `rows` (`(vault, item)`, live ones) are copies of each other: groups of two or more places in `rows`, each
/// within one vault, since that's where a merge can make one item of them, and a copy in another vault is usually there
/// for the people in it. Items are copies when they have
/// - the same username on the same host, or the same username (or none) and password on the same site. Different one-time
///   codes on one host are different people's ("admin" of two tenants): then only those with one code are copies there,
///   and those without any, which could be anyone's, of each other;
/// - the same card number;
/// - the same kind, title and username, and nothing that says otherwise (`holds`), or one of them is the second copy
///   a sync conflict made.
///
/// A shared password alone is Reused, not a copy.
pub fn copies(rows: &[(Hex, &Item)]) -> Vec<Vec<usize>> {
    let mut group: Vec<usize> = (0..rows.len()).collect();
    fn root(g: &mut [usize], mut i: usize) -> usize {
        while g[i] != i {
            g[i] = g[g[i]];
            i = g[i];
        }
        i
    }
    let join = |g: &mut Vec<usize>, a: usize, b: usize| {
        let (a, b) = (root(g, a), root(g, b));
        g[a.max(b)] = a.min(b);
    };
    // Passwords more than one item has: only those can make a pair on one site.
    let mut shared: HashMap<(Hex, &str), (usize, bool)> = HashMap::new();
    for (i, (v, it)) in rows.iter().enumerate().filter(|(_, (_, it))| !it.password.is_empty()) {
        shared.entry((*v, &it.password)).and_modify(|s| s.1 = true).or_insert((i, false));
    }
    // By vault, username, place and password, the names and passwords as the first row with them: an item can have
    // thousands of addresses, each of which would copy them.
    let mut users: HashMap<String, usize> = HashMap::new();
    let mut keyed: HashMap<(Hex, char, usize, String, usize), Vec<usize>> = HashMap::new();
    let mut titled: BTreeMap<(Hex, &str, String, String), Vec<usize>> = BTreeMap::new();
    for (i, (v, it)) in rows.iter().enumerate() {
        let user = it.username.trim().to_lowercase();
        let who = *users.entry(user.clone()).or_insert(i);
        let mut keys = vec![];
        if it.kind == "login" {
            let same_pw = shared.get(&(*v, it.password.as_str())).filter(|s| s.1).map(|s| s.0);
            for u in &it.urls {
                let (Some((scheme, _, port)), Some(host)) = (site::parts(u), site::host(u)) else { continue };
                // `http` and `https` are one place: an old address of the same site.
                let web = matches!(scheme.as_str(), "http" | "https");
                let port = port.filter(|p| !(web && matches!(p, 80 | 443))).map(|p| p.to_string()).unwrap_or_default();
                let at = format!("{}{host}:{port}", if web { "" } else { "app " });
                if !user.is_empty() {
                    keys.push(('h', who, at, 0));
                }
                if let Some(pw) = same_pw.filter(|_| web) {
                    keys.push(('p', who, format!("{}:{port}", place(&host)), pw));
                }
            }
        }
        for f in it.sections.iter().flat_map(|s| &s.fields).filter(|f| f.kind == "card_number") {
            let digits: String = f.value.chars().filter(char::is_ascii_digit).collect();
            if digits.len() >= 12 {
                keys.push(('c', 0, digits, 0));
            }
        }
        for (k, who, at, pw) in keys {
            keyed.entry((*v, k, who, at, pw)).or_default().push(i);
        }
        let title = it.title.trim().to_lowercase();
        let title = title.strip_suffix(CONFLICT).unwrap_or(&title).to_string();
        if !title.is_empty() {
            titled.entry((*v, &it.kind, title, user)).or_default().push(i);
        }
    }
    // Each row's one-time code, as the first row looked at with that code.
    let (mut code_of, mut code_ids): (HashMap<usize, Option<usize>>, HashMap<String, usize>) = Default::default();
    for ((_, k, ..), mut same) in keyed {
        same.dedup();
        if same.len() < 2 {
            continue;
        }
        // By one-time code, all of them in one when there's no more than one code.
        let mut codes: HashMap<Option<usize>, usize> = HashMap::new();
        for &i in &same {
            let code = || Some(one_time(rows[i].1)).filter(|c| !c.is_empty()).map(|c| *code_ids.entry(c).or_insert(i));
            let code = if k == 'h' { *code_of.entry(i).or_insert_with(code) } else { None };
            join(&mut group, *codes.entry(code).or_insert(i), i);
        }
        if codes.keys().flatten().count() < 2 {
            codes.into_values().for_each(|i| join(&mut group, same[0], i));
        }
    }
    let twin = |i: usize| rows[i].1.title.trim().to_lowercase().ends_with(CONFLICT);
    // ponytail: each item against the first 50 different ones of its title, and at most so much looked at in one vault, so
    // one that someone filled with a title or with fields can't stall the page; the rest are only matched by the keys
    // above.
    let mut left: HashMap<Hex, usize> = HashMap::new();
    for ((v, ..), mut same) in titled.into_iter().filter(|(_, s)| s.len() > 1) {
        let left = left.entry(v).or_insert(200_000);
        same.sort_by_key(|&i| twin(i));
        let mut kinds: Vec<(usize, Holds)> = vec![];
        for i in same {
            let it = rows[i].1;
            let size = 1 + it.urls.len() + it.files.len() + it.passkeys.len() + it.sections.iter().map(|s| s.fields.len()).sum::<usize>();
            let Some(rest) = left.checked_sub(size * (1 + kinds.len())) else { break };
            *left = rest;
            let mine = holds(it);
            let fits = kinds.iter().position(|(_, h)| mine.iter().all(|(k, v)| h.get(k).is_none_or(|w| !v.is_disjoint(w))));
            // A conflict's copy fits nothing when it differs: it goes with what it's a copy of already, or else the first.
            let own = |g: &mut Vec<usize>| {
                let r = root(g, i);
                kinds.iter().position(|(at, _)| root(g, *at) == r).unwrap_or(0)
            };
            match fits.or_else(|| (twin(i) && !kinds.is_empty()).then(|| own(&mut group))) {
                Some(n) => {
                    let (at, h) = &mut kinds[n];
                    join(&mut group, *at, i);
                    mine.into_iter().for_each(|(k, v)| h.entry(k).or_default().extend(v));
                }
                None if kinds.len() < 50 => kinds.push((i, mine)),
                None => {}
            }
        }
    }
    let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..rows.len() {
        out.entry(root(&mut group, i)).or_default().push(i);
    }
    out.into_values().filter(|g| g.len() > 1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::B64;
    use crate::item::{Field, Passkey, Section};
    use crate::tools::{Finding, Flagged, Now, date, duplicate_groups, watch};

    const V: Hex = Hex([9; 16]);
    const DAY: u64 = DAY_MS;

    fn ms(day: &str) -> u64 {
        iso_ms(&format!("{day}T12:00:00Z")).unwrap()
    }

    fn with(kind: &str, fields: &[(&str, &str, &str)]) -> Item {
        let fields = fields.iter().map(|(l, k, v)| Field { label: (*l).into(), kind: (*k).into(), value: (*v).into(), extra: Default::default() }).collect();
        Item { kind: kind.into(), sections: vec![Section { title: String::new(), fields }], ..Default::default() }
    }

    fn login(title: &str, user: &str, pw: &str, url: &str) -> Item {
        Item { kind: "login".into(), title: title.into(), username: user.into(), password: pw.into(), urls: vec![url.into()], totp: "X".into(), created: 1, updated: 1, ..Default::default() }
    }

    fn passkey(rp: &str, user: &str) -> Passkey {
        Passkey { rp_id: rp.into(), credential_id: B64(vec![1]), user_handle: B64(vec![]), user_name: user.into(), private_key: B64(vec![]), counter: 0, created: 0, extra: Default::default() }
    }

    fn look<'a>(items: &[&'a Item], now: Now) -> Vec<Flagged<'a, ()>> {
        watch(items.iter().enumerate().map(|(n, i)| ((), V, Hex([n as u8; 16]), *i)), now)
    }

    #[test]
    fn labels_that_mean_an_expiry_and_those_that_dont() {
        let yes = [
            "Expiry date", "expiry date", "Expires", "Expires on", "Expiration", "Expiration date", "EXP", "Exp.", "Valid until", "Valid thru", "Good thru", "Card expiry", "Fecha de caducidad", "Válido hasta", "Data de vencimento", "Válido até",
            "Date d'expiration", "Date d’expiration", "Valable jusqu’au", "Ablaufdatum", "Läuft ab", "Läuft ab am", "Karte läuft ab", "Expires:", "Exp.:", "End date", "Subscription end-date", "Valid to (MM/YY)", "Use by", "Gültig bis", "Data di scadenza", "Geldig tot", "Giltigt till", "Data ważności", "Ważny do", "Data wygaśnięcia", "Срок действия", "Дата истечения срока действия", "Действителен до", "Дійсний до", "Закінчується", "Verfällt am", "Exp. month", "gu\u{308}ltig bis",
            "Son geçerlilik tarihi", "Berlaku hingga", "Ngày hết hạn", "วันหมดอายุ", "समाप्ति तिथि", "تاريخ الانتهاء", "有効期限", "만료일", "유효 기한", "有效期至", "到期日", "截止日期",
        ];
        for l in yes {
            assert!(expiry_label(l), "{l}");
        }
        let no = [
            "", "Birth date", "Date of birth", "Valid from", "Issued on", "Issue date", "Member since", "Start date", "Läuft ab 2020 gültig ab", "Send date", "Dividend date", "Weekend date", "Valid token", "House by the sea", "Created", "Date", "Fecha de nacimiento", "Válido desde", "Date de naissance", "Valable à partir du", "Délivré le", "Geburtsdatum",
            "Gültig ab", "Ausgestellt am", "Valida dal", "Data di rilascio", "Geldig vanaf", "Giltigt från", "Data urodzenia", "Ważny od", "Срок действия с", "Дата продления срока действия", "Начало срока действия", "Дата выдачи", "Дійсний з", "Geçerlilik başlangıcı", "Ngày cấp", "Có hiệu lực từ", "ใช้ได้ตั้งแต่",
            "تاريخ الميلاد", "صالحة من", "有効開始日", "生年月日", "유효 시작일", "有效期起", "生效日期", "出生日期", "Expert", "Expiry date (from Old card)",
        ];
        for l in no {
            assert!(!expiry_label(l), "{l}");
        }
        assert!([EXPIRY, EXPIRY_WORDS, NOT_EXPIRY, NOT_EXPIRY_WORDS].concat().iter().all(|w| w.nfc().eq(w.chars())), "compared composed");
    }

    /// The apps' own words for the templates' fields, in every language: a label someone typed or an import brought.
    #[test]
    fn every_language_the_apps_speak() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../i18n");
        let mut n = 0;
        for f in std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "json") && !p.ends_with("en.json")) {
            let words: serde_json::Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
            for (en, is) in [("Expiry date", true), ("Expires", true), ("Birth date", false), ("Date of birth", false), ("Valid from", false), ("Issued on", false), ("Member since", false)] {
                let l = words[en].as_str().unwrap();
                assert_eq!(expiry_label(l), is, "{}: {en} = {l}", f.display());
            }
            n += 1;
        }
        assert_eq!(n, 21);
    }

    #[test]
    fn dates_as_people_and_imports_write_them() {
        let d = |v: &str| last_day(v).map(date);
        for (v, want) in [
            ("2027-03-31", "2027-03-31"), ("2027-02", "2027-02-28"), ("2028/02", "2028-02-29"), ("12/2027", "2027-12-31"), ("3/2027", "2027-03-31"), ("03 / 27", "2027-03-31"), ("31.03.2027", "2027-03-31"), ("2027/3/1", "2027-03-01"),
            ("31/03/2027", "2027-03-31"), ("03/31/2027", "2027-03-31"), ("04/05/2027", "2027-05-04"), ("2027-03-31T00:00:00Z", "2027-03-31"),
            ("20270331", "2027-03-31"), ("31/03/27", "2027-03-31"), ("03/31/27", "2027-03-31"), ("31.03.27", "2027-03-31"), ("04/05/27", "2027-05-04"),
        ] {
            assert_eq!(d(v).as_deref(), Some(want), "{v}");
        }
        for v in ["", "never", "2027", "2027-13", "2027-02-30", "13/2027", "1/2/3/4", "0000-01", "99999-01-01", "4111 1111 1111 1111", "2027-03-31x", "-1/2027", "20271331", "12345678", "31/13/27"] {
            assert_eq!(d(v), None, "{v}");
        }
    }

    #[test]
    fn expiring_items() {
        let now = ms("2027-03-01");
        let of = |it: &Item| expiring(it, now).into_iter().map(date).collect::<Vec<_>>();
        assert_eq!(of(&with("card", &[("Expiry date", "month_year", "2027-04"), ("Valid from", "month_year", "2020-01")])), ["2027-04-30"]);
        assert!(of(&with("card", &[("Expiry date", "month_year", "05/2027")])).is_empty(), "91 days off");
        assert_eq!(of(&with("card", &[("Expiry date", "month_year", "2019-04")])), ["2019-04-30"], "long past still counts");
        // Dates that don't say when it runs out, past as they are.
        assert!(of(&with("passport", &[("Date of birth", "date", "1990-01-01"), ("Issued on", "date", "2020-01-01"), ("Expiry date", "date", "2030-01-01")])).is_empty());
        assert_eq!(of(&with("passport", &[("Expiry date", "date", "2027-08-01")])), ["2027-08-01"], "a passport half a year ahead");
        assert_eq!(of(&with("api_credential", &[("Expires", "date", "2027-04-01")])), Vec::<String>::new());
        assert_eq!(of(&with("api_credential", &[("Expires", "date", "2027-03-10")])), ["2027-03-10"]);
        assert_eq!(of(&with("login", &[("Gültig bis", "text", "31.03.2027")])), ["2027-03-31"], "any kind of item, a text field from an import");
        assert!(of(&with("card", &[("Expiry date", "concealed", "2027-03")])).is_empty(), "a hidden value isn't shown by its date");

        // The apps look at everything each time they reload: labels are read only beside a date that's close.
        let text: Vec<(String, String)> = (0..10).map(|n| (format!("A label of some length {n}"), format!("value {n}"))).collect();
        let text = with("login", &text.iter().map(|(l, v)| (l.as_str(), "text", v.as_str())).collect::<Vec<_>>());
        let t = std::time::Instant::now();
        assert!((0..5000).all(|_| expiring(&text, now).is_empty()));
        assert!(t.elapsed().as_millis() < 1000, "{:?}", t.elapsed());

        // Dismissed, it's about that date: the next one shows up again. The list says which day.
        let mut card = with("card", &[("Expiry date", "month_year", "2027-03")]);
        let none = SiteBreaches::default();
        let at = Now { ms: now, breaches: &none };
        let look1 = |c: &Item, now: u64| look(&[c], Now { ms: now, breaches: &SiteBreaches::default() }).into_iter().map(|f| (f.findings.clone(), f.dismissed.clone(), f.expires.map(|e| date((e / DAY) as i64)), f.expired(now))).collect::<Vec<_>>();
        assert_eq!(look1(&card, now), [(vec![Finding::Expiring], vec![], Some("2027-03-31".into()), false)]);
        assert!(!look1(&card, ms("2027-03-31"))[0].3 && !look1(&card, ms("2027-04-01") - 1)[0].3, "good through its last day, in Hawaii too");
        assert!(look1(&card, ms("2027-04-01"))[0].3);
        assert_eq!(look(&[&card], at)[0].expires, Some(ms("2027-03-31") - 2 * 3_600_000), "that day from Hawaii to New Zealand");
        card.exclude(&Finding::Expiring, true, at);
        assert_eq!(card.watchtower_exclusions, ["expiring:2027-03-31"]);
        assert_eq!(look1(&card, now), [(vec![], vec![Finding::Expiring], Some("2027-03-31".into()), false)]);
        card.sections[0].fields[0].value = "2030-03".into();
        assert!(look1(&card, now).is_empty());
        assert_eq!(look1(&card, ms("2030-03-01"))[0].0, [Finding::Expiring], "the new card's own date");
        card.exclude(&Finding::Expiring, false, at);
        assert!(card.watchtower_exclusions.is_empty(), "Show again takes every date off");
        // With nothing expiring there's nothing to dismiss, and what was dismissed stays so.
        card.watchtower_exclusions = vec!["expiring:2027-03-31".into()];
        card.exclude(&Finding::Expiring, true, at);
        assert_eq!(card.watchtower_exclusions, ["expiring:2027-03-31"]);
    }

    fn breaches() -> SiteBreaches {
        let row = |title: &str, domain: &str, date: &str, added: &str, classes: &str, more: &str| format!(r#"{{"Name":"x","Title":"{title}","Domain":"{domain}","BreachDate":"{date}","AddedDate":"{added}T08:00:00Z","DataClasses":["Email addresses"{classes}],"IsVerified":true{more}}}"#);
        let pw = r#","Passwords""#;
        let rows = [
            row("Adobe", "adobe.com", "2013-10-04", "2013-12-04", pw, ""),
            row("Adobe again", "adobe.com", "2025-05-01", "2025-06-01", pw, ""),
            row("Forum", "forum.example.com", "2025-01-01", "2025-01-02", pw, ""),
            row("Emails only", "mails.example", "2025-01-01", "2025-01-02", "", ""),
            row("Fake", "fake.example", "2025-01-01", "2025-01-02", pw, r#","IsFabricated":true"#),
            row("Gone", "gone.example", "2025-01-01", "2025-01-02", pw, r#","IsRetired":true"#),
            row("Unproven", "unproven.example", "2025-01-01", "2025-01-02", pw, "").replace("true", "false"),
            row("Combo", "", "2025-01-01", "2025-01-02", pw, r#","IsSpamList":true"#),
        ];
        SiteBreaches::parse(format!("[{}]", rows.join(",")).as_bytes()).unwrap()
    }

    #[test]
    fn a_site_breached_since_the_password_was_set() {
        let b = breaches();
        assert!(SiteBreaches::parse(b"<html>").is_none() && SiteBreaches::parse(b"[]").unwrap().is_empty());
        let odd = br#"[null,{"Title":null,"Domain":null},{"Title":"Shop","Domain":"shop.example","BreachDate":"2025-01-01","AddedDate":"2025-01-02T00:00:00Z","DataClasses":["Passwords"],"IsVerified":true}]"#;
        assert_eq!(SiteBreaches::parse(odd).unwrap().0.len(), 1, "a row that isn't right takes no other with it");
        let names = |it: &Item| b.since_password(it).iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        let at = |url: &str, day: &str| Item { created: ms(day), updated: ms(day), ..login("t", "me", "pw", url) };
        assert_eq!(names(&at("https://www.adobe.com/login", "2010-01-01")), ["Adobe again", "Adobe"]);
        assert_eq!(names(&at("account.adobe.com", "2020-01-01")), ["Adobe again"], "a host under it, without a scheme");
        assert!(names(&at("https://adobe.com", "2025-05-01")).is_empty(), "the day itself doesn't count");
        assert!(names(&at("https://adobe.com", "2026-01-01")).is_empty());
        assert!(names(&at("https://example.com", "2020-01-01")).is_empty(), "a forum's breach isn't its whole site's");
        assert_eq!(names(&at("https://forum.example.com:8443", "2020-01-01")), ["Forum"]);
        for url in ["https://notadobe.com", "androidapp://com.adobe", "https://mails.example", "https://fake.example", "https://gone.example", "https://unproven.example", ""] {
            assert!(names(&at(url, "2010-01-01")).is_empty(), "{url}");
        }
        assert!(names(&Item { password: String::new(), ..at("https://adobe.com", "2010-01-01") }).is_empty());
        assert!(names(&Item { created: 0, updated: 0, ..at("https://adobe.com", "2010-01-01") }).is_empty(), "nobody knows since when");
    }

    #[test]
    fn when_the_password_was_set_is_not_when_the_item_was_edited() {
        let b = breaches();
        let hit = |it: &Item| !b.since_password(it).is_empty();
        let mut it = Item { created: ms("2020-01-01"), updated: ms("2020-01-01"), ..login("t", "me", "old", "https://adobe.com") };
        // Edited after the breach, the password as it was: still flagged.
        it.edit(Item { title: "new title".into(), history: vec![], ..it.clone() }, ms("2026-01-01"));
        assert_eq!(it.password_set(), ms("2020-01-01"));
        assert!(hit(&it));
        // Watchtower's Change keeps the new password in the history first: that isn't a change yet.
        it.keep_password("new".into(), ms("2026-02-01"));
        assert!(hit(&it));
        // Changed: safe, and an edit later doesn't matter.
        it.edit(Item { password: "new".into(), history: vec![], ..it.clone() }, ms("2026-02-02"));
        it.edit(Item { title: "t3".into(), history: vec![], ..it.clone() }, ms("2026-03-01"));
        assert_eq!(it.password_set(), ms("2026-02-02"));
        assert!(!hit(&it));
        // A child agent's copy has no history to tell by, so nothing is said.
        let lone = it.child_copy(V, V, crate::api::Contents::See);
        assert_eq!((lone.created, lone.password_set()), (ms("2020-01-01"), 0));
        assert!(!hit(&lone));
        // More edits than the versions kept, none with another password: the history of passwords still knows.
        for n in 0..12 {
            it.edit(Item { title: format!("n{n}"), history: vec![], ..it.clone() }, ms("2026-04-01") + n);
        }
        assert_eq!(it.password_set(), ms("2026-02-02"));
        // An import: its password history's last change, before the item came here.
        let old = |day: &str| crate::item::OldPassword { password: "x".into(), changed: ms(day) };
        let it = Item { created: ms("2012-01-01"), updated: ms("2025-12-01"), password_history: vec![old("2025-07-01"), old("2015-01-01")], ..login("t", "me", "pw", "https://adobe.com") };
        assert_eq!(it.password_set(), ms("2025-07-01"));
        assert!(!hit(&it));
        // Merged with an older copy it gets that one's `created`, but its password isn't older for it.
        let mut it = Item { created: ms("2025-08-01"), updated: ms("2025-08-01"), ..login("t", "me", "pw", "https://adobe.com") };
        it.edit(Item { notes: "merged".into(), history: vec![], ..it.clone() }, ms("2026-01-01"));
        it.created = ms("2010-01-01");
        assert_eq!(it.password_set(), ms("2025-08-01"));
        assert!(!hit(&it));
    }

    #[test]
    fn a_dismissed_breach_comes_back_with_the_next_one() {
        let b = breaches();
        let mut it = Item { created: ms("2010-01-01"), ..login("t", "me", "a-long-enough-password-1", "https://adobe.com") };
        let look1 = |it: &Item| look(&[it], Now { ms: ms("2026-01-01"), breaches: &b }).into_iter().map(|f| (f.findings.clone(), f.dismissed.clone(), f.breach.map(|b| b.name))).next().unwrap();
        // adobe.com takes passkeys too.
        assert_eq!(look1(&it), (vec![Finding::BreachedSite, Finding::PasskeyAvailable], vec![], Some("Adobe again".into())));
        let now = Now { ms: ms("2026-01-01"), breaches: &b };
        it.watchtower_exclusions = vec![format!("breached_site:{}", ms("2020-01-01"))];
        assert_eq!(look1(&it).0[0], Finding::BreachedSite, "one added since");
        it.exclude(&Finding::BreachedSite, true, now);
        // The newest one listed there, whenever this device's list is from.
        assert_eq!(it.watchtower_exclusions, [format!("breached_site:{}", iso_ms("2025-06-01T08:00:00Z").unwrap())]);
        assert_eq!(look1(&it), (vec![Finding::PasskeyAvailable], vec![Finding::BreachedSite], Some("Adobe again".into())));
        it.exclude(&Finding::BreachedSite, false, now);
        assert_eq!(look1(&it).0[0], Finding::BreachedSite);
        // Off (no list), it says nothing.
        assert!(look(&[&it], Now { ms: ms("2026-01-01"), breaches: &SiteBreaches::default() })[0].findings.iter().all(|f| *f != Finding::BreachedSite));
    }

    #[test]
    fn sites_that_take_passkeys() {
        let is = |url: &str| takes_passkeys(&login("t", "me", "pw", url));
        assert!(is("https://github.com/login") && is("accounts.google.com") && is("https://www.paypal.com") && is("http://discord.com"));
        // A second step after the password only (1password.com, in the directory's "mfa"), a site that isn't in it, an app.
        assert!(!is("https://1password.com") && !is("https://example.com") && !is("androidapp://com.github.android") && !is("https://github.com.evil.com") && !is(""));
        let found = |items: &[&Item]| look(items, Now { ms: 0, breaches: &SiteBreaches::default() }).iter().filter(|f| f.findings.contains(&Finding::PasskeyAvailable)).count();
        let a = login("GitHub", "Me", "a-long-enough-password-1", "https://github.com");
        assert_eq!(found(&[&a]), 1);
        assert_eq!(found(&[&Item { passkeys: vec![passkey("github.com", "me")], ..a.clone() }]), 0);
        let unread = [("bitwarden_passkeys".to_string(), serde_json::json!([{}]))].into_iter().collect();
        assert_eq!(found(&[&Item { extra: unread, ..a.clone() }]), 0, "one an import couldn't read is one all the same");
        // The passkey in an item of its own, for the same person there; someone else's is no help.
        let own = |user: &str| Item { kind: "login".into(), title: "Passkey".into(), passkeys: vec![passkey("github.com", user)], ..Default::default() };
        assert_eq!((found(&[&a, &own("me")]), found(&[&a, &own("other")])), (0, 1));
        // A login saved with no username could be anyone's.
        assert_eq!(found(&[&Item { username: String::new(), ..a.clone() }, &own("other")]), 0);
        // Google's sign-up asks for the name alone, and its passkeys say the whole address.
        let g = login("Google", "New.Me", "a-long-enough-password-2", "https://accounts.google.com");
        let at = |user: &str| Item { passkeys: vec![passkey("google.com", user)], ..own(user) };
        assert_eq!((found(&[&g, &at("new.me@gmail.com")]), found(&[&g, &at("new.me@work.example")]), found(&[&g, &at("you@gmail.com")])), (0, 1, 1));
        assert!(same_user("github.com", "Me", "me") && !same_user("github.com", "me", "me@gmail.com") && !same_user("google.com", "", "@gmail.com"));
        // Nor is one with someone else's there and one of theirs elsewhere.
        let both = Item { passkeys: vec![passkey("github.com", "ann"), passkey("google.com", "me")], ..own("ann") };
        assert_eq!(found(&[&a, &both]), 1);
        // One item with thousands of them is quick.
        let many = Item { passkeys: (0..3000).map(|n| passkey(&format!("s{n}.example"), &format!("u{n}"))).collect(), ..own("me") };
        let t = std::time::Instant::now();
        assert_eq!(found(&[&a, &many]), 1);
        assert!(t.elapsed().as_secs() < 3, "{:?}", t.elapsed());
        assert_eq!(found(&[&Item { kind: "note".into(), ..a.clone() }, &Item { archived: true, ..a.clone() }]), 0);
        assert!(PASSKEY_SITES.lines().filter(|l| !l.starts_with('#')).all(|l| site::parts(l).is_some_and(|p| p.1 == l)));
    }

    /// The groups of titles, each sorted.
    fn groups(items: &[&Item]) -> Vec<Vec<String>> {
        let rows: Vec<(Hex, &Item)> = items.iter().map(|i| (V, *i)).collect();
        let mut g: Vec<Vec<String>> = copies(&rows).into_iter().map(|g| g.into_iter().map(|i| items[i].title.clone()).collect()).collect();
        g.iter_mut().for_each(|g| g.sort());
        g
    }

    #[test]
    fn copies_of_a_login() {
        let a = login("GitHub", "alice", "one", "https://github.com/login");
        let same = |b: &Item| groups(&[&a, b]).len() == 1;
        assert!(same(&login("Work", "Alice", "two", "http://www.github.com")), "the same person on the same host");
        assert!(same(&login("github ", "alice", "two", "https://gist.github.com")), "the same title and person on the same site");
        assert!(same(&login("Gist", "alice", "one", "https://gist.github.com")), "the same login on the same site");
        assert!(!same(&login("Gist", "alice", "two", "https://gist.github.com")));
        assert!(!same(&login("GitHub", "bob", "one", "https://github.com")), "another account");
        assert!(!same(&login("GitHub", "", "two", "https://github.com")), "nothing says whose it is");
        let coded = |user: &str, pw: &str, totp: &str| Item { totp: totp.into(), ..login("GitHub", user, pw, "https://github.com") };
        let (one, two) = ("JBSWY3DPEHPK3PXP", "GEZDGNBVGY3TQOJQ");
        assert!(groups(&[&coded("admin", "a", one), &coded("admin", "b", two)]).is_empty(), "two tenants' admins on one host");
        assert_eq!(groups(&[&coded("admin", "a", one), &coded("admin", "b", &format!("otpauth://totp/x?secret={one}")), &coded("admin", "c", two)])[0].len(), 2, "one code written two ways");
        assert_eq!(groups(&[&coded("admin", "a", one), &coded("admin", "b", "")]).len(), 1, "one without a code");
        let titled = |title: &str, it: Item| Item { title: title.into(), ..it };
        assert!(groups(&[&coded("admin", "a", one), &coded("admin", "b", two), &titled("Old", coded("admin", "c", ""))]).is_empty(), "nobody knows whose the one without is");
        assert_eq!(groups(&[&coded("admin", "a", one), &coded("admin", "b", two), &titled("GitHub (conflict)", coded("admin", "c", two))])[0], ["GitHub", "GitHub (conflict)"], "a conflict's copy goes with its own");
        let noted = |notes: &str, it: Item| Item { notes: notes.into(), ..it };
        let g = groups(&[&coded("admin", "a", one), &noted("x", coded("admin", "b", two)), &titled("GitHub (conflict)", noted("y", coded("admin", "c", two)))]);
        assert_eq!(g.iter().map(Vec::len).collect::<Vec<_>>(), [2], "one that differs too");
        // One item with a long code, a long name and thousands of addresses is quick, and no copy of itself.
        let hosts = |n: usize| (0..n).flat_map(|n| [format!("https://h{n}.example"), "https://one.example".into()]).collect::<Vec<_>>();
        let long = Item { urls: hosts(5000), username: "u".repeat(100_000), ..coded("", &"p".repeat(100_000), &"!".repeat(100_000)) };
        let t = std::time::Instant::now();
        assert!(groups(&[&long]).is_empty());
        assert_eq!(groups(&[&long, &titled("Two", long.clone())]).len(), 1);
        assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
        assert_eq!(groups(&[&coded("admin", "a", one), &coded("admin", "a", two)]).len(), 1, "the same password, two-factor set up again");
        assert!(!same(&login("Bank", "alice", "one", "https://bank.example")), "a reused password isn't a copy");
        // Machines and ports are each their own.
        let admin = |url: &str| login(url, "admin", "pw", url);
        assert!(groups(&[&admin("https://books.tail1.ts.net"), &admin("https://tv.tail1.ts.net"), &admin("http://192.168.1.2:80"), &admin("http://192.168.1.2:8080"), &admin("https://nas.lan"), &admin("https://router.lan")]).is_empty());
        // Three in a row, each a copy of the next, are one group.
        let b = Item { urls: vec!["https://github.com".into(), "https://github.example".into()], ..login("Two", "alice", "x", "") };
        assert_eq!(groups(&[&a, &b, &login("Three", "alice", "y", "https://github.example")]), [["GitHub", "Three", "Two"]]);
    }

    #[test]
    fn copies_of_other_items() {
        let card = |title: &str, n: &str, exp: &str| Item { title: title.into(), ..with("card", &[("Number", "card_number", n), ("Expiry date", "month_year", exp)]) };
        assert_eq!(groups(&[&card("Visa", "4111 1111 1111 1111", "2027-01"), &card("Joint card", "4111111111111111", "2030-01")]).len(), 1, "one number");
        assert!(groups(&[&card("Visa", "4111 1111 1111 1111", "2027-01"), &card("Visa", "4222 2222 2222 2222", "2027-01")]).is_empty(), "two cards");
        let pass = |who: &str, n: &str| Item { title: "Passport".into(), ..with("passport", &[("Full name", "text", who), ("Number", "text", n)]) };
        assert!(groups(&[&pass("Ann", "1"), &pass("Ben", "2")]).is_empty());
        assert_eq!(groups(&[&pass("Ann", "1"), &pass("Ann", "")]).len(), 1, "one of them filled in less");
        assert_eq!(groups(&[&pass("Ann", "1"), &pass("Ben", "2"), &pass("Ann", "1")]).len(), 1);
        let note = |title: &str, text: &str| Item { kind: "note".into(), title: title.into(), notes: text.into(), ..Default::default() };
        assert_eq!(groups(&[&note("Codes", "a"), &note("Codes", "a "), &note("Codes", "b")]).len(), 1);
        assert_eq!(groups(&[&note("Codes", "a"), &note("Codes", "a "), &note("Codes", "b")])[0].len(), 2);
        // The second copy a sync conflict made differs by nature, whichever comes first.
        assert_eq!(groups(&[&note("Codes (conflict)", "b"), &note("Codes", "a")]).len(), 1);
        assert!(groups(&[&note("", "a"), &note("", "a")]).is_empty(), "without a title there's nothing to go by");
        assert!(groups(&[&note("Codes", "a"), &Item { kind: "document".into(), ..note("Codes", "a") }]).is_empty());
        // In two vaults, they're two.
        let (a, b) = (note("Codes", "a"), note("Codes", "a"));
        assert!(copies(&[(V, &a), (Hex([8; 16]), &b)]).is_empty());
        // A vault full of one title, each different, is quick.
        let many: Vec<Item> = (0..5000).map(|n| note("Same", &n.to_string())).collect();
        assert!(copies(&many.iter().map(|i| (V, i)).collect::<Vec<_>>()).is_empty());
        // So is one of items with 200 fields each: past so many looked at, the title alone says nothing.
        let fields: Vec<(String, String)> = (0..200).map(|n| (format!("f{n}"), "x".into())).collect();
        let big = |n: usize| {
            let f: Vec<(&str, &str, &str)> = fields.iter().map(|(l, v)| (l.as_str(), "text", v.as_str())).collect();
            let mut it = Item { title: "Same".into(), ..with("note", &f) };
            it.sections[0].fields[0].value = n.to_string();
            it
        };
        let many: Vec<Item> = (0..1000).map(big).collect();
        let t = std::time::Instant::now();
        assert!(copies(&many.iter().map(|i| (V, i)).collect::<Vec<_>>()).is_empty());
        assert!(t.elapsed().as_secs() < 3, "{:?}", t.elapsed());
    }

    #[test]
    fn duplicates_shown_and_dismissed() {
        let none = SiteBreaches::default();
        let now = Now { ms: 0, breaches: &none };
        let mut a = login("Shop", "me", "a-long-enough-password-1", "https://shop.example");
        let mut b = Item { updated: 9, ..login("Shop", "me", "another-long-password-2", "https://shop.example") };
        let gone = Item { archived: true, ..a.clone() };
        let r = look(&[&a, &b, &gone], now);
        assert_eq!(r.iter().map(|f| (f.findings.clone(), f.copies().collect::<Vec<_>>())).collect::<Vec<_>>(), [(vec![Finding::Duplicate], vec![Hex([1; 16])]), (vec![Finding::Duplicate], vec![Hex([0; 16])])], "archived ones stay out");
        let g = duplicate_groups(&r);
        assert_eq!(g.iter().map(|g| g.iter().map(|f| f.id).collect::<Vec<_>>()).collect::<Vec<_>>(), [vec![Hex([1; 16]), Hex([0; 16])]], "the one changed last first");
        // The same item through two accounts is one item, no copy of itself.
        assert!(watch([(1, V, Hex([1; 16]), &a), (2, V, Hex([1; 16]), &a)], now).is_empty());
        // Dismissed on each of them, it's quiet; on one of them, not yet.
        a.exclude(&Finding::Duplicate, true, now);
        assert_eq!(look(&[&a, &b], now)[0].findings, [Finding::Duplicate]);
        b.exclude(&Finding::Duplicate, true, now);
        let r = look(&[&a, &b], now);
        assert!(r.iter().all(|f| f.findings.is_empty() && f.dismissed == [Finding::Duplicate]) && duplicate_groups(&r).is_empty());
        // A new copy brings the group back, all of it.
        let c = login("Shop", "me", "a-third-long-password-3", "https://shop.example");
        assert_eq!(duplicate_groups(&look(&[&a, &b, &c], now))[0].len(), 3);
    }

    #[test]
    fn iso_and_dates() {
        assert_eq!((iso_ms("1999-12-31T23:59:59Z"), iso_ms("1970-01-01T00:00:00.5Z"), iso_ms("2027-02-30T00:00:00Z")), (Some(946_684_799_000), Some(500), None));
        assert_eq!((date(0), date(days(2028, 2, 29).unwrap())), ("1970-01-01".into(), "2028-02-29".into()));
    }
}

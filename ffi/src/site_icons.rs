//! Each site's own icon, asked from the site itself while the app's "Website icons" setting is on (UI.md "Icons",
//! DESIGN "Website icons"). Never from an icon service or the Plaintext server, which must never learn the list of
//! sites. What the site sends is untrusted: it's decoded here, with limits, and only a small PNG made from it is
//! kept, in one file per account sealed with its Account Key, like the vault snapshots.

use crate::PlaintextApp;
use plaintext_client::now;
use plaintext_client::plaintext_core::{self as core, item::Item, site};
use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;
use zeroize::Zeroizing;

/// The icons' side, in pixels.
const PX: u32 = 64;
/// How long a fetched icon is used before it's asked for again, and how long a site that had none isn't asked.
pub const FRESH: u64 = 30 * 86400;
const MISS: u64 = 7 * 86400;
/// The most taken from a page, and from an icon.
const PAGE_BYTES: u64 = 512 << 10;
const ICON_BYTES: u64 = 256 << 10;

/// Names that are never a public site, so asking them would probe this network (or Tor, for `.onion`).
const LOCAL: [&str; 17] = [
    ".local", ".lan", ".internal", ".localhost", ".localdomain", ".home", ".home.arpa", ".arpa", ".intranet", ".corp",
    ".private", ".test", ".example", ".invalid", ".onion", ".ts.net", ".beta.tailscale.net",
];

/// Whether a host may be asked at all: a public DNS name, not an IP address, a single label (`localhost`, `nas`) or a
/// local name.
pub fn fetchable(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    !host.starts_with('[')
        && host.parse::<std::net::IpAddr>().is_err()
        && host.contains('.')
        // inet_aton reads `1.2.3.4`, `0x7f.1` and the like as addresses.
        && !host.split('.').next_back().is_some_and(|tld| tld.chars().all(|c| c.is_ascii_digit()) || (tld.starts_with("0x") && tld[2..].chars().all(|c| c.is_ascii_hexdigit())))
        && !LOCAL.iter().any(|s| host.ends_with(s) || host == s[1..])
}

/// What an item's icon is fetched for: its first web address's host, with its port when not the usual one, or ""
/// when that host is never asked (`fetchable`).
pub fn icon_host(urls: &[String]) -> String {
    let Some((scheme, host, port)) = urls.iter().filter_map(|u| site::parts(u)).find(|(s, ..)| s == "https" || s == "http") else {
        return String::new();
    };
    match port {
        _ if !fetchable(&host) => String::new(),
        Some(p) if p != if scheme == "https" { 443 } else { 80 } => format!("{host}:{p}"),
        _ => host,
    }
}

/// One account's icons: by `icon_host`, when each was fetched and the PNG, or none when the site had none.
#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Stored(HashMap<String, (u64, Option<String>)>);

type Map = HashMap<String, (u64, Option<Vec<u8>>)>;

pub(crate) struct Icons {
    key: core::crypto::Key,
    ad: Vec<u8>,
    path: PathBuf,
    /// Read from `path` at first use.
    loaded: Option<Map>,
    dirty: bool,
}

pub(crate) const FILE: &str = "site-icons";

impl Icons {
    pub(crate) fn new(account: &core::Account, dir: PathBuf) -> Icons {
        Icons { key: account.account_key.clone(), ad: core::crypto::ad("site-icons", &[&account.id]), path: dir.join(FILE), loaded: None, dirty: false }
    }

    fn map(&mut self) -> &mut Map {
        let (key, ad, path) = (&self.key, &self.ad, &self.path);
        self.loaded.get_or_insert_with(|| {
            let read = std::fs::read(path).ok().and_then(|b| core::crypto::open(key, ad, &b).ok());
            let stored: Stored = read.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            stored.0.into_iter().map(|(h, (at, png))| (h, (at, png.and_then(|p| base64::Engine::decode(&base64::engine::general_purpose::STANDARD, p).ok())))).collect()
        })
    }

    pub(crate) fn get(&mut self, host: &str) -> Option<(u64, Option<Vec<u8>>)> {
        self.map().get(host).cloned()
    }

    pub(crate) fn put(&mut self, host: String, png: Option<Vec<u8>>) {
        self.map().insert(host, (now(), png));
        self.dirty = true;
    }

    pub(crate) fn forget(&mut self) {
        self.loaded = Some(HashMap::new());
        self.dirty = false;
    }

    /// Write what changed since the last save, sealed.
    pub(crate) fn save(&mut self) -> std::io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let b64 = |p: &Vec<u8>| base64::Engine::encode(&base64::engine::general_purpose::STANDARD, p);
        let stored = Stored(self.map().iter().map(|(h, (at, png))| (h.clone(), (*at, png.as_ref().map(b64)))).collect());
        let plain = Zeroizing::new(serde_json::to_vec(&stored).expect("serializable"));
        let sealed = core::crypto::seal(&self.key, &self.ad, &plain);
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, sealed)?;
        std::fs::rename(&tmp, &self.path)?;
        self.dirty = false;
        Ok(())
    }
}

/// Whether a copy fetched (or found missing) at `at` is still good.
pub(crate) fn fresh(at: u64, png: &Option<Vec<u8>>) -> bool {
    now().saturating_sub(at) < if png.is_some() { FRESH } else { MISS }
}

/// The site couldn't be reached at all (offline, say), or the fetch was stopped: nothing is remembered, so it's
/// asked again next time.
#[derive(Debug)]
pub(crate) struct Unreachable;

/// Asked before every request: false once the fetch must stop (the setting turned off, a lock).
pub(crate) type Go<'a> = &'a dyn Fn() -> bool;

/// Ask `host` for its icon: the page's `<link rel="icon">` or apple-touch-icon, else `/favicon.ico`. `Ok(None)`: the
/// site answered, and had no icon this app can use, or it's a name only this network has.
pub(crate) fn fetch(host: &str, go: Go) -> Result<Option<Vec<u8>>, Unreachable> {
    if !fetchable(name_of(host)) {
        return Ok(None);
    }
    if !go() {
        return Err(Unreachable);
    }
    GETS.fetch_add(1, SeqCst);
    // Tests never reach the network: every fetch fails there as if offline.
    if cfg!(test) {
        return Err(Unreachable);
    }
    {
        let agent = agent();
        let home = format!("https://{host}/");
        let (page, html) = get(&agent, &home, PAGE_BYTES, go)?.unwrap_or_else(|| (home.clone(), vec![]));
        let mut tries: Vec<String> = links(&String::from_utf8_lossy(&html)).into_iter().filter_map(|h| join(&page, &h)).collect();
        tries.push(format!("https://{host}/favicon.ico"));
        tries.dedup();
        for url in tries.into_iter().take(4) {
            if let Some((_, bytes)) = get(&agent, &url, ICON_BYTES, go)?
                && let Some(png) = decode(&bytes)
            {
                return Ok(Some(png));
            }
        }
        Ok(None)
    }
}

/// `example.com` of `example.com:8443`.
fn name_of(host: &str) -> &str {
    host.rsplit_once(':').filter(|(_, p)| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())).map_or(host, |(h, _)| h)
}

/// HTTPS only, short timeouts, a browser's generic User-Agent, and no cookies or Referer (ureq keeps or sends
/// neither). Names that resolve to this network's addresses aren't connected to; a proxy from the environment is
/// used, and only its own address may be one.
fn agent() -> ureq::Agent {
    let proxy = ureq::Proxy::try_from_env();
    let proxy_host = proxy.as_ref().map(|p| p.host().to_ascii_lowercase());
    let config = ureq::Agent::config_builder()
        .https_only(true)
        .http_status_as_error(false)
        // Followed here, so each hop's host is checked.
        .max_redirects(0)
        .timeout_connect(Some(std::time::Duration::from_secs(5)))
        .timeout_global(Some(std::time::Duration::from_secs(10)))
        .user_agent("Mozilla/5.0")
        .proxy(proxy)
        .tls_config(ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(plaintext_client::pqtls::provider()).build())
        .build();
    ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::new(), PublicOnly { proxy_host })
}

#[derive(Debug)]
struct PublicOnly {
    proxy_host: Option<String>,
}

impl ureq::unversioned::resolver::Resolver for PublicOnly {
    fn resolve(&self, uri: &ureq::http::Uri, config: &ureq::config::Config, timeout: ureq::unversioned::transport::NextTimeout) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        use ureq::unversioned::resolver::DefaultResolver;
        let all = DefaultResolver::default().resolve(uri, config, timeout)?;
        // The proxy is the person's own choice, and may well be on this computer or network.
        if self.proxy_host.is_some() && uri.host().map(str::to_ascii_lowercase) == self.proxy_host {
            return Ok(all);
        }
        let mut out = self.empty();
        for a in all.iter().filter(|a| public(a.ip())) {
            out.push(*a);
        }
        if out.is_empty() { Err(ureq::Error::HostNotFound) } else { Ok(out) }
    }
}

/// Whether `name` resolves, here, only to addresses on the internet: checked before each request, since through a
/// proxy the name is resolved by the proxy, where the resolver above never sees it. `Unreachable` when it doesn't
/// resolve at all.
fn resolves_public(name: &str) -> Result<bool, Unreachable> {
    use std::net::ToSocketAddrs;
    let addrs: Vec<_> = (name, 443).to_socket_addrs().map_err(|_| Unreachable)?.collect();
    Ok(!addrs.is_empty() && addrs.iter().all(|a| public(a.ip())))
}

/// An address on the internet, not on this computer or its networks (private, link-local, Tailscale's CGNAT range,
/// benchmarking), nor an IPv6 one that carries such an IPv4 address (mapped, NAT64, 6to4).
fn public(ip: std::net::IpAddr) -> bool {
    use std::net::{IpAddr, Ipv4Addr};
    match ip {
        IpAddr::V4(v) => {
            let [a, b, ..] = v.octets();
            !(v.is_private() || v.is_loopback() || v.is_link_local() || v.is_unspecified() || v.is_broadcast() || v.is_multicast() || a == 0 || (a == 100 && (64..128).contains(&b)) || (a == 198 && (18..20).contains(&b)) || a >= 240)
        }
        IpAddr::V6(v) => {
            let s = v.segments();
            let o = v.octets();
            if let Some(v4) = v.to_ipv4_mapped() {
                public(IpAddr::V4(v4))
            } else if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                public(IpAddr::V4(Ipv4Addr::new(o[12], o[13], o[14], o[15])))
            } else if s[0] == 0x2002 {
                public(IpAddr::V4(Ipv4Addr::new(o[2], o[3], o[4], o[5])))
            } else {
                !(v.is_loopback() || v.is_unspecified() || v.is_multicast() || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80)
            }
        }
    }
}

/// A built-in logo, ready to draw: `path` (SVG path data, nonzero fill, plain: absolute M, L, Q, C and Z only) in a `w` × `h` box, in `glyph` on a rounded
/// tile of `fill`, with a 1 px `border` when the tile would vanish into the background. Colors are `0xRRGGBB`.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct BrandTile {
    pub slug: String,
    pub title: String,
    pub w: f32,
    pub h: f32,
    pub path: String,
    pub fill: u32,
    pub glyph: u32,
    pub border: Option<u32>,
    /// A logo in its own colors (Google's G), drawn in place of `path` in the same box, in order.
    pub layers: Vec<BrandLayer>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct BrandLayer {
    pub color: u32,
    pub path: String,
}

/// The tile for `slug` (an `ItemSummary::brand`), in dark mode or light. None in a build without the `brands`
/// feature, which carries no logos, and for a logo whose paths don't parse (the item shows its next tile instead).
#[uniffi::export]
pub fn brand_tile(slug: String, dark: bool) -> Option<BrandTile> {
    #[cfg(feature = "brands")]
    {
        let b = plaintext_client::brands::brand(&slug)?;
        let t = b.tile(dark);
        let (path, layers) = plain(b)?;
        let layers = b.layers.iter().zip(layers).map(|(l, path)| BrandLayer { color: u32::from_str_radix(&l.color, 16).unwrap_or(0), path }).collect();
        Some(BrandTile { slug, title: b.title.clone(), w: b.w, h: b.h, path, fill: t.fill, glyph: t.glyph, border: t.border, layers })
    }
    #[cfg(not(feature = "brands"))]
    {
        let _ = (slug, dark);
        None
    }
}

/// A logo's path and its layers' as absolute M, L, Q, C and Z with plain numbers (3 decimals at most): minified paths
/// (relative commands, arcs, `.5.5`, arc flags run together) are more than some apps' parsers take (XAML's, on
/// Windows). Made once per logo, since apps ask on every redraw; None when one doesn't parse.
#[cfg(feature = "brands")]
#[allow(clippy::type_complexity)]
fn plain(b: &plaintext_client::brands::Brand) -> Option<(String, Vec<String>)> {
    use kurbo::PathEl::*;
    use std::fmt::Write;
    static MADE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Option<(String, Vec<String>)>>>> = std::sync::OnceLock::new();
    let one = |svg: &str| -> Option<String> {
        let mut out = String::new();
        let n = |out: &mut String, p: kurbo::Point| {
            let f = |v: f64| {
                let s = format!("{v:.3}");
                let s = s.trim_end_matches('0').trim_end_matches('.');
                if s == "-0" { "0".to_string() } else { s.to_string() }
            };
            let _ = write!(out, "{},{} ", f(p.x), f(p.y));
        };
        for el in kurbo::BezPath::from_svg(svg).ok()?.elements() {
            match *el {
                MoveTo(p) => { out.push('M'); n(&mut out, p) }
                LineTo(p) => { out.push('L'); n(&mut out, p) }
                QuadTo(a, p) => { out.push('Q'); n(&mut out, a); n(&mut out, p) }
                CurveTo(a, c, p) => { out.push('C'); n(&mut out, a); n(&mut out, c); n(&mut out, p) }
                ClosePath => out.push_str("Z "),
            }
        }
        (!out.is_empty()).then(|| out.trim_end().to_string())
    };
    let mut made = MADE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    made.entry(b.slug.clone()).or_insert_with(|| Some((one(&b.path)?, b.layers.iter().map(|l| one(&l.path)).collect::<Option<_>>()?))).clone()
}

/// The built-in logo for an item with this title, these websites, this kind and these sections (a payment card's number
/// tells its network's), or "" (`ItemSummary::brand`).
#[uniffi::export]
pub fn item_brand(title: String, urls: Vec<String>, kind: String, sections: Vec<crate::SectionData>) -> String {
    brand_of(&Item { title, urls, kind, sections: sections.into_iter().map(crate::section).collect(), ..Default::default() })
}

pub(crate) fn brand_of(item: &Item) -> String {
    #[cfg(feature = "brands")]
    return plaintext_client::brands::brand_of(item).map_or(String::new(), |b| b.slug.clone());
    #[cfg(not(feature = "brands"))]
    {
        let _ = item;
        String::new()
    }
}

/// Where an item with these websites gets its icon, or "" (`ItemSummary::icon_host`).
#[uniffi::export]
pub fn site_icon_host(urls: Vec<String>) -> String {
    icon_host(&urls)
}

#[uniffi::export]
impl PlaintextApp {
    /// Turn website icons on or off (they're off until the app says). Off forgets every icon, and deletes every
    /// account's file of them, signed in or not; a fetch still running keeps nothing.
    pub fn set_site_icons(&self, on: bool) {
        self.icon_run.fetch_add(1, SeqCst);
        self.site_icons.store(on, SeqCst);
        if on {
            return;
        }
        // A copy: the icons' lock is never taken while holding the accounts' one.
        let accounts = self.accounts.read().expect("lock").clone();
        for a in accounts {
            a.icons.lock().unwrap_or_else(|e| e.into_inner()).forget();
        }
        if let Ok(dirs) = std::fs::read_dir(self.dir.join("vaults")) {
            for d in dirs.flatten() {
                let _ = std::fs::remove_file(d.path().join(FILE));
            }
        }
    }

    /// The icon this device has for `host` (an `ItemSummary::icon_host`) as a PNG, however old, without the
    /// network.
    pub fn site_icon(&self, account: String, host: String) -> Option<Vec<u8>> {
        if !self.site_icons.load(SeqCst) || host.is_empty() {
            return None;
        }
        self.acct(&account).ok()?.icons.lock().unwrap_or_else(|e| e.into_inner()).get(&host)?.1
    }

    /// Ask the site for its icon, unless the copy here is fresh (or the site had none a few days ago); blocks for up
    /// to a few seconds. Nothing while off or locked, and a fetch stops asking once either happens. Call
    /// `save_site_icons` now and then, and once a batch is done.
    pub fn fetch_site_icon(&self, account: String, host: String) -> Option<Vec<u8>> {
        let run = self.icon_run.load(SeqCst);
        if !self.site_icons.load(SeqCst) || host.is_empty() {
            return None;
        }
        let a = self.acct(&account).ok()?;
        let had = a.icons.lock().unwrap_or_else(|e| e.into_inner()).get(&host).map(|(at, png)| if fresh(at, &png) { Ok(png) } else { Err(png) });
        let old = match had {
            Some(Ok(png)) => return png,
            Some(Err(png)) => png,
            None => None,
        };
        // Locked, or turned off (or off and on) since this started.
        let live = || self.icon_run.load(SeqCst) == run && self.accounts.read().expect("lock").iter().any(|x| Arc::ptr_eq(x, &a));
        let got = fetch(&host, &live);
        if !live() {
            return None;
        }
        let mut icons = a.icons.lock().unwrap_or_else(|e| e.into_inner());
        // Again under the icons' lock, which `set_site_icons` takes to forget them after moving `icon_run`. (An
        // account locked meanwhile only gets an icon in a copy that's being dropped.)
        if self.icon_run.load(SeqCst) != run {
            return None;
        }
        match got {
            // A site that answered without one (or with an error) keeps the copy it had, asked again in a month.
            Ok(png) => {
                let png = png.or(old);
                icons.put(host, png.clone());
                png
            }
            // Offline, say: the old copy until the site can be asked.
            Err(Unreachable) => old,
        }
    }

    /// Save each account's icons fetched since the last save, sealed with its Account Key.
    pub fn save_site_icons(&self) {
        if !self.site_icons.load(SeqCst) {
            return;
        }
        let accounts = self.accounts.read().expect("lock").clone();
        save_icons(&accounts);
    }
}

/// Seal and write what each of `accounts` fetched since its last save (a lock saves them before they go).
pub(crate) fn save_icons(accounts: &[Arc<crate::Acct>]) {
    for a in accounts.iter().filter(|a| a.saves) {
        let _ = a.icons.lock().unwrap_or_else(|e| e.into_inner()).save();
    }
}

/// Fetches that went out to the network (tests count them).
pub(crate) static GETS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// GET `url` and up to three redirects, each to HTTPS on a host `fetchable` allows that resolves only to public
/// addresses. The final URL and up to `limit` bytes of a 2xx answer, or `Ok(None)` for any other answer.
fn get(agent: &ureq::Agent, url: &str, limit: u64, go: Go) -> Result<Option<(String, Vec<u8>)>, Unreachable> {
    let mut url = url.to_string();
    for _ in 0..4 {
        let Some((_, host, _)) = site::parts(&url) else { return Ok(None) };
        if !go() {
            return Err(Unreachable);
        }
        if !resolves_public(&host)? {
            return Ok(None);
        }
        let mut r = agent.get(&url).call().map_err(|_| Unreachable)?;
        let status = r.status().as_u16();
        if (300..400).contains(&status) {
            match r.headers().get("location").and_then(|l| l.to_str().ok()).and_then(|l| join(&url, l)) {
                Some(next) => url = next,
                None => return Ok(None),
            }
            continue;
        }
        if !(200..300).contains(&status) {
            return Ok(None);
        }
        let mut body = vec![];
        std::io::Read::read_to_end(&mut std::io::Read::take(r.body_mut().as_reader(), limit), &mut body).map_err(|_| Unreachable)?;
        return Ok(Some((url, body)));
    }
    Ok(None)
}

/// `href` as an HTTPS URL on an allowed host, read against `base` (an HTTPS URL), or None.
pub(crate) fn join(base: &str, href: &str) -> Option<String> {
    let href = href.trim().replace("&amp;", "&");
    let href = href.split('#').next().unwrap_or_default();
    let origin_end = base.find("://").map(|i| i + 3).and_then(|i| base[i..].find('/').map(|j| i + j)).unwrap_or(base.len());
    let absolute = href.split_once("://").is_some_and(|(scheme, _)| {
        let mut c = scheme.chars();
        c.next().is_some_and(|f| f.is_ascii_alphabetic()) && c.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    });
    let url = if absolute {
        href.to_string()
    } else if let Some(rest) = href.strip_prefix("//") {
        format!("https://{rest}")
    } else if href.starts_with('/') {
        format!("{}{href}", &base[..origin_end])
    } else if href.is_empty() || href.contains(':') {
        // data:, javascript: and the like.
        return None;
    } else {
        let path = base[origin_end..].split(['?', '#']).next().unwrap_or_default();
        let dir = path.rfind('/').map_or("/", |i| &path[..=i]);
        format!("{}{dir}{href}", &base[..origin_end])
    };
    let (scheme, host, _) = site::parts(&url)?;
    (scheme == "https" && fetchable(&host) && !url.chars().any(char::is_whitespace)).then_some(url)
}

/// The icons a page names in `<link>` tags, best first: apple-touch-icon (180 px, opaque), then the others by size.
/// SVG is skipped: the app never draws a site's SVG.
pub(crate) fn links(html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut found = vec![];
    let mut at = 0;
    while let Some(i) = lower[at..].find("<link") {
        let start = at + i + 5;
        let end = lower[start..].find('>').map_or(lower.len(), |j| start + j);
        let attrs = attributes(&html[start..end]);
        at = end;
        let get = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()).unwrap_or_default();
        let rel: Vec<String> = get("rel").to_ascii_lowercase().split_whitespace().map(String::from).collect();
        let touch = rel.iter().any(|r| r.starts_with("apple-touch-icon"));
        let href = get("href");
        let svg = get("type").contains("svg") || href.split(['?', '#']).next().unwrap_or_default().to_ascii_lowercase().ends_with(".svg");
        if (!touch && !rel.iter().any(|r| r == "icon")) || svg || href.is_empty() {
            continue;
        }
        let size = get("sizes").split(|c: char| !c.is_ascii_digit()).find_map(|n| n.parse::<u32>().ok()).unwrap_or(16).min(512);
        found.push((if touch { 1000 } else { size }, href.to_string()));
    }
    found.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
    found.into_iter().map(|(_, h)| h).collect()
}

/// `name=value` pairs of a tag, names lowercased; values quoted with either quote, or not at all.
fn attributes(tag: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut s = tag;
    loop {
        s = s.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        let Some(eq) = s.find(|c: char| c == '=' || c.is_whitespace()) else { break };
        let name = s[..eq].to_ascii_lowercase();
        s = s[eq..].trim_start();
        let Some(rest) = s.strip_prefix('=') else { continue };
        let rest = rest.trim_start();
        let (value, after) = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => rest[1..].split_once(q).unwrap_or((&rest[1..], "")),
            _ => rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len())),
        };
        out.push((name, value.to_string()));
        s = after;
    }
    out
}

/// A site's image as a PNG at most `PX` on a side, or None. PNG, ICO, JPEG and WebP only, told apart by their bytes,
/// never by what the site says they are; at most 1024 × 1024 and 16 MB decoded; blank and tiny ones are no icon.
pub fn decode(bytes: &[u8]) -> Option<Vec<u8>> {
    // A decoder that panics on what a site sent is a site without an icon, not a crash at every unlock.
    std::panic::catch_unwind(|| decode_inner(bytes)).ok().flatten()
}

fn decode_inner(bytes: &[u8]) -> Option<Vec<u8>> {
    use image::{ImageFormat, ImageReader, Limits};
    if bytes.len() as u64 > ICON_BYTES {
        return None;
    }
    let mut r = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    if !matches!(r.format(), Some(ImageFormat::Png | ImageFormat::Ico | ImageFormat::Jpeg | ImageFormat::WebP)) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(16 << 20);
    r.limits(limits);
    let img = r.decode().ok()?;
    if img.width() < 16 || img.height() < 16 {
        return None;
    }
    let img = img.resize(PX, PX, image::imageops::FilterType::Lanczos3).to_rgba8();
    if img.pixels().all(|p| p[3] == 0) {
        return None;
    }
    let mut out = vec![];
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        for h in ["github.com", "accounts.google.com", "xn--bcher-kva.de"] {
            assert!(fetchable(h), "{h}");
        }
        for h in ["0x7f.1", "1.0x7f", "localhost", "nas", "192.168.1.1", "10.0.0.1", "[::1]", "printer.local", "router.lan", "db.internal", "pi.home.arpa", "agentboard.icefish-betta.ts.net", "abc.onion", "x.test", "foo.localhost", "1.2.3.4", "x.123"] {
            assert!(!fetchable(h), "{h}");
        }
        let u = |v: &[&str]| icon_host(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(u(&["https://accounts.google.com/signin?x=1"]), "accounts.google.com");
        assert_eq!(u(&["github.com"]), "github.com");
        assert_eq!(u(&["http://example.com"]), "example.com");
        assert_eq!(u(&["https://vault.example.com:8443/"]), "vault.example.com:8443");
        assert_eq!(u(&["androidapp://com.x", "ssh://git.example.com", "http://192.168.1.10:8080"]), "");
        assert_eq!(u(&[]), "");
        for ip in ["10.1.2.3", "127.0.0.1", "192.168.0.1", "172.16.0.1", "169.254.1.1", "100.100.1.1", "0.0.0.0", "::1", "fd00::1", "fe80::1", "::ffff:10.0.0.1", "64:ff9b::a00:1", "2002:c0a8:101::1", "198.18.0.1"] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "140.82.112.3", "2606:4700::1111", "100.63.0.1"] {
            assert!(public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn page_links() {
        let html = r##"<html><head>
            <LINK REL="shortcut icon" href="/favicon.ico">
            <link rel=icon type="image/png" sizes="32x32" href='/i/32.png?v=2'>
            <link rel="icon" sizes="192x192" href="https://cdn.example.net/192.png">
            <link rel="mask-icon" href="/mask.svg" color="#000">
            <link rel="icon" type="image/svg+xml" href="/icon.svg">
            <link rel="apple-touch-icon" href="apple.png">
            <link rel="stylesheet" href="/s.css">
            <link rel="icon" href="data:image/png;base64,AAAA">
        </head>"##;
        let l = links(html);
        assert_eq!(l, vec!["apple.png", "https://cdn.example.net/192.png", "/i/32.png?v=2", "/favicon.ico", "data:image/png;base64,AAAA"]);
        let base = "https://www.example.com/en/home?x=1";
        let joined: Vec<_> = l.iter().filter_map(|h| join(base, h)).collect();
        assert_eq!(joined, vec!["https://www.example.com/en/apple.png", "https://cdn.example.net/192.png", "https://www.example.com/i/32.png?v=2", "https://www.example.com/favicon.ico"]);
        // Redirects and links stay on HTTPS and off this network.
        assert_eq!(join(base, "http://example.com/x.png"), None);
        assert_eq!(join(base, "https://192.168.1.1/x.png"), None);
        assert_eq!(join(base, "https://router.lan/x.png"), None);
        assert_eq!(join(base, "//static.example.org/f.ico"), Some("https://static.example.org/f.ico".into()));
        assert_eq!(join("https://example.com", "f.ico"), Some("https://example.com/f.ico".into()));
        // A query holding a URL is still a path on this site.
        assert_eq!(join("https://example.com/a", "/login?next=https://other.example/"), Some("https://example.com/login?next=https://other.example/".into()));
    }

    fn png(w: u32, h: u32, alpha: u8) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, alpha]));
        let mut out = vec![];
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn image_limits() {
        let small = decode(&png(32, 32, 255)).unwrap();
        let img = image::load_from_memory(&small).unwrap();
        assert_eq!((img.width(), img.height()), (PX, PX));
        let wide = image::load_from_memory(&decode(&png(256, 128, 255)).unwrap()).unwrap();
        assert_eq!((wide.width(), wide.height()), (PX, PX / 2));
        // Too big, too small, blank, too many bytes, or not a format taken.
        assert!(decode(&png(1100, 20, 255)).is_none());
        assert!(decode(&png(8, 8, 255)).is_none());
        assert!(decode(&png(32, 32, 0)).is_none());
        assert!(decode(&vec![0; ICON_BYTES as usize + 1]).is_none());
        assert!(decode(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>").is_none());
        let mut gif = vec![];
        image::RgbaImage::from_pixel(32, 32, image::Rgba([1, 2, 3, 255])).write_to(&mut Cursor::new(&mut gif), image::ImageFormat::Bmp).unwrap();
        assert!(decode(&gif).is_none(), "a BMP isn't taken");
        // A PNG whose header claims a huge size is refused before anything that big is allocated.
        let mut huge = png(32, 32, 255);
        huge[16..20].copy_from_slice(&60000u32.to_be_bytes());
        huge[20..24].copy_from_slice(&60000u32.to_be_bytes());
        assert!(decode(&huge).is_none());
        // ICO, JPEG and WebP decode too, whatever a server would have called them.
        for f in [image::ImageFormat::Ico, image::ImageFormat::Jpeg, image::ImageFormat::WebP] {
            let mut b = vec![];
            // An ICO's PNG is RGBA (the format says so); JPEG has no alpha.
            let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(48, 48, image::Rgba([9, 99, 199, 255])));
            let img = if f == image::ImageFormat::Jpeg { image::DynamicImage::ImageRgb8(img.to_rgb8()) } else { img };
            img.write_to(&mut Cursor::new(&mut b), f).unwrap();
            assert!(decode(&b).is_some(), "{f:?}");
        }
    }
}

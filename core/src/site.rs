//! Which saved logins belong to a web page. Autofill everywhere (the browser
//! extension, and later the phone and desktop apps) asks this one function, so a
//! login offered on one platform is offered on all of them.
//!
//! By default a login matches every page on the same site: the registrable
//! domain, or eTLD+1 (`accounts.google.com` and `mail.google.com` share
//! `google.com`; `a.github.io` and `b.github.io` don't, since `github.io` is a
//! public suffix). An item can ask for its own subdomain instead (`Item::exact_host`,
//! on for new logins unless Settings says otherwise): its host and every host under it,
//! never one above or beside it. A `www.` never counts as a subdomain of its own within
//! the same site (`www.github.io` is not `github.io`). The path never matters.

use std::collections::HashMap;
use std::sync::OnceLock;

static LIST: &str = include_str!("public_suffix_list.txt");

/// Each rule, and whether it's in the list's private section: a company's own suffix (`ts.net`, `github.io`).
fn rules() -> &'static HashMap<&'static str, bool> {
    static RULES: OnceLock<HashMap<&'static str, bool>> = OnceLock::new();
    RULES.get_or_init(|| {
        let (icann, private) = LIST.split_once("// ===BEGIN PRIVATE DOMAINS===").unwrap_or((LIST, ""));
        let rules = |s: &'static str, p: bool| s.lines().filter(|l| !l.is_empty() && !l.starts_with("//")).map(move |l| (l, p));
        rules(icann, false).chain(rules(private, true)).collect()
    })
}

/// The site a host belongs to: its registrable domain, or the host itself for
/// IP addresses, single labels (`localhost`) and public suffixes.
pub fn site(host: &str) -> String {
    split(host).0
}

/// The site, and whether its hosts are each someone's own: a site under a private suffix (a tailnet's
/// `books.x.ts.net` and `tv.x.ts.net` are two machines) or a TLD the list doesn't know (`.local`, `.lan`).
pub(crate) fn split(host: &str) -> (String, bool) {
    let Some(host) = ascii_host(host) else { return (host.trim_end_matches('.').to_ascii_lowercase(), false) };
    if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') {
        return (host, false);
    }
    let labels: Vec<&str> = host.split('.').collect();
    let rules = rules();
    // The longest matching rule wins; an exception (`!`) makes its parent the suffix.
    for i in 0..labels.len() {
        let rest = labels[i..].join(".");
        let wild = (i + 1 < labels.len()).then(|| format!("*.{}", labels[i + 1..].join(".")));
        let (suffix_len, own) = if let Some(&p) = rules.get(format!("!{rest}").as_str()) {
            (labels.len() - i - 1, p)
        } else if let Some(&p) = rules.get(rest.as_str()).or_else(|| wild.as_deref().and_then(|w| rules.get(w))) {
            (labels.len() - i, p)
        } else {
            continue;
        };
        return (if suffix_len < labels.len() { labels[labels.len() - suffix_len - 1..].join(".") } else { host }, own);
    }
    // Not in the list: the default rule `*` makes the last label the suffix.
    let n = labels.len();
    (if n >= 2 { labels[n - 2..].join(".") } else { host }, n >= 2)
}

/// A host the way the browser reports it: lowercase ASCII, Unicode labels in
/// punycode (UTS #46, as the URL standard does it), so `Bücher.de` is
/// `xn--bcher-kva.de`. `None` for what no browser would load. An ASCII host
/// that idna refuses is only lowercased: a newer browser may load labels from a
/// Unicode version these tables don't know yet.
fn ascii_host(host: &str) -> Option<String> {
    // DNS names stop at 253 bytes. A longer one (any vault writer can save it) isn't a site, and `site` would take
    // time growing with the square of its length on every page the extension sees.
    if host.len() > 1024 {
        return None;
    }
    let host = if host.starts_with('[') || host.parse::<std::net::IpAddr>().is_ok() {
        host.to_ascii_lowercase()
    } else {
        match idna::domain_to_ascii_cow(host.as_bytes(), idna::AsciiDenyList::URL) {
            Ok(h) => h.into_owned(),
            Err(_) if host.is_ascii() && !host.contains('%') => host.to_ascii_lowercase(),
            Err(_) => return None,
        }
    };
    let host = host.trim_end_matches('.');
    (host.len() <= 253 && !host.split('.').any(str::is_empty) && !host.contains(char::is_whitespace)).then(|| host.into())
}

/// `(scheme, host, port)` of a URL as people save them: `https://a.com/x`,
/// `a.com:8443`, `http://user@[::1]:80`. A missing scheme means https.
pub fn parts(url: &str) -> Option<(String, String, Option<u16>)> {
    let url = url.trim();
    // A scheme only at the very start: `a.com/?next=https://b.com` is a.com.
    let scheme = url.split_once("://").map(|(s, _)| s).filter(|s| {
        let mut c = s.chars();
        c.next().is_some_and(|f| f.is_ascii_alphabetic()) && c.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    });
    let (scheme, rest) = match scheme {
        Some(s) => (s.to_ascii_lowercase(), &url[s.len() + 3..]),
        None => ("https".into(), url),
    };
    // Browsers end the host at a backslash too.
    let authority = rest.split(['/', '?', '#', '\\']).next()?;
    let authority = authority.rsplit_once('@').map_or(authority, |(_, a)| a);
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) && (!h.contains(':') || h.ends_with(']')) => (h, Some(p.parse().ok()?)),
        _ => (authority, None),
    };
    let host = ascii_host(host)?;
    let port = port.or(match scheme.as_str() {
        "https" => Some(443),
        "http" => Some(80),
        _ => None,
    });
    Some((scheme, host, port))
}

/// The package of `androidapp://<package>`, as written: package names are
/// case-sensitive, so not through the lowercased host.
fn app(url: &str) -> Option<&str> {
    let (scheme, rest) = url.trim().split_once("://")?;
    scheme.eq_ignore_ascii_case("androidapp").then(|| rest.split(['/', '?', '#']).next().unwrap_or_default())
}

/// Whether a login saved for `saved` may be offered on `page`. Only http(s)
/// pages qualify, and a login saved for https is never offered to a plain http
/// page, where anyone on the network could read what gets filled. An Android
/// app (`androidapp://com.example.app`, which the system names) matches only a
/// login saved for that same app.
pub fn matches(saved: &str, page: &str, exact_host: bool) -> bool {
    if let Some(p_app) = app(page) {
        return app(saved).is_some_and(|s| !s.is_empty() && s == p_app);
    }
    let (Some((s_scheme, s_host, s_port)), Some((p_scheme, p_host, p_port))) = (parts(saved), parts(page)) else { return false };
    let web = |s: &str| matches!(s, "http" | "https");
    if !web(&p_scheme) || !web(&s_scheme) || (p_scheme == "http" && s_scheme != "http") {
        return false;
    }
    let (site_s, own) = split(&s_host);
    // Both ways, never past the site: `github.io` is above `a.github.io`, but that's someone else's.
    if site_s != site(&p_host) {
        return false;
    }
    let (s, p) = (bare(&s_host), bare(&p_host));
    let under = |a: &str, b: &str| a.strip_suffix(b).is_some_and(|r| r.is_empty() || r.ends_with('.'));
    if exact_host {
        return under(p, s) && s_port == p_port;
    }
    // On a site whose hosts are each someone's own, a login goes to its host and the hosts above and below it, never
    // to a sibling: one tailnet service's login isn't another's.
    !own || under(p, s) || under(s, p)
}

/// A host without its leading `www.`, unless that changes the site:
/// `www.github.io` is someone's own site, not `github.io`.
fn bare(h: &str) -> &str {
    h.strip_prefix("www.").filter(|b| site(b) == site(h)).unwrap_or(h)
}

/// The host of a page URL, for naming a new login after it (`www.` dropped
/// within the same site).
pub fn host(url: &str) -> Option<String> {
    let (_, h, _) = parts(url)?;
    Some(bare(&h).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registrable_domains() {
        assert_eq!(site("accounts.google.com"), "google.com");
        assert_eq!(site("WWW.Example.CO.UK."), "example.co.uk");
        assert_eq!(site("a.github.io"), "a.github.io");
        assert_eq!(site("github.io"), "github.io");
        assert_eq!(site("x.y.nom.br"), "x.y.nom.br"); // *.nom.br
        assert_eq!(site("a.www.ck"), "www.ck"); // !www.ck
        assert_eq!(site("localhost"), "localhost");
        assert_eq!(site("192.168.1.10"), "192.168.1.10");
        assert_eq!(site("foo.bar.unknowntld"), "bar.unknowntld");
        assert_eq!(site("xn--80ak6aa92e.xn--p1ai"), "xn--80ak6aa92e.xn--p1ai"); // .рф
    }

    #[test]
    fn login_matching() {
        assert!(matches("https://accounts.google.com/signin", "https://mail.google.com/", false));
        assert!(matches("google.com", "https://www.google.com/x?y#z", false));
        assert!(!matches("https://a.github.io", "https://b.github.io", false));
        // A tailnet's machines (ts.net is a private suffix), or hosts under a TLD the list doesn't know, are each their own.
        assert!(!matches("https://books.tail1.ts.net", "https://tv.tail1.ts.net/", false));
        assert!(matches("https://books.tail1.ts.net", "https://books.tail1.ts.net/login", false));
        assert!(matches("https://tail1.ts.net", "https://books.tail1.ts.net/", false));
        assert!(matches("https://a.books.tail1.ts.net", "https://books.tail1.ts.net/", false));
        assert!(!matches("https://nas.home.lan", "https://router.home.lan", false));
        assert!(!matches("https://xbooks.tail1.ts.net", "https://books.tail1.ts.net", false));
        assert!(!matches("https://google.com.evil.com", "https://google.com", false));
        assert!(!matches("https://google.com", "https://google.com.evil.com", false));
        // Its subdomain only: that host and every one under it, whatever the path; none above or beside it, and no other port.
        for (saved, page, on) in [
            ("https://app.example.com/signin", "https://app.example.com:443/a?b#c", true),
            ("https://app.example.com", "https://www.app.example.com/", true),
            ("https://app.example.com", "https://eu.west.app.example.com/", true),
            ("https://app.example.com", "https://example.com/", false),
            ("https://app.example.com", "https://www.example.com/", false),
            ("https://app.example.com", "https://login.example.com/", false),
            ("https://app.example.com", "https://myapp.example.com/", false),
            ("https://app.example.com", "https://app.example.com.evil.com/", false),
            ("https://app.example.com", "https://app.example.com:8443/", false),
            ("https://app.example.com", "http://app.example.com/", false),
            ("https://example.com", "https://www.example.com/", true),
            ("https://example.com", "https://login.example.com/", true),
            ("https://www.example.com", "https://login.example.com/", true),
            ("https://example.com", "https://notexample.com/", false),
            ("https://example.com", "https://example.com:8443/", false),
            // Never past the site: what's under a public suffix is someone else's.
            ("https://github.io", "https://a.github.io/", false),
            ("https://co.uk", "https://example.co.uk/", false),
            ("https://a.github.io", "https://x.a.github.io/", true),
            // Nor is an IP address or a single name the end of another.
            ("http://1.10", "http://192.168.1.10/", false),
            ("http://localhost:3000", "http://app.localhost:3000/", false),
        ] {
            assert_eq!(matches(saved, page, true), on, "{saved} on {page}");
        }
        // An https login never goes to a plain http page; an http one goes to both.
        assert!(!matches("https://example.com", "http://example.com", false));
        assert!(matches("http://192.168.1.1", "http://192.168.1.1/login", false));
        assert!(matches("http://router.lan:8080", "https://router.lan:8080", true));
        // Only web pages.
        assert!(!matches("example.com", "file:///etc/example.com", false));
        assert!(!matches("example.com", "javascript://example.com/", false));
        assert!(!matches("", "https://example.com", false));
        // User info never decides the host.
        assert!(!matches("https://example.com", "https://example.com@evil.com/", false));
        assert!(matches("http://[::1]:3000", "http://[::1]:3000/", true));
        // A URL inside a saved URL is not its host; nor is what follows a backslash.
        assert!(!matches("bank.com/login?next=https://evil.com", "https://evil.com", false));
        assert!(matches("bank.com/login?next=https://evil.com", "https://bank.com", false));
        assert!(!matches("https://evil.com\\@bank.com", "https://bank.com", false));
        // App links and other schemes never fill web pages.
        assert!(!matches("androidapp://com.google.android.gm", "https://android.gm", false));
        assert!(!matches("ftp://example.com", "https://example.com", false));
        // An app gets only its own logins, never a site's or another app's.
        assert!(matches("androidapp://com.google.android.gm", "androidapp://com.google.android.gm", false));
        assert!(!matches("androidapp://com.google.android.gm", "androidapp://com.google.android", false));
        assert!(!matches("https://gm.com", "androidapp://gm.com", false));
        assert!(!matches("gm.com", "androidapp://gm.com", false));
        assert!(!matches("androidapp://com.Example.app", "androidapp://com.example.app", false));
        assert!(matches("androidapp://com.Example.app/", "androidapp://com.Example.app", false));
        assert!(!matches("androidapp://", "androidapp://", false));
        assert_eq!(host("https://www.example.com/login").as_deref(), Some("example.com"));
        assert_eq!(host("https://www.github.io/").as_deref(), Some("www.github.io"));
    }
}

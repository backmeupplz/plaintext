//! The web app's side of the server (DESIGN "The web app"): CORS for the
//! origins it's served from, and, only when the operator asks for it
//! (`PLAINTEXT_WEB=1`), the same static bundle getplaintext.org serves, at `/app/`
//! (`PLAINTEXT_WEB=moved` sends `/app/` to getplaintext.org's copy instead).

use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;

/// The web app's own origin, which every server lets in.
pub const ORIGIN: &str = "https://getplaintext.org";

/// Whether `o` is an origin a browser sends exactly: a lowercase `http(s)://host[:port]`,
/// nothing after it. Anything else would never match, and `null` (sandboxed and
/// `file:` pages) must never be let in.
pub fn origin_ok(o: &str) -> bool {
    let Some(rest) = o.strip_prefix("https://").or_else(|| o.strip_prefix("http://")) else { return false };
    let host = match rest.rsplit_once(':') {
        Some((h, port)) if !rest.ends_with(']') => if port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok() { h } else { "" },
        _ => rest,
    };
    let ipv6 = host.starts_with('[') && host.ends_with(']');
    !host.is_empty() && o == o.to_ascii_lowercase() && host.chars().all(|c| c.is_ascii_alphanumeric() || "-.".contains(c) || (ipv6 && "[]:".contains(c)))
}

/// `docs/app/`, built by `wasm/build.sh web` and committed, so the server's copy
/// is byte for byte the one getplaintext.org serves. `wasm/web.sh` writes the list
/// (`web_bundle.rs`), and a test checks it's whole.
macro_rules! bundle {
    ($($path:literal),* $(,)?) => { &[$(($path, include_bytes!(concat!("../../docs/app/", $path)))),*] };
}
const FILES: &[(&str, &[u8])] = include!("web_bundle.rs");

/// Where `/app/` sends people on a server that served the web app once and stopped.
const MOVED: &str = "https://getplaintext.org/app/";

/// Tells a browser to drop everything pages at this address saved in it (not cookies; the server sets none).
pub const CLEAR: (&str, &str) = ("clear-site-data", "\"storage\"");

pub fn routes(on: bool, moved: bool) -> Router {
    if moved {
        // Temporary, so a browser asks again if the operator turns the app back on. The browser also drops what
        // the copy served here saved under this address (the Secret Key sealed under the password, the vaults'
        // sealed copies), so no page served from here later can read it.
        let go = || async { ([CLEAR], Redirect::temporary(MOVED)) };
        return Router::new().route("/app", get(go)).route("/app/", get(go)).route("/app/{*path}", get(go));
    }
    if !on {
        return Router::new();
    }
    Router::new()
        .route("/app", get(|| async { Redirect::permanent("/app/") }))
        .route("/app/", get(|| async { file("index.html") }))
        .route("/app/{*path}", get(|Path(p): Path<String>| async move { file(&p) }))
}

fn file(path: &str) -> Response {
    let Some((_, body)) = FILES.iter().find(|(p, _)| *p == path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let kind = match path.rsplit_once('.').map(|(_, ext)| ext) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("wasm") => "application/wasm",
        _ => "text/plain; charset=utf-8",
    };
    // A file under a name carrying its hash (wasm/web.sh) never changes, so browsers keep it; the page
    // (and the rest) is asked again each time, so a new build reaches them at the next load.
    let hashed = path.rsplit('.').nth(1).is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    // The page's own <meta> policy covers the rest; a header is the only way to refuse framing.
    let headers = [
        (header::CONTENT_TYPE, kind),
        (header::CACHE_CONTROL, if hashed { "public, max-age=31536000, immutable" } else { "no-cache" }),
        (header::CONTENT_SECURITY_POLICY, "frame-ancestors 'none'"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
    ];
    (headers, *body).into_response()
}

/// Lets the web app at one of `origins` call the API. Sessions are bearer
/// tokens the app holds, never cookies, so no credentials are allowed.
pub async fn cors(State(origins): State<Arc<Vec<String>>>, req: Request, next: Next) -> Response {
    let Some(sent) = req.headers().get(header::ORIGIN).cloned() else { return next.run(req).await };
    // Every answer to a request with an Origin varies by it, refused ones too: a cache in
    // front of the server mustn't hand one without the CORS header to an allowed origin.
    let Some(origin) = origins.iter().any(|w| w.as_bytes() == sent.as_bytes()).then_some(sent) else {
        let mut r = next.run(req).await;
        r.headers_mut().append(header::VARY, HeaderValue::from_static("origin"));
        return r;
    };
    let mut r = if req.method() == Method::OPTIONS && req.headers().contains_key(header::ACCESS_CONTROL_REQUEST_METHOD) {
        let mut r = StatusCode::NO_CONTENT.into_response();
        let h = r.headers_mut();
        h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, PUT, DELETE"));
        h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("authorization, content-type"));
        h.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
        // Chrome asks before a public page reaches a server on a private network (a home or tailnet server).
        if req.headers().get("access-control-request-private-network").is_some_and(|v| v == "true") {
            h.insert("access-control-allow-private-network", HeaderValue::from_static("true"));
        }
        r
    } else {
        next.run(req).await
    };
    r.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    r.headers_mut().append(header::VARY, HeaderValue::from_static("origin"));
    r
}

#[cfg(test)]
mod tests {
    use super::ORIGIN;

    /// A server on a free port, and a client that hands back any status.
    fn start(web: bool) -> (String, ureq::Agent, tokio::runtime::Runtime) {
        start_with(web, false)
    }

    fn start_with(web: bool, web_moved: bool) -> (String, ureq::Agent, tokio::runtime::Runtime) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let l = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let path = std::env::temp_dir().join(format!("plaintext-web-{}.db", hex::encode(getrandom_bytes())));
        let db = crate::open_db(path.to_str().unwrap()).unwrap();
        let cfg = crate::Config { web_origins: vec![ORIGIN.into(), "https://vault.example".into()], web, web_moved, ..Default::default() };
        rt.spawn(crate::serve(l, db, cfg));
        (url, ureq::Agent::config_builder().http_status_as_error(false).max_idle_connections(0).timeout_global(Some(std::time::Duration::from_secs(30))).build().into(), rt)
    }

    fn getrandom_bytes() -> [u8; 8] {
        let mut b = [0; 8];
        getrandom::fill(&mut b).unwrap();
        b
    }

    fn send(agent: &ureq::Agent, method: &str, url: &str, headers: &[(&str, &str)]) -> ureq::http::Response<ureq::Body> {
        let mut req = ureq::http::Request::builder().method(method).uri(url);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        agent.run(req.body(()).unwrap()).unwrap()
    }

    #[test]
    fn cors_lets_only_the_web_apps_origins_in() {
        let (url, agent, _rt) = start(false);
        let header = |r: &ureq::http::Response<ureq::Body>, k: &str| r.headers().get(k).map(|v| v.to_str().unwrap().to_string());
        let pre = [("origin", ORIGIN), ("access-control-request-method", "PUT"), ("access-control-request-headers", "authorization, content-type")];
        let r = send(&agent, "OPTIONS", &format!("{url}/v1/vaults/00"), &pre);
        assert_eq!(r.status(), 204);
        assert_eq!(header(&r, "access-control-allow-origin").as_deref(), Some(ORIGIN));
        assert!(header(&r, "access-control-allow-headers").unwrap().contains("authorization"));
        assert!(header(&r, "access-control-allow-methods").unwrap().contains("PUT"));
        assert!(header(&r, "access-control-allow-credentials").is_none());
        assert!(header(&r, "access-control-allow-private-network").is_none());
        let r = send(&agent, "OPTIONS", &format!("{url}/v1/info"), &[("origin", "https://vault.example"), ("access-control-request-method", "GET"), ("access-control-request-private-network", "true")]);
        assert_eq!((header(&r, "access-control-allow-origin").as_deref(), header(&r, "access-control-allow-private-network").as_deref()), (Some("https://vault.example"), Some("true")));

        // The real request, and refusals, carry it too.
        let r = send(&agent, "GET", &format!("{url}/v1/info"), &[("origin", ORIGIN)]);
        assert_eq!((r.status().as_u16(), header(&r, "access-control-allow-origin").as_deref()), (200, Some(ORIGIN)));
        let r = send(&agent, "GET", &format!("{url}/v1/account"), &[("origin", ORIGIN)]);
        assert_eq!((r.status().as_u16(), header(&r, "access-control-allow-origin").as_deref()), (401, Some(ORIGIN)));

        // Any other page gets nothing.
        let r = send(&agent, "OPTIONS", &format!("{url}/v1/account"), &[("origin", "https://evil.example"), ("access-control-request-method", "GET")]);
        assert_ne!(r.status(), 204);
        assert!(header(&r, "access-control-allow-origin").is_none());
        let r = send(&agent, "GET", &format!("{url}/v1/info"), &[("origin", "https://getplaintext.org.evil.example")]);
        assert!(header(&r, "access-control-allow-origin").is_none());
        // Still marked as varying by origin, so a cache never serves it to the app.
        assert_eq!(header(&r, "vary").as_deref(), Some("origin"));

        // The bundle only when the operator asks for it.
        assert_eq!(send(&agent, "GET", &format!("{url}/app/"), &[]).status(), 404);
        // The server's own address shows how to connect instead.
        let r = send(&agent, "GET", &format!("{url}/"), &[]);
        assert_eq!((r.status().as_u16(), r.headers()["content-type"].to_str().unwrap()), (200, "text/html; charset=utf-8"));
        assert!(r.into_body().read_to_string().unwrap().contains("My own server"));
    }

    /// The page at `/` lists the addresses sign-ins are accepted for, escaped, and says who may join.
    #[test]
    fn the_home_page_names_the_addresses() {
        let cfg = crate::Config { urls: vec!["http://nas.local:8327".into(), "https://a<b>&\"".into(), "http://JOIN.lan".into()], ..Default::default() };
        let page = crate::home_page(&cfg);
        assert!(page.contains("<li><code>http://nas.local:8327</code></li>") && page.contains("https://a&lt;b&gt;&amp;&quot;") && page.contains("<li><code>http://JOIN.lan</code></li>"), "{page}");
        assert!(page.contains("invite from an admin") && !page.contains("ADDRESS") && !page.contains("<p>JOIN</p>"));
        let open = crate::home_page(&crate::Config { open_signup: true, ..Default::default() });
        assert!(open.contains("Anyone can create an account") && !open.contains("invite") && open.contains("PLAINTEXT_URL"), "{open}");
    }

    #[test]
    fn the_bundle_is_served_when_asked() {
        let (url, agent, _rt) = start(true);
        // The server's own address opens the app.
        assert!(send(&agent, "GET", &format!("{url}/"), &[]).into_body().read_to_string().unwrap().contains("data-src="));
        let r = send(&agent, "GET", &format!("{url}/app/"), &[]);
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["content-type"], "text/html; charset=utf-8");
        assert_eq!(r.headers()["x-frame-options"], "DENY");
        assert_eq!(r.headers()["content-security-policy"], "frame-ancestors 'none'");
        assert_eq!(r.headers()["cache-control"], "no-cache");
        // Under the hashed name index.html gives it, whatever the query.
        let name = super::FILES.iter().map(|(p, _)| *p).find(|p| p.ends_with(".wasm")).unwrap();
        let html = send(&agent, "GET", &format!("{url}/app/"), &[]).into_body().read_to_string().unwrap();
        assert!(html.contains(&format!("data-src=\"{name}\"")), "{name}");
        let wasm = send(&agent, "GET", &format!("{url}/app/{name}?x"), &[]);
        assert_eq!(wasm.headers()["content-type"], "application/wasm");
        assert_eq!(wasm.headers()["cache-control"], "public, max-age=31536000, immutable");
        let bytes = wasm.into_body().read_to_vec().unwrap();
        assert_eq!(bytes, std::fs::read(format!("{}/../docs/app/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap());
        assert_eq!(send(&agent, "GET", &format!("{url}/app/app.js"), &[]).status(), 404);
        assert_eq!(send(&agent, "GET", &format!("{url}/app/../Cargo.toml"), &[]).status(), 404);
        assert_eq!(send(&agent, "GET", &format!("{url}/app/nope.js"), &[]).status(), 404);
        let r = send(&agent, "GET", &format!("{url}/app"), &[]);
        assert!(r.status().is_redirection() || r.status() == 200);
    }
    #[test]
    fn a_moved_app_sends_people_to_getplaintext_org() {
        let (url, _, _rt) = start_with(false, true);
        let agent: ureq::Agent = ureq::Agent::config_builder().max_redirects(0).max_redirects_will_error(false).http_status_as_error(false).build().into();
        for path in ["/app", "/app/", "/app/index.html", "/app/a/b.js"] {
            let r = send(&agent, "GET", &format!("{url}{path}"), &[]);
            assert_eq!((r.status().as_u16(), r.headers()["location"].to_str().unwrap()), (307, super::MOVED), "{path}");
            assert_eq!(r.headers()["clear-site-data"], "\"storage\"", "{path}");
        }
        // The server's own address shows its page (people bookmarked it too: it used to open the app), and the API
        // still answers, without the header.
        let home = send(&agent, "GET", &format!("{url}/"), &[]);
        assert_eq!((home.status().as_u16(), home.headers()["clear-site-data"].to_str().unwrap()), (200, "\"storage\""));
        let info = send(&agent, "GET", &format!("{url}/v1/info"), &[]);
        assert_eq!((info.status().as_u16(), info.headers().get("clear-site-data")), (200, None));
        // A server that never served it has nothing there.
        let (url, agent, _rt) = start(false);
        assert_eq!(send(&agent, "GET", &format!("{url}/app/"), &[]).status(), 404);
        assert!(send(&agent, "GET", &format!("{url}/"), &[]).headers().get("clear-site-data").is_none());
        // And one that serves it never tells a browser to drop what it saved.
        let (url, agent, _rt) = start(true);
        assert!(send(&agent, "GET", &format!("{url}/app/"), &[]).headers().get("clear-site-data").is_none());
    }

    #[test]
    fn origins() {
        for ok in [ORIGIN, "http://127.0.0.1:18082", "https://vault.example", "https://[::1]:8080", "http://[::1]", "https://my-box.tail1234.ts.net"] {
            assert!(super::origin_ok(ok), "{ok}");
        }
        for bad in ["null", "vault.example", "https://Vault.example", "https://vault.example/app", "https://vault.example:", "https://", "file://", "https://a@vault.example", "ftp://vault.example", "https://vault.example:99999", "https://a:b:80", "https://x:+80", "https://[::1"] {
            assert!(!super::origin_ok(bad), "{bad}");
        }
    }

    #[test]
    fn the_bundle_lists_every_file() {
        fn walk(dir: &std::path::Path, base: &std::path::Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(&p, base, out);
                } else {
                    out.push(p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/app");
        let mut found = Vec::new();
        walk(&base, &base, &mut found);
        found.sort();
        let mut listed: Vec<String> = super::FILES.iter().map(|(p, _)| p.to_string()).collect();
        listed.sort();
        assert_eq!(found, listed, "rerun wasm/web.sh: server/src/web_bundle.rs must list every file in docs/app");
    }
}

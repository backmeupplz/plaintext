//! An agent signs in with a passkey in its own browser (DESIGN "Passkeys for agents"): MCP's `sign_in_with_passkey`
//! against a real server. The part with a real Chromium runs when PLAINTEXT_TEST_CHROME is a Chromium's binary.

#[path = "../../server/src/testdir.rs"]
mod testdir;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use plaintext_client::plaintext_core::api::{Changes, Contents, Hex, Policy};
use plaintext_client::plaintext_core::item::Item;
use plaintext_client::plaintext_core::passkey;
use plaintext_client::{Http, Session};
use serde_json::{Value, json};

fn server() -> String {
    let path = testdir::dir().join(format!("plaintext-browser-{}.db", hex::encode(plaintext_client::plaintext_core::crypto::random::<8>())));
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new().unwrap().block_on(async move {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(l.local_addr().unwrap()).unwrap();
            plaintext_server::serve(l, db, Default::default()).await.unwrap();
        });
    });
    format!("http://{}", rx.recv().unwrap())
}

struct Mcp(Child, ChildStdin, BufReader<ChildStdout>);

impl Mcp {
    fn start(url: &str, key: &str, browser: &str) -> Mcp {
        let mut c = Command::new(env!("CARGO_BIN_EXE_plaintext"));
        c.arg("mcp").env("PLAINTEXT_SERVER", url).env("PLAINTEXT_AGENT_KEY", key).env("PLAINTEXT_BROWSER", browser).stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = c.spawn().unwrap();
        let (i, o) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        Mcp(child, i, o)
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        writeln!(self.1, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})).unwrap();
        let mut line = String::new();
        self.2.read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()["result"].clone()
    }

    fn sign_in(&mut self, args: Value) -> (String, bool) {
        let r = self.call("tools/call", json!({"name": "sign_in_with_passkey", "arguments": args}));
        (r["content"][0]["text"].as_str().unwrap().to_string(), r["isError"] == true)
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn policy(contents: Contents, changes: Changes) -> Policy {
    Policy { contents, changes, tags: vec![], ask: false, compare: false }
}

fn login(title: &str, passkeys: Vec<plaintext_client::plaintext_core::item::Passkey>) -> (Hex, Item) {
    (plaintext_client::plaintext_core::new_item_id(), Item { kind: "login".into(), title: title.into(), passkeys, ..Default::default() })
}

#[test]
fn who_may_sign_in() {
    let url = server();
    let (_, alice) = Session::signup(Http::new(&url), "alice", "correct horse", None, "test").unwrap();
    let mut alice = alice.unwrap();
    alice.sync().unwrap();
    let work = alice.create_vault("Work").unwrap();
    let (one, it) = login("One", vec![passkey::new("example.com", b"u", "bot@example.com", 0)]);
    alice.put_item(&work, one, it).unwrap();
    let (two, it) = login("Two", vec![passkey::new("example.com", b"a", "ann", 0), passkey::new("example.com", b"b", "ben", 0)]);
    alice.put_item(&work, two, it).unwrap();
    let (none, it) = login("None", vec![]);
    alice.put_item(&work, none, it).unwrap();
    let mut agent = |name: &str, c| alice.new_agent_with(name, &[(work, policy(c, Changes::None))], false, None, |e| e.to_string()).unwrap().0;
    let (uses, names) = (agent("uses", Contents::Use), agent("names", Contents::Names));

    // Nothing listens there.
    let closed = format!("http://{}", TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap());
    let mut m = Mcp::start(&url, &uses, &closed);
    let shown = m.call("tools/call", json!({"name": "get_item", "arguments": {"id": one}}))["content"][0]["text"].as_str().unwrap().to_string();
    let shown: Value = serde_json::from_str(&shown).unwrap();
    assert_eq!(shown["passkeys"], 1);
    for (args, says) in [
        (json!({"id": one}), "no browser answers at"),
        (json!({"id": two}), "name one in user (ann, ben)"),
        (json!({"id": two, "user": "ben"}), "no browser answers at"),
        (json!({"id": two, "user": "eve"}), "no passkey for eve"),
        (json!({"id": none}), "has no passkey"),
        // An address from the model is no address at all.
        (json!({"id": one, "browser": "http://evil.test"}), &closed),
    ] {
        let (text, err) = m.sign_in(args.clone());
        assert!(err && text.contains(says), "{args}: {text}");
    }
    let (text, err) = Mcp::start(&url, &names, &closed).sign_in(json!({"id": one}));
    assert!(err && text.contains("unknown tool"), "{text}");
}

// ----- With a real Chromium -----

/// Signs in on load of `/waits` as a login field's suggestions do, and when asked elsewhere; the outcome is `out`.
const SITE: &str = r#"<!doctype html><title>Site</title><script>
const enc = (s) => new TextEncoder().encode(s)
window.sign = (o = {}) => navigator.credentials.get({ publicKey: { challenge: enc('challenge'), rpId: location.hostname }, ...o }).then((c) => {
  window.out = { user: new TextDecoder().decode(c.response.userHandle), client: JSON.parse(new TextDecoder().decode(c.response.clientDataJSON)), json: c.toJSON() }
  return check(c)
}, (e) => { window.out = { error: e.name } })
async function check(c) {
  const r = c.response, key = Uint8Array.from(atob(KEY), (x) => x.charCodeAt(0)), der = new Uint8Array(r.signature)
  const part = (at) => [...der.slice(at + 2, at + 2 + der[at + 1])], pad = (a) => [...Array(32).fill(0), ...a].slice(-32)
  const sig = new Uint8Array([...pad(part(2)), ...pad(part(4 + der[3]))])
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', r.clientDataJSON)), es = { name: 'ECDSA', namedCurve: 'P-256' }
  window.out.valid = await crypto.subtle.verify({ name: 'ECDSA', hash: 'SHA-256' }, await crypto.subtle.importKey('spki', key, es, false, ['verify']), sig, new Uint8Array([...new Uint8Array(r.authenticatorData), ...hash]))
  window.out.done = true
  if (parent !== window) parent.postMessage(window.out, '*')
}
if (location.pathname === '/waits') sign({ mediation: 'conditional' })
if (location.pathname === '/framed') sign()
if (location.pathname === '/around') addEventListener('message', (e) => { if (e.data.done) window.out = e.data })
if (location.pathname === '/around') document.write(`<iframe allow="publickey-credentials-get *" src="http://localhost:${location.port}/framed"></iframe>`)
</script>"#;

fn site(key: String) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let page = SITE.replace("KEY", &format!("'{key}'"));
    std::thread::spawn(move || {
        for s in l.incoming() {
            let (mut s, page) = (s.unwrap(), page.clone());
            std::thread::spawn(move || {
                let _ = s.read(&mut [0; 4096]);
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len());
            });
        }
    });
    port
}

struct Chrome(Child, String);

impl Chrome {
    fn start(bin: &str) -> Chrome {
        let dir = testdir::dir().join(format!("plaintext-chrome-{}", hex::encode(plaintext_client::plaintext_core::crypto::random::<8>())));
        let args = ["--headless=new", "--remote-debugging-port=0", "--no-first-run", "--no-sandbox", "--use-mock-keychain", "--password-store=basic", "about:blank"];
        let c = Command::new(bin).arg(format!("--user-data-dir={}", dir.display())).args(args).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let mut c = Chrome(c, String::new());
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(port) = std::fs::read_to_string(dir.join("DevToolsActivePort")).ok().and_then(|t| t.lines().next().map(String::from)).filter(|p| !p.is_empty()) {
                c.1 = format!("127.0.0.1:{port}");
                return c;
            }
            assert!(Instant::now() < until, "Chromium didn't start");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// A tab of its own, as another program driving this browser has it.
    fn open(&self, url: &str) -> Tab {
        let said = ureq::put(format!("http://{}/json/new?{url}", self.1)).send_empty().unwrap().body_mut().read_to_string().unwrap();
        let v: Value = serde_json::from_str(&said).unwrap();
        let ws = v["webSocketDebuggerUrl"].as_str().unwrap();
        let (ws, _) = tungstenite::client(ws, TcpStream::connect(&self.1).unwrap()).unwrap();
        let mut t = Tab(ws, v["id"].as_str().unwrap().into());
        t.until("document.readyState === 'complete' && location.href !== 'about:blank'");
        t
    }
}

impl Drop for Chrome {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Tab(tungstenite::WebSocket<TcpStream>, String);

impl Tab {
    fn eval(&mut self, js: &str) -> Value {
        self.0.send(tungstenite::Message::text(json!({"id": 1, "method": "Runtime.evaluate", "params": {"expression": js, "returnByValue": true, "userGesture": true}}).to_string())).unwrap();
        loop {
            let v: Value = serde_json::from_str(self.0.read().unwrap().to_text().unwrap()).unwrap();
            if v["id"] == 1 {
                return v["result"]["result"]["value"].clone();
            }
        }
    }

    #[track_caller]
    fn until(&mut self, js: &str) -> Value {
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            let v = self.eval(js);
            if !v.is_null() && v != false {
                return v;
            }
            assert!(Instant::now() < until, "never: {js}; out: {}", self.eval("window.out"));
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[track_caller]
    fn signed(&mut self, user: &str) -> Value {
        let out = self.until("window.out?.done && window.out");
        assert_eq!((&out["user"], &out["valid"]), (&json!(user), &json!(true)), "{out}");
        out
    }
}

#[test]
fn in_a_real_browser() {
    let Ok(bin) = std::env::var("PLAINTEXT_TEST_CHROME") else { return eprintln!("skipped: PLAINTEXT_TEST_CHROME isn't set") };
    let url = server();
    let (_, alice) = Session::signup(Http::new(&url), "alice", "correct horse", None, "test").unwrap();
    let mut alice = alice.unwrap();
    alice.sync().unwrap();
    let work = alice.create_vault("Work").unwrap();
    let mut p = passkey::new("localhost", b"bot", "bot", 0);
    p.counter = 5;
    let (_, spki) = passkey::registration_parts(&passkey::attestation(&p).unwrap()).unwrap();
    let port = site(base64::Engine::encode(&base64::engine::general_purpose::STANDARD, spki));
    let (id, it) = login("Site", vec![p]);
    alice.put_item(&work, id, it).unwrap();
    let (key, _) = alice.new_agent_with("bot", &[(work, policy(Contents::Use, Changes::Edit))], false, None, |e| e.to_string()).unwrap();
    let chrome = Chrome::start(&bin);
    let mut m = Mcp::start(&url, &key, &format!("http://{}", chrome.1));
    let mut ready = |before: &str| {
        let (text, err) = m.sign_in(json!({"id": id}));
        assert!(!err && text.contains("for one sign-in on localhost") && text.contains(before), "{text}");
    };

    // A page that was open before the call.
    let mut tab = chrome.open(&format!("http://localhost:{port}/"));
    ready("");
    tab.eval("void sign()");
    let out = tab.signed("bot");
    assert_eq!(out["client"], json!({"type": "webauthn.get", "challenge": "Y2hhbGxlbmdl", "origin": format!("http://localhost:{port}"), "crossOrigin": false}));
    // That was one sign-in: the browser answers the next. And the page can't reach us by itself.
    tab.eval("window.out = null; void sign({ signal: AbortSignal.timeout(3000) })");
    assert!(tab.until("window.out")["error"].is_string());
    assert_eq!(tab.eval("typeof plaintextAsk + typeof plaintextAnswer"), "undefinedundefined");
    // Its sign count went on, for the person's next sign-in too.
    alice.sync().unwrap();
    assert_eq!(alice.vaults[&work].get(&id).unwrap().passkeys[0].counter, 6);

    // A page that waits for a pick under its login field, reloaded after the call; a window opened after it, by its button.
    let mut waits = chrome.open(&format!("http://localhost:{port}/waits"));
    ready("got its passkey sign-in");
    waits.eval("location.reload()");
    waits.signed("bot");
    ready("");
    waits.eval("window.out = null; window.w = open('/')");
    waits.until("w.document.title === 'Site' && w.sign");
    std::thread::sleep(Duration::from_millis(500));
    waits.eval("void w.sign()");
    waits.until("window.out = w.out?.done && w.out");
    waits.signed("bot");

    // A tab that hangs, floods us or logs what isn't text holds nothing up, and a request the page gave up on isn't
    // the one sign-in.
    let mut noisy = chrome.open(&format!("http://noise.localhost:{port}/"));
    noisy.eval("console.log('\\ud800'); setInterval(() => console.log('\\ud800'), 50); setInterval(() => PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable(), 20)");
    let mut hung = chrome.open(&format!("http://hung.localhost:{port}/"));
    hung.eval("setTimeout(() => { for (;;); }, 300)");
    std::thread::sleep(Duration::from_secs(1));
    let started = Instant::now();
    ready("");
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    tab.eval("window.out = null; const stop = new AbortController(); void sign({ signal: stop.signal }); stop.abort()");
    tab.until("window.out?.error === 'AbortError'");
    tab.eval("window.out = null; void sign()");
    tab.signed("bot");
    noisy.eval("location.href = 'about:blank'");
    // Nor does one that closes with its answer on the way.
    ready("");
    let mut closed = chrome.open(&format!("http://localhost:{port}/"));
    closed.eval("addEventListener('message', (e) => { if (e.data['plaintext-passkey'] === 'ack') for (;;); }); setTimeout(sign, 200)");
    std::thread::sleep(Duration::from_secs(1));
    ureq::get(format!("http://{}/json/close/{}", chrome.1, closed.1)).call().unwrap();
    tab.eval("window.out = null; void sign()");
    tab.signed("bot");

    // Another site asking for its own isn't answered, while this one still is, in a frame on that site too.
    ready("");
    let mut other = chrome.open(&format!("http://shop.localhost:{port}/"));
    other.eval("void sign({ signal: AbortSignal.timeout(3000) })");
    assert!(other.until("window.out")["error"].is_string());
    other.eval("location.pathname = '/around'");
    let out = other.signed("bot");
    assert_eq!((&out["client"]["crossOrigin"], &out["client"]["topOrigin"]), (&json!(true), &json!(format!("http://shop.localhost:{port}"))), "{out}");
}

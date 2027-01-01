//! Passkey sign-ins in an agent's own browser (DESIGN "Passkeys for agents"): MCP's `sign_in_with_passkey` connects to a
//! Chromium over its DevTools protocol, puts the extension's page script into its pages, and answers the next passkey
//! sign-in for the item's site. What's signed is made here from the address the browser reports, never from the page's
//! word or the model's, and the key never leaves this process.

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use plaintext_client::plaintext_core::crypto::framed_client_data;
use plaintext_client::plaintext_core::item::Passkey;
use plaintext_client::plaintext_core::passkey::{assertion, bytes, framed, relying_party};
use serde_json::{Value, json};
use tungstenite::{Message, WebSocket};

use crate::state::Res;

/// The extension's own scripts (links to extension/, which a Windows checkout without links would leave as their paths).
const PAGE: &str = include_str!("passkeys.js");
const RELAY: &str = include_str!("passkeys-relay.js");
const _: () = assert!(PAGE.len() > 1000 && RELAY.len() > 1000);

/// The isolated world the relay runs in, out of the page's reach, and the function there that reaches us.
const WORLD: &str = "plaintext";
const ASK: &str = "plaintextAsk";
/// How long a sign-in is waited for.
pub const WAIT: Duration = Duration::from_secs(120);

/// passkeys-relay.js with this process where the extension's background would be.
fn relay() -> String {
    format!(
        "{}{RELAY}\n}})()",
        r#"(() => {
  // A page open since an earlier sign-in has its relay already, in this same world. And an empty one, where the relay
  // does nothing, may pass its world on to the page that loads in it.
  if (globalThis.plaintextAnswer || window.origin !== location.origin) return
  let next = 0
  let listener = () => {}
  const open = new Map()
  // True when the page was still waiting for it.
  globalThis.plaintextAnswer = (n, answer) => {
    const o = open.get(n)
    o?.to(answer)
    return open.delete(n)
  }
  const chrome = { runtime: {
    id: 'plaintext',
    onMessage: { addListener: (f) => { listener = f } },
    sendMessage: ({ op, id, data, same }) => new Promise((resolve) => {
      if (op === 'cancel') {
        open.forEach((o, n) => o.id === id && open.delete(n))
        return resolve(null)
      }
      const n = ++next
      if (op === 'waiting') {
        // Nobody picks here: asking for the sign-in was the pick.
        open.set(n, { id, to: (answer) => listener({ action: 'passkeyAnswer', id, origin: location.origin, answer }, { id: 'plaintext' }) })
        resolve(null)
      } else {
        open.set(n, { id, to: (ok) => resolve({ ok }) })
        // Plaintext has gone: the browser answers. (Long enough for a busy computer.)
        setTimeout(() => open.delete(n) && resolve(null), 5000)
      }
      try { plaintextAsk(JSON.stringify({ n, op, data, same })) } catch { resolve(null) }
    }),
  } }
"#
    )
}

/// The answer to one of the page's calls, as passkeys.js takes it: None leaves it to the browser. `page` and `top` are
/// origins as the browser reports them, `top` only for a frame of another site than the page around it.
fn answer(passkeys: &[Passkey], m: &Value, page: &str, top: Option<&str>) -> Option<Value> {
    if m["op"] == "available" {
        return passkeys.iter().any(|p| relying_party(&p.rp_id, page).is_some()).then_some(json!(true));
    }
    if m["op"] != "get" && m["op"] != "waiting" {
        return None; // A new passkey is the browser's.
    }
    let r = &m["data"];
    let (rp_id, origin) = relying_party(r["rpId"].as_str()?, page)?;
    let around = top.map(|t| framed(page, t).ok_or(())).transpose().ok()?;
    let challenge = bytes(&r["challenge"]).filter(|c| !c.is_empty() && c.len() <= 1024)?;
    // One that doesn't read fails it all: an allow list without it would allow every passkey for the site.
    let allow: Vec<Vec<u8>> = r["allow"].as_array()?.iter().map(bytes).collect::<Option<_>>()?;
    let p = passkeys.iter().find(|p| p.rp_id == rp_id && (allow.is_empty() || allow.contains(&p.credential_id.0)))?;
    let data = framed_client_data("webauthn.get", &challenge, &origin, around.as_ref().map(|f| f.origin.as_str()));
    // A copy's count goes on: an answer that doesn't arrive leaves the next one the count that was saved for it.
    Some(json!({ "credential": assertion(&mut p.clone(), &data, &r["prf"]).ok()? }))
}

/// One target (a page, or a frame in a process of its own) the browser attached us to. Execution contexts go by their
/// unique ids: the plain ones start over in each process a tab moves to, so an answer sent to one could reach the next
/// site's page.
struct Target {
    id: String,
    /// The session of the page or frame around it, for a frame.
    parent: Option<String>,
    /// Each frame's origin, from its page's own world, and that world's context.
    origins: HashMap<String, (String, String)>,
    /// The frame each of our relays runs in and its context, by the plain id its calls come with.
    relays: HashMap<i64, (String, String)>,
}

/// Nothing here waits for one page's reply: a hung tab, or one that floods us, holds up neither the others nor the
/// server.
pub struct Browser {
    ws: WebSocket<TcpStream>,
    next: u64,
    passkeys: Vec<Passkey>,
    targets: HashMap<String, Target>,
    /// The last command to each target not set up yet.
    setting_up: HashSet<u64>,
    /// The command that carries a signed answer and its session, until we know whether its page took it. Other calls
    /// wait in `held`.
    answering: Option<(u64, String)>,
    held: Vec<Ask>,
}

/// A page's call, and where it came from.
struct Ask {
    session: String,
    context: String,
    page: String,
    top: Option<String>,
    m: Value,
}

/// Where the browser's DevTools are, and how to have one: from our own settings only. An address the model could name
/// could be a stranger's "browser", which would say it's on any site and take the sign-in.
fn address() -> String {
    std::env::var("PLAINTEXT_BROWSER").ok().filter(|a| !a.trim().is_empty()).unwrap_or("http://127.0.0.1:9222".into()).trim().trim_end_matches('/').to_string()
}

impl Browser {
    pub fn connect() -> Res<Browser> {
        let at = address();
        let (scheme, rest) = at.split_once("://").ok_or("PLAINTEXT_BROWSER looks like http://127.0.0.1:9222")?;
        if scheme != "http" && scheme != "ws" {
            return Err("PLAINTEXT_BROWSER is an http:// or ws:// address".into());
        }
        let (host, path) = rest.split_once('/').map_or((rest, None), |(h, p)| (h, Some(p)));
        let none = |e: &dyn std::fmt::Display| {
            format!("no browser answers at {at} ({e}). Start your Chromium with --remote-debugging-port=9222 (Chrome also needs a --user-data-dir of its own), or have whoever set up this server put its DevTools address in PLAINTEXT_BROWSER")
        };
        let url = if let (Some(p), "ws") = (path, scheme) {
            format!("ws://{host}/{p}")
        } else {
            let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(5))).proxy(None).max_redirects(0).build().into();
            let said = agent.get(format!("http://{host}/json/version")).call().and_then(|mut r| r.body_mut().read_to_string()).map_err(|e| none(&e))?;
            let v: Value = serde_json::from_str(&said).map_err(|e| none(&e))?;
            // Its path at the address we were given: the browser may name itself otherwise, in a container say.
            let ws = v["webSocketDebuggerUrl"].as_str().and_then(|u| u.strip_prefix("ws://")?.split_once('/')).ok_or_else(|| none(&"it isn't a browser's DevTools"))?;
            format!("ws://{host}/{}", ws.1)
        };
        let port_host = if host.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) { host.to_string() } else { format!("{host}:80") };
        let addrs: Vec<_> = port_host.to_socket_addrs().map_err(|e| none(&e))?.collect();
        let tcp = addrs.iter().find_map(|a| TcpStream::connect_timeout(a, Duration::from_secs(5)).ok()).ok_or_else(|| none(&"no connection"))?;
        tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
        tcp.set_write_timeout(Some(Duration::from_secs(5)))?;
        let (ws, _) = tungstenite::client(url, tcp).map_err(|e| none(&e))?;
        ws.get_ref().set_read_timeout(Some(Duration::from_millis(200)))?;
        let mut b = Browser { ws, next: 0, passkeys: vec![], targets: HashMap::new(), setting_up: HashSet::new(), answering: None, held: vec![] };
        // Every page there is, and each new one before its first script runs. The pages there are get three seconds, so
        // the sign-in isn't asked for before they're ready; one that's busy for longer goes without.
        let all = b.send(None, "Target.setAutoAttach", json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true, "filter": [{"type": "page"}]}))?;
        b.setting_up.insert(all);
        let until = Instant::now() + Duration::from_secs(3);
        while !b.setting_up.is_empty() && Instant::now() < until {
            b.step()?;
        }
        if b.setting_up.contains(&all) {
            return Err(none(&"it doesn't answer").into());
        }
        Ok(b)
    }

    fn send(&mut self, session: Option<&str>, method: &str, params: Value) -> Res<u64> {
        self.next += 1;
        let mut m = json!({"id": self.next, "method": method, "params": params});
        if let Some(s) = session {
            m["sessionId"] = json!(s);
        }
        self.ws.send(Message::text(m.to_string()))?;
        Ok(self.next)
    }

    /// Our scripts into a target's pages, those open now and those to come.
    fn attach(&mut self, session: &str, page: bool) -> Res<()> {
        let s = Some(session);
        self.send(s, "Page.enable", json!({}))?;
        self.send(s, "Runtime.enable", json!({}))?;
        self.send(s, "Runtime.addBinding", json!({"name": ASK, "executionContextName": WORLD}))?;
        self.send(s, "Page.addScriptToEvaluateOnNewDocument", json!({"source": relay(), "worldName": WORLD, "runImmediately": true}))?;
        self.send(s, "Page.addScriptToEvaluateOnNewDocument", json!({"source": PAGE, "runImmediately": true}))?;
        if page {
            // The relay asks only for the page in front, and nobody has this browser's window there.
            self.send(s, "Emulation.setFocusEmulationEnabled", json!({"enabled": true}))?;
        }
        self.send(s, "Target.setAutoAttach", json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true, "filter": [{"type": "iframe"}]}))?;
        let last = self.send(s, "Runtime.runIfWaitingForDebugger", json!({}))?;
        self.setting_up.insert(last);
        Ok(())
    }

    /// Take in one message, if one comes soon. True once a page took a signed answer.
    fn step(&mut self) -> Res<bool> {
        let e: Value = match self.ws.read() {
            // One that doesn't read is a page's doing (half an emoji in its console): not a reason to stop.
            Ok(Message::Text(t)) => serde_json::from_str(t.as_str()).unwrap_or_default(),
            Ok(_) => return Ok(false),
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => return Ok(false),
            Err(e) => return Err(format!("the browser went away: {e}").into()),
        };
        if let Some(id) = e["id"].as_u64() {
            self.setting_up.remove(&id);
            if self.answering.as_ref().is_some_and(|(sent, _)| *sent == id) {
                if e["result"]["result"]["value"] == true {
                    return Ok(true);
                }
                self.not_taken()?;
            }
            return Ok(false);
        }
        let p = &e["params"];
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let session = text(&e["sessionId"]);
        match e["method"].as_str().unwrap_or_default() {
            "Target.attachedToTarget" => {
                let new = text(&p["sessionId"]);
                let page = p["targetInfo"]["type"] == "page";
                self.targets.insert(new.clone(), Target { id: text(&p["targetInfo"]["targetId"]), parent: (!page).then_some(session), origins: HashMap::new(), relays: HashMap::new() });
                self.attach(&new, page)?;
            }
            "Target.detachedFromTarget" => {
                let gone = text(&p["sessionId"]);
                self.targets.remove(&gone);
                // Closed with an answer on its way: no reply comes.
                if self.answering.as_ref().is_some_and(|(_, s)| *s == gone) {
                    self.not_taken()?;
                }
            }
            "Runtime.executionContextCreated" => {
                let c = &p["context"];
                let Some(t) = self.targets.get_mut(&session) else { return Ok(false) };
                let (frame, context) = (text(&c["auxData"]["frameId"]), text(&c["uniqueId"]));
                if c["auxData"]["isDefault"] == true {
                    t.origins.insert(frame, (text(&c["origin"]), context));
                } else if c["name"] == WORLD {
                    t.relays.insert(c["id"].as_i64().unwrap_or_default(), (frame, context));
                }
            }
            "Runtime.executionContextDestroyed" => {
                if let Some(t) = self.targets.get_mut(&session) {
                    let gone = text(&p["executionContextUniqueId"]);
                    t.relays.retain(|_, (_, c)| *c != gone);
                    t.origins.retain(|_, (_, c)| *c != gone);
                }
            }
            "Runtime.executionContextsCleared" => {
                if let Some(t) = self.targets.get_mut(&session) {
                    t.relays.clear();
                    t.origins.clear();
                }
            }
            // A new window's (or frame's) empty page passes its worlds on to the first page of its own origin that
            // loads in it, and the browser runs no scripts for that one. (Any other page's worlds are new: the old
            // ones are gone by now.)
            "Page.frameNavigated" => {
                let frame = text(&p["frame"]["id"]);
                let Some(t) = self.targets.get(&session) else { return Ok(false) };
                let ours: Vec<String> = t.relays.values().filter(|(f, _)| *f == frame).map(|(_, c)| c.clone()).collect();
                if let (Some((_, page)), false) = (t.origins.get(&frame).cloned(), ours.is_empty()) {
                    for (context, script) in ours.into_iter().map(|c| (c, relay())).chain([(page, PAGE.to_string())]) {
                        self.send(Some(&session), "Runtime.evaluate", json!({"uniqueContextId": context, "expression": script}))?;
                    }
                }
            }
            "Runtime.bindingCalled" if p["name"] == ASK => {
                let Ok(m) = serde_json::from_str::<Value>(p["payload"].as_str().unwrap_or_default()) else { return Ok(false) };
                let Some((context, page, top)) = self.place(&session, p["executionContextId"].as_i64().unwrap_or_default(), m["same"] == true) else { return Ok(false) };
                self.reply(Ask { session, context, page, top, m })?;
            }
            _ => {}
        }
        Ok(false)
    }

    /// The signed answer didn't reach its page: on to the calls held meanwhile.
    fn not_taken(&mut self) -> Res<()> {
        self.answering = None;
        for ask in std::mem::take(&mut self.held) {
            self.reply(ask)?;
        }
        Ok(())
    }

    /// Answer a call, signed if it's for one of the passkeys: to the very document that made it, or nowhere.
    fn reply(&mut self, ask: Ask) -> Res<()> {
        let said = answer(&self.passkeys, &ask.m, &ask.page, ask.top.as_deref());
        let signed = said.as_ref().is_some_and(Value::is_object);
        if signed && self.answering.is_some() {
            self.held.push(ask);
            return Ok(());
        }
        if ask.m["op"] == "waiting" && !signed {
            return Ok(()); // The browser's own waits beside it.
        }
        let n = ask.m["n"].as_u64().unwrap_or_default();
        let js = format!("plaintextAnswer({n}, {})", said.unwrap_or(Value::Null));
        let sent = self.send(Some(&ask.session), "Runtime.evaluate", json!({"uniqueContextId": ask.context, "returnByValue": true, "expression": js}))?;
        if signed {
            self.answering = Some((sent, ask.session));
        }
        Ok(())
    }

    /// For a call from the relay in `context`: its unique context, the origin of its frame and, unless that's the page
    /// itself or `same` (every page around it is of its own origin), the page's. None for a relay the browser didn't
    /// tell us of.
    fn place(&self, session: &str, context: i64, same: bool) -> Option<(String, String, Option<String>)> {
        let t = self.targets.get(session)?;
        let (frame, context) = t.relays.get(&context)?;
        let origin = t.origins.get(frame)?.0.clone();
        let mut root = t;
        while let Some(p) = &root.parent {
            root = self.targets.get(p)?;
        }
        // A page's main frame has the page's own id.
        let top = if *frame == root.id || same { None } else { Some(root.origins.get(&root.id)?.0.clone()) };
        Some((context.clone(), origin, top))
    }

    /// Answer one sign-in, or give up after `WAIT` or when a newer call takes over (`mine`).
    fn answer_one(&mut self, mine: u64) -> Res<bool> {
        let until = Instant::now() + WAIT;
        while Instant::now() < until && ROUND.load(Ordering::SeqCst) == mine {
            if self.step()? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Counts the calls: only the newest answers.
static ROUND: AtomicU64 = AtomicU64::new(0);
/// How the one before went, for the next call to say.
static LAST: Mutex<Option<String>> = Mutex::new(None);

pub fn last() -> Option<String> {
    LAST.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Answer the next passkey sign-in in `b` with one of `passkeys`, beside whatever the agent does next.
pub fn sign_in(mut b: Browser, passkeys: Vec<Passkey>, title: String) {
    b.passkeys = passkeys;
    let mine = ROUND.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        let said = match b.answer_one(mine) {
            Ok(true) => format!("{title}: the page asked and got its passkey sign-in"),
            Ok(false) => format!("{title}: no page took a sign-in with that passkey in time"),
            Err(e) => format!("{title}: {e}"),
        };
        // A newer call took over: that one's word counts.
        if ROUND.load(Ordering::SeqCst) == mine {
            *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(said);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use plaintext_client::plaintext_core::passkey;

    #[test]
    fn signs_only_for_the_passkeys_site() {
        let p = passkey::new("example.com", b"u", "bot", 0);
        let id = json!(base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, &p.credential_id.0));
        let ask = |rp: &str, allow: Value| json!({"op": "get", "data": {"rpId": rp, "challenge": "AAAA", "allow": allow}});
        let all = [p];
        let to = |m: &Value, page: &str, top: Option<&str>| answer(&all, m, page, top);
        let signed = |a: Option<Value>| -> Value {
            let data = bytes(&a.expect("signed")["credential"]["clientDataJSON"]).unwrap();
            serde_json::from_slice(&data).unwrap()
        };
        let any = ask("example.com", json!([]));
        assert_eq!(signed(to(&any, "https://login.example.com", None))["origin"], "https://login.example.com");
        assert_eq!(signed(to(&ask("example.com", json!(["AAAA", id])), "https://example.com", None))["crossOrigin"], false);
        let framed = signed(to(&any, "https://example.com", Some("https://shop.test")));
        assert_eq!((&framed["crossOrigin"], &framed["topOrigin"]), (&json!(true), &json!("https://shop.test")));
        // Another site naming this one, another site's own, a page with no address, http, and one that names others.
        for (m, page) in [
            (&any, "https://evil.test"),
            (&any, "https://example.com.evil.test"),
            (&ask("", json!([])), "https://evil.test"),
            (&any, "null"),
            (&any, ""),
            (&any, "http://example.com"),
            (&ask("example.com", json!(["AAAA"])), "https://example.com"),
            (&ask("example.com", json!([7])), "https://example.com"),
            (&json!({"op": "create", "data": {}}), "https://example.com"),
        ] {
            assert!(to(m, page, None).is_none(), "{m} on {page}");
        }
        assert!(to(&any, "https://example.com", Some("http://shop.test")).is_none());
        assert_eq!(to(&json!({"op": "available"}), "https://example.com", None), Some(json!(true)));
        assert_eq!(to(&json!({"op": "available"}), "https://evil.test", None), None);
    }
}

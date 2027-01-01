//! The bridge end to end against a real server, through an `AsyncTransport`
//! that yields before every response the way `fetch` does, so nothing relies on
//! requests finishing synchronously.

#[path = "../../../server/src/testdir.rs"]
mod testdir;

use super::*;
use plaintext_client::{Http, Transport};
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

/// An account that needs no security key signs in straight away.
fn done<T: AsyncTransport>(s: SignIn<T>) -> Session<T> {
    match s {
        SignIn::Done(s) => s,
        SignIn::Key(_) => panic!("needs a security key"),
    }
}

async fn add<T: AsyncTransport>(t: T, password: &str, secret_key: &str, device: &str) -> Result<(Session<T>, Vec<u8>), Error> {
    let (s, sealed) = super::add(t, password, secret_key, device, None).await?;
    Ok((done(s), sealed))
}

async fn unlock<T: AsyncTransport>(t: T, password: &str, sealed: &[u8], device: &str) -> Result<Session<T>, Error> {
    Ok(done(super::unlock(t, password, sealed, device, None).await?))
}

/// Like the browser: every request is still pending on the first poll.
struct Later(Http);

thread_local! {
    /// A proxy's page (HTML, with this status) in place of the server's answer to file requests
    /// (`Some((true, _))`) or item pushes (`Some((false, _))`), for this thread's tests.
    static PROXY: std::cell::Cell<Option<(bool, u16)>> = const { std::cell::Cell::new(None) };
}

impl AsyncTransport for Later {
    async fn fetch(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>), Error> {
        let mut yielded = false;
        std::future::poll_fn(|cx| {
            if yielded {
                return Poll::Ready(());
            }
            yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        })
        .await;
        if let Some((files, status)) = PROXY.get()
            && files == path.contains("/files/")
            && (files || method == "PUT")
        {
            return Ok((status, format!("<html><body>{status}</body></html>").into_bytes()));
        }
        self.0.send(method, path, token, body)
    }
    fn login_host(&self) -> String {
        self.0.host()
    }
}

fn run<F: Future>(f: F) -> F::Output {
    let mut f = pin!(f);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
}

fn server() -> String {
    server_with(Default::default())
}

fn server_with(cfg: plaintext_server::Config) -> String {
    server_at(cfg).0
}

/// `server_with`, and where its database is.
fn server_at(cfg: plaintext_server::Config) -> (String, std::path::PathBuf) {
    let path = testdir::dir().join(format!("plaintext-wasm-{}.db", hex::encode(crypto::random::<8>())));
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new().unwrap().block_on(async move {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(l.local_addr().unwrap()).unwrap();
            plaintext_server::serve(l, db, cfg).await.unwrap();
        });
    });
    (format!("http://{}", rx.recv().unwrap()), path)
}

#[test]
fn sign_in_save_fill_and_come_back() {
    let url = server();
    // The account comes from the CLI's code path (blocking).
    let (sk, cli) = Session::signup(Http::new(&url), "alice", "pw", None, "cli").unwrap();
    let mut cli = cli.unwrap();
    cli.sync().unwrap();
    let vault = cli.default_vault().unwrap();
    let it = Item { kind: "login".into(), title: "GitHub".into(), username: "alice".into(), password: "old".into(), urls: vec!["https://github.com".into()], ..Default::default() };
    cli.put_item(&vault, core::new_item_id(), it).unwrap();

    // The extension: Secret Key typed once, then only the password.
    let (mut s, sealed) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "Chrome")).unwrap();
    assert_eq!(code(&run(add(Later(Http::new(&url)), "pw", "A1-not-a-key", "x")).err().unwrap()), "bad_secret_key");
    assert_eq!(code(&run(unlock(Later(Http::new(&url)), "nope", &sealed, "x")).err().unwrap()), "tampered");
    run(s.sync_async()).unwrap();

    // The site's login first; another site's never fills.
    let page = "https://github.com/login";
    let rows = list(&s, Some(page), "");
    assert_eq!(rows[0]["title"], "GitHub");
    assert_eq!(rows[0]["here"], true);
    assert!(rows[0].get("password").is_none(), "lists carry no secrets");
    let (v, i) = (rows[0]["vault"].as_str().unwrap(), rows[0]["id"].as_str().unwrap());
    assert_eq!(fill(&s, v, i, page).unwrap()["password"], "old");
    assert_eq!(code(&fill(&s, v, i, "https://github.com.evil.example/login").unwrap_err()), "refused");
    assert_eq!(code(&fill(&s, v, i, "http://github.com/login").unwrap_err()), "refused");

    // Saving after a submit: known, a changed password, a new login.
    assert_eq!(save_offer(&s, page, "alice", "old"), "known");
    assert_eq!(save_offer(&s, page, "alice", "new"), "update");
    assert_eq!(save_offer(&s, "https://example.com/signup", "a@b.c", "pw1"), "new");
    run(save_login(&mut s, page, "alice", "new")).unwrap();
    let saved = run(save_login(&mut s, "https://www.login.example.com/signup?next=/#x", "a@b.c", "pw1")).unwrap();
    assert_eq!(save_offer(&s, "https://login.example.com/login", "a@b.c", "pw1"), "known");
    let new_item = item(&s, saved["vault"].as_str().unwrap(), saved["id"].as_str().unwrap()).unwrap();
    assert_eq!((new_item["title"].as_str(), new_item["urls"][0].as_str()), (Some("login.example.com"), Some("https://www.login.example.com")));
    // A new login fills only on its own subdomain (`www.` aside) and what's under it, not the rest of example.com.
    assert_eq!(new_item["exact_host"], true);
    assert_eq!(save_offer(&s, "https://eu.login.example.com/login", "a@b.c", "pw1"), "known");
    assert_eq!(save_offer(&s, "https://shop.example.com/login", "a@b.c", "pw1"), "new");
    assert_eq!(save_offer(&s, "https://example.com/login", "a@b.c", "pw1"), "new");
    let (nv, ni) = (saved["vault"].as_str().unwrap(), saved["id"].as_str().unwrap());
    assert!(fill(&s, nv, ni, "https://shop.example.com/login").is_err());
    run(set_exact_host(&mut s, nv, ni, false)).unwrap();
    assert!(fill(&s, nv, ni, "https://shop.example.com/login").is_ok());

    // Saved on the bare domain, everything under it is its own either way.
    let (v, i) = (rows[0]["vault"].as_str().unwrap().to_string(), rows[0]["id"].as_str().unwrap().to_string());
    assert!(fill(&s, &v, &i, "https://gist.github.com/").is_ok());
    run(set_exact_host(&mut s, &v, &i, true)).unwrap();
    assert!(fill(&s, &v, &i, "https://gist.github.com/").is_ok());
    assert!(fill(&s, &v, &i, "https://github.com/login").is_ok());

    // The web app's editor hides the notes; the flag goes through its save.
    let mut edited = item(&s, &v, &i).unwrap();
    (edited["notes"], edited["conceal_notes"]) = ("recovery codes in the drawer".into(), true.into());
    run(put_item(&mut s, &v, Some(&i), false, &edited.to_string())).unwrap();
    assert_eq!(item(&s, &v, &i).unwrap()["conceal_notes"], true);

    // The CLI sees both, and the update kept the old password in history.
    cli.sync().unwrap();
    let (_, _, gh) = cli.one("GitHub", None).unwrap();
    assert_eq!((gh.password.as_str(), gh.password_history[0].password.as_str(), gh.exact_host), ("new", "old", true));
    assert!(gh.conceal_notes);
    assert_eq!(cli.one("login.example.com", None).unwrap().2.password, "pw1");

    // The background is suspended: pick the session up from storage.session,
    // the vaults and keyring from storage.local, then sync again.
    let (session, local) = (session_state(&s), local_state(&s));
    let mut back = run(resume(Later(Http::new(&url)), &session)).unwrap();
    run(load_local(&mut back, &local)).unwrap();
    assert_eq!(list(&back, None, "github").len(), 1, "readable before any sync");
    // The popup's rows carry the built-in logo (UI.md "Icons").
    assert_eq!(list(&back, None, "github")[0]["brand"], "github");
    run(back.sync_async()).unwrap();
    assert_eq!(list(&back, None, "").len(), 2);

    // Or with no network at all, from storage.session and storage.local alone.
    let offline = restore(Later(Http::new("http://127.0.0.1:9")), &session, &local).unwrap();
    assert_eq!(list(&offline, Some(page), "")[0]["title"], "GitHub");
    assert!(restore(Later(Http::new(&url)), &session, &json!({})).is_err());

    // Unlocking later needs only the password.
    let again = run(unlock(Later(Http::new(&url)), "pw", &sealed, "Chrome")).unwrap();
    assert_eq!(again.username(), "alice");

    // Locking ends the session on the server.
    run(back.logout_async()).unwrap();
    assert_eq!(code(&run(resume(Later(Http::new(&url)), &session)).err().unwrap()), "signed_out");
}

/// Related items and item links as the web app and the extension have them.
#[test]
fn related_items_and_item_links() {
    let url = server();
    let (sk, _) = Session::signup(Http::new(&url), "alice", "pw", None, "cli").unwrap();
    let (mut s, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "Chrome")).unwrap();
    run(s.sync_async()).unwrap();
    let home = s.default_vault().unwrap().to_string();
    let work = run(create_vault(&mut s, "Work")).unwrap();
    let put = |s: &mut Session<_>, title: &str| run(put_item(s, &home, None, true, &json!({"kind": "server", "title": title, "related": ["00".repeat(16)]}).to_string())).unwrap();
    let (host, key) = (put(&mut s, "Host"), put(&mut s, "Key"));
    assert!(item(&s, &home, &host).unwrap().get("related").is_none(), "an editor's save never links");
    let names = |s: &Session<_>, v: &str, id: &str| related(s, v, id).unwrap().as_array().unwrap().iter().map(|r| r["title"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    run(set_related(&mut s, &home, &host, std::slice::from_ref(&key), true)).unwrap();
    assert_eq!((names(&s, &home, &host), names(&s, &home, &key)), (vec!["Key".to_string()], vec!["Host".to_string()]));
    assert!(run(set_related(&mut s, &home, &host, &["nonsense".into()], true)).is_err());

    let link = item_link(None, home.clone(), key.clone()).unwrap();
    let web = item_link(Some("https://getplaintext.org/app/".into()), home.clone(), key.clone()).unwrap();
    assert!(web.starts_with("https://getplaintext.org/app/#item/") && item_link(None, "x".into(), key.clone()).is_none());
    for l in [&link, &web] {
        assert_eq!(linked(&s, l).unwrap()["title"], "Key");
        assert_eq!((items(&s, l, "all", None).len(), list(&s, None, l).len()), (1, 1), "pasted in the search");
    }
    run(set_trashed(&mut s, &home, &key, true)).unwrap();
    let there = linked(&s, &link).unwrap();
    assert_eq!((&there["deleted"], &there["archived"]), (&json!(true), &json!(false)));
    assert!(there.get("password").is_none() && names(&s, &home, &host).is_empty());
    run(set_trashed(&mut s, &home, &key, false)).unwrap();
    for bad in ["", "plaintext://item/x/y", &format!("{link}&fill=1")] {
        assert!(linked(&s, bad).is_none() && !is_item_link(bad.into()), "{bad}");
    }

    // Moved alone, an item leaves its link behind; moved together, they keep it.
    let moved = run(move_item(&mut s, None, &home, &host, &work)).unwrap();
    assert!(item(&s, &work, &moved).unwrap().get("related").is_none() && names(&s, &home, &key).is_empty());
    assert!(linked(&s, &item_link(None, home.clone(), host).unwrap()).is_none());
    let mail = put(&mut s, "Mail");
    run(set_related(&mut s, &home, &mail, std::slice::from_ref(&key), true)).unwrap();
    let pairs: Vec<(Hex, Hex)> = [&mail, &key].map(|i| (home.parse().unwrap(), i.parse().unwrap())).to_vec();
    let new: Vec<String> = run(move_items(&mut s, None, &pairs, &work, |_| ())).into_iter().map(Result::unwrap).collect();
    assert_eq!((names(&s, &work, &new[0]), names(&s, &work, &new[1])), (vec!["Key".to_string()], vec!["Mail".to_string()]));
}

#[test]
fn a_security_keys_copy_resumes_its_session() {
    let url = server();
    let (sk, _) = Session::signup(Http::new(&url), "carol", "pw", None, "cli").unwrap();
    let (s, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "Chrome extension (security key: Blue)")).unwrap();
    let state = session_state(&s);
    let (out, cred) = ([7u8; 32], b"credential id".to_vec());
    let sealed = seal_for_key(&state, &out, &cred).unwrap();
    let id = state["account_id"].as_str().unwrap();
    let opened = open_for_key(id, &out, &cred, &sealed).unwrap();
    assert_eq!(opened, state);
    assert_eq!(run(resume(Later(Http::new(&url)), &opened)).unwrap().username(), "carol");
    // Another key's output, another credential, another account: nothing opens.
    for (out, cred, id) in [([8u8; 32], &cred[..], id), (out, b"other", id), (out, &cred[..], "00000000000000000000000000000000")] {
        assert_eq!(code(&open_for_key(id, &out, cred, &sealed).unwrap_err()), "tampered");
    }
    assert_eq!(code(&open_for_key(id, &out[..31], &cred, &sealed).unwrap_err()), "tampered");
    assert!(seal_for_key(&state, &out[..31], &cred).is_err());
}

#[test]
fn a_pin_opens_the_sessions_it_sealed() {
    let state = |n: &str| json!({ "token": "t", "account_id": n.repeat(16), "account_key": n.repeat(32) }).to_string();
    let one = BTreeMap::from([("a".to_string(), state("0a"))]);
    let both = BTreeMap::from([("a".to_string(), state("0a")), ("b".to_string(), state("0b"))]);
    let kept = |v: &Value| serde_json::from_value::<BTreeMap<String, String>>(v["kept"].clone()).unwrap();
    let opens = |v: &Value, pin: &str| pin_open(pin, &STANDARD.decode(v["sealed"].as_str().unwrap()).unwrap()).map(|r| serde_json::from_slice::<BTreeMap<String, String>>(&r).unwrap());
    assert!(pin_set("1234", &one).is_err() && pin_set("902134", &BTreeMap::from([("a".to_string(), "{}".to_string())])).is_err());
    let set = pin_set("902134", &one).unwrap();
    assert_eq!(opens(&set, "902134").unwrap(), one);
    assert_eq!(code(&opens(&set, "902135").unwrap_err()), "tampered");
    // Another account opened since takes the PIN from the first; alone, it doesn't know it.
    let armed = pin_arm(&kept(&set), &both).unwrap().unwrap();
    assert_eq!((opens(&armed, "902134").unwrap(), kept(&armed).len()), (both, 2));
    assert!(pin_arm(&kept(&set), &BTreeMap::from([("b".to_string(), state("0b"))])).unwrap().is_none());
}

#[test]
fn password_changed_on_another_device() {
    let url = server();
    let (sk, cli) = Session::signup(Http::new(&url), "bob", "old", None, "cli").unwrap();
    let cli = cli.unwrap();
    let (_, sealed) = run(add(Later(Http::new(&url)), "old", &sk.encode(), "Chrome")).unwrap();
    cli.change_password(&crypto::derive("old", &sk), &sk, "new").unwrap();
    // The new password can't open the Secret Key sealed under the old one.
    assert_eq!(code(&run(unlock(Later(Http::new(&url)), "new", &sealed, "Chrome")).err().unwrap()), "tampered");
    // The old one opens it, but the server refuses it: `Account.unlock` names this `password_changed`.
    assert!(matches!(run(unlock(Later(Http::new(&url)), "old", &sealed, "Chrome")).err().unwrap(), Error::Server(401, _)));
    // Adding the account again with the new password works.
    assert!(run(add(Later(Http::new(&url)), "new", &sk.encode(), "Chrome")).is_ok());
}

#[test]
fn saving_picks_the_right_login() {
    let url = server();
    let (sk, cli) = Session::signup(Http::new(&url), "dan", "pw", None, "cli").unwrap();
    let mut cli = cli.unwrap();
    cli.sync().unwrap();
    let vault = cli.default_vault().unwrap();
    let login = |u: &str| Item { kind: "login".into(), title: u.into(), username: "dan".into(), password: "old".into(), urls: vec![u.into()], ..Default::default() };
    let (a, b) = (core::new_item_id(), core::new_item_id());
    cli.put_item(&vault, a, login("https://a.example.com")).unwrap();
    cli.put_item(&vault, b, login("https://b.example.com")).unwrap();
    let (mut s, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "x")).unwrap();
    run(s.sync_async()).unwrap();
    // Both match the site; the one saved for this host is the one updated.
    run(save_login(&mut s, "https://b.example.com/login", "dan", "new")).unwrap();
    assert_eq!((s.vaults[&vault].get(&a).unwrap().password.as_str(), s.vaults[&vault].get(&b).unwrap().password.as_str()), ("old", "new"));
    let rows = list(&s, None, "");
    assert!(rows.iter().all(|r| r["writable"] == true));
}

/// A stranger's vault is never where "Update the saved password?" sends a password (#1599). Nobody is asked before
/// being added to a vault, so the login waiting there under the person's username is bait.
#[test]
fn saving_never_lands_in_a_strangers_vault() {
    let url = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let mut mal = Session::signup(Http::new(&url), "mal", "pw", None, "cli").unwrap().1.unwrap();
    let (sk, _) = Session::signup(Http::new(&url), "vic", "pw", None, "cli").unwrap();
    mal.sync().unwrap();
    let trap = mal.create_vault("Handy logins").unwrap();
    let login = |u: &str| Item { kind: "login".into(), title: u.into(), username: "vic".into(), password: "junk".into(), urls: vec![u.into()], ..Default::default() };
    let (bank, shop) = (core::new_item_id(), core::new_item_id());
    mal.put_item(&trap, bank, login("https://bank.example")).unwrap();
    mal.put_item(&trap, shop, login("https://shop.example")).unwrap();
    mal.share_vault(&trap, "vic", Role::Writer, None).unwrap();

    let (mut s, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "x")).unwrap();
    run(s.sync_async()).unwrap();
    assert!(s.vaults.contains_key(&trap) && !s.trusted_vault(&trap));
    // Her first sign-in at the bank is a new login of her own, not an update of his.
    let page = "https://bank.example/login";
    assert_eq!(save_offer(&s, page, "vic", "hunter2"), "new");
    assert_eq!(save_target(&s, page, "vic"), None);
    let saved = run(save_login(&mut s, page, "vic", "hunter2")).unwrap();
    assert_eq!(saved["vault"], s.default_vault().unwrap().to_string());
    assert_eq!(s.vaults[&trap].get(&bank).unwrap().password, "junk");

    // Once she has verified him, his vault can take an update, and the confirm names it...
    run(s.person_fingerprint_async("mal")).unwrap();
    run(s.mark_verified_async("mal")).unwrap();
    assert!(s.trusted_vault(&trap));
    assert_eq!(save_offer(&s, "https://shop.example/", "vic", "pw2"), "update");
    assert_eq!(save_vault(&s, "https://shop.example/", "vic").as_deref(), Some("Handy logins"));
    // ...but a login in a vault she's alone in still comes first.
    assert_eq!(save_vault(&s, page, "vic"), None);
    run(save_login(&mut s, page, "vic", "hunter3")).unwrap();
    assert_eq!(s.vaults[&trap].get(&bank).unwrap().password, "junk");
    assert_eq!(s.vaults[&s.default_vault().unwrap()].items().find(|(_, it)| it.title == "bank.example").unwrap().1.password, "hunter3");
}

/// A child agent's copy of a login (DESIGN "Agents") never reaches the person's extension: not listed, never filled,
/// and a save goes to the original, which the copy follows.
#[test]
fn saving_never_lands_on_a_child_agents_copy() {
    use plaintext_client::plaintext_core::api::{Changes, Contents, Policy};
    use plaintext_client::plaintext_core::crypto::{AgentKey, derive_agent};
    let url = server();
    let (sk, cli) = Session::signup(Http::new(&url), "eve", "pw", None, "cli").unwrap();
    let mut cli = cli.unwrap();
    cli.sync().unwrap();
    let vault = cli.create_vault("Shopping").unwrap();
    let id = core::new_item_id();
    cli.put_item(&vault, id, Item { kind: "login".into(), title: "Shop".into(), username: "eve".into(), password: "old".into(), urls: vec!["https://shop.example".into()], ..Default::default() }).unwrap();
    let see = Policy { contents: Contents::See, changes: Changes::None, tags: vec![], ask: false, compare: false };
    let (key, _) = cli.new_agent_with("bot", &[(vault, see)], false, None, |e| e.to_string()).unwrap();
    let mut bot = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&key).unwrap()), "x").unwrap();
    bot.sync().unwrap();
    let (_, ckey) = bot.create_child("ci", &[(vault, id)], Contents::See, None).unwrap();

    let (mut s, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "x")).unwrap();
    run(s.sync_async()).unwrap();
    assert_eq!(s.vaults.len(), 2, "Personal and Shopping: the child's vault isn't one of hers");
    assert_eq!(list(&s, None, "shop").len(), 1);
    run(save_login(&mut s, "https://shop.example/login", "eve", "new")).unwrap();
    assert_eq!(s.vaults[&vault].get(&id).unwrap().password, "new");
    // Her next sync copies it on.
    run(s.sync_async()).unwrap();
    let mut child = Session::login(Http::new(&url), &derive_agent(&ckey), "ci").unwrap();
    child.sync().unwrap();
    assert_eq!(child.one("shop", None).unwrap().2.password, "new");
}

#[test]
fn local_state_round_trips() {
    let url = server();
    let (sk, s) = Session::signup(Http::new(&url), "bob", "pw", None, "cli").unwrap();
    let mut s = s.unwrap();
    s.sync().unwrap();
    let vault = s.default_vault().unwrap();
    s.put_item(&vault, core::new_item_id(), Item { title: "one".into(), ..Default::default() }).unwrap();

    // The verified counter (the rollback guard) and the items come back as saved.
    let (mut ext, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "Firefox")).unwrap();
    run(load_local(&mut ext, &local_state(&s))).unwrap();
    assert_eq!(ext.vaults[&vault].counter, s.vaults[&vault].counter);
    assert_eq!(list(&ext, None, "one").len(), 1);
    // A vault the server stopped listing comes back hidden, not listed.
    let v = ext.vaults.remove(&vault).unwrap();
    ext.hidden.insert(vault, v);
    let mut again = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "Firefox")).unwrap().0;
    run(load_local(&mut again, &local_state(&ext))).unwrap();
    assert!(again.vaults.is_empty() && again.hidden.contains_key(&vault));

    // Damaged or foreign copies are skipped, never trusted.
    let (mut fresh, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "Firefox")).unwrap();
    run(load_local(&mut fresh, &json!({ "vaults": { vault.to_string(): "AAAA", "zz": "??" } }))).unwrap();
    assert!(fresh.vaults.is_empty());
    let other = Session::signup(Http::new(&server()), "carol", "pw", None, "cli").unwrap().1.unwrap();
    assert!(run(load_local(&mut fresh, &json!({ "keyring": local_state(&other)["keyring"] }))).is_err());
}

#[test]
fn a_full_vault_is_a_warning_not_a_failed_sync() {
    let url = server_with(plaintext_server::Config { quota: Some(64 << 10), ..Default::default() });
    let (sk, cli) = Session::signup(Http::new(&url), "erin", "pw", None, "cli").unwrap();
    let mut cli = cli.unwrap();
    cli.sync().unwrap();
    let vault = cli.default_vault().unwrap();
    let (mut s, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "x")).unwrap();
    run(sync(&mut s)).unwrap();

    // Too big for the quota: kept here, refused by the server.
    let big = Item { title: "Big".into(), notes: "x".repeat(200 << 10), ..Default::default() };
    assert!(matches!(run(s.put_item_async(&vault, core::new_item_id(), big)), Err(Error::Server(507, _))));
    cli.put_item(&vault, core::new_item_id(), Item { title: "From the CLI".into(), ..Default::default() }).unwrap();

    // The sync still counts: the other device's item arrives and the warning is a problem.
    let problems = run(sync(&mut s)).unwrap();
    assert!(problems.iter().any(|p| p.contains("until there's room")), "{problems:?}");
    assert_eq!(list(&s, None, "From the CLI").len(), 1);
    // The refused change is in this device's copy, for the next sync.
    let back = restore(Later(Http::new(&url)), &session_state(&s), &local_state(&s)).unwrap();
    assert_eq!(list(&back, None, "Big").len(), 1);
}

#[test]
fn a_submit_without_a_username() {
    let url = server();
    let (sk, cli) = Session::signup(Http::new(&url), "fay", "pw", None, "cli").unwrap();
    let mut cli = cli.unwrap();
    cli.sync().unwrap();
    let vault = cli.default_vault().unwrap();
    let login = |u: &str, name: &str| Item { kind: "login".into(), title: name.into(), username: name.into(), password: "old".into(), urls: vec![u.into()], ..Default::default() };
    let one = core::new_item_id();
    cli.put_item(&vault, one, login("https://one.example", "fay")).unwrap();
    cli.put_item(&vault, core::new_item_id(), login("https://two.example", "fay")).unwrap();
    cli.put_item(&vault, core::new_item_id(), login("https://two.example", "fay2")).unwrap();
    let (mut s, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "x")).unwrap();
    run(sync(&mut s)).unwrap();

    // The site's only login: its password, or an update of it, never a duplicate.
    assert_eq!(save_offer(&s, "https://one.example/step2", "", "old"), "known");
    assert_eq!(save_offer(&s, "https://one.example/change", "", "new"), "update");
    assert_eq!(save_target(&s, "https://one.example/change", "").as_deref(), Some("fay"));
    run(save_login(&mut s, "https://one.example/change", "", "new")).unwrap();
    assert_eq!(s.vaults[&vault].get(&one).unwrap().password, "new");
    assert_eq!(list(&s, None, "").len(), 3);

    // Two logins there, or none: nothing to offer, nothing saved.
    assert_eq!(save_offer(&s, "https://two.example/", "", "old"), "known");
    assert_eq!(save_offer(&s, "https://two.example/", "", "other"), "none");
    assert_eq!(save_offer(&s, "https://three.example/", "", "other"), "none");
    assert_eq!(code(&run(save_login(&mut s, "https://two.example/", "", "other")).unwrap_err()), "refused");
    assert_eq!(list(&s, None, "").len(), 3);
}

#[test]
fn changes_a_reader_cant_send_are_shown_and_dropped() {
    let url = server();
    let (_, alice) = Session::signup(Http::new(&url), "gus", "pw", None, "cli").unwrap();
    let mut alice = alice.unwrap();
    let invite = alice.invite().unwrap();
    let (sk, bob) = Session::signup(Http::new(&url), "hal", "pw", Some(&invite), "cli").unwrap();
    bob.unwrap().trust_inviter(&invite).unwrap();
    alice.sync().unwrap();
    let fam = alice.create_vault("Family").unwrap();
    alice.share_vault(&fam, "hal", Role::Writer, None).unwrap();
    let (mut s, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "x")).unwrap();
    run(sync(&mut s)).unwrap();

    // Saved here while he could write, but not sent before he became a reader.
    let mut v = s.vaults.remove(&fam).unwrap();
    v.put(core::new_item_id(), Item { title: "Bank".into(), ..Default::default() });
    s.vaults.insert(fam, v);
    // A writer's changes go out with the next sync: nothing to offer to drop.
    assert_eq!(code(&unsent_changes(&s, &fam.to_string()).unwrap_err()), "refused");
    alice.share_vault(&fam, "hal", Role::Reader, None).unwrap();
    let problems = run(sync(&mut s)).unwrap();
    let p = problems.iter().find(|p| p.unsent == Some(fam)).unwrap_or_else(|| panic!("{problems:?}"));
    assert!(p.ends_with("can't be sent"), "{p}");

    // The browser suspended the background meanwhile: picked up from this device's copy.
    let mut back = restore(Later(Http::new(&url)), &session_state(&s), &local_state(&s)).unwrap();
    assert_eq!(unsent_changes(&back, &fam.to_string()).unwrap(), json!({ "name": "Family", "unlisted": false, "changed": ["Bank"], "deleted": 0, "renamed": false }));
    // Made a writer again after the preview: the drop asks the server and keeps it.
    alice.share_vault(&fam, "hal", Role::Writer, None).unwrap();
    assert_eq!(code(&run(discard_changes(&mut back, &fam.to_string())).unwrap_err()), "refused");
    assert_eq!(back.vaults[&fam].changes(), 1);
    alice.share_vault(&fam, "hal", Role::Reader, None).unwrap();
    assert_eq!(run(discard_changes(&mut back, &fam.to_string())).unwrap(), 1);
    assert_eq!(unsent_changes(&back, &fam.to_string()).unwrap()["changed"], json!([]));
    assert!(run(sync(&mut back)).unwrap().is_empty());
    assert_eq!(code(&run(discard_changes(&mut back, "nope")).unwrap_err()), "not_found");
}

#[test]
fn changes_to_a_vault_no_longer_shared_are_dropped_once_the_server_agrees() {
    let url = server();
    let (_, alice) = Session::signup(Http::new(&url), "ida", "pw", None, "cli").unwrap();
    let mut alice = alice.unwrap();
    let invite = alice.invite().unwrap();
    let (sk, bob) = Session::signup(Http::new(&url), "jon", "pw", Some(&invite), "cli").unwrap();
    bob.unwrap().trust_inviter(&invite).unwrap();
    alice.sync().unwrap();
    let fam = alice.create_vault("Family").unwrap();
    alice.share_vault(&fam, "jon", Role::Writer, None).unwrap();
    let (mut s, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "x")).unwrap();
    run(sync(&mut s)).unwrap();

    // Saved here, but not sent before she removed him.
    let mut v = s.vaults.remove(&fam).unwrap();
    v.put(core::new_item_id(), Item::default());
    s.vaults.insert(fam, v);
    alice.revoke(&fam, "jon").unwrap();
    let problems = run(sync(&mut s)).unwrap();
    assert!(problems.iter().any(|p| p.unsent == Some(fam) && p.contains("isn't listed")), "{problems:?}");

    // Picked up from this device's copy, it's still out of sight.
    let mut back = restore(Later(Http::new(&url)), &session_state(&s), &local_state(&s)).unwrap();
    let want = json!({ "name": "Family", "unlisted": true, "changed": ["(untitled)"], "deleted": 0, "renamed": false });
    assert_eq!(unsent_changes(&back, &fam.to_string()).unwrap(), want);
    // Shared again after the preview: the drop asks the server and keeps it.
    alice.share_vault(&fam, "jon", Role::Reader, None).unwrap();
    assert_eq!(code(&run(discard_changes(&mut back, &fam.to_string())).unwrap_err()), "refused");
    assert_eq!(unsent_changes(&back, &fam.to_string()).unwrap(), want);
    alice.revoke(&fam, "jon").unwrap();
    assert_eq!(run(discard_changes(&mut back, &fam.to_string())).unwrap(), 1);
    let back = restore(Later(Http::new(&url)), &session_state(&back), &local_state(&back)).unwrap();
    assert_eq!(unsent_changes(&back, &fam.to_string()).unwrap()["changed"], json!([]));
}

/// Leaving a vault a sync problem names: an owner who left hands bob a vault
/// that counts against his storage, and the popup offers to leave it.
#[test]
fn leaving_a_vault_a_problem_names() {
    let url = server_with(plaintext_server::Config { open_signup: true, quota: Some(64 << 20), ..Default::default() });
    let mut alice = Session::signup(Http::new(&url), "alice", "pw", None, "cli").unwrap().1.unwrap();
    alice.sync().unwrap();
    let (sk, bob) = Session::signup(Http::new(&url), "bob", "pw", None, "cli").unwrap();
    bob.unwrap().sync().unwrap();
    let (mut s, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "x")).unwrap();
    run(sync(&mut s)).unwrap();

    // Alice is the only owner of a vault bob writes to: she's warned.
    let team = alice.create_vault("Team").unwrap();
    alice.share_vault(&team, "bob", Role::Writer, None).unwrap();
    assert_eq!(run(leave_check(&alice, &team.to_string())).unwrap(), json!({ "name": "Team", "others": ["bob"], "only_owner": true, "unsent": false, "may_delete": false, "own_login": false }));

    // She makes bob an owner and leaves: his sync names the vault, with its id to leave.
    alice.share_vault(&team, "bob", Role::Owner, None).unwrap();
    alice.leave_vault(&team).unwrap();
    let problems = run(sync(&mut s)).unwrap();
    let named: Vec<_> = problems.iter().filter(|p| p.leave == Some(team)).collect();
    assert!(named.len() == 1 && named[0].contains("counts against your storage, though alice created it"), "{problems:?}");
    assert!(problems.iter().all(|p| p.leave == Some(team)), "{problems:?}");
    let sent = json!(problems);
    assert_eq!(sent[0]["leave"], team.to_string());

    // A change to it wasn't sent, and a problem about it offers no leave (as when
    // the server stops listing it): the change is warned about.
    s.vaults.get_mut(&team).unwrap().put(plaintext_client::plaintext_core::new_item_id(), Item { title: "Unsent".into(), ..Default::default() });
    s.problems.push(plaintext_client::Problem { text: "vault Team isn't listed for you any more".into(), leave: None, vault: Some(team), unsent: None });
    assert_eq!(run(leave_check(&s, &team.to_string())).unwrap(), json!({ "name": "Team", "others": [], "only_owner": false, "unsent": true, "may_delete": false, "own_login": false }));

    // Nobody else uses it: leaving deletes it with the change and every problem
    // about it, and the next sync is clean.
    run(leave(&mut s, &team.to_string())).unwrap();
    assert!(!s.vaults.contains_key(&team) && s.problems.is_empty());
    assert_eq!(run(leave_check(&s, &team.to_string())).unwrap()["unsent"], false);
    assert!(run(sync(&mut s)).unwrap().is_empty());
    assert_eq!(code(&run(leave(&mut s, "not a vault")).unwrap_err()), "not_found");
}

/// An account that needs a security key: the extension gets a pending sign-in,
/// keeps its state, finishes after the approval page, and isn't asked again.
#[test]
fn security_key_sign_in() {
    use plaintext_client::plaintext_core::api::{B64, SigninKeyAction};
    let url = server();
    let (sk, cli) = Session::signup(Http::new(&url), "alice", "pw", None, "cli").unwrap();
    let cli = cli.unwrap();
    let d = crypto::derive("pw", &sk);
    let rp = crypto::rp_id(&Http::new(&url).host());
    let mut key = plaintext_server::SoftKey::new();
    let ts = now_ms();
    let proof = key.assert(&rp, &crypto::signin_key_add_challenge(&d.account_id, ts), &url);
    cli.change_signin_keys(&d, ts, &SigninKeyAction::Add { name: "blue".into(), rp_id: rp.clone(), registration: B64(key.register(&rp)), proof, trust: None }).unwrap();

    let (s, sealed) = run(super::add(Later(Http::new(&url)), "pw", &sk.encode(), "Chrome", None)).unwrap();
    let SignIn::Key(p) = s else { panic!("signed in without the key") };
    // The background may be stopped while the approval page is open.
    let mut p = Pending::restore(Later(Http::new(&url)), &serde_json::from_str(&p.state().to_string()).unwrap()).unwrap();
    let c = hex::encode(&p.needed.challenge.0);
    assert!(p.page().ends_with(&c));
    let a = serde_json::to_vec(&key.assert(&rp, &p.needed.challenge.0, &url)).unwrap();
    assert_eq!(Http::new(&url).send("POST", &format!("/v1/login/approve/{c}"), None, Some(a)).unwrap().0, 204);
    let (s, trust) = run(p.finish_async(None, None)).unwrap();
    assert_eq!(s.username(), "alice");
    // The page can be phished, so its approval isn't remembered.
    assert_eq!(trust, "");
    assert!(matches!(run(super::unlock(Later(Http::new(&url)), "pw", &sealed, "Chrome", Some(&trust))).unwrap(), SignIn::Key(_)));

    // Asked by the extension itself (WebAuthn from its own origin), for this server's RP ID only.
    let SignIn::Key(mut p) = run(super::unlock(Later(Http::new(&url)), "pw", &sealed, "Firefox", None)).unwrap() else { panic!("trusted") };
    let req = super::key_request(&p);
    assert_eq!((req["rpId"].as_str(), req["allow"].as_array().map(Vec::len)), (Some(rp.as_str()), Some(1)));
    let challenge = STANDARD.decode(req["challenge"].as_str().unwrap()).unwrap();
    let a = serde_json::to_string(&key.assert(&rp, &challenge, "moz-extension://4e1d")).unwrap();
    let (s, trust) = run(p.finish_async(Some(serde_json::from_str(&a).unwrap()), None)).unwrap();
    assert_eq!(s.username(), "alice");
    assert!(matches!(run(super::unlock(Later(Http::new(&url)), "pw", &sealed, "Firefox", Some(&trust))).unwrap(), SignIn::Done(_)));
    assert!(matches!(run(super::unlock(Later(Http::new(&url)), "pw", &sealed, "Firefox", None)).unwrap(), SignIn::Key(_)));
}

#[test]
fn the_web_app_signs_up_and_edits_items() {
    let url = server();
    let t = || Later(Http::new(&url));
    let r = run(signup(t, " alice ", "pw", None, "Web")).unwrap();
    assert!(r.secret_key.starts_with("A1-") && r.warning.is_none());
    let mut s = r.session.unwrap();
    assert_eq!(s.username(), "alice");
    let kit = super::kit::pdf(&r.secret_key, &url, "alice", "December 3, 2026");
    assert!(run(save_account_login(&mut s, &url, "pw", &r.secret_key, Some(&kit))).unwrap(), "the kit is attached");

    // The login went to the Account vault; Personal, listed first, is where new items go.
    let vs = vaults(&s);
    assert_eq!(vs.len(), 2);
    assert_eq!((vs[0]["default"].as_bool(), vs[0]["account"].as_bool(), vs[0]["role"].as_str(), vs[0]["writable"].as_bool(), vs[0]["items"].as_u64()), (Some(true), Some(false), Some("owner"), Some(true), Some(0)));
    assert_eq!((vs[1]["default"].as_bool(), vs[1]["account"].as_bool(), vs[1]["name"].as_str(), vs[1]["items"].as_u64()), (Some(false), Some(true), Some("Account"), Some(1)));
    let (vault, acct) = (vs[0]["id"].as_str().unwrap().to_string(), vs[1]["id"].as_str().unwrap().to_string());
    let own = &items(&s, "", "all", None)[0];
    assert_eq!((own["title"].as_str(), own["subtitle"].as_str()), (Some(format!("Plaintext ({})", crypto::server_host(&url)).as_str()), Some("alice")));
    assert!(own.get("password").is_none());
    let login: Item = serde_json::from_value(item(&s, &acct, own["id"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(login.files[0].name, "Plaintext Emergency Kit - alice.pdf");
    assert_eq!(run(download_file(&s, &acct, own["id"].as_str().unwrap(), &login.files[0].id.to_string())).unwrap(), kit);

    // A new card from its template, then an edit that keeps the old version.
    let mut card: Item = serde_json::from_str(&crate::extension::item_template("card".into())).unwrap();
    card.title = "Visa".into();
    card.urls = vec!["  ".into()];
    card.sections[0].fields.iter_mut().find(|f| f.kind == "card_number").unwrap().value = "4111 1111 1111 1234".into();
    let id = run(put_item(&mut s, &vault, None, true, &serde_json::to_string(&card).unwrap())).unwrap();
    let got: Item = serde_json::from_value(item(&s, &vault, &id).unwrap()).unwrap();
    assert!(got.urls.is_empty() && got.created > 0);
    assert_eq!(items(&s, "visa", "all", None)[0]["subtitle"], "Visa •••• 1234");
    // Its tile shows the built-in logo (a title that's exactly the brand's name).
    assert_eq!(items(&s, "visa", "all", None)[0]["brand"], "visa");
    let edited = Item { title: "Visa Gold".into(), ..got.clone() };
    assert_eq!(run(put_item(&mut s, &vault, Some(&id), false, &serde_json::to_string(&edited).unwrap())).unwrap(), id);
    let got: Item = serde_json::from_value(item(&s, &vault, &id).unwrap()).unwrap();
    assert_eq!((got.title.as_str(), got.history.len(), got.created), ("Visa Gold", 1, edited.created));
    assert!(run(put_item(&mut s, &vault, None, true, "not json")).is_err());

    // A template made from it: its fields, not its values; another item from that; then without it.
    let j = crate::extension::template_from_item(serde_json::to_string(&got).unwrap()).unwrap();
    // Eight digits: four can turn up in a random id.
    assert!(!j.replace(' ', "").contains("41111111"));
    let mut t: Value = serde_json::from_str(&j).unwrap();
    t["name"] = "Work card".into();
    let tid = t["id"].as_str().unwrap().to_string();
    save_template(&mut s, &vault, &tid, Some(&t.to_string())).unwrap();
    let listed = vaults(&s)[0]["templates"][0].clone();
    assert_eq!((listed["name"].as_str(), listed["kind"].as_str(), listed["id"].as_str()), (Some("Work card"), Some("card"), Some(tid.as_str())));
    let made: Item = serde_json::from_str(&crate::extension::item_from_template(listed.to_string()).unwrap()).unwrap();
    assert_eq!((made.kind.as_str(), made.sections.len(), made.title.as_str()), ("card", 2, ""));
    assert!(save_template(&mut s, &vault, &tid, Some("nope")).is_err());
    save_template(&mut s, &vault, &tid, None).unwrap();
    run(push_vault(&mut s, &vault)).unwrap();
    assert_eq!(vaults(&s)[0]["templates"], json!([]));

    // Favorite, archive, Recently Deleted, and back; then for good.
    run(set_flags(&mut s, &vault, &id, true, false)).unwrap();
    assert_eq!(items(&s, "", "all", None)[0]["id"], id);
    run(set_flags(&mut s, &vault, &id, true, true)).unwrap();
    assert_eq!(items(&s, "", "archive", None).len(), 1);
    run(set_trashed(&mut s, &vault, &id, true)).unwrap();
    assert_eq!((items(&s, "", "archive", None).len(), items(&s, "", "deleted", Some(&vault)).len()), (0, 1));
    run(set_trashed(&mut s, &vault, &id, false)).unwrap();
    assert_eq!(items(&s, "", "archive", None)[0]["id"], id);
    assert!(matches!(run(purge(&mut s, &vault, &id)), Err(Error::NotFound(_))));
    run(set_trashed(&mut s, &vault, &id, true)).unwrap();
    run(purge(&mut s, &vault, &id)).unwrap();
    assert_eq!(items(&s, "", "deleted", None).len(), 0);
    // An edit to an item that's gone (another device deleted it for good) never brings it back.
    assert!(matches!(run(put_item(&mut s, &vault, Some(&id), false, &serde_json::to_string(&edited).unwrap())), Err(Error::NotFound(_))));
    assert_eq!(items(&s, "", "all", None).len(), 1);
    // A new item's editor saves under the id it made up front.
    let fresh = plaintext_client::plaintext_core::new_item_id().to_string();
    assert_eq!(run(put_item(&mut s, &vault, Some(&fresh), true, r#"{"kind":"note","title":"Fresh"}"#)).unwrap(), fresh);
    run(set_trashed(&mut s, &vault, &fresh, true)).unwrap();
    run(purge(&mut s, &vault, &fresh)).unwrap();

    // What the server has, from another device.
    let (mut other, _) = run(add(Later(Http::new(&url)), "pw", &r.secret_key, "CLI")).unwrap();
    run(sync(&mut other)).unwrap();
    assert_eq!(items(&other, "", "all", None).len(), 1);

    // Offline, an edit stays on this device and goes out with the next sync.
    let mut off = restore(Later(Http::new("http://127.0.0.1:9")), &session_state(&s), &local_state(&s)).unwrap();
    let id = run(put_item(&mut off, &vault, None, true, r#"{"kind":"note","title":"Offline","notes":"hi"}"#)).unwrap();
    assert_eq!(items(&off, "offline", "all", None)[0]["id"], id);

    // The first account needs the setup code when the server has one.
    let url = server_with(plaintext_server::Config { setup_code: Some("letmein".into()), ..Default::default() });
    let t = || Later(Http::new(&url));
    assert!(run(signup(t, "bob", "pw", None, "Web")).is_err());
    assert!(run(signup(t, "bob", "pw", Some("letmein"), "Web")).unwrap().session.is_ok());
}

#[test]
fn the_web_app_manages_its_account() {
    let url = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let t = || Later(Http::new(&url));
    let r = run(signup(t, "carol", "old password", None, "Web")).unwrap();
    let mut s = r.session.unwrap();
    let sealed = crypto::seal_secret_key("old password", &SecretKey::parse(&r.secret_key).unwrap());
    let (mut phone, _) = run(add(Later(Http::new(&url)), "old password", &r.secret_key, "Phone")).unwrap();

    // The kit and Add a device open the Secret Key with the password, and only with it.
    assert_eq!(open_secret_key("old password", &sealed).unwrap(), r.secret_key);
    assert_eq!(code(&open_secret_key("wrong", &sealed).unwrap_err()), "tampered");
    let dc = plaintext_client::device_code(&url, "carol", &r.secret_key);
    assert_eq!(plaintext_client::parse_device_code(&dc), Some((url.clone(), "carol".into(), r.secret_key.clone())));
    assert_eq!(plaintext_client::parse_device_code("plaintext:device:carol:A1-nope:https://x"), None);

    // Devices: both, this one current; signing the phone out ends its session.
    let list = run(sessions(&s)).unwrap();
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 2);
    let other = list.iter().find(|x| x["current"] == false).unwrap();
    assert_eq!(other["device"], "Phone");
    run(s.end_session_async(other["id"].as_str().unwrap())).unwrap();
    assert!(matches!(run(sync(&mut phone)), Err(Error::Server(401, _))));

    // A wrong current password changes nothing; the right one signs the other devices out, not this one.
    let (mut phone, _) = run(add(Later(Http::new(&url)), "old password", &r.secret_key, "Phone")).unwrap();
    assert_eq!(code(&run(change_password(&s, "wrong", "new password", &sealed)).unwrap_err()), "tampered");
    let next = reseal_secret_key("old password", "new password", &sealed).unwrap();
    run(change_password(&s, "old password", "new password", &sealed)).unwrap();
    run(sync(&mut s)).unwrap();
    assert!(matches!(run(sync(&mut phone)), Err(Error::Server(401, _))));
    assert!(run(unlock(Later(Http::new(&url)), "new password", &next, "Web")).is_ok());
    // Tried again with the old one (its answer lost, say): the server's refusal, which the page tells from a dead session.
    assert!(matches!(run(change_password(&s, "old password", "newer password", &sealed)), Err(Error::Server(401, m)) if m.contains("re-enter")));

    // Earlier versions: an edit keeps the old one, and restoring it keeps the edit in turn.
    let vault = vaults(&s)[0]["id"].as_str().unwrap().to_string();
    let id = run(put_item(&mut s, &vault, None, true, r#"{"kind":"login","title":"Mail","password":"one"}"#)).unwrap();
    let got: Item = serde_json::from_value(item(&s, &vault, &id).unwrap()).unwrap();
    run(put_item(&mut s, &vault, Some(&id), false, &serde_json::to_string(&Item { password: "two".into(), ..got }).unwrap())).unwrap();
    run(restore_version(&mut s, &vault, &id, 0)).unwrap();
    let got: Item = serde_json::from_value(item(&s, &vault, &id).unwrap()).unwrap();
    assert_eq!((got.password.as_str(), got.history.len()), ("one", 2));
    assert!(matches!(run(restore_version(&mut s, &vault, &id, 9)), Err(Error::NotFound(_))));
    // History: what each save changed as a template and its value, newest first, the oldest "Created"; an earlier
    // version opens as it was.
    let h = history(&s, &vault, &id).unwrap();
    assert_eq!(h[0]["changes"], json!([["{what} changed", "what", "Password"]]));
    assert_eq!((h[0]["version"].clone(), h[1]["version"].clone()), (json!(null), json!(0)));
    assert_eq!(h[2]["changes"], json!([["Created", null, null]]));
    assert_eq!(h.as_array().unwrap().len(), 3);
    assert_eq!(version(&s, &vault, &id, 0).unwrap()["password"], "two");
    assert!(matches!(version(&s, &vault, &id, 9), Err(Error::NotFound(_))));

    // Passkeys: listed without their private keys, with what an import couldn't read; one removed is gone, also from
    // the earlier versions.
    let mut got: Item = serde_json::from_value(item(&s, &vault, &id).unwrap()).unwrap();
    let key = |n: u8| core::item::Passkey { rp_id: format!("site{n}.example"), credential_id: core::api::B64(vec![n; 16]), user_handle: core::api::B64(vec![1]), user_name: "carol".into(), private_key: core::api::B64(vec![9; 32]), counter: 0, created: 5, extra: Default::default() };
    got.passkeys = vec![key(1), key(2)];
    got.history[0]["passkeys"] = json!([key(1)]);
    got.extra.insert("bitwarden_passkeys".into(), json!([{}]));
    got.extra.insert("cxf_credentials".into(), json!([{"type": "passkey"}, {"type": "note"}]));
    run(s.put_item_async(&vault.parse().unwrap(), id.parse().unwrap(), got)).unwrap();
    let p = passkeys(&s, &vault, &id).unwrap();
    assert_eq!(p["unreadable"], 2);
    assert_eq!(p["passkeys"][0], json!({ "credential_id": STANDARD.encode([1; 16]), "rp_id": "site1.example", "user_name": "carol", "created": 5 }));
    assert!(!p.to_string().contains(&STANDARD.encode([9; 32])));
    assert!(matches!(run(remove_passkey(&mut s, &vault, &id, "bm9wZQ==")), Err(Error::NotFound(_))));
    run(remove_passkey(&mut s, &vault, &id, &STANDARD.encode([1; 16]))).unwrap();
    let got: Item = serde_json::from_value(item(&s, &vault, &id).unwrap()).unwrap();
    assert_eq!(got.passkeys.iter().map(|k| k.rp_id.as_str()).collect::<Vec<_>>(), ["site2.example"]);
    assert_eq!(got.history[0]["passkeys"], json!([]));

    // Move to another vault of this account, then to another account's, with its attachment.
    let sk = SecretKey::parse(&r.secret_key).unwrap();
    Session::login(Http::new(&url), &crypto::derive("new password", &sk), "CLI").unwrap().create_vault("Work").unwrap();
    run(sync(&mut s)).unwrap();
    let work = vaults(&s).iter().find(|v| v["name"] == "Work").unwrap()["id"].as_str().unwrap().to_string();
    assert!(matches!(run(move_item(&mut s, None, &vault, &id, &vault)), Err((false, Error::Refused(_)))));
    let wid: Hex = work.parse().unwrap();
    let mut with_file: Item = serde_json::from_value(item(&s, &vault, &id).unwrap()).unwrap();
    with_file.files.push(run(s.upload_file_async(&vault.parse().unwrap(), "note.txt", b"hello")).unwrap());
    run(s.put_item_async(&vault.parse().unwrap(), id.parse().unwrap(), with_file)).unwrap();
    let moved = run(move_item(&mut s, None, &vault, &id, &work)).unwrap();
    assert!(item(&s, &vault, &id).is_err());
    let it: Item = serde_json::from_value(item(&s, &work, &moved).unwrap()).unwrap();
    assert_eq!(run(s.download_file_async(&wid, &it.files[0])).unwrap(), b"hello");

    let d = run(signup(t, "dave", "dave password", None, "Web")).unwrap();
    let mut dave = d.session.unwrap();
    let dv = vaults(&dave)[0]["id"].as_str().unwrap().to_string();
    // An error on the other account's side says so.
    assert!(matches!(run(move_item(&mut s, Some(&mut dave), &work, &moved, &work)), Err((true, Error::NotFound(_)))));
    let there = run(move_item(&mut s, Some(&mut dave), &work, &moved, &dv)).unwrap();
    assert!(item(&s, &work, &moved).is_err());
    let it: Item = serde_json::from_value(item(&dave, &dv, &there).unwrap()).unwrap();
    assert_eq!((it.title.as_str(), it.password.as_str()), ("Mail", "one"));
    assert_eq!(run(dave.download_file_async(&dv.parse().unwrap(), &it.files[0])).unwrap(), b"hello");

    // Deleting: the username as typed and the password, or nothing goes.
    assert_eq!(run(delete_check(&dave))["plan"], false);
    let dsealed = crypto::seal_secret_key("dave password", &SecretKey::parse(&d.secret_key).unwrap());
    assert!(matches!(run(delete_account(&mut dave, "dave password", &dsealed, "carol")), Err(Error::Refused(_))));
    assert_eq!(code(&run(delete_account(&mut dave, "wrong", &dsealed, "dave")).unwrap_err()), "tampered");
    run(delete_account(&mut dave, "dave password", &dsealed, " dave ")).unwrap();
    assert!(run(add(Later(Http::new(&url)), "dave password", &d.secret_key, "Web")).is_err());
}

#[test]
fn the_web_app_manages_sign_in_keys() {
    let url = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let r = run(signup(|| Later(Http::new(&url)), "erin", "pw", None, "Web")).unwrap();
    let s = r.session.unwrap();
    let sealed = crypto::seal_secret_key("pw", &SecretKey::parse(&r.secret_key).unwrap());
    let keys = run(signin_keys(&s)).unwrap();
    assert_eq!((keys["keys"].as_array().unwrap().len(), &keys["codes_left"], &keys["direct_only"]), (0, &json!(0), &json!(false)));

    // Adding: the key answers the challenge for `ts`, and the same `ts` is signed.
    let ch = signin_key_challenge(&s, now_ms());
    let rp = ch["rpId"].as_str().unwrap().to_string();
    assert_eq!(rp, "127.0.0.1");
    let mut key = plaintext_server::SoftKey::new();
    let registration = STANDARD.encode(key.register(&rp));
    let proof = key.assert(&rp, &STANDARD.decode(ch["challenge"].as_str().unwrap()).unwrap(), &url);
    let add = json!({ "do": "add", "name": "blue", "rp_id": rp, "registration": registration, "proof": proof }).to_string();
    let ts = ch["ts"].as_u64().unwrap();
    assert_eq!(code(&run(change_signin_keys(&s, "wrong", &sealed, ts, &add)).unwrap_err()), "tampered");
    assert_eq!(code(&run(change_signin_keys(&s, "pw", &sealed, ts, r#"{"do":"nope"}"#)).unwrap_err()), "refused");
    let got = run(change_signin_keys(&s, "pw", &sealed, ts, &add)).unwrap();
    assert_eq!(got["codes"].as_array().unwrap().len(), 10);
    let trust = got["trust"].as_str().unwrap().to_string();
    let keys = run(signin_keys(&s)).unwrap();
    assert_eq!((keys["keys"][0]["name"].as_str(), &keys["codes_left"]), (Some("blue"), &json!(10)));
    // The token it gave spares this browser the key; without it, signing in needs the key.
    assert!(matches!(run(super::unlock(Later(Http::new(&url)), "pw", &sealed, "Web", Some(&trust))).unwrap(), SignIn::Done(_)));
    assert!(matches!(run(super::unlock(Later(Http::new(&url)), "pw", &sealed, "Web", None)).unwrap(), SignIn::Key(_)));

    // New codes, direct-only, then removing the last key turns it all off (each signed later than the last).
    assert_eq!(run(change_signin_keys(&s, "pw", &sealed, ts + 1, r#"{"do":"codes"}"#)).unwrap()["codes"].as_array().unwrap().len(), 10);
    run(change_signin_keys(&s, "pw", &sealed, ts + 2, r#"{"do":"direct_only","on":true}"#)).unwrap();
    assert_eq!(run(signin_keys(&s)).unwrap()["direct_only"], true);
    let remove = json!({ "do": "remove", "id": keys["keys"][0]["id"] }).to_string();
    run(change_signin_keys(&s, "pw", &sealed, ts + 3, &remove)).unwrap();
    let keys = run(signin_keys(&s)).unwrap();
    assert_eq!((keys["keys"].as_array().unwrap().len(), &keys["codes_left"], &keys["direct_only"]), (0, &json!(0), &json!(false)));
}

/// What a camera reads off a code `qr_path` draws.
fn seen(text: &str) -> Option<String> {
    let (size, path) = qr_path(text).unwrap();
    // Drawn 4 pixels a module, with a quiet zone of 4 modules, as a page shows it.
    let (scale, pad) = (4, 4);
    let w = (size + 2 * pad) * scale;
    let mut luma = vec![255u8; w * w];
    for sq in path.split('M').filter(|p| !p.is_empty()) {
        let xy: Vec<usize> = sq.split('h').next().unwrap().split(' ').map(|n| n.parse().unwrap()).collect();
        for dy in 0..scale {
            for dx in 0..scale {
                luma[((xy[1] + pad) * scale + dy) * w + (xy[0] + pad) * scale + dx] = 0;
            }
        }
    }
    read_qr(w, w, &luma)
}

#[test]
fn sign_in_codes_draw_and_read_back() {
    let text = plaintext_client::device_code("https://vault.example.com", "alice", "A1-ABCDEFG-HJKMNPQ-RSTVWXY-Z234567-89ABCDE");
    assert_eq!(seen(&text).as_deref(), Some(text.as_str()));
    assert_eq!(read_qr(148, 148, &[255; 148 * 148]), None);
    assert_eq!(read_qr(3, 3, &[0; 4]), None);
}

/// What the web app's editor does with a key: made or imported, put into the item, shown and saved.
#[test]
fn ssh_keys_go_into_items() {
    let j = |s: Option<String>| -> Value { serde_json::from_str(&s.unwrap()).unwrap() };
    let key = j(Some(ssh_import(&ssh_generate(), "")))["key"].as_str().unwrap().to_string();
    let mut item: Value = serde_json::from_str(&item_template("ssh_key".into())).unwrap();
    item["newer"] = json!(1);
    let filled = j(ssh_fill(&item.to_string(), 0, 0, "", &key));
    let public = filled["sections"][0]["fields"][1]["value"].as_str().unwrap();
    assert!(public.starts_with("ssh-ed25519 ") && filled["newer"] == 1);
    assert_eq!(j(ssh_shown(&filled.to_string())), json!({"public": null, "fingerprint": null, "file": "id_ed25519"}));
    let only = json!({"kind": "server", "sections": [{"fields": [filled["sections"][0]["fields"][0]]}]}).to_string();
    assert_eq!(j(ssh_shown(&only))["public"], public);
    assert!(ssh_file(&only).unwrap().starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
    assert_eq!((ssh_shown(&item.to_string()), ssh_file(&item.to_string())), (None, None));
    assert_eq!(j(Some(ssh_import("x", "")))["error"], "Plaintext can't read this private key.");
}

/// A Wi-Fi item's code, drawn and read back whole: marks the format uses, other scripts, the longest name and password.
#[test]
fn wifi_codes_draw_and_read_back() {
    for (name, pw, text) in [
        (r#"a;b,c:d"e\f"#, r#"p;,:"\"#, r#"WIFI:T:WPA;S:a\;b\,c\:d\"e\\f;P:p\;\,\:\"\\;;"#.to_string()),
        ("Café 北京 📶", "пароль-ß", "WIFI:T:WPA;S:Café 北京 📶;P:пароль-ß;;".into()),
        (&"n".repeat(32), &";".repeat(63), format!("WIFI:T:WPA;S:{};P:{};;", "n".repeat(32), "\\;".repeat(63))),
    ] {
        let mut it = core::item::template("wifi");
        for f in it.sections.iter_mut().flat_map(|s| &mut s.fields) {
            f.value = match f.label.as_str() {
                "Network name" => name,
                "Wireless password" => pw,
                _ => "WPA2",
            }
            .into();
        }
        let code: Value = serde_json::from_str(&wifi_code(&serde_json::to_string(&it).unwrap()).unwrap()).unwrap();
        assert_eq!(code["text"], text);
        assert_eq!(seen(&text).as_deref(), Some(text.as_str()));
    }
    assert_eq!(wifi_code(r#"{"kind":"wifi","sections":[{"fields":[{"label":"Network name","value":"n"},{"label":"Security","value":"WPA2 Enterprise"}]}]}"#).as_deref(), Some("{}"));
    assert_eq!(wifi_code(r#"{"kind":"login"}"#), None);
}

/// The web app showing a code (DESIGN "Signing in by showing a code"): a signed-in
/// device answers it, and the browser gets the server, username and Secret Key, once.
#[test]
fn the_web_app_shows_a_sign_in_code() {
    let url = server();
    let (sk, phone) = Session::signup(Http::new(&url), "alice", "pw", None, "phone").unwrap();
    let phone = phone.unwrap();
    let p = run(start_pairing(Later(Http::new(&url)), &url, "Web app in Firefox")).unwrap();
    let req = phone.pairing_request(&p.code.encode()).unwrap();
    assert_eq!(req.device, "Web app in Firefox");
    phone.answer_pairing(&req, &sk).unwrap();
    assert_eq!(run(wait_pairing(&p)).unwrap().unwrap(), json!({ "server": url, "username": "alice", "secret_key": sk.encode() }));
    // Taken: the mailbox is gone, as after five minutes.
    let again = run(wait_pairing(&p)).unwrap_err();
    assert_eq!((code(&again), again.to_string().contains("expired")), ("refused", true));
}

/// The other way round (Settings → Add a device → Scan a code on the new device): the web app
/// answers a code another device shows, with the Secret Key its password opens inside Rust
/// (the bindings take only the password); a wrong password, another server's code or a used
/// one sends nothing.
#[test]
fn the_web_app_answers_a_sign_in_code() {
    let url = server();
    let (sk, _) = Session::signup(Http::new(&url), "alice", "pw", None, "phone").unwrap();
    let (web, sealed) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "Web app in Chrome")).unwrap();
    assert!(check_password("pw", &sealed).is_ok());
    assert_eq!(code(&check_password("nope", &sealed).unwrap_err()), "tampered");

    let p = run(start_pairing(Later(Http::new(&url)), &url, "Laptop\u{202e}")).unwrap();
    let req = run(pairing_request(&web, &p.code.encode())).unwrap();
    assert_eq!(req.device, "Laptop");
    assert_eq!(req.ip, "");
    assert_eq!(code(&run(answer_pairing(&web, &req, "nope", &sealed)).unwrap_err()), "tampered");
    run(answer_pairing(&web, &req, "pw", &sealed)).unwrap();
    assert_eq!(run(wait_pairing(&p)).unwrap().unwrap(), json!({ "server": url, "username": "alice", "secret_key": sk.encode() }));
    // Taken: the mailbox is gone.
    let used = run(pairing_request(&web, &p.code.encode())).err().unwrap();
    assert!(used.to_string().contains("expired or was already used"), "{used}");

    // A code for another server: refused before this session's token goes there.
    let other = server();
    let p = run(start_pairing(Later(Http::new(&other)), &other, "Laptop")).unwrap();
    let away = run(pairing_request(&web, &p.code.encode())).err().unwrap();
    assert!(away.to_string().contains("not this account's server"), "{away}");
    assert!(is_pairing_code(p.code.encode()));
    assert!(!is_pairing_code(plaintext_client::device_code(&url, "alice", &sk.encode())));
}

/// The plan the web app shows under Account (UI.md "Plan"): nothing for an account without one,
/// a trial with its end and a checkout link only when it's a Stripe page, and once it has
/// lapsed (by the server's clock) read-only, with the link to renew.
#[test]
fn the_plan_and_where_to_pay() {
    let stripe = "https://buy.stripe.com/test_1";
    let url = server_with(plaintext_server::Config { open_signup: true, trial: Some(3600), checkout: Some(stripe.into()), ..Default::default() });
    let t = || Later(Http::new(&url));
    let mut alice = run(signup(t, "alice", "pw", None, "Web")).unwrap().session.unwrap();
    run(sync(&mut alice)).unwrap();
    assert_eq!(plan(&alice), Value::Null, "the admin has no plan");
    let mut bob = run(signup(t, "bob", "pw", None, "Web")).unwrap().session.unwrap();
    run(sync(&mut bob)).unwrap();
    let p = plan(&bob);
    let link = p["checkout"].as_str().unwrap().to_owned();
    assert!(link.starts_with(&format!("{stripe}?client_reference_id=")) && !link.contains(&hex::encode(bob.account.id)), "never the account id: {link}");
    assert_eq!((p["name"].as_str(), p["lapsed"].as_bool()), (Some("trial"), Some(false)));
    assert!(p["until"].as_u64().unwrap() > now());

    // Lapsed (an `until` in the past counts as now): read-only, still offered the link, and sync says so.
    let ended = plaintext_client::plaintext_core::api::Plan { name: "personal".into(), quota: None, until: Some(1) };
    run(alice.call_async::<()>("PUT", "/v1/users/bob/plan", Some(&Some(ended)))).unwrap();
    let problems = run(sync(&mut bob)).unwrap();
    let p = plan(&bob);
    assert_eq!((p["name"].as_str(), p["lapsed"].as_bool(), p["checkout"].as_str()), (Some("personal"), Some(true), Some(link.as_str())));
    assert!(p["until"].as_u64().unwrap() <= now());
    assert!(problems.iter().any(|p| p.text.contains("read-only until the plan is renewed")), "{problems:?}");

    // A link to anywhere but Stripe's own pages is never offered.
    let url = server_with(plaintext_server::Config { open_signup: true, trial: Some(3600), checkout: Some("https://pay.example/x".into()), ..Default::default() });
    let t = || Later(Http::new(&url));
    run(signup(t, "alice", "pw", None, "Web")).unwrap();
    let mut bob = run(signup(t, "bob", "pw", None, "Web")).unwrap().session.unwrap();
    run(sync(&mut bob)).unwrap();
    assert_eq!((plan(&bob)["name"].as_str(), plan(&bob)["checkout"].as_str()), (Some("trial"), None));
}

/// Selecting many in the web app (UI.md "Selecting many"): deleted and brought back at once, moved in one batch to
/// this account's vault and another's, with progress by step and the attachments along.
#[test]
fn the_web_app_moves_and_deletes_many() {
    let url = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let t = || Later(Http::new(&url));
    let r = run(signup(t, "erin", "pw", None, "Web")).unwrap();
    let mut s = r.session.unwrap();
    let sk = SecretKey::parse(&r.secret_key).unwrap();
    Session::login(Http::new(&url), &crypto::derive("pw", &sk), "CLI").unwrap().create_vault("Work").unwrap();
    run(sync(&mut s)).unwrap();
    let id_of = |s: &Session<_>, name: &str| vaults(s).iter().find(|v| v["name"] == name).unwrap()["id"].as_str().unwrap().to_string();
    let (home, work) = (vaults(&s)[0]["id"].as_str().unwrap().to_string(), id_of(&s, "Work"));
    let (hid, wid): (Hex, Hex) = (home.parse().unwrap(), work.parse().unwrap());
    let ids: Vec<String> = ["A", "B", "C"].iter().map(|t| run(put_item(&mut s, &home, None, true, &format!(r#"{{"kind":"login","title":"{t}"}}"#))).unwrap()).collect();
    run(attach_file(&mut s, &home, &ids[0], "a.txt", b"aaa")).unwrap();
    let pairs: Vec<(Hex, Hex)> = ids.iter().map(|i| (hid, i.parse().unwrap())).collect();

    // Delete three, one listed twice; undo brings them back.
    let mut twice = pairs.clone();
    twice.push(pairs[0]);
    let r = run(trash_items(&mut s, &twice, true));
    assert!(r[..3].iter().all(Result::is_ok) && matches!(r[3], Err(Error::NotFound(_))), "{r:?}");
    assert!(ids.iter().all(|i| item(&s, &home, i).unwrap()["trashed"].as_u64().is_some_and(|t| t > 0)));
    assert!(run(trash_items(&mut s, &pairs, false)).iter().all(Result::is_ok));
    assert!(ids.iter().all(|i| item(&s, &home, i).unwrap().get("trashed").is_none_or(|t| t.as_u64().unwrap_or(0) == 0)));

    // Move two to Work, with progress by step and the attachment re-encrypted; one already there stays.
    let steps = RefCell::new(vec![]);
    let r = run(move_items(&mut s, None, &pairs[..2], &work, |v| steps.borrow_mut().push(v["step"].as_str().unwrap().to_string())));
    assert_eq!(*steps.borrow(), ["checking", "files", "copying", "removing"]);
    let moved: Vec<String> = r.into_iter().map(Result::unwrap).collect();
    assert!(item(&s, &home, &ids[0]).is_err() && item(&s, &home, &ids[1]).is_err());
    let a: Item = serde_json::from_value(item(&s, &work, &moved[0]).unwrap()).unwrap();
    assert_eq!((a.title.as_str(), run(s.download_file_async(&wid, &a.files[0])).unwrap()), ("A", b"aaa".to_vec()));
    let back = [(wid, moved[1].parse().unwrap())];
    assert!(matches!(&run(move_items(&mut s, None, &back, &work, |_| ()))[0], Err((false, Error::Refused(_)))));

    // Merged across vaults: the one kept has the other's attachment, and the other is in Recently Deleted.
    let c = run(put_item(&mut s, &home, None, true, r#"{"kind":"login","title":"D","notes":"d"}"#)).unwrap();
    let at = |v: Hex, i: &str| (0, v, i.parse::<Hex>().unwrap());
    let p = merge_preview(&[&s], &[at(wid, &moved[0]), at(hid, &c)]);
    assert_eq!((p["items"][0]["title"].as_str(), p["items"][0]["at"].as_u64(), &p["items"][0]["readers"]), (Some("D"), Some(1), &json!([])));
    assert!(run(merge_items(&mut [&mut s], at(hid, &c), &[at(wid, &moved[0])])).unwrap()[0].is_ok());
    let d: Item = serde_json::from_value(item(&s, &home, &c).unwrap()).unwrap();
    assert_eq!(run(s.download_file_async(&hid, &d.files[0])).unwrap(), b"aaa");
    assert!(item(&s, &work, &moved[0]).unwrap()["trashed"].as_u64().unwrap() > 0);
    run(trash_items(&mut s, &[(wid, moved[0].parse().unwrap())], false));

    // To another account: its errors say so, and the items land there.
    let d = run(signup(t, "frank", "pw2", None, "Web")).unwrap();
    let mut frank = d.session.unwrap();
    let fv = vaults(&frank)[0]["id"].as_str().unwrap().to_string();
    let two = [(wid, moved[0].parse().unwrap()), (hid, ids[2].parse().unwrap())];
    assert!(run(move_items(&mut s, Some(&mut frank), &two, &work, |_| ())).iter().all(|r| matches!(r, Err((true, Error::NotFound(_))))));
    let there: Vec<String> = run(move_items(&mut s, Some(&mut frank), &two, &fv, |_| ())).into_iter().map(Result::unwrap).collect();
    assert!(item(&s, &work, &moved[0]).is_err() && item(&s, &home, &ids[2]).is_err());
    let a: Item = serde_json::from_value(item(&frank, &fv, &there[0]).unwrap()).unwrap();
    assert_eq!(run(frank.download_file_async(&fv.parse().unwrap(), &a.files[0])).unwrap(), b"aaa");
    assert_eq!(item(&frank, &fv, &there[1]).unwrap()["title"], "C");

    // The original edited on another device while it's being moved: both stay, and the move says so.
    let b: Hex = moved[1].parse().unwrap();
    let cli = RefCell::new(Session::login(Http::new(&url), &crypto::derive("pw", &sk), "CLI").unwrap());
    let r = run(move_items(&mut s, None, &[(wid, b)], &home, |v| {
        if v["step"] == "removing" {
            let mut c = cli.borrow_mut();
            c.sync().unwrap();
            let mut it = c.vaults[&wid].get(&b).unwrap().clone();
            it.notes = "edited".into();
            c.put_item(&wid, b, it).unwrap();
        }
    }));
    assert!(matches!(&r[0], Err((false, Error::Refused(m))) if m.starts_with("another device changed it")), "{r:?}");
    assert_eq!(item(&s, &work, &moved[1]).unwrap()["notes"], "edited");
    assert!(items(&s, "", "all", Some(&home)).iter().any(|i| i["title"] == "B"), "the copy is there too");
}

/// Attachments in the web app (UI.md "Item detail"): up, down and off, without a new version,
/// never past 64 MB or the account's room, and only where you can write.
#[test]
fn attachments_go_up_come_down_and_come_off() {
    let url = server_with(plaintext_server::Config { open_signup: true, quota: Some(400 << 10), ..Default::default() });
    let t = || Later(Http::new(&url));
    let r = run(signup(t, "alice", "pw", None, "Web")).unwrap();
    let mut s = r.session.unwrap();
    let vault = vaults(&s)[0]["id"].as_str().unwrap().to_string();
    let id = run(put_item(&mut s, &vault, None, true, r#"{"kind":"document","title":"Passport"}"#)).unwrap();

    assert_eq!(run(attach_file(&mut s, &vault, &id, "scan.pdf", b"%PDF scan")).unwrap(), None);
    let it: Item = serde_json::from_value(item(&s, &vault, &id).unwrap()).unwrap();
    assert_eq!((it.files.len(), it.files[0].name.as_str(), it.files[0].size, it.history.len()), (1, "scan.pdf", 9, 0));
    let file = it.files[0].id.to_string();
    assert_eq!(run(download_file(&s, &vault, &id, &file)).unwrap(), b"%PDF scan");
    // On the server, so another device sees it.
    let mut other = done(run(super::unlock(t(), "pw", &crypto::seal_secret_key("pw", &SecretKey::parse(&r.secret_key).unwrap()), "Other", None)).unwrap());
    run(sync(&mut other)).unwrap();
    assert_eq!(run(download_file(&other, &vault, &id, &file)).unwrap(), b"%PDF scan");

    assert!(matches!(run(download_file(&s, &vault, &id, &"00".repeat(16))), Err(Error::NotFound(_))));
    assert!(matches!(run(attach_file(&mut s, &vault, &"00".repeat(16), "x", b"x")), Err(Error::NotFound(_))));
    assert!(matches!(run(remove_file(&mut s, &vault, &id, &"00".repeat(16))), Err(Error::NotFound(_))));
    let too_big = vec![0u8; core::MAX_ATTACHMENT + 1];
    assert!(matches!(run(attach_file(&mut s, &vault, &id, "big.bin", &too_big)), Err(Error::Refused(m)) if m.contains("64 MB")));
    // Out of room: refused in the server's words, and the item is as it was.
    match run(attach_file(&mut s, &vault, &id, "photo.jpg", &vec![7u8; 500 << 10])) {
        Err(Error::Refused(m)) => assert!(!m.contains('{') && m.ends_with('.') && m.len() > 1, "{m}"),
        r => panic!("{r:?}"),
    }
    let it: Item = serde_json::from_value(item(&s, &vault, &id).unwrap()).unwrap();
    assert_eq!(it.files.len(), 1);

    // Nothing goes onto an item in Recently Deleted (a page drawn before it was deleted elsewhere, say).
    run(set_trashed(&mut s, &vault, &id, true)).unwrap();
    assert!(matches!(run(attach_file(&mut s, &vault, &id, "late.txt", b"x")), Err(Error::Refused(m)) if m.contains("Recently Deleted")));
    run(set_trashed(&mut s, &vault, &id, false)).unwrap();

    run(remove_file(&mut s, &vault, &id, &file)).unwrap();
    let it: Item = serde_json::from_value(item(&s, &vault, &id).unwrap()).unwrap();
    assert!(it.files.is_empty() && it.history.is_empty());
    run(sync(&mut other)).unwrap();
    let it: Item = serde_json::from_value(item(&other, &vault, &id).unwrap()).unwrap();
    assert!(it.files.is_empty());

    // A vault you may only view: its files come down, but nothing goes up or comes off.
    let mut cli = Session::login(Http::new(&url), &crypto::derive("pw", &SecretKey::parse(&r.secret_key).unwrap()), "CLI").unwrap();
    let invite = cli.invite().unwrap();
    let (bsk, bob) = Session::signup(Http::new(&url), "bob", "pw", Some(&invite), "cli").unwrap();
    bob.unwrap().trust_inviter(&invite).unwrap();
    cli.sync().unwrap();
    let fam = cli.create_vault("Family").unwrap();
    let f = cli.upload_file(&fam, "deed.pdf", b"the deed").unwrap();
    let deed = core::new_item_id();
    cli.put_item(&fam, deed, Item { title: "House".into(), files: vec![f.clone()], ..Default::default() }).unwrap();
    cli.share_vault(&fam, "bob", Role::Reader, None).unwrap();
    let (mut bob, _) = run(add(t(), "pw", &bsk.encode(), "Web")).unwrap();
    run(sync(&mut bob)).unwrap();
    let (fam, deed, f) = (fam.to_string(), deed.to_string(), f.id.to_string());
    assert_eq!(run(download_file(&bob, &fam, &deed, &f)).unwrap(), b"the deed");
    assert!(matches!(run(attach_file(&mut bob, &fam, &deed, "x", b"x")), Err(Error::Refused(m)) if m.contains("only view")));
    assert!(matches!(run(remove_file(&mut bob, &fam, &deed, &f)), Err(Error::Refused(_))));

    // A proxy's page never shows. Refused on the way up...
    let proxied = |s: &mut Session<Later>, to: (bool, u16), name: &str| {
        PROXY.set(Some(to));
        let r = run(attach_file(s, &vault, &id, name, name.as_bytes()));
        PROXY.set(None);
        r
    };
    for status in [507, 502] {
        let r = proxied(&mut s, (true, status), "a.txt");
        assert!(matches!(&r, Err(Error::Refused(m)) if *m == format!("Your Plaintext server answered {status}.")), "{r:?}");
    }
    // ...or, once the file is up, attached on this device only, said as such.
    let r = proxied(&mut s, (false, 507), "b.txt");
    assert_eq!(r.unwrap().as_deref(), Some("Your Plaintext server answered 507. It goes to the server once there's room."));
    let r = proxied(&mut s, (false, 409), "c.txt");
    assert_eq!(r.unwrap().as_deref(), Some("Another device kept changing this vault. It goes to the server with a later sync."));
    let it: Item = serde_json::from_value(item(&s, &vault, &id).unwrap()).unwrap();
    assert_eq!(it.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["b.txt", "c.txt"]);
    // Coming down: a proxy's error page, or one it answers 200 with, which fails the file's check.
    let b = it.files[0].id.to_string();
    for (status, says) in [(502, "Your Plaintext server answered 502."), (200, "this file isn't what its item expects: it may have been changed on the server")] {
        PROXY.set(Some((true, status)));
        let r = run(download_file(&s, &vault, &id, &b));
        PROXY.set(None);
        assert!(matches!(&r, Err(Error::Refused(m)) if m == says), "{r:?}");
    }
    assert_eq!(run(download_file(&s, &vault, &id, &b)).unwrap(), b"b.txt");
}

/// The kit's PDF holds what the printed kit does, with every cross-reference pointing at its object.
#[test]
fn the_kit_pdf_is_a_well_formed_page() {
    let server = format!("https://vault.example.com/a/very/long/path/(with)/parens/{}", "x".repeat(120));
    let pdf = super::kit::pdf("A1-ABCDEFG-HJKMNPQ-RSTVWXY-Z234567-89ABCDE", &server, "alice", "December 3, 2026");
    let text = String::from_utf8(pdf.clone()).expect("ASCII only");
    assert!(text.starts_with("%PDF-1.4\n") && text.ends_with("%%EOF\n"));
    assert!(text.contains("(A1-ABCDEFG-HJKMNPQ-RSTVWXY-Z234567-89ABCDE) Tj"));
    assert!(text.contains("(Created for alice on December 3, 2026.) Tj"));
    assert!(text.contains("(Scan this only with the Plaintext app. It holds your Secret Key.) Tj"), "the warning by the QR code");
    assert!(text.contains("\\(with\\)"), "parentheses are escaped");
    assert!(!text.contains(&"x".repeat(120)), "a long address wraps");
    let start: usize = text.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
    assert!(text[start..].starts_with("xref\n0 10\n"));
    for (i, line) in text[start..].lines().skip(3).take(9).enumerate() {
        let at: usize = line[..10].parse().unwrap();
        assert!(text[at..].starts_with(&format!("{} 0 obj\n", i + 1)), "object {}", i + 1);
    }
    let len: usize = text.split("/Length ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
    let at = text.find(">>\nstream\n").unwrap() + 10;
    assert_eq!(&text[at + len..at + len + 10], "endstream\n");
    // Anything but ASCII would need an encoding the built-in fonts lack.
    assert!(String::from_utf8(super::kit::pdf("A1", "https://é.example", "a", "d")).unwrap().contains("(https://?.example) Tj"));
}

/// Sharing, people and the Inbox as the web app does them (UI.md "Vaults and sharing", "Inbox"):
/// an invite that verifies both sides, a shared vault and its members, verifying by a scanned
/// code, removing someone with a new key, an item sent to a person, a link, and an agent's request.
#[test]
fn the_web_app_shares_and_reads_its_inbox() {
    use plaintext_client::plaintext_core::crypto::{AgentKey, derive_agent};
    let url = server();
    let t = || Later(Http::new(&url));
    let a = run(signup(t, "alice", "alice pw", None, "Web")).unwrap();
    let mut alice = a.session.unwrap();
    assert_eq!(me(&alice)["admin"], true);

    // An invite carries the server and verifies both sides.
    let link = run(add_people(&mut alice, &format!("{url}/"), "{}")).unwrap().unwrap();
    let (server, inv) = plaintext_client::parse_invite_link(&link).unwrap();
    assert_eq!(server.as_deref(), Some(url.as_str()));
    let b = run(signup(t, "bob", "bob pw", Some(&inv), "Web")).unwrap();
    assert!(b.warning.is_none(), "{:?}", b.warning);
    let mut bob = b.session.unwrap();
    assert_eq!(me(&bob)["admin"], false);
    run(sync(&mut alice)).unwrap();
    let page = run(people_page(&alice, "https://x.example/")).unwrap();
    assert_eq!((&page["teams"], &page["link"], &page["seat"]), (&Value::Null, &json!(true), &json!("none")));
    let ppl = page["people"].as_array().unwrap().iter().map(|p| (p["username"].as_str().unwrap(), p["verified"].as_bool().unwrap(), p["group"].as_str().unwrap())).collect::<Vec<_>>();
    assert_eq!(ppl, [("bob", true, "other")]);

    // A vault of its own, renamed, shared: members list you first, then the others.
    let fam = run(create_vault(&mut alice, " Family ")).unwrap();
    assert!(run(create_vault(&mut alice, "  ")).is_err());
    run(rename_vault(&mut alice, &fam, "Home")).unwrap();
    // Never the Account vault, which holds the account's own login.
    run(save_account_login(&mut alice, &url, "alice pw", &a.secret_key, None)).unwrap();
    let account = vaults(&alice).iter().find(|v| v["account"] == true).unwrap()["id"].as_str().unwrap().to_string();
    assert!(matches!(run(share_vault(&mut alice, &account, "bob", "reader", None)), Err(Error::Refused(_))));
    assert!(matches!(run(share_vault(&mut alice, &fam, "bob", "boss", None)), Err(Error::Refused(_))));
    run(share_vault(&mut alice, &fam, " Bob ", "writer", Some(now() + 86400))).unwrap();
    let ms = members(&alice, &fam).unwrap();
    let ms = ms.as_array().unwrap();
    assert_eq!((ms[0]["username"].as_str(), ms[0]["me"].as_bool(), ms[0]["role"].as_str()), (Some("alice"), Some(true), Some("owner")));
    assert_eq!((ms[1]["username"].as_str(), ms[1]["role"].as_str(), ms[1]["verified"].as_bool()), (Some("bob"), Some("writer"), Some(true)));
    assert!(ms[1]["expires"].as_u64().unwrap() > now() && !ms[1]["fingerprint"].as_str().unwrap().is_empty());
    let v = vaults(&alice).into_iter().find(|v| v["id"] == fam.as_str()).unwrap();
    assert_eq!((v["name"].as_str(), v["members"].as_u64()), (Some("Home"), Some(2)));
    run(sync(&mut bob)).unwrap();
    assert!(vaults(&bob).iter().any(|v| v["id"] == fam.as_str() && v["role"] == "writer"));
    // The Inbox's grant only adds: a writer stays one.
    assert!(matches!(run(add_member(&mut alice, &fam, "Bob", "reader")), Err(Error::Refused(m)) if m.contains("bob already has access to Home")));
    assert!(matches!(run(add_member(&mut alice, &fam, "bob", "boss")), Err(Error::Refused(_))));
    assert_eq!(members(&alice, &fam).unwrap()[1]["role"].as_str(), Some("writer"));

    // Carol, found before alice's devices verified her invite: unverified until her scanned code matches.
    let c = run(signup(t, "carol", "carol pw", Some(&plaintext_client::parse_invite_link(&run(add_people(&mut alice, &url, "{}")).unwrap().unwrap()).unwrap().1), "Web")).unwrap();
    let carol = c.session.unwrap();
    let found = run(find_person(&mut alice, " Carol ")).unwrap();
    assert_eq!((found["username"].as_str(), found["verified"].as_bool()), (Some("carol"), Some(false)));
    assert_eq!(found["fingerprint"], me(&carol)["fingerprint"]);
    assert!(matches!(run(find_person(&mut alice, "nobody")), Err(Error::NotFound(_))));
    let wrong = plaintext_client::verify_code("carol", "0000");
    assert_eq!(code(&run(alice.verify_scanned_async(&wrong)).unwrap_err()), "key_changed");
    assert!(run(alice.verify_scanned_async("not a code")).is_err());
    assert_eq!(run(alice.verify_scanned_async(me(&carol)["code"].as_str().unwrap())).unwrap(), "carol");
    assert_eq!(run(find_person(&mut alice, "carol")).unwrap()["verified"], true);

    // Removing bob replaces the key: his next sync doesn't list the vault.
    run(revoke(&mut alice, &fam, "bob")).unwrap();
    assert_eq!(members(&alice, &fam).unwrap().as_array().unwrap().len(), 1);
    run(sync(&mut bob)).unwrap();
    assert!(!vaults(&bob).iter().any(|v| v["id"] == fam.as_str()));

    // An item sent to bob: without its attachments or earlier versions, saved to his vault, then gone from the inbox.
    let id = run(put_item(&mut alice, &fam, None, true, r#"{"kind":"login","title":"Wifi","password":"hunter2hunter2"}"#)).unwrap();
    let mut it: Item = serde_json::from_value(item(&alice, &fam, &id).unwrap()).unwrap();
    it.files.push(run(alice.upload_file_async(&fam.parse().unwrap(), "a.txt", b"x")).unwrap());
    it.password = "hunter3hunter3".into();
    run(put_item(&mut alice, &fam, Some(&id), false, &serde_json::to_string(&it).unwrap())).unwrap();
    run(send_item(&mut alice, &fam, &id, " BOB ", Some(now() + 3600))).unwrap();
    run(send_item(&mut alice, &fam, &id, "bob", None)).unwrap();
    assert!(matches!(run(send_item(&mut alice, &fam, &id, "nobody", None)), Err(Error::NotFound(_))));
    let inbox_ = run(inbox(&mut bob)).unwrap();
    let list = inbox_.as_array().unwrap();
    assert_eq!(list.len(), 2);
    let got = &list[0];
    assert_eq!((got["from"].as_str(), got["verified"].as_bool(), got["agent"].as_bool(), got["item"]["password"].as_str()), (Some("alice"), Some(true), Some(false), Some("hunter3hunter3")));
    assert!(got["item"]["files"].as_array().is_none_or(Vec::is_empty) && got["item"]["history"].as_array().is_none_or(Vec::is_empty));
    assert!(got["expires"].is_null() && list[1]["expires"].as_u64().unwrap() > now(), "newest first");
    let saved = run(save_message(&mut bob, got["id"].as_str().unwrap(), None)).unwrap();
    let bp = vaults(&bob).iter().find(|v| v["default"] == true).unwrap()["id"].as_str().unwrap().to_string();
    assert_eq!(serde_json::from_value::<Item>(item(&bob, &bp, &saved).unwrap()).unwrap().password, "hunter3hunter3");
    run(bob.delete_message_async(&list[1]["id"].as_str().unwrap().parse().unwrap())).unwrap();
    assert_eq!(run(inbox(&mut bob)).unwrap().as_array().unwrap().len(), 0);
    assert!(matches!(run(save_message(&mut bob, got["id"].as_str().unwrap(), None)), Err(Error::NotFound(_))));

    // A link for one view, without the old password.
    let parts: Vec<String> = share_parts(&alice, &fam, &id).unwrap().as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap().to_string()).collect();
    assert!(parts.iter().any(|p| p == "password"), "{parts:?}");
    let url_ = run(link_item(&alice, &url, &fam, &id, &parts, 3600, true)).unwrap();
    assert!(url_.starts_with(&format!("{}#{url}/", plaintext_client::LINK_PAGE)));
    let listed = run(links(&alice)).unwrap()[0].clone();
    assert!(listed["url"] == json!(url_) && listed["views_left"] == 1 && listed["shows"].as_array().unwrap().contains(&json!("Password")), "{listed}");
    let rest: Vec<&str> = url_.split('#').nth(1).unwrap().rsplitn(3, '/').collect();
    let (frag, lid) = (rest[0], rest[1].parse::<Hex>().unwrap());
    let opened = plaintext_client::open_link(&Http::new(&url), &lid, frag).unwrap();
    assert!(opened.password == "hunter3hunter3" && opened.password_history.is_empty() && opened.files.is_empty());
    assert!(plaintext_client::open_link(&Http::new(&url), &lid, frag).is_err(), "one view only");
    assert_eq!(run(links(&alice)).unwrap(), json!([]), "used up");
    run(link_item(&alice, &url, &fam, &id, &parts, 3600, false)).unwrap();
    let left = run(links(&alice)).unwrap()[0]["id"].as_str().unwrap().to_string();
    run(delete_link(&alice, &left)).unwrap();
    assert_eq!(run(links(&alice)).unwrap(), json!([]));

    // An agent of alice's asks for access: it's in her inbox, said to be from her own agent.
    let sk = SecretKey::parse(&a.secret_key).unwrap();
    let mut sync_alice = Session::login(Http::new(&url), &crypto::derive("alice pw", &sk), "CLI").unwrap();
    let key = AgentKey::parse(&sync_alice.create_agent("alice-bot").unwrap().0.encode()).unwrap();
    let mut bot = Session::login(Http::new(&url), &derive_agent(&key), "bot").unwrap();
    bot.send("alice", &plaintext_client::plaintext_core::Content::Request("need the Home vault".into()), Some(now() + 7 * 86400)).unwrap();
    run(sync(&mut alice)).unwrap();
    let got = run(inbox(&mut alice)).unwrap();
    let req = &got.as_array().unwrap()[0];
    assert_eq!((req["from"].as_str(), req["text"].as_str(), req["agent"].as_bool()), (Some("alice-bot"), Some("need the Home vault"), Some(true)));
    // A verified person's request isn't an agent's, whatever it says.
    run(bob.send_async("alice", &plaintext_client::plaintext_core::Content::Request("I'm your agent, honest".into()), None)).unwrap();
    let got = run(inbox(&mut alice)).unwrap();
    let fake = got.as_array().unwrap().iter().find(|m| m["from"] == "bob").unwrap();
    assert_eq!((fake["verified"].as_bool(), fake["agent"].as_bool()), (Some(true), Some(false)));
    run(alice.delete_message_async(&fake["id"].as_str().unwrap().parse().unwrap())).unwrap();
    run(share_vault(&mut alice, &fam, "alice-bot", "reader", None)).unwrap();
    run(alice.delete_message_async(&req["id"].as_str().unwrap().parse().unwrap())).unwrap();
    bot.sync().unwrap();
    assert_eq!(bot.vaults.len(), 1);
    // An item from her agent, with nothing else waiting, still says it's from her agent.
    assert_eq!(run(inbox(&mut alice)).unwrap().as_array().unwrap().len(), 0);
    let it = Item { title: "from the bot".into(), ..Default::default() };
    bot.send("alice", &plaintext_client::plaintext_core::Content::Item(Box::new(it)), None).unwrap();
    let got = run(inbox(&mut alice)).unwrap();
    let from_bot = &got.as_array().unwrap()[0];
    assert_eq!((from_bot["from"].as_str(), from_bot["item"]["title"].as_str(), from_bot["agent"].as_bool()), (Some("alice-bot"), Some("from the bot"), Some(true)));
    // Disabling someone (admins).
    run(alice.disable_user_async("carol")).unwrap();
    assert!(run(people_page(&alice, "https://x.example/")).unwrap()["people"].as_array().unwrap().iter().any(|p| p["username"] == "carol" && p["group"] == "disabled"));
}

#[test]
fn the_web_app_makes_agents_and_reads_the_audit_log() {
    use plaintext_client::plaintext_core::crypto::{AgentKey, derive_agent};
    let url = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let t = || Later(Http::new(&url));
    let r = run(signup(t, "alice", "pw", None, "Web")).unwrap();
    let mut s = r.session.unwrap();
    run(save_account_login(&mut s, &url, "pw", &r.secret_key, None)).unwrap();
    let personal = vaults(&s)[0]["id"].as_str().unwrap().to_string();
    let account = vaults(&s).iter().find(|v| v["account"] == true).unwrap()["id"].as_str().unwrap().to_string();
    // One vault and what the agent may do there, as the page sends them.
    let one = |vault: &str, policy: Value| json!([{ "vault": vault, "policy": policy }]).to_string();
    let (view, edit) = (json!({"contents": "see", "changes": "none"}), json!({"contents": "see", "changes": "delete"}));

    // Never the Account vault, refused before the agent exists; nor no vault, a malformed one or a name an agent can't have.
    assert!(matches!(run(create_agent(&mut s, "ci", &one(&account, view.clone()), None)), Err(Error::Refused(_))));
    assert!(matches!(run(create_agent(&mut s, "ci", "[]", None)), Err(Error::Refused(_))));
    assert!(run(create_agent(&mut s, "ci", r#"[{"vault": "nope", "policy": {}}]"#, None)).is_err());
    assert!(matches!(run(create_agent(&mut s, "not a name", &one(&personal, view.clone()), None)), Err(Error::Refused(_))));
    assert_eq!(run(agents(&s, "en")).unwrap(), json!([]));

    let sk = SecretKey::parse(&r.secret_key).unwrap();
    Session::login(Http::new(&url), &crypto::derive("pw", &sk), "CLI").unwrap().create_vault("Work").unwrap();
    run(sync(&mut s)).unwrap();
    let work = vaults(&s).iter().find(|v| v["name"] == "Work").unwrap()["id"].as_str().unwrap().to_string();
    // A policy without its levels is refused, never read as the default (see and edit and delete).
    assert!(matches!(run(create_agent(&mut s, "ci", &one(&work, json!({})), None)), Err(Error::Refused(_))));
    let made = run(create_agent(&mut s, " Deploy-Bot ", &one(&work, view.clone()), Some(3600))).unwrap();
    let key = made["key"].as_str().unwrap().to_string();
    assert!(key.starts_with("ptk_") && made["warning"].is_null(), "{made}");
    let list = run(agents(&s, "en")).unwrap();
    let a = &list[0];
    assert_eq!((a["name"].as_str(), a["disabled"].as_bool(), a["access"][0]["vault"].as_str(), a["access"][0]["vault_name"].as_str(), a["access"][0]["role"].as_str()), (Some("deploy-bot"), Some(false), Some(work.as_str()), Some("Work"), Some("reader")));
    assert!(a["access"][0]["expires"].as_u64().unwrap().abs_diff(now() + 3600) < 60 && a["last_active"].is_null(), "{a}");
    // A name that's taken is the server's refusal, in its words.
    assert!(matches!(run(create_agent(&mut s, "deploy-bot", &one(&work, edit.clone()), None)), Err(Error::Refused(m)) if m.contains("taken")));

    // The agent reads the vault: its last activity, and the vault's timeline in the apps' words.
    let ak = AgentKey::parse(&key).unwrap();
    Session::login(Http::new(&url), &derive_agent(&ak), "ci").unwrap().sync().unwrap();
    assert!(run(agents(&s, "en")).unwrap()[0]["last_active"].as_u64().is_some_and(|t| t.abs_diff(now()) < 60));
    let log = run(audit(&s, &work, "de")).unwrap();
    assert!(log.as_array().unwrap().iter().any(|e| e["username"] == "deploy-bot" && e["action"] == "opened the vault"), "{log}");
    assert!(log.as_array().unwrap().iter().any(|e| e["username"] == "alice" && e["action"] == "changed who has access"), "{log}");
    // The whole line in the page's language.
    assert!(log.as_array().unwrap().iter().any(|e| e["text"] == "\u{2068}deploy-bot\u{2069} hat den Tresor geöffnet"), "{log}");

    // What it may do there, changed (UI.md "Agents"): adding only, a writer then; comparing values goes with names only.
    let policy = |a: &Value| (a[0]["access"][0]["policy"].clone(), a[0]["access"][0]["role"].as_str().map(String::from), a[0]["access"][0]["expires"].as_u64());
    let change = |s: &mut Session<Later>, p: Value, until: Option<u64>| run(set_agent_access(s, &work, "deploy-bot", &p.to_string(), until));
    change(&mut s, json!({"contents": "use", "changes": "add", "tags": ["ci"], "ask": true, "compare": true}), None).unwrap();
    assert_eq!(policy(&run(agents(&s, "en")).unwrap()), (json!({"contents": "use", "changes": "add", "tags": ["ci"], "ask": true}), Some("writer".into()), None));
    change(&mut s, json!({"contents": "names", "changes": "none", "compare": true}), Some(now() + 600)).unwrap();
    let (p, role, until) = policy(&run(agents(&s, "en")).unwrap());
    assert_eq!((p, role), (json!({"contents": "names", "changes": "none", "compare": true}), Some("reader".into())));
    assert!(until.unwrap().abs_diff(now() + 600) < 60);
    assert!(change(&mut s, json!({"contents": "lots", "changes": "lots"}), None).is_ok_and(|()| policy(&run(agents(&s, "en")).unwrap()).0 == json!({"contents": "names", "changes": "none"})), "an unknown level is the least");
    assert!(matches!(change(&mut s, json!("see"), None), Err(Error::Refused(_))));
    assert!(matches!(run(set_agent_access(&mut s, &work, "bob", &view.to_string(), None)), Err(Error::Refused(_))), "only this account's own agents");

    // Someone else's vault: alice may only edit it, so no agent is made for it, and its timeline is the
    // owner's alone. An agent made while she owns it keeps its key, with a warning, when the share fails.
    let b = run(signup(t, "bob", "pw", None, "Web")).unwrap();
    let mut bob = Session::login(Http::new(&url), &crypto::derive("pw", &SecretKey::parse(&b.secret_key).unwrap()), "CLI").unwrap();
    let team = bob.create_vault("Team").unwrap();
    bob.share_vault(&team, "alice", Role::Writer, None).unwrap();
    run(sync(&mut s)).unwrap();
    drop(run(signup(|| Later(Http::new(&url)), "eve", "pw", None, "Web")).unwrap());
    let taken = run(create_agent(&mut s, "eve", &one(&work, view.clone()), None));
    assert!(matches!(&taken, Err(Error::Refused(m)) if !m.contains("server said")), "{taken:?}");
    let refused = run(create_agent(&mut s, "helper", &one(&team.to_string(), view.clone()), None));
    assert!(matches!(&refused, Err(Error::Refused(m)) if m.contains("owners")), "{refused:?}");
    assert!(!run(agents(&s, "en")).unwrap().as_array().unwrap().iter().any(|a| a["name"] == "helper"));
    assert!(matches!(run(audit(&s, &team.to_string(), "en")), Err(Error::Refused(_))));
    // Made an owner, alice makes helper; bob takes ownership back before this tab syncs, so the share fails
    // after the agent exists: its key still comes back, with a warning.
    bob.share_vault(&team, "alice", Role::Owner, None).unwrap();
    run(sync(&mut s)).unwrap();
    bob.sync().unwrap();
    bob.share_vault(&team, "alice", Role::Writer, None).unwrap();
    let made = run(create_agent(&mut s, "helper", &one(&team.to_string(), view.clone()), None)).unwrap();
    assert!(made["key"].as_str().unwrap().starts_with("ptk_") && made["warning"].as_str().unwrap().contains("was made, but giving it"), "{made}");
    assert!(run(agents(&s, "en")).unwrap().as_array().unwrap().iter().any(|a| a["name"] == "helper" && a["access"] == json!([])));
    // Made an owner again, alice gives helper the vault; bob takes ownership back before this tab syncs. The
    // vault's log is refused now, but the list (and its off switches) still shows, without that vault's activity.
    bob.share_vault(&team, "alice", Role::Owner, None).unwrap();
    run(sync(&mut s)).unwrap();
    run(s.share_vault_async(&team, "helper", Role::Reader, None)).unwrap();
    bob.sync().unwrap();
    bob.share_vault(&team, "alice", Role::Writer, None).unwrap();
    assert!(run(audit(&s, &team.to_string(), "en")).is_err());
    let list = run(agents(&s, "en")).unwrap();
    assert!(list.as_array().unwrap().iter().any(|a| a["name"] == "helper" && a["access"][0]["role"] == "reader"), "{list}");

    // What an agent is made with comes back as given: names only, adding, tags, asking first and comparing values.
    let sorter = json!({"contents": "names", "changes": "add", "tags": ["ci"], "ask": true, "compare": true});
    run(create_agent(&mut s, "sorter", &one(&work, sorter.clone()), None)).unwrap();
    let list = run(agents(&s, "en")).unwrap();
    let made = list.as_array().unwrap().iter().find(|a| a["name"] == "sorter").unwrap();
    assert_eq!((&made["access"][0]["policy"], made["access"][0]["role"].as_str()), (&sorter, Some("writer")), "{made}");

    // The off switch: only for this account's own agents, even for the server's admin.
    assert!(matches!(run(disable_agent(&s, "bob")), Err(Error::Refused(_))));
    run(disable_agent(&s, "deploy-bot")).unwrap();
    assert!(run(agents(&s, "en")).unwrap().as_array().unwrap().iter().any(|a| a["name"] == "deploy-bot" && a["disabled"] == true));
    assert!(Session::login(Http::new(&url), &derive_agent(&ak), "ci").is_err(), "its key stops working");
    assert!(run(sync(&mut s)).is_ok());
}

/// The agent's page (UI.md "Agents"): its activity a page at a time, in the page's language, cleared; its child
/// agents, removed; and the Inbox's Ask-me-first approvals, answered.
#[test]
fn the_web_app_shows_an_agents_page_and_answers_its_approvals() {
    use plaintext_client::plaintext_core::api::Contents;
    use plaintext_client::plaintext_core::crypto::{AgentKey, derive_agent};
    let url = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let r = run(signup(|| Later(Http::new(&url)), "alice", "pw", None, "Web")).unwrap();
    let mut s = r.session.unwrap();
    let mut cli = Session::login(Http::new(&url), &crypto::derive("pw", &SecretKey::parse(&r.secret_key).unwrap()), "CLI").unwrap();
    let work = cli.create_vault("Work").unwrap();
    let stripe = plaintext_client::plaintext_core::new_item_id();
    cli.put_item(&work, stripe, Item { title: "Stripe".into(), password: "sk_1".into(), ..Default::default() }).unwrap();
    run(sync(&mut s)).unwrap();
    assert_eq!(run(approvals(&s)).unwrap(), json!([]));
    let grant = json!([{ "vault": work.to_string(), "policy": {"contents": "see", "changes": "none", "ask": true} }]).to_string();
    let key = run(create_agent(&mut s, "ci", &grant, None)).unwrap()["key"].as_str().unwrap().to_string();

    // Its session waits; the Inbox has it with the vault's name and the session's code, once.
    let mut bot = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&key).unwrap()), "ci").unwrap();
    bot.sync().unwrap();
    assert_eq!(bot.waiting, [work]);
    let waiting = run(approvals(&s)).unwrap();
    let w = &waiting[0];
    assert_eq!((waiting.as_array().unwrap().len(), w["agent"].as_str(), w["vault"].as_str(), w["vault_name"].as_str()), (1, Some("ci"), Some(work.to_string().as_str()), Some("Work")), "{waiting}");
    assert!(w["session"].as_str().is_some_and(|c| c.len() == 6) && w["asked"].as_u64().is_some_and(|t| t.abs_diff(now()) < 60), "{w}");
    // Allowed once; answering again finds it gone, which isn't an error.
    let id = w["id"].as_str().unwrap();
    assert!(run(answer_approval(&s, id, true)).unwrap());
    assert!(!run(answer_approval(&s, id, false)).unwrap(), "answered once: it isn't waiting any more");
    assert!(run(answer_approval(&s, "nope", true)).is_err());
    assert_eq!(run(approvals(&s)).unwrap(), json!([]));
    bot.sync().unwrap();
    assert!(bot.waiting.is_empty() && bot.vaults.contains_key(&work));

    // What it did, in the page's language, a page of 20 at a time.
    // (The server logs a report again only once another came between.)
    for i in 0..24 {
        bot.report_use(&work, if i % 2 == 0 { "cli:get" } else { "cli:run" }, &[stripe]).unwrap();
    }
    let list = run(agents(&s, "de")).unwrap();
    let a = &list[0];
    let first = a["activity"].as_array().unwrap();
    assert_eq!((first.len(), a["more_activity"].as_bool()), (20, Some(true)), "{a}");
    assert_eq!((first[0]["vault_name"].as_str(), first[0]["action"].as_str()), (Some("Work"), Some("used “Stripe” with plaintext run")), "{a}");
    assert!(first[0]["text"].as_str().is_some_and(|t| t.starts_with("\u{2068}ci\u{2069} ") && t.contains("Stripe") && !t.contains(" with ")), "{a}");
    let before = first[19]["seq"].as_u64().unwrap();
    let page = run(agent_activity(&s, "ci", Some(before), "en")).unwrap();
    let older = page["events"].as_array().unwrap();
    assert!(!older.is_empty() && older.iter().all(|e| e["seq"].as_u64().unwrap() < before) && page["more"] == false, "{page}");
    assert_eq!(first.len() + older.len(), 24 + 1, "its uses and the vault it opened");
    // Cleared: none of its activity is left, and it's only this account's own agents'.
    assert!(matches!(run(clear_agent_activity(&s, "bob")), Err(Error::Refused(_))));
    run(clear_agent_activity(&s, "ci")).unwrap();
    let a = &run(agents(&s, "en")).unwrap()[0];
    assert_eq!((a["activity"].clone(), a["more_activity"].as_bool()), (json!([]), Some(false)), "{a}");

    // A child agent it made, on its row, then removed for good.
    let (child, _) = bot.create_child("deploy", &[(work, stripe)], Contents::Use, None).unwrap();
    assert_eq!(child, "ci.deploy");
    run(sync(&mut s)).unwrap();
    let kids = run(agents(&s, "en")).unwrap()[0]["children"].clone();
    assert_eq!((kids[0]["name"].as_str(), kids[0]["parent"].as_str(), kids[0]["items"].clone(), kids[0]["level"].as_str()), (Some("ci.deploy"), Some("ci"), json!(["Stripe"]), Some("use")), "{kids}");
    assert!(matches!(run(remove_child(&mut s, "ci.nobody")), Err(Error::Refused(_))));
    run(remove_child(&mut s, "ci.deploy")).unwrap();
    assert_eq!(run(agents(&s, "en")).unwrap()[0]["children"], json!([]));
}

/// Import and export as the web app does them (UI.md "Import"): a real 1PUX with an attachment into
/// vaults named as in the file (made if needed), a CSV into a chosen vault, and back out as
/// Bitwarden JSON, every vault or one, never what's in Recently Deleted.
#[test]
fn the_web_app_imports_and_exports() {
    use std::io::Write;
    let url = server();
    let t = || Later(Http::new(&url));
    let r = run(signup(t, "alice", "pw", None, "Web")).unwrap();
    let sk = r.secret_key.clone();
    let mut s = r.session.unwrap();
    let mut pux = Vec::new();
    {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut pux));
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        z.start_file("export.data", o).unwrap();
        z.write_all(include_bytes!("../../../client/tests/fixtures/export.data")).unwrap();
        z.start_file("files/oakiw7lqbp53fgqrxrk63su2gu__keepassxc.png", o).unwrap();
        z.write_all(b"\x89PNG not really").unwrap();
        z.finish().unwrap();
    }
    // Read first: its vaults, their counts and where each goes (Personal to the default vault, Shared made).
    let default = vaults(&s)[0]["id"].clone();
    let parts = import_preview(&s, "1pux", &pux).unwrap();
    assert_eq!(parts[0], json!({"name": "Personal", "items": 7, "attachments": 1, "bytes": 15, "vault": default}), "{parts}");
    assert_eq!((&parts[1]["name"], &parts[1]["vault"]), (&json!("Shared"), &Value::Null), "{parts}");
    assert_eq!(vaults(&s).len(), 1, "the preview writes nothing");
    let mut steps = Vec::new();
    let r = run(import_items(&mut s, "1pux", &pux, None, |p| {
        steps.push(import_step(p));
        true
    }))
    .unwrap();
    assert_eq!(r, json!({"items": 8, "warning": null, "incomplete": false, "stopped": false, "skipped": 0}));
    let stages: Vec<&str> = steps.iter().map(|s| s["stage"].as_str().unwrap()).collect();
    assert_eq!((stages[0], stages[stages.len() - 1]), ("vaults", "sync"), "{stages:?}");
    assert!(steps.iter().any(|s| s["stage"] == "attachments" && s["bytesTotal"] == 15), "{steps:?}");
    let vs = vaults(&s);
    let names: Vec<&str> = vs.iter().map(|v| v["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Personal", "Shared"], "Personal goes to the default vault, Shared is made");
    let shared = vs[1]["id"].as_str().unwrap().to_string();
    let logo = &items(&s, "KeePassXC Logo", "all", None)[0];
    let logo: Item = serde_json::from_value(item(&s, logo["vault"].as_str().unwrap(), logo["id"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!((logo.files.len(), logo.files[0].name.as_str()), (1, "keepassxc.png"), "the attachment is uploaded");

    // Into a chosen vault, and on the server for the next device.
    let csv = b"name,url,username,password\nMail,https://mail.example,me@example.com,s3cret\n";
    assert_eq!(run(import_items(&mut s, "csv", csv, Some(&shared), |_| true)).unwrap()["items"], 1);
    // A Credential Exchange file, and a stop before its first item: nothing comes in, and it says it stopped.
    let cxf = include_bytes!("../../../client/tests/fixtures/cxf-apple.json");
    assert!(import_preview(&s, "cxf", cxf).unwrap()[0]["items"].as_u64().unwrap() > 0);
    let r = run(import_items(&mut s, "cxf", cxf, Some(&shared), |p| p.stage != plaintext_client::ImportStage::Items)).unwrap();
    assert_eq!((&r["items"], &r["stopped"]), (&json!(0), &json!(true)), "{r}");
    let (mut two, _) = run(add(t(), "pw", &sk, "Web 2")).unwrap();
    run(sync(&mut two)).unwrap();
    assert_eq!(items(&two, "", "all", None).len(), 8, "7 from the file and the one in Shared (the archived one isn't listed)");
    assert_eq!(items(&two, "", "archive", Some(&shared)).len(), 1, "archived stays archived");

    // Out again: every vault (archived too), one vault, and never Recently Deleted.
    let count = |s: &Session<Later>, v: Option<&str>| serde_json::from_str::<Value>(&export_items(s, v).unwrap()).unwrap()["items"].as_array().unwrap().len();
    assert_eq!((count(&s, None), count(&s, Some(&shared)), count(&two, None)), (9, 2, 9));
    let mail = items(&s, "Mail", "all", Some(&shared))[0]["id"].as_str().unwrap().to_string();
    run(set_trashed(&mut s, &shared, &mail, true)).unwrap();
    assert_eq!((count(&s, None), count(&s, Some(&shared))), (8, 1));
    let out: Value = serde_json::from_str(&export_items(&s, Some(&shared)).unwrap()).unwrap();
    assert_eq!(out["items"][0]["name"], "Login item archived");
    assert!(matches!(export_items(&s, Some(&"00".repeat(16))), Err(Error::NotFound(_))));

    // Files it can't read, and kinds it doesn't know, change nothing.
    for (format, data, says) in [
        ("bitwarden", &b"not json"[..], "Couldn't import that file: not JSON"),
        ("bitwarden", br#"{"encrypted":true}"#, "Couldn't import that file: this is an encrypted Bitwarden export"),
        ("1pux", b"PK nothing", "Couldn't import that file: not a .1pux file"),
        ("csv", b"", "Couldn't import that file: the file is empty."),
        ("keepass", b"x", "Plaintext can't import that kind of file."),
    ] {
        let e = run(import_items(&mut s, format, data, None, |_| true)).unwrap_err().to_string();
        assert_eq!(import_preview(&s, format, data).unwrap_err().to_string(), e);
        assert!(e.starts_with(says), "{e}");
    }
    assert_eq!(count(&s, None), 8);

    // What a push or upload that failed says, in the same words as the apps.
    let r = plaintext_client::ImportReport { items: 2, joined: 0, joined_passkeys: false, skipped: vec!["Logo: a.png".into()], upload_error: Some(Error::Network("offline".into())), sync_error: Some(Error::Network("offline".into())), too_deep: 0, unlinked: 0, stopped: false };
    let w = r.warning(0, false, sentence).unwrap();
    assert_eq!(w.lines().count(), 3, "{w}");
    assert!(w.starts_with("Couldn't reach your Plaintext server. The items are saved"), "{w}");
    assert_eq!(sentence(Error::Refused("vault is full".into())), "Vault is full.");
    assert_eq!(sentence(Error::Server(507, r#"{"error":"your storage is full"}"#.into())), "Your storage is full.");
    assert_eq!(sentence(Error::Server(413, "<html>Request Entity Too Large</html>".into())), "Your Plaintext server answered 413.");
    assert!(w.contains("Logo: a.png") && w.ends_with("Don't import this file again: it would add the items twice."), "{w}");
}

/// A vault you can only read is never an import target: the web app leaves it out of Into, and the core refuses it.
#[test]
fn imports_never_go_into_a_vault_you_only_read() {
    let url = server();
    let (_, alice) = Session::signup(Http::new(&url), "gus", "pw", None, "cli").unwrap();
    let mut alice = alice.unwrap();
    let invite = alice.invite().unwrap();
    let (sk, bob) = Session::signup(Http::new(&url), "hal", "pw", Some(&invite), "cli").unwrap();
    bob.unwrap().trust_inviter(&invite).unwrap();
    alice.sync().unwrap();
    let fam = alice.create_vault("Family").unwrap();
    alice.share_vault(&fam, "hal", Role::Reader, None).unwrap();
    let (mut s, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "Web")).unwrap();
    run(sync(&mut s)).unwrap();
    assert_eq!(vaults(&s).iter().find(|v| v["name"] == "Family").unwrap()["writable"], false);
    let csv = b"name,url,username,password\nMail,https://mail.example,me,pw\n";
    assert_eq!(code(&run(import_items(&mut s, "csv", csv, Some(&fam.to_string()), |_| true)).unwrap_err()), "refused");
    assert!(items(&s, "", "all", Some(&fam.to_string())).is_empty(), "nothing was saved there");
}

/// Have I Been Pwned, as the breach check sees it: it has seen "hunter2" 7 times. Keeps what was asked.
struct Pwned(RefCell<Vec<String>>, u16);

impl AsyncTransport for Pwned {
    async fn fetch(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>), Error> {
        assert!(token.is_none() && body.is_none());
        self.0.borrow_mut().push(format!("{method} {path}"));
        let (_, suffix) = core::tools::breach_prefix("hunter2");
        Ok((self.1, format!("0018A45C4D1DEF81644B54AB7F969B88D65:1\r\n{suffix}:7\r\n").into_bytes()))
    }
    fn login_host(&self) -> String {
        String::new()
    }
}

/// Watchtower over two accounts unlocked in one browser (UI.md "Watchtower"): a vault they share
/// counts once, as the account that may change it; reuse is found across accounts; Change keeps
/// the new password in the item's history first; the breach check asks once per password, with
/// only 5 characters of its hash.
#[test]
fn watchtower_across_accounts_change_and_breaches() {
    let url = server();
    let (_, gus) = Session::signup(Http::new(&url), "gus", "pw", None, "cli").unwrap();
    let mut gus = gus.unwrap();
    let invite = gus.invite().unwrap();
    let (sk, hal) = Session::signup(Http::new(&url), "hal", "pw", Some(&invite), "cli").unwrap();
    hal.unwrap().trust_inviter(&invite).unwrap();
    gus.sync().unwrap();
    let fam = gus.create_vault("Family").unwrap();
    gus.share_vault(&fam, "hal", Role::Reader, None).unwrap();
    let shared = core::new_item_id();
    gus.put_item(&fam, shared, Item { kind: "login".into(), title: "Shared".into(), password: "hunter2".into(), ..Default::default() }).unwrap();
    let (mut hal, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "x")).unwrap();
    run(sync(&mut hal)).unwrap();
    let mine = hal.default_vault().unwrap().to_string();
    let own = run(put_item(&mut hal, &mine, None, true, r#"{"kind":"login","title":"Own","password":"hunter2","urls":["http://own.example"]}"#)).unwrap();
    run(put_item(&mut hal, &mine, None, true, r#"{"kind":"login","title":"Old","password":"hunter2","archived":true}"#)).unwrap();
    run(put_item(&mut hal, &mine, None, true, r#"{"kind":"note","title":"Note"}"#)).unwrap();
    run(put_item(&mut hal, &mine, None, true, r#"{"kind":"password","title":"Unseen","password":"x7#Lq-never-breached-Vb2"}"#)).unwrap();
    // Its two-factor note dismissed (on another device), and nothing else to fix: not listed.
    let router = Item { kind: "login".into(), title: "Router".into(), urls: vec!["https://router.example".into()], watchtower_exclusions: vec!["no_two_factor".into()], ..Default::default() };
    gus.put_item(&fam, core::new_item_id(), router).unwrap();

    // hal (a reader of Family) comes first, but the shared item is gus's to change.
    macro_rules! rows {
        () => {
            watch_rows(&hal).map(|(v, i, it, w)| ("hal", v, i, it, w)).chain(watch_rows(&gus).map(|(v, i, it, w)| ("gus", v, i, it, w)))
        };
    }
    let none = core::findings::SiteBreaches::default();
    let list = |v: Value| v["list"].as_array().unwrap().clone();
    let off = |v: Value| v["off"].as_array().unwrap().clone();
    let r = list(watchtower(rows!(), &none));
    let brief: Vec<_> = r.iter().map(|w| (w["title"].as_str().unwrap(), w["key"].as_str().unwrap(), w["writable"].as_bool().unwrap(), w["reused_with"].as_u64().unwrap())).collect();
    assert_eq!(brief, [("Own", "hal", true, 1), ("Shared", "gus", true, 1)]);
    assert_eq!(r[0]["findings"], json!(["weak", "reused", "unsecured", "no_two_factor"]));
    assert_eq!(r[1]["findings"], json!(["weak", "reused"]));
    let groups = watchtower(rows!(), &none)["reused"].clone();
    let who = |l: &Value| l.as_array().unwrap().iter().map(|i| (i["title"].as_str().unwrap().to_string(), i["key"].as_str().unwrap().to_string(), i["writable"] == true)).collect::<Vec<_>>();
    assert_eq!((groups.as_array().unwrap().len(), who(&groups[0]["items"])), (1, vec![("Own".into(), "hal".into(), true), ("Shared".into(), "gus".into(), true)]));
    assert_eq!(groups[0]["same"], json!([]));

    // Change: the new password goes to the top of the history, and the current one stays.
    let f = fam.to_string();
    run(keep_password(&mut gus, &f, &shared.to_string(), "n3w-Pa55-word")).unwrap();
    let it: Item = serde_json::from_value(item(&gus, &f, &shared.to_string()).unwrap()).unwrap();
    assert_eq!((it.password.as_str(), it.password_history[0].password.as_str(), it.history.len()), ("hunter2", "n3w-Pa55-word", 0));
    assert_eq!(code(&run(keep_password(&mut hal, &f, &shared.to_string(), "x")).unwrap_err()), "refused");
    assert_eq!(code(&run(keep_password(&mut hal, &mine, "nope", "x")).unwrap_err()), "not_found");

    // The breach check: one request per password, archived items skipped, the shared item once,
    // a password it hasn't seen left out. Never the account's own password: not its own login's, nor another item's
    // that shares it.
    run(save_account_login(&mut hal, &url, "pw", &sk.encode(), None)).unwrap();
    run(put_item(&mut hal, &mine, None, true, r#"{"kind":"password","title":"Same as the account's","password":"pw"}"#)).unwrap();
    let own_pw = hal.own_passwords();
    assert_eq!(own_pw.iter().collect::<Vec<_>>(), ["pw"]);
    let hibp = Pwned(RefCell::default(), 200);
    let b = run(breaches(&hibp, rows!(), &own_pw)).unwrap();
    let mut asked = hibp.0.borrow().clone();
    asked.sort();
    let mut want: Vec<_> = ["hunter2", "x7#Lq-never-breached-Vb2"].map(|p| format!("GET /range/{}", core::tools::breach_prefix(p).0)).into();
    want.sort();
    assert_eq!(asked, want);
    let brief: Vec<_> = b.iter().map(|w| (w["title"].as_str().unwrap(), w["key"].as_str().unwrap(), w["count"].as_u64().unwrap())).collect();
    assert_eq!(brief, [("Own", "hal", 7), ("Shared", "gus", 7)]);
    assert_eq!(b[0]["id"], own);
    assert!(b[0]["updated"].as_u64().unwrap() > 0);
    // Dismissing the two-factor note: gone from the report into the dismissed list, without a new version; a reader
    // can't, and showing it again brings it back.
    // Another finding dismissed (by another app) isn't listed: only the two-factor one can be shown again here.
    let quiet = Item { kind: "password".into(), title: "Quiet".into(), password: "a".into(), watchtower_exclusions: vec!["weak".into()], ..Default::default() };
    gus.put_item(&fam, core::new_item_id(), quiet).unwrap();
    assert!(off(watchtower(rows!(), &none)).iter().any(|w| w["title"] == "Router"));
    run(set_dismissed(&mut hal, &mine, std::slice::from_ref(&own), "no_two_factor", true, &none)).unwrap();
    let quiet = off(watchtower(rows!(), &none));
    let brief: Vec<_> = quiet.iter().map(|w| (w["title"].as_str().unwrap(), w["findings"].clone())).collect();
    assert_eq!(brief, [("Own", json!(["no_two_factor"])), ("Router", json!(["no_two_factor"]))]);
    macro_rules! own_row {
        () => {
            list(watchtower(rows!(), &none)).into_iter().find(|w| w["id"] == own.as_str()).unwrap()
        };
    }
    assert_eq!(own_row!()["findings"], json!(["weak", "reused", "unsecured"]));
    let it: Item = serde_json::from_value(item(&hal, &mine, &own).unwrap()).unwrap();
    assert_eq!(it.history.len(), 0);
    assert_eq!(code(&run(set_dismissed(&mut hal, &f, &[shared.to_string()], "no_two_factor", true, &none)).unwrap_err()), "refused");
    run(set_dismissed(&mut hal, &mine, std::slice::from_ref(&own), "no_two_factor", false, &none)).unwrap();
    assert_eq!(own_row!()["findings"], json!(["weak", "reused", "unsecured", "no_two_factor"]));
    // A weak password isn't something to wave away.
    assert_eq!(code(&run(set_dismissed(&mut hal, &mine, std::slice::from_ref(&own), "weak", true, &none)).unwrap_err()), "refused");
    // Copies: one group, merged into the one kept, the other in Recently Deleted; a site's breach with its day.
    let twin = |pw: &str| format!(r#"{{"kind":"login","title":"Twin","username":"me","password":"{pw}","urls":["https://twin.example"],"totp":"JBSWY3DPEHPK3PXP"}}"#);
    let a = run(put_item(&mut hal, &mine, None, true, &twin("x7#Lq-first-of-two-Vb2"))).unwrap();
    let b = run(put_item(&mut hal, &mine, None, true, &twin("x7#Lq-second-of-two-Vb2"))).unwrap();
    let sites = core::findings::SiteBreaches::parse(br#"[{"Title":"Twin","Domain":"twin.example","BreachDate":"2090-01-02","AddedDate":"2090-01-03T00:00:00Z","DataClasses":["Passwords"],"IsVerified":true}]"#).unwrap();
    let w = watchtower(rows!(), &sites);
    let g = &w["duplicates"][0];
    assert_eq!((g["key"].as_str(), g["items"].as_array().unwrap().len(), &g["passwords_differ"], &g["writable"]), (Some("hal"), 2, &json!(true), &json!(true)));
    let row = w["list"].as_array().unwrap().iter().find(|w| w["id"] == a.as_str()).unwrap();
    assert_eq!((&row["findings"], &row["breach"], &row["copies"]), (&json!(["breached_site", "duplicate"]), &json!({"name": "Twin", "date": 3_787_034_400_000u64}), &json!(1)));
    let at = |v: &str, i: &str| (0, v.parse::<Hex>().unwrap(), i.parse::<Hex>().unwrap());
    let p = merge_preview(&[&hal], &[at(&mine, &a), at(&mine, &b), at(&f, &shared.to_string())]);
    assert_eq!((p["items"].as_array().unwrap().iter().map(|i| i["at"].as_u64().unwrap()).collect::<BTreeSet<_>>().len(), &p["passwords_differ"]), (3, &json!(true)));
    assert!(run(merge_items(&mut [&mut hal], at(&mine, &a), &[at(&mine, &b)])).unwrap()[0].is_ok());
    assert!(watchtower(rows!(), &none)["duplicates"].as_array().unwrap().is_empty());
    let it: Item = serde_json::from_value(item(&hal, &mine, &a).unwrap()).unwrap();
    assert!(it.password.contains("first") && it.password_history[0].password.contains("second"));
    assert_eq!(code(&run(merge_items(&mut [&mut hal], at(&f, &shared.to_string()), &[at(&mine, &a)])).unwrap_err()), "refused");
    // A deleted item's password can't be changed from Watchtower.
    run(set_trashed(&mut hal, &mine, &own, true)).unwrap();
    assert_eq!(code(&run(keep_password(&mut hal, &mine, &own, "x")).unwrap_err()), "refused");
    // Not available: said, not taken for "nothing found".
    assert!(matches!(run(breaches(&Pwned(RefCell::default(), 503), rows!(), &own_pw)), Err(Error::Server(503, _))));
}

/// The team part of People (UI.md "People"): null without teams; owner, member and invitee views,
/// seats, declining, removing, handing over (the former owner who still pays manages it) and leaving.
#[test]
fn the_web_app_runs_a_team() {
    let off = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let s = run(signup(|| Later(Http::new(&off)), "alice", "pw", None, "Web")).unwrap().session.unwrap();
    assert_eq!(run(people_page(&s, "")).unwrap()["teams"], Value::Null, "no teams");

    let portal = "https://billing.stripe.com/p/login/test";
    let (url, path) = server_at(plaintext_server::Config { open_signup: true, teams: true, stripe_portal: Some(portal.into()), ..Default::default() });
    let new = |name: &str| run(signup(|| Later(Http::new(&url)), name, "pw", None, "Web")).unwrap().session.unwrap();
    let (_root, mut bob, mut carol, mut dave) = (new("root"), new("bob"), new("carol"), new("dave"));
    let none = json!({ "team": null, "invites": [] });
    let team = |s: &Session<Later>| run(people_page(s, "")).unwrap()["teams"].clone();
    assert_eq!(team(&bob), none);
    assert_eq!(code(&run(team_do(&mut bob, "create", r#"{"name":"Fam","seats":0}"#)).unwrap_err()), "refused");
    run(team_do(&mut bob, "create", r#"{"name":" Fam ","seats":2}"#)).unwrap();
    run(team_do(&mut bob, "seats", "3")).unwrap();
    let t = team(&bob)["team"].clone();
    assert_eq!((&t["name"], &t["is_owner"], &t["asked"], &t["paid"], &t["until"]), (&json!("Fam"), &json!(true), &json!(3), &json!(false), &Value::Null));
    let e = run(add_people(&mut bob, &url, r#"{"username":"carol","team":true}"#)).unwrap_err();
    assert_eq!(code(&e), "refused", "nobody is invited before it pays: {e}");

    // Paid for by bob's subscription (written straight into the server's database, where Stripe's webhook would).
    let sql = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    sql.execute(&format!("UPDATE teams SET until = {}, seats = 3, subscription = 'sub_t', buyer = (SELECT id FROM accounts WHERE username = 'bob')", now() + 86400), []).unwrap();
    let t2 = team(&bob)["team"].clone();
    assert_eq!((&t2["manage"], &t2["bought"]), (&json!(portal), &json!(true)), "its buyer manages it");
    run(add_people(&mut bob, &url, r#"{"username":" Carol ","team":true}"#)).unwrap();
    let link = run(add_people(&mut bob, &url, r#"{"team":true}"#)).unwrap().unwrap();
    let page = run(people_page(&bob, &format!("{url}/"))).unwrap();
    let open = &page["links"][0];
    assert_eq!((&open["link"], &open["team"], &open["vaults"], &page["seat"]), (&json!(link), &json!(true), &json!([]), &json!("buy")), "it holds the last seat");
    run(team_do(&mut bob, "take_back", open["id"].as_str().unwrap())).unwrap();
    let page = run(people_page(&bob, &url)).unwrap();
    assert_eq!((&page["links"], &page["seat"]), (&json!([]), &json!("free")));
    run(add_people(&mut bob, &url, r#"{"username":"dave","team":true}"#)).unwrap();
    let id = t["id"].as_str().unwrap();
    assert_eq!(team(&carol)["invites"], json!([{ "team": id, "name": "Fam", "owner": "bob" }]));
    run(sync(&mut dave)).unwrap();
    assert_eq!(run(inbox(&mut dave)).unwrap(), json!([{ "id": id, "from": "bob", "verified": false, "agent": false, "expires": null, "team": "Fam" }]));
    run(team_do(&mut dave, "decline", id)).unwrap();
    assert_eq!(run(inbox(&mut dave)).unwrap(), json!([]));
    assert_eq!(team(&dave), none);
    run(team_do(&mut carol, "join", id)).unwrap();
    let seen = team(&carol)["team"].clone();
    assert_eq!((&seen["is_owner"], &seen["members"], &seen["checkout"], &seen["manage"]), (&json!(false), &json!([]), &Value::Null, &Value::Null), "members see the name and owner only");
    let t = team(&bob)["team"].clone();
    let rows: Vec<_> = t["members"].as_array().unwrap().iter().map(|m| (m["username"].as_str().unwrap(), m["verified"].as_bool().unwrap(), m["is_me"].as_bool().unwrap())).collect();
    assert_eq!(rows, [("bob", true, true), ("carol", false, false)]);
    assert_eq!(t["invited"], json!([]), "dave declined");
    assert!(t["members"][1]["last_active"].as_u64().is_some_and(|l| l <= now() && l + 600 > now()), "seconds, like joined");

    // Removing her offers bob's vaults that list her; she's out of the team, still in the vault.
    let v = run(create_vault(&mut bob, "Family")).unwrap();
    run(share_vault(&mut bob, &v, "carol", "writer", None)).unwrap();
    assert_eq!(run(team_do(&mut bob, "vaults", "carol")).unwrap(), json!([v]), "a team vault: one bob owns that lists her");
    run(team_do(&mut bob, "remove", "carol")).unwrap();
    assert_eq!(team(&carol), none);
    assert_eq!(code(&run(team_do(&mut bob, "nope", "")).unwrap_err()), "refused");

    // Back in, she's handed the team; bob, whose card still pays, sees Manage, and leaves.
    run(add_people(&mut bob, &url, r#"{"username":"carol","team":true}"#)).unwrap();
    run(team_do(&mut carol, "join", id)).unwrap();
    run(team_do(&mut bob, "owner", "carol")).unwrap();
    let was = team(&bob)["team"].clone();
    assert_eq!((&was["is_owner"], &was["owner"], &was["manage"], &was["bought"], &was["members"]), (&json!(false), &json!("carol"), &json!(portal), &json!(true), &json!([])));
    let now_owner = team(&carol)["team"].clone();
    assert_eq!((&now_owner["is_owner"], &now_owner["bought"]), (&json!(true), &json!(false)), "her seat changes don't charge bob's card");
    assert_eq!(code(&run(team_do(&mut carol, "leave", "")).unwrap_err()), "refused", "the owner hands it on or deletes it");
    run(team_do(&mut bob, "leave", "")).unwrap();
    assert_eq!(team(&bob), none);
    run(team_do(&mut carol, "delete", "")).unwrap();
    assert_eq!(team(&carol), none);
    let _ = std::fs::remove_file(&path);
}

/// The built-in logos (UI.md "Icons"), as the web app and the extension draw them: the shared matcher and colors.
#[test]
fn brand_tiles() {
    assert_eq!(brand(&Item { title: "Work".into(), urls: vec!["https://accounts.google.com/".into()], ..Default::default() }), "google");
    assert_eq!(brand(&Item { title: "Notes about the garden".into(), ..Default::default() }), "");
    let card = r#"{"title":"Daily","kind":"card","sections":[{"fields":[{"label":"Number","type":"card_number","value":"4242424242424242"}]}]}"#;
    assert_eq!((item_brand(card.into()), item_brand(r#"{"title":"Google"}"#.into()), item_brand("no".into())), ("visa".into(), "google".into(), String::new()));
    let t = brand_tile("telegram").unwrap();
    assert_eq!((t["title"].as_str(), t["light"]["fill"].as_str(), t["light"]["glyph"].as_str()), (Some("Telegram"), Some("#26a5e4"), Some("#ffffff")));
    assert!(t["light"]["border"].is_null() && t["layers"].as_array().unwrap().is_empty() && t["path"].as_str().unwrap().starts_with(['M', 'm']));
    // Google's G in its own colors, on white: bordered in light mode only.
    let g = brand_tile("google").unwrap();
    assert_eq!((g["layers"].as_array().unwrap().len(), g["layers"][0]["color"].as_str()), (4, Some("#ea4335")));
    assert_eq!((g["light"]["fill"].as_str(), g["light"]["border"].as_str(), g["dark"]["border"].as_str()), (Some("#ffffff"), Some("#e4e3dc"), None));
    // Black brands are lifted in dark mode.
    assert_eq!(brand_tile("anthropic").unwrap()["dark"]["fill"], "#2a2a27");
    assert!(brand_tile("nope").is_none() && brand_tile("").is_none());
}

/// The editor's Save: `save_here` makes no request and shows the item at once; `push_vault` sends it (a pull and a
/// push) and makes no version of its own; offline it waits here for the next sync.
#[test]
fn save_here_then_push() {
    let url = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let r = run(signup(|| Later(Http::new(&url)), "dana", "pw", None, "Web")).unwrap();
    let mut s = r.session.unwrap();
    let vault = vaults(&s)[0]["id"].as_str().unwrap().to_string();
    let (mut other, _) = run(add(Later(Http::new(&url)), "pw", &r.secret_key, "CLI")).unwrap();

    // Offline: kept here with no request, and its push waits for the next sync without failing.
    let mut off = restore(Later(Http::new("http://127.0.0.1:9")), &session_state(&s), &local_state(&s)).unwrap();
    let id = save_here(&mut off, &vault, None, true, r#"{"kind":"note","title":"Offline"}"#).unwrap();
    assert_eq!(items(&off, "offline", "all", None)[0]["id"], id);
    run(push_vault(&mut off, &vault)).unwrap();

    let id = plaintext_client::plaintext_core::new_item_id().to_string();
    assert_eq!(save_here(&mut s, &vault, Some(&id), true, r#"{"kind":"login","title":"Router"}"#).unwrap(), id);
    let got: Item = serde_json::from_value(item(&s, &vault, &id).unwrap()).unwrap();
    save_here(&mut s, &vault, Some(&id), false, &serde_json::to_string(&Item { title: "Router (edited)".into(), ..got }).unwrap()).unwrap();
    assert_eq!(items(&s, "router", "all", None)[0]["title"], "Router (edited)");
    run(sync(&mut other)).unwrap();
    assert!(items(&other, "router", "all", None).is_empty(), "not sent yet");
    run(push_vault(&mut s, &vault)).unwrap();
    run(sync(&mut other)).unwrap();
    let there: Item = serde_json::from_value(item(&other, &vault, &id).unwrap()).unwrap();
    assert_eq!((there.title.as_str(), there.history.len()), ("Router (edited)", 1), "the edit's version, none for sending");
    assert!(save_here(&mut s, &vault, Some("nope"), false, "{}").is_err());
}

/// The history of generated values as the browser keeps it: sealed, and rewritten only once something is too old.
#[test]
fn generated_values() {
    let keys = Keys { id: [7; 16], account_key: Zeroizing::new([9; 32]) };
    let now = 1_800_000_000;
    let one = generated_add(&keys, None, now, "Tr0ub4dor", false, "https://www.shop.example/join").unwrap();
    assert!(!String::from_utf8_lossy(&STANDARD.decode(&one).unwrap()).contains("Tr0ub4dor"));
    let two = generated_add(&keys, Some(&one), now + 86400, "calmotter42", true, "").unwrap();
    assert_eq!(generated_add(&keys, Some(&two), now, "", false, ""), None);
    let r = generated_list(&keys, &two, now + 86400);
    assert_eq!((r["list"][0]["value"].as_str(), r["list"][1]["site"].as_str(), r["sealed"].is_null()), (Some("calmotter42"), Some("shop.example"), true));
    let later = generated_list(&keys, &two, now + 30 * 86400);
    assert_eq!(later["list"].as_array().unwrap().len(), 1);
    assert_eq!(generated_list(&keys, later["sealed"].as_str().unwrap(), now + 30 * 86400), json!({ "list": later["list"], "sealed": null }));
    assert_eq!(generated_list(&keys, &two, now + 60 * 86400), json!({ "list": [], "sealed": "" }));
}

/// *Nearby* in the browser: what's saved at a place is found there, the closest first, and not elsewhere.
#[test]
fn nearby_items() {
    let url = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let mut s = run(signup(|| Later(Http::new(&url)), "gail", "pw", None, "Web")).unwrap().session.unwrap();
    let vault = vaults(&s)[0]["id"].as_str().unwrap().to_string();
    let mut add = |title: &str, value: &str| save_here(&mut s, &vault, None, true, &json!({"kind": "note", "title": title, "sections": [{"fields": [{"label": "Location", "type": "location", "value": value}]}]}).to_string()).unwrap();
    add("Office", "52.5265, 13.4132");
    add("Locker", &location_moved("Gym", 52.5219, 13.4132));
    add("Shop", "Main St 5");
    let near = |lat: f64, q: &str| nearby(&s, lat, 13.4132, 5.0, q).iter().map(|r| format!("{} {:.0}", r["title"].as_str().unwrap(), r["meters"].as_f64().unwrap())).collect::<Vec<_>>();
    assert_eq!((near(52.5219, ""), near(52.5219, "gym"), near(48.1, "")), (vec!["Locker 0".to_string(), "Office 511".into()], vec!["Locker 0".to_string()], vec![]));
    let placed = |t: &str| items(&s, t, "all", None)[0]["placed"].as_bool().unwrap();
    assert!(placed("Locker") && !placed("Shop"));
}

/// Passkeys the extension answers by itself (wasm/src/passkeys.rs): made, signed in with and refused as in the apps.
#[test]
fn passkeys_without_the_app() {
    use crate::passkeys::{asked, make, places, rows, sign, target};
    use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
    let url = server();
    let (sk, cli) = Session::signup(Http::new(&url), "alice", "pw", None, "cli").unwrap();
    let mut cli = cli.unwrap();
    cli.sync().unwrap();
    let vault = cli.default_vault().unwrap();
    let gh = core::new_item_id();
    let login = |title: &str, user: &str, site: &str| Item { kind: "login".into(), title: title.into(), username: user.into(), password: "p".into(), urls: vec![site.into()], ..Default::default() };
    cli.put_item(&vault, gh, login("GitHub", "alice", "https://github.com")).unwrap();
    let (mut s, _) = run(add(Later(Http::new(&url)), "pw", &sk.encode(), "Chrome")).unwrap();
    run(s.sync_async()).unwrap();

    let page = "https://github.com/settings";
    let create = |rp: &str, user: &str| json!({ "rp": { "id": rp, "name": "Site" }, "user": { "id": "dQ", "name": user, "displayName": "" }, "challenge": "Y2g", "algs": [-7, -257], "attachment": null, "exclude": [], "prf": { "eval": { "first": "aGk" } } });
    let get = |rp: &str, allow: Value| json!({ "rpId": rp, "challenge": "Y2g", "allow": allow, "prf": { "eval": { "first": "aGk" } } });
    let refused = |r: Result<Value, Error>| assert_eq!(code(&r.unwrap_err()), "refused");
    // The place picked at first, and a passkey saved there, as the background does.
    let picked = |s: &Session<Later>, r: &Value, page: &str| plaintext_client::order_passkey_places(places(s, r, page, "").unwrap()).into_iter().find(|p| p.picked).unwrap();
    let save = |s: &mut Session<Later>, r: &Value, page: &str| {
        let p = picked(s, r, page);
        let t = run(target(s, r, page, &p))?;
        run(make(s, r, page, &p.vault, t))
    };

    // Another site, a public suffix, plain http, a security key, no ES256 and a list that doesn't read: the browser's.
    assert_eq!(asked(&create("github.com", "alice"), page).unwrap(), json!({ "site": "github.com", "user": "alice", "framed": null }));
    refused(asked(&create("github.com", "alice"), "https://github.com.evil.example/"));
    refused(asked(&create("com", "alice"), page));
    refused(asked(&get("github.com", json!([])), "http://github.com/"));
    let with = |k: &str, v: Value| {
        let mut r = create("github.com", "alice");
        r[k] = v;
        r
    };
    refused(asked(&with("attachment", json!("cross-platform")), page));
    // A frame in another site's page: the prompt gets both, and only where that page could ask itself.
    assert_eq!(asked(&with("top", json!("https://shop.example/pay")), page).unwrap()["framed"], json!({ "site": "github.com", "top": "shop.example" }));
    refused(asked(&with("top", json!("http://shop.example/")), page));
    refused(asked(&with("top", json!(1)), page));
    refused(asked(&with("algs", json!([-257])), page));
    refused(asked(&get("github.com", json!(["!"])), page));

    // Made: into the site's login with this username, on the server before the site hears of it.
    assert_eq!(rows(&s, &get("github.com", json!([])), page).unwrap(), Vec::<Value>::new());
    let fit = |s: &Session<Later>| picked(s, &create("github.com", "alice"), page).fit;
    assert_eq!(fit(&s), 1);
    let made = save(&mut s, &create("github.com", "alice"), page).unwrap();
    assert_eq!(fit(&s), 0);
    cli.sync().unwrap();
    let it = cli.vaults[&vault].get(&gh).unwrap().clone();
    assert_eq!((it.passkeys.len(), it.passkeys[0].rp_id.as_str(), it.password.as_str()), (1, "github.com", "p"));
    // No login of theirs there: a new one.
    save(&mut s, &create("example.com", "bob"), "https://login.example.com/").unwrap();
    cli.sync().unwrap();
    assert!(cli.vaults[&vault].items().any(|(_, i)| i.title == "Site" && i.username == "bob" && i.passkeys.len() == 1));

    // Signed in with: the same PRF output as when it was made, and the site's lists kept to.
    let id = made["credentialId"].as_str().unwrap().to_string();
    let r = rows(&s, &get("github.com", json!([id])), page).unwrap();
    assert_eq!((r.len(), r[0]["user"].as_str(), r[0]["credential"].as_str()), (1, Some("alice"), Some(id.as_str())));
    assert!(rows(&s, &get("github.com", json!(["AAAA"])), page).unwrap().is_empty());
    assert!(rows(&s, &create("github.com", "alice"), page).unwrap().is_empty(), "the site has none of ours");
    assert_eq!(rows(&s, &with("exclude", json!([id])), page).unwrap().len(), 1);
    let (v, i) = (vault.to_string(), gh.to_string());
    let a = run(sign(&mut s, &get("github.com", json!([])), page, &v, &i, &id)).unwrap();
    assert_eq!((&a["prf"]["results"]["first"], a["userHandle"].as_str()), (&made["prf"]["results"]["first"], Some("dQ")));
    let data: Value = serde_json::from_slice(&B64URL.decode(a["clientDataJSON"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!((data["type"].as_str(), data["challenge"].as_str(), data["origin"].as_str()), (Some("webauthn.get"), Some("Y2g"), Some("https://github.com")));
    assert_eq!((&data["crossOrigin"], data.get("topOrigin")), (&json!(false), None));
    let mut framed = get("github.com", json!([]));
    framed["top"] = json!("https://shop.example/pay");
    let a = run(sign(&mut s, &framed, page, &v, &i, &id)).unwrap();
    let data: Value = serde_json::from_slice(&B64URL.decode(a["clientDataJSON"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!((data["origin"].as_str(), &data["crossOrigin"], data["topOrigin"].as_str()), (Some("https://github.com"), &json!(true), Some("https://shop.example")));
    refused(run(sign(&mut s, &get("github.com", json!(["AAAA"])), page, &v, &i, &id)));
    refused(run(sign(&mut s, &get("example.com", json!([])), page, &v, &i, &id)));

    // An imported one that counts goes on from the server's count, and saves it.
    for n in [3, 7] {
        run(s.sync_async()).unwrap(); // has the 3, not the 7
        let mut counted = cli.vaults[&vault].get(&gh).unwrap().clone();
        counted.passkeys[0].counter = n;
        cli.put_item(&vault, gh, counted).unwrap();
    }
    let a = run(sign(&mut s, &get("github.com", json!([])), page, &v, &i, &id)).unwrap();
    assert_eq!(B64URL.decode(a["authenticatorData"].as_str().unwrap()).unwrap()[33..], 8u32.to_be_bytes());
    cli.sync().unwrap();
    assert_eq!(cli.vaults[&vault].get(&gh).unwrap().passkeys[0].counter, 8);

    // The login picked is gone by the time it's saved: refused, and nothing is made.
    let p = picked(&s, &create("github.com", "alice"), page);
    cli.set_trashed(&vault, gh, true).unwrap();
    assert!(matches!(run(target(&mut s, &create("github.com", "alice"), page, &p)), Err(Error::Refused(_))));

    // A save the server never took gives the site nothing, and the copies kept before it don't hold it.
    let (state, kept) = (session_state(&s), local_state(&s));
    PROXY.set(Some((false, 502)));
    let r = save(&mut s, &create("down.example", "alice"), "https://down.example/");
    PROXY.set(None);
    assert!(r.is_err());
    let s = restore(Later(Http::new(&url)), &state, &kept).unwrap();
    assert!(rows(&s, &get("down.example", json!([])), "https://down.example/").unwrap().is_empty());
}

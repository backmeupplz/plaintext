//! End to end over real HTTP: a family, a shared vault, an agent, inbox, links,
//! files, password change, and a database that never holds anything readable.

#[path = "../../server/src/testdir.rs"]
pub(crate) mod testdir;

use super::*;
use plaintext_core::crypto::{AgentKey, derive_agent};
use plaintext_core::item::Item;

fn server() -> (String, std::path::PathBuf) {
    server_with(plaintext_server::Config { setup_code: Some("first-run-code".into()), ..Default::default() })
}

fn server_with(cfg: plaintext_server::Config) -> (String, std::path::PathBuf) {
    let path = testdir::dir().join(format!("plaintext-e2e-{}.db", hex::encode(plaintext_core::crypto::random::<8>())));
    (server_at(&path, cfg), path)
}

/// A server on an existing database (a restart with other settings).
fn server_at(path: &std::path::Path, cfg: plaintext_server::Config) -> String {
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async move {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(l.local_addr().unwrap()).unwrap();
            plaintext_server::serve(l, db, cfg).await.unwrap();
        });
    });
    format!("http://{}", rx.recv().unwrap())
}

fn login(url: &str, pw: &str, sk: &SecretKey) -> Session<Http> {
    Session::login(Http::new(url), &derive(pw, sk), "test").unwrap()
}

/// Sign up and sign in, both expected to work.
fn join<T: Transport>(t: T, username: &str, pw: &str, invite: Option<&str>, device: &str) -> (SecretKey, Session<T>) {
    let (sk, s) = Session::signup(t, username, pw, invite, device).unwrap();
    let mut s = s.unwrap();
    if let Some(code) = invite {
        s.trust_inviter(code).unwrap();
    }
    (sk, s)
}

fn item(title: &str, pw: &str) -> Item {
    Item { kind: "login".into(), title: title.into(), username: format!("{title}-user"), password: pw.into(), ..Default::default() }
}

fn status(r: Result<impl Sized>) -> u16 {
    match r {
        Err(Error::Server(code, _)) => code,
        Ok(_) => 200,
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn family_agent_and_sharing() {
    let (url, path) = server();

    // The first user becomes the admin; the next needs an invite.
    assert_eq!(status(Session::signup(Http::new(&url), "mallory", "pw", None, "x")), 403, "the setup code guards the first account");
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    assert!(alice.admin);
    assert_eq!(status(Session::signup(Http::new(&url), "bob", "bob pw", None, "phone")), 403);
    let code = alice.invite().unwrap();
    let (bsk, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    assert!(!bob.admin);
    assert_eq!(status(Session::signup(Http::new(&url), "carol", "pw", Some(&code), "x")), 403); // used up
    alice.sync().unwrap();
    assert!(alice.keyring.contacts["bob"].verified, "the invite proof verifies bob for alice");
    assert!(bob.keyring.contacts["alice"].verified, "the invite code verifies alice for bob");

    // Personal items sync to alice's second device.
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    let id = plaintext_core::new_item_id();
    alice.put_item(&personal, id, item("Bank of Nowhere", "SuperSecret-9431")).unwrap();
    let mut alice2 = login(&url, "alice pw", &ask);
    alice2.sync().unwrap();
    assert_eq!(alice2.one("bank of nowhere", None).unwrap().2.password, "SuperSecret-9431");

    // A family vault shared with bob as a writer.
    let fam = alice.create_vault("Family vault").unwrap();
    alice.put_item(&fam, plaintext_core::new_item_id(), item("Netflix", "n3tfl1x-pass")).unwrap();
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    bob.sync().unwrap();
    assert_eq!(bob.vaults[&fam].meta.name, "Family vault");
    let (_, nid, mut netflix) = bob.one("netflix", None).unwrap();
    netflix.notes = "shared login, don't change".into();
    bob.put_item(&fam, nid, netflix).unwrap();
    alice.sync().unwrap();
    assert_eq!(alice.vaults[&fam].get(&nid).unwrap().notes, "shared login, don't change");
    assert!(bob.one("bank of nowhere", None).is_err(), "bob can't see alice's personal vault");
    // The Account vault holds the account's own login, so it's never shared with anyone new.
    alice.save_account_login(&url, "alice pw", &ask.encode(), None).unwrap();
    let account = alice.account_vault().unwrap();
    assert!(matches!(alice.share_vault(&account, "bob", Role::Reader, None), Err(Error::Refused(_))));
    assert!(alice.vaults[&account].role("bob", now()).is_none());

    // Removing bob replaces the key; he loses the vault and can't fetch it.
    alice.revoke(&fam, "bob").unwrap();
    alice.put_item(&fam, plaintext_core::new_item_id(), item("New after bob", "after-revoke-secret")).unwrap();
    bob.sync().unwrap();
    assert!(!bob.vaults.contains_key(&fam));
    assert_eq!(status(bob.call::<VaultResponse>("GET", &format!("/v1/vaults/{fam}?since=0"), NONE)), 404);

    // An agent with read-only, expiring access to one vault.
    let ci = alice.create_vault("CI").unwrap();
    alice.put_item(&ci, plaintext_core::new_item_id(), item("Deploy token", "ghp_deploy_token_123")).unwrap();
    let key = alice.create_agent("ci-bot").unwrap().0;
    alice.share_vault(&ci, "ci-bot", Role::Reader, Some(now() + 3600)).unwrap();
    let key = AgentKey::parse(&key.encode()).unwrap();
    let mut agent = Session::login(Http::new(&url), &derive_agent(&key), "ci").unwrap();
    agent.sync().unwrap();
    assert_eq!(agent.vaults.len(), 1);
    assert_eq!(agent.one("deploy token", None).unwrap().2.password, "ghp_deploy_token_123");
    assert!(agent.find("netflix", None).is_empty());
    // Read-only: the client refuses, and so does the server if the client misbehaves.
    agent.vaults.get_mut(&ci).unwrap().put(plaintext_core::new_item_id(), item("x", "y"));
    agent.sync().unwrap(); // a reader's sync never pushes, and says why
    assert!(agent.problems.iter().any(|p| p.contains("only read")), "{:?}", agent.problems);
    let agent_me = agent.me();
    let av = agent.vaults.get_mut(&ci).unwrap();
    assert_eq!(av.push(&agent_me, now()).err(), Some(plaintext_core::Error::ReadOnly));
    av.roster.as_mut().unwrap().members.iter_mut().for_each(|m| m.role = Role::Writer);
    let put = av.push(&agent_me, now()).unwrap();
    assert_eq!(status(agent.call::<()>("PUT", &format!("/v1/vaults/{ci}"), Some(&put))), 403);
    assert!(alice.audit(&ci).unwrap().iter().any(|e| e.username == "ci-bot" && e.action == "read"));
    // A vault it makes is its owner's too (DESIGN "Agents").
    let mine = agent.create_vault("mine").unwrap();
    alice.sync().unwrap();
    assert_eq!((alice.vaults[&mine].role("alice", now()), alice.vaults[&mine].role("ci-bot", now())), (Some(Role::Owner), Some(Role::Owner)));
    assert_eq!(status(agent.invite()), 403);

    // The agent asks its owner for something; the owner sees it.
    agent.send("alice", &Content::Request("need the prod DB password for the migration".into()), None).unwrap();
    let inbox = alice.inbox().unwrap();
    let (from, msg) = &inbox[0];
    assert_eq!(from, "ci-bot");
    let (m, c) = msg.as_ref().unwrap();
    assert_eq!(*c, Content::Request("need the prod DB password for the migration".into()));
    alice.delete_message(&m.id).unwrap();

    // Alice shares one item with bob's inbox, and makes a link for anyone.
    alice.send("bob", &Content::Item(Box::new(item("Home Wifi", "hunter2hunter2"))), Some(now() + 60)).unwrap();
    let got = bob.inbox().unwrap();
    assert!(matches!(&got[0].1, Ok((_, Content::Item(i))) if i.password == "hunter2hunter2"));
    let link = alice.create_link(LINK_PAGE, &url, &item("Door code", "4711-door"), now() + 600, Some(1)).unwrap();
    let rest = link.split('#').nth(1).unwrap();
    let parts: Vec<&str> = rest.rsplitn(3, '/').collect();
    let (frag, lid) = (parts[0], parts[1].parse::<Hex>().unwrap());
    assert_eq!(open_link(&Http::new(&url), &lid, frag).unwrap().password, "4711-door");
    assert_eq!(status(open_link(&Http::new(&url), &lid, frag)), 404, "one view only");

    // Files are sealed client-side with their own key.
    let f = alice.upload_file(&personal, "passport.pdf", b"%PDF passport scan").unwrap();
    assert_eq!(alice.download_file(&personal, &f).unwrap(), b"%PDF passport scan");

    // Password change: other sessions end, the old password stops working.
    alice.change_password(&derive("alice pw", &ask), &ask, "new alice pw").unwrap();
    assert_eq!(status(alice2.sessions()), 401);
    assert!(Session::login(Http::new(&url), &derive("alice pw", &ask), "x").is_err());
    let mut alice3 = login(&url, "new alice pw", &ask);
    alice3.sync().unwrap();
    assert!(alice3.one("bank of nowhere", None).is_ok());
    assert_eq!(alice3.sessions().unwrap().len(), 2);

    // Disabling an agent cuts it off.
    alice.disable_user("ci-bot").unwrap();
    assert_eq!(status(agent.sync()), 401);
    let _ = bsk;

    // The database holds nothing readable. It also holds ~150k distinct characters of
    // base64, where a short alphanumeric needle turns up by chance ("Wifi" did, ~1% of runs):
    // each needle has a space or punctuation, or at least 7 alphanumerics.
    let mut raw = std::fs::read(&path).unwrap();
    raw.extend(std::fs::read(path.with_extension("db-wal")).unwrap_or_default());
    assert!(raw.windows(5).any(|w| w == b"alice"), "positive control: usernames are stored");
    for needle in [
        "SuperSecret", "Bank of Nowhere", "Netflix", "n3tfl1x", "shared login", "Family vault", "Deploy token", "ghp_deploy",
        "after-revoke", "prod DB password", "hunter2", "Home Wifi", "Door code", "4711-door", "New after bob", "passport", "alice pw",
    ] {
        assert!(!raw.windows(needle.len()).any(|w| w == needle.as_bytes()), "found {needle:?} in the database");
    }
    let _ = std::fs::remove_file(&path);
}

/// A server that lies: it can serve an old keyring, hide a vault, replay an
/// old (genuine) vault response, or report another time in file listings.
struct Evil {
    inner: Http,
    old_keyring: std::cell::RefCell<Option<B64>>,
    hide: std::cell::Cell<Option<Hex>>,
    replay: std::cell::RefCell<Option<(String, Vec<u8>)>>,
    /// `replay`, for the first request only.
    once: std::cell::RefCell<Option<(String, Vec<u8>)>>,
    files_now: std::cell::Cell<Option<u64>>,
    /// File listings asked for (pages).
    listings: std::cell::Cell<u32>,
    /// A vault to list as a child agent's (`child_vaults`) instead of among the account's own.
    as_child: std::cell::Cell<Option<Hex>>,
    /// A vault to list among the account's own, which it may not be in (its pulls `replay` a forged one).
    listed: std::cell::Cell<Option<Hex>>,
    /// Answer this method on exactly this path with this status instead.
    fail: std::cell::RefCell<Option<(&'static str, String, u16)>>,
}

impl Transport for Evil {
    fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
        if method == "GET" && path.split('?').next().is_some_and(|p| p.ends_with("/files")) {
            self.listings.set(self.listings.get() + 1);
        }
        if let Some((m, p, status)) = &*self.fail.borrow()
            && method == *m
            && path == p
        {
            return Ok((*status, br#"{"error":"not now"}"#.to_vec()));
        }
        if method == "GET" && self.once.borrow().as_ref().is_some_and(|(prefix, _)| path.starts_with(prefix.as_str())) {
            return Ok((200, self.once.take().unwrap().1));
        }
        if let Some((prefix, bytes)) = &*self.replay.borrow()
            && method == "GET"
            && path.starts_with(prefix.as_str())
        {
            return Ok((200, bytes.clone()));
        }
        let (status, bytes) = self.inner.send(method, path, token, body)?;
        if method == "GET" && path == "/v1/account" && status == 200 {
            let mut acct: AccountResponse = serde_json::from_slice(&bytes).unwrap();
            if let Some(k) = &*self.old_keyring.borrow() {
                acct.keyring = k.clone();
            }
            if let Some(h) = self.hide.get() {
                acct.vaults.retain(|v| *v != h);
            }
            if let Some(c) = self.as_child.get() {
                acct.vaults.retain(|v| *v != c);
                acct.child_vaults.push(c);
            }
            if let Some(l) = self.listed.get().filter(|l| !acct.vaults.contains(l) && self.as_child.get() != Some(*l)) {
                acct.vaults.push(l);
            }
            return Ok((status, serde_json::to_vec(&acct).unwrap()));
        }
        if let Some(now) = self.files_now.get()
            && method == "GET"
            && path.ends_with("/files")
            && status == 200
        {
            let mut list: FileList = serde_json::from_slice(&bytes).unwrap();
            list.now = now;
            return Ok((status, serde_json::to_vec(&list).unwrap()));
        }
        Ok((status, bytes))
    }

    fn host(&self) -> String {
        self.inner.host()
    }
}

/// The account's own login lives in the Account vault, which is never shared; Personal is shared like any other
/// vault once the login has left it and its key has changed (DESIGN "The account's own login").
#[test]
fn personal_shared_once_the_account_login_leaves_it() {
    let (url, _path) = server();
    let (sk, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    let epoch = |s: &Session<Http>, v: &Hex| s.vaults[v].roster.as_ref().unwrap().epoch;
    let holds_login = |s: &Session<Http>| {
        s.vaults.values().any(|v| v.items().any(|(_, it)| it.password == "alice pw" || serde_json::to_string(it).unwrap().contains(&sk.encode())))
    };
    // An older client saved the login in Personal at signup, kit and all, and Personal was shared before the rule.
    let mut own = account_login(&url, "alice", "alice pw", &sk.encode());
    own.files.push(alice.upload_file(&personal, "kit.pdf", b"%PDF kit").unwrap());
    alice.put_item(&personal, plaintext_core::new_item_id(), own.clone()).unwrap();
    alice.put_item(&personal, plaintext_core::new_item_id(), item("Bank", "bank pw")).unwrap();
    alice.grant_vault(&personal, "bob", Role::Reader, None, false).unwrap();
    let sealed = epoch(&alice, &personal);
    assert!(alice.account_vault().is_none() && matches!(alice.check_share(&personal, "carol"), Err(Error::Refused(_))));

    // The next sync moves it into a new Account vault, attachment too, and gives Personal a new key.
    alice.sync().unwrap();
    let account = alice.account_vault().unwrap();
    assert!(epoch(&alice, &personal) > sealed, "Personal got a new key");
    assert!(alice.find_in("plaintext", Some(&personal), false).is_empty() && alice.find_in("plaintext", Some(&personal), true).is_empty());
    let (_, _, moved) = alice.one("plaintext", Some(&account)).unwrap();
    assert_eq!((moved.password.as_str(), moved.files.len()), ("alice pw", 1));
    assert_eq!(alice.download_file(&account, &moved.files[0]).unwrap(), b"%PDF kit");
    // New items still go to Personal; another device finds the same Account vault and makes none.
    assert_eq!(alice.default_vault().unwrap(), personal);
    let mut laptop2 = login(&url, "alice pw", &sk);
    laptop2.sync().unwrap();
    assert_eq!((laptop2.account_vault(), laptop2.vaults.len()), (Some(account), 2));
    // The member from before the rule keeps Personal, under its new key, without the login.
    bob.sync().unwrap();
    assert!(bob.one("bank", None).is_ok() && !holds_login(&bob));

    // Personal can now be given to an agent, which can't read the login: it has no key to the Account vault.
    let key = AgentKey::parse(&alice.create_agent("cleanup").unwrap().0.encode()).unwrap();
    alice.share_vault(&personal, "cleanup", Role::Reader, None).unwrap();
    let mut agent = Session::login(Http::new(&url), &derive_agent(&key), "audit").unwrap();
    agent.sync().unwrap();
    assert_eq!(agent.one("bank", None).unwrap().2.password, "bank pw");
    assert!(!agent.vaults.contains_key(&account) && !holds_login(&agent));
    assert_ne!(status(agent.call::<VaultResponse>("GET", &format!("/v1/vaults/{account}?since=0"), NONE)), 200);
    // The Account vault is never shared, with an agent or a person.
    for who in ["cleanup", "bob"] {
        assert!(matches!(alice.share_vault(&account, who, Role::Reader, None), Err(Error::Refused(m)) if m.contains("Account vault")));
    }
    assert!(alice.new_agent("auditor", &account, Role::Reader, false, None, |e| e.to_string()).is_err());

    // An older client saves the login in Personal again: the next sync moves it out again, with another new key.
    let before = epoch(&alice, &personal);
    alice.put_item(&personal, plaintext_core::new_item_id(), own).unwrap();
    alice.sync().unwrap();
    assert!(epoch(&alice, &personal) > before && alice.find_in("plaintext", Some(&personal), false).is_empty());
    assert_eq!(alice.vaults[&account].items().filter(|(_, it)| it.password == "alice pw").count(), 1, "the same login isn't copied twice");
    agent.sync().unwrap();
    assert!(!holds_login(&agent));
    // An older client shares it anyway: then it's no Account vault, and no login moves into it again.
    alice.grant_vault(&account, "bob", Role::Reader, None, false).unwrap();
    assert_ne!(alice.account_vault(), Some(account));
}

/// A new account saves its login straight into the Account vault, and Personal is shared with no new key: its first
/// one never sealed the login.
#[test]
fn new_account_login_goes_to_the_account_vault() {
    let (url, _path) = server();
    let (sk, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    assert!(!alice.save_account_login(&url, "alice pw", &sk.encode(), None).unwrap(), "no kit to attach");
    let account = alice.account_vault().unwrap();
    let personal = alice.default_vault().unwrap();
    assert!(alice.one("plaintext", Some(&account)).is_ok() && alice.find_in("plaintext", Some(&personal), false).is_empty());
    alice.share_vault(&personal, "bob", Role::Reader, None).unwrap();
    assert!(alice.vaults[&personal].role("bob", now()).is_some());
    assert_eq!(alice.vaults[&personal].roster.as_ref().unwrap().epoch, 0);
}

/// Two devices that each make an Account vault at once end up with one: the empty spare goes at the next sync, and
/// can be left by hand.
#[test]
fn a_spare_account_vault_goes() {
    let (url, _path) = server();
    let (sk, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let mut laptop2 = login(&url, "alice pw", &sk);
    laptop2.sync().unwrap();
    alice.save_account_login(&url, "alice pw", &sk.encode(), None).unwrap();
    let account = alice.account_vault().unwrap();
    let spare = block_on(laptop2.account_vault_async(false)).unwrap();
    assert_ne!(spare, account);
    alice.sync().unwrap();
    assert_eq!((alice.account_vault(), alice.vaults.contains_key(&spare)), (Some(account), false));
    laptop2.sync().unwrap();
    assert_eq!((laptop2.account_vault(), laptop2.vaults.contains_key(&spare)), (Some(account), false));
    assert!(laptop2.one("plaintext", Some(&account)).is_ok());
    // One made by hand before a sync: leaving it works.
    let mut meta = VaultMeta { name: "Account".into(), ..Default::default() };
    meta.extra.insert(ACCOUNT_MARK.into(), true.into());
    let spare = block_on(laptop2.create_vault_meta_async(meta, None)).unwrap();
    laptop2.leave_vault(&spare).unwrap();
    alice.sync().unwrap();
    assert_eq!((alice.account_vault(), alice.vaults.len()), (Some(account), 2));
}

/// The other way round: the login lands in the vault the other device made, and that one stays whichever id is lower
/// (vault ids are random, so a few rounds cover both orders).
#[test]
fn the_account_vault_with_the_login_stays() {
    for _ in 0..4 {
        let (url, _path) = server();
        let (sk, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
        let mut laptop2 = login(&url, "alice pw", &sk);
        laptop2.sync().unwrap();
        let empty = block_on(alice.account_vault_async(true)).unwrap();
        laptop2.save_account_login(&url, "alice pw", &sk.encode(), None).unwrap();
        let full = laptop2.account_vault().unwrap();
        assert_ne!(empty, full);
        alice.sync().unwrap();
        assert!(!alice.vaults.contains_key(&empty) && alice.account_vault() == Some(full));
        laptop2.sync().unwrap();
        assert!(laptop2.one("plaintext", Some(&full)).is_ok() && !laptop2.vaults.contains_key(&empty));
    }
}

/// The person may delete the Account vault: it's gone from every device and isn't made again, not even when Personal is
/// shared, whose key still changes first if it ever sealed the login. A login an older client saves makes a new one.
#[test]
fn the_account_vault_can_be_deleted() {
    let (url, _path) = server();
    let (sk, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    let epoch = |s: &Session<Http>| s.vaults[&personal].roster.as_ref().unwrap().epoch;
    alice.save_account_login(&url, "alice pw", &sk.encode(), None).unwrap();
    let account = alice.account_vault().unwrap();
    let mut laptop2 = login(&url, "alice pw", &sk);
    laptop2.sync().unwrap();
    // It owes Personal a new key that wasn't made yet, as when a device stopped half way through a move.
    block_on(alice.owe_personal_key_async(&account, epoch(&alice) + 1)).unwrap();

    let c = alice.leave_check(&account).unwrap();
    assert_eq!(c, LeaveCheck { name: Some("Account".into()), others: Some(vec![]), own_login: true, ..Default::default() });
    let sealed = epoch(&alice);
    alice.leave_vault(&account).unwrap();
    for s in [&mut alice, &mut laptop2] {
        s.sync().unwrap();
        assert_eq!((s.account_vault(), s.vaults.len(), s.problems.len()), (None, 1, 0), "{:?}", s.problems);
        assert_eq!(epoch(s), sealed + 1, "the key it owed was made, once");
    }
    // Personal is shared from either device with no Account vault made for it, and no other new key.
    laptop2.share_vault(&personal, "bob", Role::Reader, None).unwrap();
    laptop2.sync().unwrap();
    assert_eq!((laptop2.account_vault(), epoch(&laptop2)), (None, sealed + 1));
    // The others are named, and leaving isn't deleting.
    let c = laptop2.leave_check(&personal).unwrap();
    assert_eq!((c.others, c.only_owner, c.own_login), (Some(vec!["bob".to_string()]), true, false));

    // An older client saves the login in Personal: a new Account vault takes it, and Personal gets a new key.
    alice.sync().unwrap();
    alice.put_item(&personal, plaintext_core::new_item_id(), account_login(&url, "alice", "alice pw", &sk.encode())).unwrap();
    alice.sync().unwrap();
    assert!(alice.account_vault().is_some_and(|a| a != account) && epoch(&alice) == sealed + 2);
}

/// Your own agents and people who left don't count as others: with nobody else, leaving deletes the vault, whatever
/// this device last saw.
#[test]
fn leaving_says_who_keeps_the_vault() {
    let (url, _path) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    let team = alice.create_vault("Team").unwrap();
    let _key = alice.create_agent("helper").unwrap();
    alice.share_vault(&team, "helper", Role::Reader, None).unwrap();
    assert_eq!(alice.leave_check(&team).unwrap().others, Some(vec![]));
    alice.share_vault(&team, "bob", Role::Owner, None).unwrap();
    bob.sync().unwrap();
    let c = alice.leave_check(&team).unwrap();
    assert_eq!((c.others, c.only_owner), (Some(vec!["bob".to_string()]), false));
    assert_eq!(bob.leave_check(&team).unwrap().others, Some(vec!["alice".to_string(), "helper".to_string()]), "her agent keeps it too");
    // Bob leaves; alice's device hasn't synced since.
    bob.leave_vault(&team).unwrap();
    assert_eq!(alice.leave_check(&team).unwrap().others, Some(vec![]));
}

/// Moving the login never loses it: a download that fails for now, or a copy the server holds back, keeps the
/// original, the next sync finishes with one copy, and the files of its earlier versions move too.
#[test]
fn the_account_login_move_keeps_the_original_until_its_copy_is_safe() {
    let (url, _path) = server();
    let (sk, mut alice) = join(evil(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    // An older client's login, edited once: the old kit lives on in its earlier version.
    let mut own = account_login(&url, "alice", "alice pw", &sk.encode());
    let old_kit = alice.upload_file(&personal, "old kit.pdf", b"%PDF old").unwrap();
    own.files.push(old_kit.clone());
    let mut next = Item { files: vec![alice.upload_file(&personal, "kit.pdf", b"%PDF new").unwrap()], ..own.clone() };
    next.notes = "edited".into();
    own.edit(next, now_ms());
    alice.put_item(&personal, plaintext_core::new_item_id(), own).unwrap();
    let logins = |s: &Session<Evil>, v: &Hex| s.vaults.get(v).map_or(0, |v| v.items().filter(|(_, it)| it.password == "alice pw").count());

    // The old kit can't be downloaded for now: nothing moves.
    *alice.t.fail.borrow_mut() = Some(("GET", format!("/v1/vaults/{personal}/files/{}", old_kit.id), 500));
    alice.sync().unwrap();
    let account = alice.account_vault().unwrap();
    assert_eq!((logins(&alice, &personal), logins(&alice, &account)), (1, 0));

    // The server holds the copy back: the original stays.
    *alice.t.fail.borrow_mut() = Some(("PUT", format!("/v1/vaults/{account}"), 507));
    let _ = alice.sync();
    assert_eq!(logins(&alice, &personal), 1);

    // Then it goes through: one copy, both kits with it, and the original gone.
    *alice.t.fail.borrow_mut() = None;
    alice.sync().unwrap();
    assert_eq!((logins(&alice, &personal), logins(&alice, &account)), (0, 1));
    let (_, _, moved) = alice.one("plaintext", Some(&account)).unwrap();
    assert_eq!(alice.download_file(&account, &moved.files[0]).unwrap(), b"%PDF new");
    let earlier = moved.version(0).unwrap();
    assert_ne!(earlier.files[0].id, old_kit.id);
    assert_eq!(alice.download_file(&account, &earlier.files[0]).unwrap(), b"%PDF old");
    let mut laptop2 = login(&url, "alice pw", &sk);
    laptop2.sync().unwrap();
    assert_eq!(laptop2.vaults[&account].items().count(), 1);
}

/// The login is found by its Secret Key whatever its username or website became, and a key Personal got from
/// another device after this one last looked (with the login still in it) is replaced too.
#[test]
fn the_account_login_found_by_its_secret_key_and_a_racing_key_replaced() {
    let (url, _path) = server();
    let (sk, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    // Renamed, another username, no website: only the Secret Key in its notes says what it is.
    let edited = Item { kind: "login".into(), title: "My stuff".into(), username: "me".into(), notes: format!("my key:\n{}.", sk.encode().replace('-', " ")), ..Default::default() };
    alice.put_item(&personal, plaintext_core::new_item_id(), edited).unwrap();
    alice.put_item(&personal, plaintext_core::new_item_id(), item("Bank", "bank pw")).unwrap();
    // Another device gives Personal a new key while the login is still in it; this one hasn't seen that.
    let mut phone = login(&url, "alice pw", &sk);
    phone.vaults.insert(personal, Vault::new(personal));
    phone.pull(&personal).unwrap();
    let rotate = phone.vaults[&personal].revoke(&phone.me(), &[], now()).unwrap();
    phone.post_roster(&personal, rotate).unwrap();
    phone.pull(&personal).unwrap();
    let raced = phone.vaults[&personal].roster.as_ref().unwrap().epoch;
    assert!(alice.vaults[&personal].roster.as_ref().unwrap().epoch < raced);
    let code = alice.invite().unwrap();
    join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.share_vault(&personal, "bob", Role::Reader, None).unwrap();
    assert!(alice.vaults[&personal].roster.as_ref().unwrap().epoch > raced, "the key that sealed the login was replaced");
    let account = alice.account_vault().unwrap();
    assert!(alice.one("my stuff", Some(&account)).is_ok() && alice.find_in("my stuff", Some(&personal), false).is_empty());
    assert!(alice.one("bank", Some(&personal)).is_ok());
}

/// A writer who marks a vault they share (or Personal) as an Account vault, with a huge Personal epoch, gets nothing:
/// the login moves into a real Account vault, Personal stays the default, and its key changes only once.
#[test]
fn a_planted_account_mark_means_nothing() {
    let (url, _path) = server();
    let (sk, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    let fam = alice.create_vault("Family").unwrap();
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    // Shared before the rule, with the login an older client saved in it.
    alice.put_item(&personal, plaintext_core::new_item_id(), account_login(&url, "alice", "alice pw", &sk.encode())).unwrap();
    alice.grant_vault(&personal, "bob", Role::Writer, None, false).unwrap();
    bob.sync().unwrap();
    for v in [fam, personal] {
        let mut meta = bob.vaults[&v].meta.clone();
        meta.extra.insert("account".into(), true.into());
        meta.extra.insert("personal_epoch".into(), u64::MAX.into());
        bob.vaults.get_mut(&v).unwrap().set_meta(meta);
    }
    bob.sync().unwrap();

    alice.sync().unwrap();
    let account = alice.account_vault().unwrap();
    assert!(account != fam && account != personal);
    assert!(alice.one("plaintext", Some(&account)).is_ok());
    assert!(alice.find_in("plaintext", Some(&fam), false).is_empty() && alice.find_in("plaintext", Some(&personal), false).is_empty());
    assert_eq!(alice.default_vault().unwrap(), personal);
    let epoch = |s: &Session<Http>| s.vaults[&personal].roster.as_ref().unwrap().epoch;
    let keyed = epoch(&alice);
    alice.sync().unwrap();
    assert_eq!(epoch(&alice), keyed, "a planted epoch doesn't re-key Personal on every sync");
    // Nor does it keep Personal from being shared.
    let code = alice.invite().unwrap();
    join(Http::new(&url), "carol", "carol pw", Some(&code), "tablet");
    alice.share_vault(&personal, "carol", Role::Reader, None).unwrap();
    bob.sync().unwrap();
    assert!(bob.vaults.values().all(|v| v.items().all(|(_, it)| it.password != "alice pw")));
}

/// An account with no default vault recorded (signed up before there was one) keeps the vault its new items go to as
/// Personal once it's shared, so the key Personal owes isn't asked of another vault.
#[test]
fn personal_without_a_recorded_default_stays_put() {
    let (url, _path) = server();
    let (sk, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    // As the server has it for such an account, so no device gets it back from there.
    alice.keyring.default_vault = None;
    alice.keyring_dirty = true;
    block_on(alice.save_keyring_async()).unwrap();
    alice.share_vault(&personal, "bob", Role::Reader, None).unwrap();
    // Another vault only alice is in would be the fallback now that Personal is shared.
    alice.create_vault("Solo").unwrap();
    assert_eq!((alice.keyring.default_vault, alice.default_vault().unwrap()), (Some(personal), personal));
    let epoch = |s: &Session<Http>| s.vaults.values().map(|v| (v.id, v.roster.as_ref().unwrap().epoch)).collect::<Vec<_>>();
    let before = epoch(&alice);
    alice.sync().unwrap();
    assert_eq!(epoch(&alice), before, "no vault gets a new key it doesn't owe");
    // Another device takes the same vault as Personal from the server.
    let mut phone = login(&url, "alice pw", &sk);
    phone.sync().unwrap();
    assert_eq!(phone.keyring.default_vault, Some(personal));
}

#[test]
fn add_member_never_lowers() {
    let (url, _path) = server();
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    let team = alice.create_vault("Team").unwrap();
    let mut alice2 = login(&url, "alice pw", &ask);
    alice2.sync().unwrap();
    // The laptop makes bob a writer; the second device hasn't seen it when it answers his request.
    alice.share_vault(&team, "bob", Role::Writer, None).unwrap();
    let r = |s: &Session<Http>| s.vaults[&team].roster.as_ref().map(|r| (r.version, r.epoch)).unwrap();
    let before = r(&alice);
    assert!(alice2.vaults[&team].role("bob", now()).is_none());
    let err = alice2.add_member(&team, "bob", Role::Reader).unwrap_err();
    assert!(matches!(&err, Error::Refused(m) if m.contains("bob already has access to Team")), "{err}");
    // Nothing changed: he's still a writer, under the same roster and key.
    alice.sync().unwrap();
    assert_eq!(alice2.vaults[&team].role("bob", now()), Some(Role::Writer));
    assert_eq!((r(&alice), r(&alice2)), (before, before));
    bob.sync().unwrap();
    assert_eq!(bob.vaults[&team].role("bob", now()), Some(Role::Writer));
}

fn evil(url: &str) -> Evil {
    Evil { inner: Http::new(url), old_keyring: Default::default(), hide: Default::default(), replay: Default::default(), once: Default::default(), files_now: Default::default(), listings: Default::default(), as_child: Default::default(), listed: Default::default(), fail: Default::default() }
}

/// A server can't shake off a vault's rollback guard by listing the vault as a child agent's and then as a real
/// one again, even once a writer has put a copies list into its sealed name (#1599).
#[test]
fn a_vault_relisted_as_a_child_s_keeps_its_rollback_guard() {
    let (url, _path) = server();
    let (_, mut alice) = join(evil(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    let shared = alice.create_vault("Shared").unwrap();
    alice.share_vault(&shared, "bob", Role::Writer, None).unwrap();
    // Bob, a writer, marks it the way a parent marks a child vault.
    bob.sync().unwrap();
    let mut meta = bob.vaults[&shared].meta.clone();
    meta.extra.insert("copies".into(), serde_json::json!([{"vault": shared, "item": plaintext_core::new_item_id(), "copy": plaintext_core::new_item_id()}]));
    bob.rename_vault(&shared, meta).unwrap();
    alice.sync().unwrap();
    assert!(!Session::<Evil>::copies(&alice.vaults[&shared]).is_empty(), "the copies list reached alice");
    let old: Vec<u8> = alice.t.inner.send("GET", &format!("/v1/vaults/{shared}?since=0&latest=true"), Some(&alice.token), None).unwrap().1;
    alice.put_item(&shared, plaintext_core::new_item_id(), item("Later", "added-later")).unwrap();
    // The server lists it as a child agent's vault, then as her own again with the older copy.
    alice.t.as_child.set(Some(shared));
    alice.sync().unwrap();
    assert!(!alice.child_vaults.contains_key(&shared) && alice.hidden.contains_key(&shared), "a real vault isn't taken for a child's");
    alice.t.as_child.set(None);
    *alice.t.replay.borrow_mut() = Some((format!("/v1/vaults/{shared}?"), old));
    alice.sync().unwrap();
    assert!(alice.problems.iter().any(|p| p.contains("older or different copy")), "{:?}", alice.problems);
    assert!(alice.vaults[&shared].items().any(|(_, i)| i.password == "added-later"));
}

#[test]
fn lying_server_and_hostile_users() {
    let (url, path) = server();
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let signup_keyring = alice.call::<AccountResponse>("GET", "/v1/account", NONE).unwrap().keyring;
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    assert!(alice.keyring.contacts["bob"].verified);
    let local = alice.keyring_snapshot();

    // 1. A rolled-back keyring can't erase pins this device saved.
    let mut a2 = Session::login(evil(&url), &derive("alice pw", &ask), "laptop").unwrap();
    *a2.t.old_keyring.borrow_mut() = Some(signup_keyring.clone());
    a2 = Session::login(a2.t, &derive("alice pw", &ask), "laptop").unwrap();
    assert!(!a2.keyring.contacts.contains_key("bob"), "the server served the old keyring");
    a2.merge_local_keyring(&local).unwrap();
    assert!(a2.keyring.contacts["bob"].verified, "the device's own copy restores the pin");

    // 2. Nobody can collect your new items by sharing you a vault called "Personal".
    bob.sync().unwrap();
    let trap = bob.create_vault("Personal").unwrap();
    bob.share_vault(&trap, "alice", Role::Writer, None).unwrap();
    alice.sync().unwrap();
    let mine = alice.default_vault().unwrap();
    assert_ne!(mine, trap);
    assert_eq!(alice.vaults[&mine].creator, "alice");
    assert!(alice.own_vault("personal").is_some_and(|v| v != trap));
    // Nor an import, by renaming a vault alice shared to the name her export uses: only a vault she's alone in counts.
    let shared = alice.create_vault("Private").unwrap();
    assert_eq!(alice.own_vault("private"), Some(shared));
    alice.share_vault(&shared, "bob", Role::Writer, None).unwrap();
    assert!(!alice.private_vault(&shared) && alice.private_vault(&mine));
    assert_eq!(alice.own_vault("private"), None);

    // 3. Hiding a vault and bringing it back with an older copy is caught.
    let mut a3 = Session::login(evil(&url), &derive("alice pw", &ask), "laptop").unwrap();
    a3.sync().unwrap();
    let old: Vec<u8> = a3.t.inner.send("GET", &format!("/v1/vaults/{mine}?since=0"), Some(&a3.token), None).unwrap().1;
    a3.put_item(&mine, plaintext_core::new_item_id(), item("Later", "added-later")).unwrap();
    a3.t.hide.set(Some(mine));
    a3.sync().unwrap();
    assert!(!a3.vaults.contains_key(&mine) && a3.hidden.contains_key(&mine));
    // It's still named, as a vault you pay for, but without a hint to leave (delete) it.
    assert!(a3.problems.iter().any(|p| p.contains(&format!("vault Personal ({mine}) counts against your storage"))), "{:?}", a3.problems);
    assert!(!a3.problems.iter().any(|p| p.contains("vault leave")), "{:?}", a3.problems);
    assert!(!a3.problems.iter().any(|p| p.leave == Some(mine)), "{:?}", a3.problems);
    // ...and it stays hidden (not editable) when this device opens offline.
    let dir = testdir::dir().join(format!("plaintext-hidden-{}", hex::encode(plaintext_core::crypto::random::<8>())));
    a3.save_local(&dir).unwrap();
    let acct = plaintext_core::Account { id: a3.account.id, account_key: a3.account.account_key.clone() };
    let off = Session::offline(Http::new("http://127.0.0.1:9"), a3.token.clone(), acct, &dir).unwrap();
    assert!(!off.vaults.contains_key(&mine) && off.hidden.contains_key(&mine));
    let _ = std::fs::remove_dir_all(&dir);
    a3.t.hide.set(None);
    *a3.t.replay.borrow_mut() = Some((format!("/v1/vaults/{mine}?"), old.clone()));
    // Caught and reported; the vault keeps its last verified state.
    a3.sync().unwrap();
    assert!(a3.problems.iter().any(|p| p.contains("older or different copy")), "{:?}", a3.problems);
    // Without a hint to leave (delete) the vault the server is attacking.
    assert!(!a3.problems.iter().any(|p| p.contains("vault leave") || p.leave.is_some()), "{:?}", a3.problems);
    assert!(a3.vaults[&mine].items().any(|(_, i)| i.password == "added-later"));

    // The same for a vault of your own besides the default one.
    *a3.t.replay.borrow_mut() = None;
    let work = a3.create_vault("Work").unwrap();
    a3.sync().unwrap();
    let old_work: Vec<u8> = a3.t.inner.send("GET", &format!("/v1/vaults/{work}?since=0"), Some(&a3.token), None).unwrap().1;
    a3.put_item(&work, plaintext_core::new_item_id(), item("Later", "added-later")).unwrap();
    a3.t.hide.set(Some(work));
    a3.sync().unwrap();
    assert!(a3.problems.iter().any(|p| p.contains(&format!("vault Work ({work}) counts against your storage"))), "{:?}", a3.problems);
    assert!(!a3.problems.iter().any(|p| p.contains("vault leave")), "{:?}", a3.problems);
    a3.t.hide.set(None);
    *a3.t.replay.borrow_mut() = Some((format!("/v1/vaults/{work}?"), old_work.clone()));
    a3.sync().unwrap();
    assert!(a3.problems.iter().any(|p| p.contains("vault Work wasn't updated") && p.contains("older or different copy")), "{:?}", a3.problems);
    assert!(!a3.problems.iter().any(|p| p.contains("vault leave")), "{:?}", a3.problems);
    // Dropping a hidden vault's unsent change, as sync suggests, keeps it yours:
    // still no hint while hidden, nor when an old copy of it is served next.
    *a3.t.replay.borrow_mut() = None;
    a3.sync().unwrap();
    a3.vaults.get_mut(&work).unwrap().put(plaintext_core::new_item_id(), item("Unsent", "u"));
    a3.t.hide.set(Some(work));
    a3.sync().unwrap();
    assert!(a3.unsendable.contains(&work), "{:?}", a3.problems);
    // The storage warning goes ahead of the one about its changes, and only the
    // latter offers to drop them; dropping them leaves the former.
    let storage = format!("vault Work ({work}) counts against your storage");
    let at = |s: &Session<_>, f: &dyn Fn(&Problem) -> bool| s.problems.iter().position(f);
    let (st, un) = (at(&a3, &|p| p.starts_with(&storage)), at(&a3, &|p| p.unsent == Some(work)));
    assert!(matches!((st, un), (Some(st), Some(un)) if st < un), "{:?}", a3.problems);
    assert_eq!(a3.problems.iter().filter(|p| p.unsent == Some(work)).count(), 1, "{:?}", a3.problems);
    assert_eq!(a3.discard_changes(&work).unwrap(), 1);
    assert!(a3.problems.iter().any(|p| p.starts_with(&storage)) && !a3.problems.iter().any(|p| p.unsent.is_some()), "{:?}", a3.problems);
    // That it's yours survives on disk.
    let dir = testdir::dir().join(format!("plaintext-reset-{}", hex::encode(plaintext_core::crypto::random::<8>())));
    a3.save_local(&dir).unwrap();
    let acct = plaintext_core::Account { id: a3.account.id, account_key: a3.account.account_key.clone() };
    let off = Session::offline(Http::new("http://127.0.0.1:9"), a3.token.clone(), acct, &dir).unwrap();
    assert!(off.hidden.contains_key(&work) && off.is_own(&work));
    let _ = std::fs::remove_dir_all(&dir);
    a3.sync().unwrap();
    assert!(a3.problems.iter().any(|p| p.contains(&format!("vault {work} counts against your storage"))), "{:?}", a3.problems);
    assert!(!a3.problems.iter().any(|p| p.contains("vault leave")), "{:?}", a3.problems);
    a3.t.hide.set(None);
    *a3.t.replay.borrow_mut() = Some((format!("/v1/vaults/{work}?"), old_work));
    a3.sync().unwrap();
    assert!(a3.problems.iter().any(|p| p.contains(&format!("vault {work} wasn't updated")) && p.contains("older or different copy")), "{:?}", a3.problems);
    assert!(!a3.problems.iter().any(|p| p.contains("vault leave")), "{:?}", a3.problems);
    // Served honestly again, it's downloaded in full.
    *a3.t.replay.borrow_mut() = None;
    a3.sync().unwrap();
    assert_eq!(a3.vaults[&work].meta.name, "Work");
    assert!(a3.vaults[&work].items().any(|(_, i)| i.password == "added-later") && !a3.vaults[&work].items().any(|(_, i)| i.password == "u"));

    // A fresh device has no copy to compare with, but the keyring's roster checkpoint
    // catches the replay, and the default vault isn't hinted at either, nor when hidden.
    *a3.t.replay.borrow_mut() = None;
    a3.grant_vault(&mine, "bob", Role::Reader, None, false).unwrap();
    a3.sync().unwrap();
    let mut a4 = Session::login(evil(&url), &derive("alice pw", &ask), "tablet").unwrap();
    *a4.t.replay.borrow_mut() = Some((format!("/v1/vaults/{mine}?"), old.clone()));
    a4.sync().unwrap();
    assert!(a4.problems.iter().any(|p| p.contains(&format!("vault {mine} wasn't updated")) && p.contains("older or different copy")), "{:?}", a4.problems);
    assert!(!a4.problems.iter().any(|p| p.contains("vault leave") || p.leave.is_some()), "{:?}", a4.problems);
    *a4.t.replay.borrow_mut() = None;
    a4.t.hide.set(Some(mine));
    a4.sync().unwrap();
    assert!(a4.problems.iter().any(|p| p.contains(&format!("vault {mine} counts against your storage"))), "{:?}", a4.problems);
    assert!(!a4.problems.iter().any(|p| p.contains("vault leave") || p.leave.is_some()), "{:?}", a4.problems);
    // Nor another vault of yours a fresh device has never opened, when the server
    // hides it, even before the device that made it syncs again.
    let home = a3.create_vault("Home").unwrap();
    let mut a5 = Session::login(evil(&url), &derive("alice pw", &ask), "phone").unwrap();
    a5.t.hide.set(Some(home));
    a5.sync().unwrap();
    assert!(a5.problems.iter().any(|p| p.contains(&format!("vault {home} counts against your storage"))), "{:?}", a5.problems);
    assert!(!a5.problems.iter().any(|p| p.leave.is_some()), "{:?}", a5.problems);

    // Once a co-owner really demotes you in your own vault (a signed demotion), the hint is back.
    a3.t.hide.set(None);
    a3.share_vault(&mine, "bob", Role::Owner, None).unwrap();
    bob.sync().unwrap();
    bob.share_vault(&mine, "alice", Role::Writer, Some(now() + 3600)).unwrap();
    a3.sync().unwrap();
    a3.vaults.get_mut(&mine).unwrap().put(plaintext_core::new_item_id(), item("Unsent", "u"));
    a3.t.hide.set(Some(mine));
    a3.sync().unwrap();
    assert!(a3.problems.iter().any(|p| p.contains(&format!("plaintext vault leave {mine}")) && p.leave == Some(mine)), "{:?}", a3.problems);
    // Dropping its unsent change doesn't make it yours again, though it's the signup vault.
    assert_eq!(a3.discard_changes(&mine).unwrap(), 1);
    a3.sync().unwrap();
    assert!(a3.problems.iter().any(|p| p.contains(&format!("plaintext vault leave {mine}")) && p.leave == Some(mine)), "{:?}", a3.problems);
    // And when an old copy of it fails to sync.
    a3.t.hide.set(None);
    *a3.t.replay.borrow_mut() = Some((format!("/v1/vaults/{mine}?"), old));
    a3.sync().unwrap();
    assert!(a3.problems.iter().any(|p| p.contains("older or different copy") && p.contains(&format!("plaintext vault leave {mine}")) && p.leave == Some(mine)), "{:?}", a3.problems);
    // Made an owner again, as another device of hers verified: hidden from this one,
    // whose copy still says she was demoted, it's hers again and isn't offered (#1017).
    *a3.t.replay.borrow_mut() = None;
    a3.sync().unwrap();
    bob.sync().unwrap();
    bob.share_vault(&mine, "alice", Role::Owner, None).unwrap();
    alice.sync().unwrap();
    a3.t.hide.set(Some(mine));
    a3.sync().unwrap();
    assert_eq!(a3.hidden[&mine].role("alice", now()), Some(Role::Writer));
    assert!(a3.problems.iter().any(|p| p.vault == Some(mine) && p.contains("counts against your storage")), "{:?}", a3.problems);
    assert!(!a3.problems.iter().any(|p| p.contains("vault leave") || p.leave == Some(mine)), "{:?}", a3.problems);
    let _ = std::fs::remove_file(&path);
}

/// Vaults picked for an invite reach whoever signs up with it at the inviter's next sync, once: a device with an older
/// keyring doesn't bring back someone removed since, and nobody else gets them, whatever the server says.
#[test]
fn an_invite_carries_vaults() {
    let (url, db) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (sk, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    let (_, mut dave) = join(Http::new(&url), "dave", "dave pw", None, "t");
    let (work, home) = (alice.create_vault("Work").unwrap(), alice.create_vault("Home").unwrap());
    let account = alice.account_vault_async(true);
    let account = block_on(account).unwrap();
    assert!(alice.invite_code(false, &[(account, Role::Reader)]).is_err(), "never the Account vault");
    let code = alice.invite_code(false, &[(work, Role::Writer), (home, Role::Reader)]).unwrap();
    let mut old = login(&url, "alice pw", &sk);
    old.sync().unwrap();
    // One a lying server serves later: what it has now, to show again.
    let mut late = Session::login(evil(&url), &derive("alice pw", &sk), "late").unwrap();
    late.sync().unwrap();
    let keyring = late.call::<AccountResponse>("GET", "/v1/account", None::<&()>).unwrap().keyring;
    let query = format!("/v1/vaults/{work}?{}", late.vaults[&work].pull_query(None).unwrap());
    let nothing_new = late.t.send("GET", &query, Some(&late.token), None).unwrap().1;
    // The server says someone alice already verified used it.
    let fp = dave.me().fingerprint();
    alice.verify_fingerprint("dave", &fp).unwrap();
    let c = plaintext_server::open_db(db.to_str().unwrap()).unwrap();
    c.execute("UPDATE accounts SET invite_id = ?, invite_proof = x'00' WHERE username = 'dave'", [&alice.keyring.invite_vaults.keys().next().unwrap().0[..]]).unwrap();
    alice.sync().unwrap();
    dave.sync().unwrap();
    assert!(!dave.vaults.contains_key(&work));
    c.execute("UPDATE accounts SET invite_id = NULL, invite_proof = NULL WHERE username = 'dave'", []).unwrap();

    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "t");
    bob.sync().unwrap();
    assert!(!bob.vaults.contains_key(&work), "only alice's devices hold the keys");
    alice.sync().unwrap();
    bob.sync().unwrap();
    assert_eq!((bob.vaults[&work].role("bob", now()), bob.vaults[&home].role("bob", now())), (Some(Role::Writer), Some(Role::Reader)));
    alice.revoke(&work, "bob").unwrap();
    old.sync().unwrap();
    assert!(old.vaults[&work].role("bob", now()).is_none(), "removed since: not shared again");
    // Nor by a device whose keyring still says to, which is what a server that rolls it back gets.
    for v in old.keyring.invite_vaults.values_mut() {
        v.vaults.insert(work, (Role::Writer, 0));
    }
    old.sync().unwrap();
    assert!(old.vaults[&work].role("bob", now()).is_none() && old.keyring.invite_vaults.values().all(|v| v.vaults.is_empty()), "the vault's own rosters say he had it");
    // Nor when it shows that he had it only once the check would be over: nothing new at the sync, then the rest.
    let had = alice.vaults[&work].roster.as_ref().unwrap().version;
    *late.t.old_keyring.borrow_mut() = Some(keyring);
    *late.t.once.borrow_mut() = Some((format!("/v1/vaults/{work}?"), nothing_new));
    late.sync().unwrap();
    assert!(late.t.once.borrow().is_none() && late.is_verified("bob"));
    alice.sync().unwrap();
    assert_eq!((alice.vaults[&work].role("bob", now()), alice.vaults[&work].roster.as_ref().unwrap().version), (None, had), "removed since: not shared again");
    // Two devices sharing one at the same time: the one that comes second says nothing, and is done at its next sync.
    let code = alice.invite_code(false, &[(work, Role::Reader)]).unwrap();
    *late.t.old_keyring.borrow_mut() = None;
    late.sync().unwrap();
    let query = format!("/v1/vaults/{work}?{}", late.vaults[&work].pull_query(None).unwrap());
    let nothing_new = late.t.send("GET", &query, Some(&late.token), None).unwrap().1;
    join(Http::new(&url), "carol", "carol pw", Some(&code), "t");
    alice.sync().unwrap();
    assert_eq!(alice.vaults[&work].role("carol", now()), Some(Role::Reader));
    let merged = late.keyring.clone();
    *late.t.replay.borrow_mut() = Some((format!("/v1/vaults/{work}?"), nothing_new));
    // As it was before alice's other device said it's done.
    *late.t.old_keyring.borrow_mut() = Some(B64(merged.seal(&late.account)));
    late.sync().unwrap();
    assert!(late.keyring.invite_vaults.values().any(|v| !v.vaults.is_empty()) && !late.problems.iter().any(|p| p.contains("carol")), "{:?}", late.problems);
    *late.t.replay.borrow_mut() = None;
    late.sync().unwrap();
    assert!(late.keyring.invite_vaults.values().all(|v| v.vaults.is_empty()));
    alice.sync().unwrap();
    let page = alice.people_page().unwrap();
    let row = page.people.iter().find(|p| p.username == "bob").unwrap();
    assert!(row.verified && row.group() == PersonGroup::Other && page.link && !page.teams && page.seat == Seat::NoTeam);
    let of = |id: &Hex| row.vaults.iter().find(|v| v.vault == *id).map(|v| (v.role, v.manage));
    assert_eq!((of(&work), of(&home), of(&account)), (Some((None, true)), Some((Some(Role::Reader), true)), None));
}

/// An invite link nobody has used is listed with what it gives and can be taken back for good: nobody signs up with it, a
/// device with an older keyring forgets it too, and someone who was faster gets no vaults from it.
#[test]
fn unused_invites_are_listed_and_taken_back() {
    let (url, db) = server_with(plaintext_server::Config { open_signup: true, teams: true, ..Default::default() });
    let (sk, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    let work = alice.create_vault("Work").unwrap();
    alice.create_team("Family", 3).unwrap();
    let c = plaintext_server::open_db(db.to_str().unwrap()).unwrap();
    c.execute("UPDATE teams SET seats = 3, until = ?", [now() + 86400 * 30]).unwrap();
    assert!(alice.people_page().unwrap().links.is_empty());
    let first = alice.add_by_link(true, None, &[(work, Role::Writer)]).unwrap();
    let plain = alice.invite_code(false, &[]).unwrap();
    let page = alice.people_page().unwrap();
    let (team, other) = (page.links.iter().find(|l| l.team).unwrap().clone(), page.links.iter().find(|l| !l.team).unwrap().clone());
    assert_eq!((page.links.len(), team.code.as_ref(), other.code.as_ref()), (2, Some(&first), Some(&plain)));
    assert_eq!((team.vaults.as_slice(), other.vaults.len()), ([(work, Role::Writer)].as_slice(), 0));
    assert!(team.expires > now() + 6 * 86400 && team.expires <= now() + 7 * 86400);
    // A link holds a seat, so nobody else is given the one it was made for.
    assert_eq!(page.seat, Seat::Free);
    let second = alice.add_by_link(true, None, &[]).unwrap();
    assert_eq!(alice.people_page().unwrap().seat, Seat::Full);
    assert!(alice.add_person("bob", true, None, &[]).is_err());

    // Only whoever made it sees it and takes it back.
    assert!(bob.people_page().unwrap().links.is_empty());
    assert!(bob.take_back_invite(&team.id).is_err());
    let mut old = login(&url, "alice pw", &sk);
    assert!(old.keyring.invites.contains_key(&team.id) && !old.keyring.invite_vaults[&team.id].vaults.is_empty());
    alice.take_back_invite(&team.id).unwrap();
    let page = alice.people_page().unwrap();
    assert!(page.links.iter().all(|l| l.id != team.id) && page.seat == Seat::Free);
    assert!(Session::signup(Http::new(&url), "eve", "eve pw", Some(&first), "t").is_err(), "nobody signs up with it");
    assert!(matches!(alice.take_back_invite(&team.id), Err(Error::Refused(_))), "it's gone");
    // Another device lets go of it as well, and doesn't bring it back.
    old.keyring_dirty = true;
    old.sync().unwrap();
    alice.sync().unwrap();
    // They agree on it, so neither uploads it again.
    old.sync().unwrap();
    let mut again = alice.keyring.clone();
    assert!(old.keyring.invite_vaults[&team.id] == alice.keyring.invite_vaults[&team.id] && !again.merge_from(&old.keyring));
    for s in [&old, &alice, &login(&url, "alice pw", &sk)] {
        assert!(!s.keyring.invites.contains_key(&team.id) && s.keyring.invite_vaults[&team.id].vaults.is_empty(), "{}", s.username());
        assert!(s.keyring.invites.contains_key(&other.id));
    }

    // Someone signed up with one just before: it says so, and they get nothing more from it.
    let quick = alice.add_by_link(false, None, &[(work, Role::Writer)]).unwrap();
    let id = alice.people_page().unwrap().links.iter().find(|l| l.code.as_ref() == Some(&quick)).unwrap().id;
    let (_, mut dan) = join(Http::new(&url), "dan", "dan pw", Some(&quick), "t");
    assert!(matches!(alice.take_back_invite(&id), Err(Error::Refused(m)) if m.contains("signed up with that link already")));
    alice.sync().unwrap();
    dan.sync().unwrap();
    assert!(!dan.vaults.contains_key(&work) && !alice.is_verified("dan"));

    // One for a team its maker handed on invites to no team any more.
    assert!(alice.people_page().unwrap().links.iter().any(|l| l.team && l.code.as_ref() == Some(&second)));
    c.execute("UPDATE teams SET owner = (SELECT id FROM accounts WHERE username = 'bob')", []).unwrap();
    assert!(alice.people_page().unwrap().links.iter().all(|l| !l.team));
    c.execute("UPDATE teams SET owner = (SELECT id FROM accounts WHERE username = 'alice')", []).unwrap();
    // Without the seat it was made for, a link isn't left behind.
    alice.add_person("bob", true, None, &[]).unwrap();
    c.execute("UPDATE teams SET subscription = 'sub_none', buyer = owner", []).unwrap();
    let page = alice.people_page().unwrap();
    assert_eq!(page.seat, Seat::Buy);
    assert!(alice.add_by_link(true, Some(page.next_seats), &[]).is_err(), "Stripe isn't there to sell one");
    assert_eq!(alice.people_page().unwrap().links, page.links);
    // Nor is one whose answer was lost: nobody has its code, and it'd hold a seat.
    struct Lossy(Http);
    impl Transport for Lossy {
        fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
            let r = self.0.send(method, path, token, body);
            if (method, path) == ("POST", "/v1/invites") { Err(Error::Network("timed out".into())) } else { r }
        }
        fn host(&self) -> String {
            self.0.host()
        }
    }
    let mut far = Session::login(Lossy(Http::new(&url)), &derive("alice pw", &sk), "test").unwrap();
    assert!(matches!(far.add_by_link(false, None, &[]), Err(Error::Network(_))));
    assert_eq!(alice.people_page().unwrap().links, page.links);

    // The invitee's sync brings the team's invite, until it's answered.
    bob.sync().unwrap();
    assert_eq!(bob.team_invites.iter().map(|i| (i.name.as_str(), i.owner.as_str())).collect::<Vec<_>>(), [("Family", "alice")]);
    bob.decline_team(&bob.team_invites[0].team.clone()).unwrap();
    assert!(bob.team_invites.is_empty());
    bob.sync().unwrap();
    assert!(bob.team_invites.is_empty());
    // Taken back before the answer: that's as good as declined.
    alice.team_invite("bob").unwrap();
    bob.sync().unwrap();
    alice.team_uninvite("bob").unwrap();
    bob.decline_team(&bob.team_invites[0].team.clone()).unwrap();
    assert!(bob.team_invites.is_empty());
}

/// Add people to a team: invited and given vaults in one go, safe to run again, and never past what was agreed to pay.
#[test]
fn adding_people_to_a_team() {
    let (url, db) = server_with(plaintext_server::Config { open_signup: true, teams: true, ..Default::default() });
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    let (_, _carol) = join(Http::new(&url), "carol", "carol pw", None, "t");
    let work = alice.create_vault("Work").unwrap();
    alice.create_team("Family", 2).unwrap();
    assert_eq!(alice.people_page().unwrap().seat, Seat::Unpaid);
    plaintext_server::open_db(db.to_str().unwrap()).unwrap().execute("UPDATE teams SET seats = 2, until = ?", [now() + 86400 * 30]).unwrap();
    assert_eq!(alice.people_page().unwrap().seat, Seat::Free);
    assert!(alice.add_person("nobody", true, None, &[]).is_err());
    alice.add_person("Bob ", true, None, &[(work, Role::Writer)]).unwrap();
    alice.add_person("bob", true, None, &[(work, Role::Writer)]).unwrap();
    assert!(alice.add_person("bob", false, None, &[(work, Role::Reader)]).is_err(), "he's in it with another role");
    let page = alice.people_page().unwrap();
    assert_eq!(page.seat, Seat::Full, "nobody's card to charge here");
    assert_eq!(page.next_seats, 3);
    assert!(alice.add_person("carol", true, None, &[]).is_err() && alice.add_by_link(true, None, &[]).is_err(), "nobody gets in without a seat");
    let bobs = |p: &PeoplePage| p.people.iter().find(|p| p.username == "bob").unwrap().clone();
    assert_eq!((bobs(&page).group(), bobs(&page).vaults.iter().find(|v| v.vault == work).unwrap().role), (PersonGroup::Invited, Some(Role::Writer)), "what they had stays");
    let team = bob.team().unwrap().invites[0].team;
    bob.join_team(&team).unwrap();
    bob.sync().unwrap();
    assert!(bob.vaults.contains_key(&work));
    let page = alice.people_page().unwrap();
    assert!(bobs(&page).member.is_some() && bobs(&page).group() == PersonGroup::Team);
    // Someone who joined by link and was removed before the vaults picked for them were shared doesn't get them later.
    plaintext_server::open_db(db.to_str().unwrap()).unwrap().execute("UPDATE teams SET seats = 5", []).unwrap();
    let code = alice.add_by_link(true, None, &[(work, Role::Writer)]).unwrap();
    let (_, mut erin) = join(Http::new(&url), "erin", "erin pw", Some(&code), "t");
    erin.join_team(&erin.team().unwrap().invites[0].team).unwrap();
    alice.remove_team_member("erin").unwrap();
    let code = alice.add_by_link(true, None, &[(work, Role::Writer)]).unwrap();
    join(Http::new(&url), "fay", "fay pw", Some(&code), "t");
    alice.team_uninvite("fay").unwrap();
    alice.sync().unwrap();
    assert!(["erin", "fay"].iter().all(|n| alice.vaults[&work].role(n, now()).is_none()));
    // The rosters that say who was in a vault count only as the whole chain, in order.
    alice.add_member(&work, "carol", Role::Reader).unwrap();
    alice.revoke(&work, "carol").unwrap();
    let since = 0;
    let mut chain = alice.call::<VaultResponse>("GET", &format!("/v1/vaults/{work}?since=0&roster={since}"), None::<&()>).unwrap().rosters;
    let v = &alice.vaults[&work];
    assert!(v.listed_since(since, &chain, "bob").unwrap() && !v.listed_since(since, &chain, "erin").unwrap());
    assert!(v.listed_since(since, &chain, "carol").unwrap(), "removed again, but she had it");
    let last = chain.pop().unwrap();
    assert!(v.listed_since(since, &chain, "erin").is_err(), "the newest left out");
    chain.insert(0, last);
    assert!(chain.len() > 2 && v.listed_since(since, &chain, "erin").is_err(), "out of order");
    assert!(v.listed_since(since, &[], "erin").is_err(), "none");
    // Bob sees who shares with him, and nothing he could change.
    let his = bob.people_page().unwrap();
    let row = his.people.iter().find(|p| p.username == "alice").unwrap();
    assert!(row.vaults.iter().any(|v| v.vault == work && v.role == Some(Role::Owner) && !v.manage) && his.seat == Seat::NoTeam);
}

/// A hosted server: anyone signs up, nobody can list the customers, people are
/// found by exact username, and a login signed for another host is refused.
#[test]
fn hosted_server_and_several_servers() {
    let (url, _) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let info = server_info(&Http::new(&url)).unwrap();
    assert!(info.open && !info.setup && !info.version.is_empty());
    let (_, admin) = join(Http::new(&url), "admin", "admin pw", None, "t");
    assert!(admin.admin);
    let (_, mut carol) = join(Http::new(&url), "carol", "carol pw", None, "t");
    let (_, dave) = join(Http::new(&url), "dave", "dave pw", None, "t");
    assert!(!carol.admin);
    assert_eq!(admin.users().unwrap().len(), 3);
    assert!(carol.users().unwrap().is_empty(), "no customer list on an open server");
    carol.create_agent("carol-bot").unwrap().1.unwrap();
    assert_eq!(carol.users().unwrap().len(), 1, "but your own agents are listed");
    carol.pin_user("dave").unwrap();
    assert!(matches!(carol.pin_user("nobody"), Err(Error::NotFound(_))));
    // Anyone may invite there; the invitee is visible to (and verified by) the inviter.
    let code = carol.invite().unwrap();
    let (_, erin) = join(Http::new(&url), "erin", "erin pw", Some(&code), "t");
    assert!(erin.keyring.contacts["carol"].verified);
    carol.sync().unwrap();
    assert_eq!(carol.users().unwrap().len(), 2);
    assert!(carol.keyring.contacts["erin"].verified);
    assert_eq!(status(Session::signup(Http::new(&url), "frank", "pw", Some(&code), "t")), 403, "a used invite is still refused");
    drop(dave);

    // A login relayed from a look-alike server doesn't open a session here.
    let (sk, _) = join(Http::new(&url), "gina", "gina pw", None, "t");
    let d = derive("gina pw", &sk);
    let relayed = plaintext_core::login_request(&d, now_ms(), "t", "vault.examp1e.com");
    assert_eq!(status(call::<_, LoginResponse>(&Http::new(&url), "POST", "/v1/login", None, Some(&relayed))), 401);
    login(&url, "gina pw", &sk);

    // A server that names its public address (behind a proxy) refuses logins
    // signed for any other, such as the address of the machine itself.
    let (url2, _) = server_with(plaintext_server::Config { hosts: vec!["vault.example.com".into()], ..Default::default() });
    let proxied = || Named(Http::new(&url2), "vault.example.com");
    let (sk2, _) = join(proxied(), "gina", "other pw", None, "t");
    assert!(Session::login(proxied(), &derive("other pw", &sk2), "t").is_ok());
    assert_eq!(status(Session::login(Http::new(&url2), &derive("other pw", &sk2), "t")), 401);
}

/// A sign-up link's campaign code (`?c=`) is a per-day counter and, on the account, its cohort: the stats count every
/// new person, and those that came with a valid code, but never agents, and only the stats token reads them.
#[test]
fn signup_counts() {
    struct Campaign(&'static str, &'static str);
    impl Transport for Campaign {
        fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
            Http::new(self.0).send(method, &if path == "/v1/signup" { format!("{path}?{}", self.1) } else { path.into() }, token, body)
        }

        fn host(&self) -> String {
            Http::new(self.0).host()
        }
    }
    const TOKEN: &str = "a-stats-token-of-at-least-32-chars";
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, stats_token: Some(TOKEN.into()), ..Default::default() });
    let url: &'static str = url.leak();
    let stats = |token: &str| {
        let (code, body) = Http::new(url).send("GET", "/v1/stats", Some(token), None).unwrap();
        (code, serde_json::from_slice::<serde_json::Value>(&body).unwrap_or_default())
    };
    let (_, mut ann) = join(Campaign(url, "c=tp1-a"), "ann", "ann pw", None, "t");
    join(Campaign(url, "x=1&c=tp1-a&c=other"), "bob", "bob pw", None, "t");
    join(Campaign(url, "c=no%20spaces"), "cat", "cat pw", None, "t");
    join(Campaign(url, "c="), "dan", "dan pw", None, "t");
    join(Http::new(url), "eve", "eve pw", None, "t");
    ann.create_agent("ann-bot").unwrap().1.unwrap();
    assert_eq!(status(Session::signup(Campaign(url, "c=tp1-a"), "eve", "pw", None, "t")), 409, "a failed sign-up counts nothing");
    assert_eq!(stats(&TOKEN[1..]).0, 404, "not without the token");
    assert_eq!(Http::new(url).send("GET", "/v1/stats", None, None).unwrap().0, 404);
    let (code, stats) = stats(TOKEN);
    assert_eq!(code, 200);
    let today = stats["accounts"][0]["day"].as_str().unwrap().to_string();
    let few = |c: Option<&str>| {
        let mut r = serde_json::json!({"day": today, "signups": "<5", "activated": "<5", "paid": "<5", "renewed": "<5"});
        if let Some(c) = c {
            r["campaign"] = c.into();
        }
        r
    };
    assert_eq!(stats, serde_json::json!({"accounts": [{"day": today, "count": 5}], "campaigns": [{"day": today, "campaign": "tp1-a", "count": 2}],
        "funnel": [], "sources": {}, "cohorts": [few(None), few(Some("tp1-a"))]}));
    assert_eq!(count(&path, "SELECT COUNT(*) FROM accounts WHERE campaign = 'tp1-a' AND username IN ('ann', 'bob')"), 2);
    assert_eq!(count(&path, "SELECT COUNT(*) FROM accounts WHERE campaign IS NOT NULL"), 2, "no other code is kept");

    // A day's distinct codes stop at 200; the accounts are still counted.
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    for i in 1..200 {
        db.execute("INSERT INTO signup_counts VALUES(date('now'), ?, 1)", [format!("x{i}")]).unwrap();
    }
    drop(db);
    join(Campaign(url, "c=late"), "fay", "fay pw", None, "t");
    join(Campaign(url, "c=tp1-a"), "gus", "gus pw", None, "t");
    assert_eq!(count(&path, "SELECT count FROM signup_counts WHERE campaign = '' AND day = date('now')"), 7);
    assert_eq!(count(&path, "SELECT COUNT(*) FROM signup_counts WHERE campaign = 'late'"), 0);
    assert_eq!(count(&path, "SELECT count FROM signup_counts WHERE campaign = 'tp1-a'"), 3);

    // Without a token nobody reads them; a new table starts from the people already there.
    let (url2, path2) = server();
    join(Http::new(&url2), "admin", "admin pw", Some("first-run-code"), "t");
    assert_eq!(Http::new(&url2).send("GET", "/v1/stats", Some(""), None).unwrap().0, 404);
    let (url3, _) = server_with(plaintext_server::Config { stats_token: Some(String::new()), ..Default::default() });
    assert_eq!(Http::new(&url3).send("GET", "/v1/stats", None, None).unwrap().0, 404, "an empty token opens nothing");
    let db = plaintext_server::open_db(path2.to_str().unwrap()).unwrap();
    db.execute_batch("DROP TABLE signup_counts").unwrap();
    drop(db);
    assert_eq!(count(&path2, "SELECT count FROM signup_counts WHERE campaign = ''"), 1);
}

/// getplaintext.org's visit steps (`POST /v1/count`) are bare per-day counters the stats read: well-formed steps from
/// the site count, one from elsewhere, from a browser that asks not to be tracked or with anything off counts nothing,
/// sign-up steps keep only the source and campaign, a day's new rows past a cap go to a catch-all row, and a sign-up
/// cohort's counts show as a range when under 5 or within 5 of its sign-ups. Servers without a stats token take none.
#[test]
fn visit_funnel() {
    struct Campaign(&'static str, &'static str);
    impl Transport for Campaign {
        fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
            Http::new(self.0).send(method, &if path == "/v1/signup" { format!("{path}?{}", self.1) } else { path.into() }, token, body)
        }

        fn host(&self) -> String {
            Http::new(self.0).host()
        }
    }
    const TOKEN: &str = "a-stats-token-of-at-least-32-chars";
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, stats_token: Some(TOKEN.into()), ..Default::default() });
    let url: &'static str = url.leak();
    let web: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let step = |body: serde_json::Value, headers: &[(&str, &str)]| {
        let mut req = web.post(format!("{url}/v1/count")).header("content-type", "text/plain;charset=UTF-8").header("origin", "https://getplaintext.org");
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        req.send(body.to_string()).unwrap().status().as_u16()
    };
    let visit = |step: &str| serde_json::json!({"step": step, "source": "test", "landing": "/", "campaign": "launch", "device": "phone", "country": "CA"});
    for s in ["view", "engaged", "appstore", "view"] {
        assert_eq!(step(visit(s), &[]), 204);
    }
    assert_eq!(step(serde_json::json!({"step": "view", "landing": "/docs/", "device": "desktop"}), &[]), 204, "direct, country unknown");
    assert_eq!(step(serde_json::json!({"step": "signup_open", "source": "test", "campaign": "launch"}), &[]), 204);
    assert_eq!(step(serde_json::json!({"step": "signup", "source": "test", "campaign": "launch", "device": "phone"}), &[]), 204, "nothing more on a sign-up");
    assert_eq!(step(visit("view"), &[("sec-gpc", "1")]), 204);
    let elsewhere = web.post(format!("{url}/v1/count")).header("origin", "https://elsewhere.example").send(visit("view").to_string());
    assert_eq!(elsewhere.unwrap().status().as_u16(), 204);
    assert_eq!(web.post(format!("{url}/v1/count")).send(visit("view").to_string()).unwrap().status().as_u16(), 204, "no Origin");
    assert_eq!(step(visit("view"), &[("dnt", "1")]), 204);
    for (k, v) in [("step", "hack"), ("source", "Test"), ("source", "a/b"), ("landing", "docs"), ("landing", "/Docs/"), ("campaign", "a b"), ("device", "tv"), ("country", "can"), ("country", "ca")] {
        let mut bad = visit("view");
        bad[k] = v.into();
        assert_eq!(step(bad, &[]), 204, "{k}={v} counts nothing");
    }
    assert_eq!(step(serde_json::json!({"step": "view"}), &[]), 204);
    assert_eq!(web.post(format!("{url}/v1/count")).send("not json").unwrap().status().as_u16(), 204);
    let stats = || {
        let (code, body) = Http::new(url).send("GET", "/v1/stats", Some(TOKEN), None).unwrap();
        assert_eq!(code, 200);
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()
    };
    let s = stats();
    let today = s["funnel"][0]["day"].as_str().unwrap().to_string();
    let row = |landing: &str, campaign: &str, device: &str, country: &str, source: &str, step: &str, count: u64| {
        serde_json::json!({"day": today, "source": source, "landing": landing, "campaign": campaign, "device": device, "country": country, "step": step, "count": count})
    };
    assert_eq!(s["funnel"], serde_json::json!([
        row("/docs/", "", "desktop", "", "", "view", 1),
        row("", "launch", "", "", "test", "signup_open", 1),
        row("/", "launch", "phone", "CA", "test", "appstore", 1),
        row("/", "launch", "phone", "CA", "test", "engaged", 1),
        row("/", "launch", "phone", "CA", "test", "view", 2),
    ]));
    assert_eq!(s["sources"], serde_json::json!({"": 1, "test": 2}));
    assert_eq!(count(&path, "SELECT COUNT(*) FROM pragma_table_info('visit_counts') WHERE name NOT IN ('day', 'step', 'source', 'landing', 'campaign', 'device', 'country', 'count')"), 0);

    // A day's rows stop at the cap: those already there still count, new ones go to the catch-all row.
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    db.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 4994)
         INSERT INTO visit_counts SELECT date('now'), 'view', 'x' || i, '/', '', 'desktop', '', 1 FROM n",
    )
    .unwrap();
    drop(db);
    assert_eq!(step(visit("view"), &[]), 204);
    let mut late = visit("view");
    late["source"] = "late".into();
    assert_eq!(step(late.clone(), &[]), 204);
    assert_eq!(step(late, &[]), 204);
    assert_eq!(count(&path, "SELECT COUNT(*) FROM visit_counts WHERE source = 'late'"), 0);
    assert_eq!(count(&path, "SELECT count FROM visit_counts WHERE source = 'other' AND landing = '/other' AND campaign = 'other' AND country = 'ZZ' AND step = 'view' AND device = 'phone'"), 2);
    assert_eq!(count(&path, "SELECT count FROM visit_counts WHERE source = 'test' AND step = 'view'"), 3);

    // Cohorts: per sign-up day and campaign code, what its people went on to do, never under 5 or within 5 of all.
    let mut people = Vec::new();
    for name in ["p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8", "p9", "p10"] {
        let (sk, mut p) = join(Campaign(url, "c=big"), name, "pw", None, "t");
        // Every app saves the account's own login at sign-up: that alone isn't using Plaintext.
        p.save_account_login(url, "pw", &sk.encode(), None).unwrap();
        people.push(p);
    }
    for p in &mut people[..5] {
        p.sync().unwrap();
        let personal = p.default_vault().unwrap();
        p.put_item(&personal, plaintext_core::new_item_id(), item("Bank", "Pw-1")).unwrap();
    }
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    db.execute_batch(
        "INSERT INTO billing(customer, account_id, until, created) SELECT 'cus_' || username, id, created + 800 * 86400, created FROM accounts WHERE username IN ('p1', 'p2', 'p3', 'p4', 'p5');
         INSERT INTO billing(customer, account_id, until, created) SELECT 'cus_' || username, id, created + 370 * 86400, created FROM accounts WHERE username = 'p6';
         INSERT INTO store_subs(store, id, account_id, until, paid, first_paid) SELECT 'apple', 'tx_' || username, id, created + 900 * 86400, 1, created FROM accounts WHERE username = 'p7';
         INSERT INTO store_subs(store, id, account_id, until, paid, first_paid) SELECT 'apple', 'tx_' || username, id, created + 900 * 86400, 1, created + 600 * 86400 FROM accounts WHERE username = 'p8';",
    )
    .unwrap();
    drop(db);
    let big = |s: &serde_json::Value| s["cohorts"].as_array().unwrap().iter().find(|c| c["campaign"] == "big").cloned();
    assert_eq!(big(&stats()), Some(serde_json::json!({"day": today, "campaign": "big", "signups": 10, "activated": 5, "paid": ">5", "renewed": ">5"})));
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    db.execute_batch("UPDATE billing SET until = created + 370 * 86400 WHERE customer IN ('cus_p4', 'cus_p5')").unwrap();
    drop(db);
    let c = big(&stats()).unwrap();
    assert_eq!((&c["paid"], &c["renewed"]), (&serde_json::json!(">5"), &serde_json::json!("<5")), "8 of 10 paid (p8 bought a year late, not renewed)");

    // A browser that asks not to be tracked still counts for the day, but its code isn't kept on the account.
    struct Gpc(&'static str);
    impl Transport for Gpc {
        fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
            if path != "/v1/signup" {
                return Http::new(self.0).send(method, path, token, body);
            }
            let web: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
            let mut r = web.post(format!("{}{path}?c=quiet", self.0)).header("content-type", "application/json").header("sec-gpc", "1").send(body.unwrap_or_default()).unwrap();
            Ok((r.status().as_u16(), r.body_mut().read_to_vec().unwrap()))
        }

        fn host(&self) -> String {
            Http::new(self.0).host()
        }
    }
    // (A server of its own: this one has taken its hour's sign-ups from this address.)
    let (url3, path3) = server_with(plaintext_server::Config { open_signup: true, stats_token: Some(TOKEN.into()), ..Default::default() });
    join(Gpc(url3.leak()), "quiet", "pw", None, "t");
    assert_eq!(count(&path3, "SELECT count FROM signup_counts WHERE campaign = 'quiet'"), 1);
    assert_eq!(count(&path3, "SELECT COUNT(*) FROM accounts WHERE username = 'quiet' AND campaign IS NULL"), 1);

    // A server without the stats token takes no steps.
    let (url2, path2) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    assert_eq!(web.post(format!("{url2}/v1/count")).send(visit("view").to_string()).unwrap().status().as_u16(), 404);
    assert_eq!(count(&path2, "SELECT COUNT(*) FROM visit_counts"), 0);
    join(Campaign(url2.leak(), "c=big"), "q1", "pw", None, "t");
    assert_eq!(count(&path2, "SELECT COUNT(*) FROM accounts WHERE campaign IS NOT NULL"), 0, "nor keep campaign codes");
}

/// A proxy that rewrites `Host` makes the login after signup fail, but the
/// account exists by then, so its Secret Key still comes back and works.
#[test]
fn secret_key_survives_a_failed_login_after_signup() {
    let (url, _) = server_with(plaintext_server::Config { hosts: vec!["vault.example.com".into()], ..Default::default() });
    let (sk, s) = Session::signup(Http::new(&url), "hana", "hana pw", None, "t").unwrap();
    assert_eq!(status(s), 401, "the login signed for the wrong host is refused");
    let s = Session::login(Named(Http::new(&url), "vault.example.com"), &derive("hana pw", &sk), "t").unwrap();
    assert!(s.admin, "the account was created, as the server's first");
}

/// A new device shows a code, a signed-in one scans it and answers, and the new one
/// signs in with just the password (DESIGN "Signing in by showing a code").
#[test]
fn signing_in_by_showing_a_code() {
    // The hourly limit's clock pinned, so a run can't straddle an hour.
    let (url, path) = server_with(plaintext_server::Config { setup_code: Some("first-run-code".into()), limit_clock: Some(|| 0), ..Default::default() });
    let (sk, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "phone");
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();

    let new = Pairing::start(Http::new(&url), &url, "Linux").unwrap();
    let code = new.code.encode();
    assert!(code.starts_with("plaintext:pair:") && code.ends_with(&url));
    let req = alice.pairing_request(&code).unwrap();
    // The address only when it's worth showing: a loopback one is a proxy's.
    assert_eq!((req.device.as_str(), req.ip.as_str()), ("Linux", ""));
    // The new device is already waiting when the answer comes, and only one wait at a time:
    // a new one ends the one before (whose connection may have dropped without the server
    // noticing), so the answer goes to the device that's still there.
    let got = std::thread::scope(|t| {
        let old = t.spawn(|| new.wait());
        std::thread::sleep(std::time::Duration::from_secs(1));
        let started = std::time::Instant::now();
        let got = t.spawn(|| new.wait());
        assert_eq!(status(old.join().unwrap()), 409, "the newer wait took over");
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "at once, not when its 20 seconds end");
        std::thread::sleep(std::time::Duration::from_secs(1));
        alice.answer_pairing(&req, &sk).unwrap();
        got.join().unwrap()
    });
    assert_eq!(got.unwrap(), Some(("alice".into(), sk.encode())));
    login(&url, "alice pw", &SecretKey::parse(&sk.encode()).unwrap());
    // Single use: answered and taken, the mailbox is gone.
    assert_eq!(status(new.wait()), 404);
    assert_eq!(status(alice.pairing_request(&code)), 404);
    assert_eq!(status(alice.answer_pairing(&req, &sk)), 404);

    // Answered once only, and only with this account's Secret Key.
    let new = Pairing::start(Http::new(&url), &url, "Linux").unwrap();
    let req = alice.pairing_request(&new.code.encode()).unwrap();
    assert!(matches!(alice.answer_pairing(&req, &SecretKey::generate()), Err(Error::Refused(_))));
    alice.answer_pairing(&req, &sk).unwrap();
    assert_eq!(status(alice.answer_pairing(&req, &sk)), 404);
    // Only the new device's token takes the answer.
    let stolen = Pairing { token: "guess".into(), ..Pairing::start(Http::new(&url), &url, "x").unwrap() };
    let stolen = Pairing { code: new.code.clone(), ..stolen };
    assert_eq!(status(stolen.wait()), 404);
    assert!(new.wait().unwrap().is_some());

    // The code commits to the keys and the device name: a server that swaps either is caught.
    let new = Pairing::start(Http::new(&url), &url, "Linux").unwrap();
    db.execute("UPDATE pairings SET device = 'Alice''s Linux' WHERE id = ?", [&new.code.id.0[..]]).unwrap();
    assert!(matches!(alice.pairing_request(&new.code.encode()), Err(Error::Core(plaintext_core::Error::Tampered))));
    let other = Pairing::start(Http::new(&url), &url, "Linux").unwrap();
    db.execute("UPDATE pairings SET device = 'Linux', pk = (SELECT pk FROM pairings WHERE id = ?1) WHERE id = ?2", [&other.code.id.0[..], &new.code.id.0[..]]).unwrap();
    assert!(matches!(alice.pairing_request(&new.code.encode()), Err(Error::Core(plaintext_core::Error::Tampered))));
    // Nor can it answer for the phone: it knows the keys, not the code's secret.
    let pk: Vec<u8> = db.query_row("SELECT pk FROM pairings WHERE id = ?", [&other.code.id.0[..]], |r| r.get(0)).unwrap();
    let mallory = SecretKey::generate();
    let forged = plaintext_core::crypto::seal_pairing(&pk, &[0; 16], &other.code.id.0, device_code(&url, "mallory", &mallory.encode()).as_bytes()).unwrap();
    db.execute("UPDATE pairings SET sealed = ? WHERE id = ?", [&forged[..], &other.code.id.0[..]]).unwrap();
    assert!(matches!(other.wait(), Err(Error::Core(plaintext_core::Error::Tampered))));

    // Nor answer for another server than the one the code is for.
    let new = Pairing::start(Http::new(&url), &url, "Linux").unwrap();
    let pk: Vec<u8> = db.query_row("SELECT pk FROM pairings WHERE id = ?", [&new.code.id.0[..]], |r| r.get(0)).unwrap();
    let elsewhere = plaintext_core::crypto::seal_pairing(&pk, &new.code.secret, &new.code.id.0, device_code("https://vault.example.com", "alice", &sk.encode()).as_bytes()).unwrap();
    db.execute("UPDATE pairings SET sealed = ? WHERE id = ?", [&elsewhere[..], &new.code.id.0[..]]).unwrap();
    assert!(matches!(new.wait(), Err(Error::Core(plaintext_core::Error::Tampered))));
    // A device name can't break the phone's question across lines or turn it around.
    let new = Pairing::start(Http::new(&url), &url, "Li\u{2028}nux\u{202e}\n").unwrap();
    assert_eq!(alice.pairing_request(&new.code.encode()).unwrap().device, "Linux");
    // Nor hide in invisible characters and show as a blank.
    let new = Pairing::start(Http::new(&url), &url, "\u{202e}\u{200b}\u{3164}\u{feff}").unwrap();
    assert_eq!(alice.pairing_request(&new.code.encode()).unwrap().device, "a device with no name");
    // Agents have no Secret Key to send, and can't read a mailbox.
    let bot = Session::login(Http::new(&url), &derive_agent(&alice.create_agent("pair-bot").unwrap().0), "ci").unwrap();
    assert_eq!(status(bot.pairing_request(&new.code.encode())), 403);

    // The session's token goes only to its own server.
    let mut elsewhere = PairingCode::parse(&Pairing::start(Http::new(&url), &url, "Linux").unwrap().code.encode()).unwrap();
    elsewhere.server = "https://vault.example.com".into();
    assert!(matches!(alice.pairing_request(&elsewhere.encode()), Err(Error::Refused(_))));
    assert!(PairingCode::parse("plaintext:pair:00:11:22:x").is_none() && PairingCode::parse(&device_code(&url, "alice", &sk.encode())).is_none());

    // Reading a mailbox takes a session; an expired one is never served.
    let new = Pairing::start(Http::new(&url), &url, "Linux").unwrap();
    assert_eq!(status(call::<_, PairingInfo>(&Http::new(&url), "GET", &format!("/v1/pairing/{}", new.code.id), None, NONE)), 401);
    db.execute("UPDATE pairings SET expires = 0", []).unwrap();
    assert_eq!(status(alice.pairing_request(&new.code.encode())), 404);
    assert_eq!(status(new.wait()), 404);
    // Bad keys are refused.
    let bad = PairingStart { pk: B64(vec![0; 10]), device: "x".into() };
    assert_eq!(status(call::<_, PairingStarted>(&Http::new(&url), "POST", "/v1/pairing", None, Some(&bad))), 400);
    // 20 mailboxes an hour from one address, on a server with closed signups too.
    let refused = (0..30).map(|_| Pairing::start(Http::new(&url), &url, "Linux")).find(|r| r.is_err());
    assert_eq!(status(refused.expect("refused at last")), 429);
    let opened: u64 = db.query_row("SELECT COUNT(*) FROM pairings", [], |r| r.get(0)).unwrap();
    let taken = 4; // answered (or forged) and taken above, so deleted
    assert_eq!(opened + taken, 20);
}

#[test]
fn plain_http_only_on_local_networks() {
    for ok in ["https://vault.example.com", "http://localhost:8080", "http://127.0.0.1:1", "http://192.168.1.5", "http://10.0.0.2:8080",
        "http://100.101.102.103", "http://nas.local", "http://vault.tail1234.ts.net", "http://plaintext:8080", "http://[::1]:8080", "http://[fd00::1]"] {
        assert!(!insecure_url(ok), "{ok}");
    }
    for bad in ["http://vault.example.com", "http://8.8.8.8", "http://100.128.0.1", "ftp://x", "vault.example.com", "http://[2001:db8::1]"] {
        assert!(insecure_url(bad), "{bad}");
    }
}

/// What a client behind a reverse proxy sees: its own name for the server.
struct Named(Http, &'static str);

impl Transport for Named {
    fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
        self.0.send(method, path, token, body)
    }

    fn host(&self) -> String {
        self.1.into()
    }
}

/// What Stripe knows `s`'s account by, which isn't its id.
fn stripe_ref(path: &std::path::Path, s: &Session<Http>) -> String {
    let id = hex::encode(s.account.id);
    let r: String = plaintext_server::open_db(path.to_str().unwrap()).unwrap().query_row(&format!("SELECT lower(hex(stripe_ref)) FROM accounts WHERE id = x'{id}'"), [], |r| r.get(0)).unwrap();
    assert!(r.len() == 32 && r != id);
    r
}

fn count(path: &std::path::Path, sql: &str) -> i64 {
    plaintext_server::open_db(path.to_str().unwrap()).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
}

/// Deleting an account needs the password, takes its agents, inbox, links and
/// unshared vaults with it, and leaves shared vaults to the others, whose owners
/// replace the key.
#[test]
fn account_deletion() {
    let (url, path) = server();
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "t");
    let code = alice.invite().unwrap();
    let (bsk, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "t");
    let code = alice.invite().unwrap();
    let (_, mut carol) = join(Http::new(&url), "carol", "carol pw", Some(&code), "t");
    let code = alice.invite().unwrap();
    let (_, mut dave) = join(Http::new(&url), "dave", "dave pw", Some(&code), "t");

    // Alice's family vault has bob as a writer and bob's agent as a reader.
    let fam = alice.create_vault("Family").unwrap();
    alice.put_item(&fam, plaintext_core::new_item_id(), item("Netflix", "n3tfl1x")).unwrap();
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    let bot_key = bob.create_agent("bob-bot").unwrap().0;
    alice.share_vault(&fam, "bob-bot", Role::Reader, None).unwrap();
    // Bob's vault with carol as a second owner, and one only bob and his agent use.
    let kept = bob.create_vault("Shared").unwrap();
    bob.put_item(&kept, plaintext_core::new_item_id(), item("Router", "r0uter")).unwrap();
    bob.share_vault(&kept, "carol", Role::Owner, None).unwrap();
    let solo = bob.create_vault("Solo").unwrap();
    bob.share_vault(&solo, "bob-bot", Role::Reader, None).unwrap();
    let blocked = bob.create_vault("Blocked").unwrap();
    bob.share_vault(&blocked, "carol", Role::Writer, None).unwrap();
    carol.sync().unwrap();
    carol.share_vault(&kept, "alice", Role::Reader, None).unwrap();
    // Dave's club, where bob is only a reader, keeps no owner once dave is disabled.
    let club = dave.create_vault("Club").unwrap();
    dave.share_vault(&club, "bob", Role::Reader, None).unwrap();
    dave.share_vault(&club, "carol", Role::Writer, None).unwrap();
    alice.disable_user("dave").unwrap();
    alice.send("bob", &Content::Request("hi".into()), None).unwrap();
    bob.create_link(LINK_PAGE, &url, &item("Door", "4711"), now() + 600, None).unwrap();
    bob.sync().unwrap();

    // A stolen session token isn't enough, and neither is a wrong password.
    let wrong = plaintext_core::delete_account(&derive("guess", &bsk), now_ms(), &plaintext_core::crypto::server_host(&url));
    assert_eq!(status(bob.call::<()>("DELETE", "/v1/account", Some(&wrong))), 401);
    let stale = plaintext_core::delete_account(&derive("bob pw", &bsk), now_ms() - 300_000, &plaintext_core::crypto::server_host(&url));
    assert_eq!(status(bob.call::<()>("DELETE", "/v1/account", Some(&stale))), 401);
    // Bob is the only owner of a vault carol uses: the client names it, the server refuses too.
    let refused = bob.delete_account(&derive("bob pw", &bsk)).unwrap_err().to_string();
    assert!(refused.contains("Blocked") && !refused.contains("Solo") && !refused.contains("Shared"), "{refused}");
    let signed = plaintext_core::delete_account(&derive("bob pw", &bsk), now_ms(), &plaintext_core::crypto::server_host(&url));
    assert_eq!(status(bob.call::<()>("DELETE", "/v1/account", Some(&signed))), 409);

    bob.revoke(&blocked, "carol").unwrap();
    bob.delete_account(&derive("bob pw", &bsk)).unwrap();
    assert_eq!(status(bob.sessions()), 401);
    assert_eq!(status(Session::login(Http::new(&url), &derive("bob pw", &bsk), "t")), 401);
    let bot = AgentKey::parse(&bot_key.encode()).unwrap();
    assert_eq!(status(Session::login(Http::new(&url), &derive_agent(&bot), "t")), 401, "his agent went with him");
    assert!(matches!(alice.pin_user("bob"), Err(Error::NotFound(_))));
    for (table, n) in [("accounts", 3), ("messages", 0), ("links", 0), ("vaults", 6)] {
        assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM {table}")), n, "{table}");
    }
    assert_eq!(count(&path, "SELECT COUNT(*) FROM vaults WHERE creator = 'carol'"), 2, "carol now carries bob's shared vault");
    assert_eq!(count(&path, "SELECT COUNT(*) FROM vault_keys WHERE username IN ('bob', 'bob-bot')"), 0);

    // Alice's device removes bob and his agent in one new roster with a new key.
    let epoch = alice.vaults[&fam].roster.as_ref().unwrap().epoch;
    alice.sync().unwrap();
    let r = alice.vaults[&fam].roster.as_ref().unwrap();
    assert_eq!(r.epoch, epoch + 1);
    assert_eq!(r.members.iter().map(|m| m.username.as_str()).collect::<Vec<_>>(), ["alice"]);
    // Carol keeps bob's shared vault. Removing someone takes bob out in the same new key.
    carol.revoke(&kept, "alice").unwrap();
    assert_eq!(carol.vaults[&kept].roster.as_ref().unwrap().members.len(), 1);
    carol.sync().unwrap();
    assert_eq!(carol.one("router", None).unwrap().2.password, "r0uter");
    assert_eq!(carol.vaults[&kept].roster.as_ref().unwrap().members.len(), 1);
    carol.share_vault(&kept, "alice", Role::Reader, None).unwrap();
    assert!(!carol.vaults.contains_key(&solo) && !carol.vaults.contains_key(&blocked));
    assert!(carol.vaults.contains_key(&club), "a vault bob only read stays with the others");
    // A creator who is removed stops paying for the vault; the owner who removed them does.
    let vault_creator = |v: &Hex| count(&path, &format!("SELECT COUNT(*) FROM vaults WHERE lower(hex(id)) = '{v}' AND creator = 'alice'"));
    let handoff = carol.create_vault("Handoff").unwrap();
    carol.share_vault(&handoff, "alice", Role::Owner, None).unwrap();
    assert_eq!(vault_creator(&handoff), 0);
    alice.sync().unwrap();
    alice.revoke(&handoff, "carol").unwrap();
    assert_eq!(vault_creator(&handoff), 1);

    // The name is free again, but nobody who pinned the old bob accepts the new one.
    let code = alice.invite().unwrap();
    join(Http::new(&url), "bob", "new bob pw", Some(&code), "t");
    assert!(matches!(alice.pin_user("bob"), Err(Error::Core(plaintext_core::Error::KeyChanged(_)))));

    // An agent may delete itself; its owner's device removes it from the vault.
    let key = alice.create_agent("ci").unwrap().0;
    alice.share_vault(&fam, "ci", Role::Reader, None).unwrap();
    let mut ci = Session::login(Http::new(&url), &derive_agent(&key), "ci").unwrap();
    ci.delete_account(&derive_agent(&key)).unwrap();
    alice.sync().unwrap();
    assert_eq!(alice.vaults[&fam].roster.as_ref().unwrap().members.len(), 1);

    // The admin can't leave a server others use.
    let err = alice.delete_account(&derive("alice pw", &ask)).unwrap_err();
    assert!(matches!(&err, Error::Server(409, m) if m.contains("admin")), "{err}");

    let _ = std::fs::remove_file(&path);
}

/// Sends `ev` to the server's Stripe webhook, signed with `key` at `ts`, and gives the status.
fn send_stripe(url: &str, ev: &serde_json::Value, ts: u64, key: &str) -> u16 {
    let web: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let body = serde_json::to_vec(ev).unwrap();
    let sig = hex::encode(plaintext_core::crypto::hmac(key.as_bytes(), &[format!("{ts}.").as_bytes(), &body].concat()));
    web.post(format!("{url}/v1/billing/stripe")).header("stripe-signature", format!("t={ts},v1={sig}")).send(body).unwrap().status().as_u16()
}

/// A stand-in for Stripe's API: hands over each request's head (lowercased) and
/// answers 200 for `sub_ok`, 500 for anything else.
fn fake_stripe() -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::{BufRead, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for mut conn in listener.incoming().flatten() {
            let mut head = String::new();
            let mut r = std::io::BufReader::new(&conn);
            while r.read_line(&mut head).unwrap_or(0) > 2 && !head.ends_with("\r\n\r\n") {}
            let mut head = head.to_lowercase();
            // A form's body follows, as it was sent; a Checkout Session for `price_down` fails.
            let len = head.lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok()).unwrap_or(0);
            let mut form = vec![0; len];
            let _ = r.read_exact(&mut form);
            head += &String::from_utf8_lossy(&form);
            // A subscription's items, with the quantity a change asked for (1 when read).
            // `sub_late` bills 4 seats, and a change to it gets no answer (a timeout, say).
            let quantity: u64 = head.split("items%5B0%5D%5Bquantity%5D=").nth(1).and_then(|q| q.split('&').next()?.parse().ok()).unwrap_or(1);
            let items = |quantity| format!(r#"{{"items":{{"data":[{{"id":"si_other","price":{{"id":"price_other"}}}},{{"id":"si_ok","quantity":{quantity},"price":{{"id":"price_month"}}}}]}}}}"#);
            let (items, late) = (items(quantity), items(4));
            let (status, body) = if head.starts_with("get /v1/subscriptions/sub_ok ") || head.starts_with("post /v1/subscriptions/sub_ok ") {
                ("200 OK", items.as_str())
            } else if head.starts_with("get /v1/subscriptions/sub_late ") {
                ("200 OK", late.as_str())
            } else if head.contains("/sub_ok ") {
                ("200 OK", "{}")
            } else if head.starts_with("post /v1/checkout/sessions ") && !head.contains("price_down") {
                ("200 OK", r#"{"url":"https://checkout.stripe.com/c/pay/cs_test_1"}"#)
            } else {
                ("500 Internal Server Error", r#"{"error":{"message":"down"}}"#)
            };
            let _ = write!(conn, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            let _ = tx.send(head);
        }
    });
    (url, rx)
}

/// A server's notice (DESIGN "Notices"): plain text, people only, dismissed once for every device.
#[test]
fn operator_notice() {
    let text = "Our terms change on 1 March:\n\u{202e}old \"10 GB\", new \"5 GB\".\u{7}";
    let n = plaintext_server::notice(text, Some("https://example.org/terms/#changes"));
    let cfg = plaintext_server::Config { open_signup: true, notice: Some(n.clone()), ..Default::default() };
    let (url, _) = server_with(cfg);
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    let (bsk, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    // Shown as plain text: no control or direction-changing characters.
    let shown = alice.notice.clone().expect("sent on sign-in");
    assert_eq!(shown.text, "Our terms change on 1 March:\nold \"10 GB\", new \"5 GB\".");
    assert_eq!((shown.id.as_str(), shown.url.as_deref()), (n.id.as_str(), Some("https://example.org/terms/#changes")));
    let key = AgentKey::parse(&alice.create_agent("alice-bot").unwrap().0.encode()).unwrap();
    let agent = Session::login(Http::new(&url), &derive_agent(&key), "ci").unwrap();
    assert_eq!(agent.notice, None, "agents get none");

    // Dismissed once, it's gone on every device and stays gone; others still get it.
    let mut again = login(&url, "bob pw", &bsk);
    bob.dismiss_notice(&n.id).unwrap();
    assert_eq!(bob.notice, None);
    again.sync().unwrap();
    assert_eq!(again.notice, None);
    alice.sync().unwrap();
    assert!(alice.notice.is_some());
    assert_eq!(status(alice.call::<()>("POST", "/v1/account/notice", Some(&NoticeSeen { id: "x".repeat(65) }))), 400);

    // A reworded notice shows again; an unsafe link is dropped.
    let (url, _) = server_with(plaintext_server::Config { open_signup: true, notice: Some(plaintext_server::notice("Reworded", Some("javascript:alert(1)"))), ..Default::default() });
    let (_, carol) = join(Http::new(&url), "carol", "carol pw", None, "t");
    assert_eq!(carol.notice.as_ref().map(|n| (n.text.as_str(), n.url.is_none())), Some(("Reworded", true)));
    // One the server wouldn't let anyone dismiss isn't shown at all.
    assert_eq!(safe_notice(Some(&Notice { id: "x".repeat(65), text: "Stuck".into(), url: None })), None);
}

#[test]
fn notice_links() {
    for ok in ["https://example.org/terms/#changes", "https://a.example:8443/x?y=1"] {
        assert!(plaintext_core::api::notice_link_ok(ok), "{ok}");
    }
    for bad in ["https://evil.example\\@good.example/", "https://good.example@evil.example/", "https://a<b/", "https://[", "https://a^b", "https://", "https://:443/", "https://a.example:x/", "https://a.example:99999/", "https://a.example:0/", "https://a.example:+1/", "http://a.example/", "https://a.example/\u{202e}"] {
        assert!(!plaintext_core::api::notice_link_ok(bad), "{bad}");
    }
}

/// Plans (DESIGN "Plans"): every account but the admin's starts on a trial, the
/// admin sets plans, and a lapsed one makes its account read-only: reading and
/// deleting for good still work, its agents can't add either, and a renewal lets the
/// waiting change through. Stripe's signed events, in either order, renew it,
/// and deleting the account cancels its subscription.
#[test]
fn plans() {
    let secret = "whsec_test";
    let (stripe_api, stripe_calls) = fake_stripe();
    let cfg = plaintext_server::Config {
        stripe_key: Some("rk_test".into()),
        stripe_api: Some(stripe_api),
        open_signup: true,
        trial: Some(3600),
        stripe_secret: Some(secret.into()),
        stripe_prices: vec!["price_old".into(), "price_new".into()],
        ..Default::default()
    };
    let (url, path) = server_with(cfg);
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    let (bsk, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    alice.sync().unwrap();
    let fam = alice.create_vault("Family").unwrap();
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    let plan = |s: &Session<Http>| s.call::<AccountResponse>("GET", "/v1/account", NONE).unwrap().plan;
    assert_eq!(plan(&alice), None, "the admin has none");
    let trial = plan(&bob).unwrap();
    assert_eq!(trial.name, "trial");
    assert!(trial.until.unwrap().abs_diff(now() + 3600) < 60);

    bob.sync().unwrap();
    let v = bob.default_vault().unwrap();
    let (keep, gone) = (plaintext_core::new_item_id(), plaintext_core::new_item_id());
    bob.put_item(&v, keep, item("Bank", "b4nk")).unwrap();
    bob.put_item(&v, gone, item("Mail", "m4il")).unwrap();
    let bot = bob.create_agent("bob-bot").unwrap().0;
    bob.grant_vault(&v, "bob-bot", Role::Writer, None, false).unwrap();
    let items = || count(&path, &format!("SELECT COUNT(*) FROM items WHERE vault_id = x'{v}'"));

    let set = |p: Option<Plan>| status(alice.call::<()>("PUT", "/v1/users/bob/plan", Some(&p)));
    let lapsed = Plan { name: "personal".into(), quota: None, until: Some(1) };
    assert_eq!(status(bob.call::<()>("PUT", "/v1/users/bob/plan", Some(&None::<Plan>))), 403, "only the admin");
    assert_eq!(status(alice.call::<()>("PUT", "/v1/users/bob-bot/plan", Some(&lapsed))), 404, "agents use their owner's");
    assert_eq!(set(Some(lapsed.clone())), 200);
    let err = bob.put_item(&v, plaintext_core::new_item_id(), item("New", "n3w")).unwrap_err();
    assert!(matches!(&err, Error::Server(507, m) if m.contains("plan")), "{err}");
    let bot_key = bot;
    let mut bot = Session::login(Http::new(&url), &derive_agent(&bot_key), "ci").unwrap();
    bot.sync().unwrap();
    assert_eq!(status(bot.put_item(&v, plaintext_core::new_item_id(), item("Bot", "b0t"))), 507, "an agent writes into its owner's account");
    // A stolen session's bytes in the agent's keyring are put back even so: the repair outgrows neither copy it has.
    let thief = Session::login(Http::new(&url), &derive_agent(&bot_key), "ci").unwrap();
    let acct: AccountResponse = thief.call("GET", "/v1/account", NONE).unwrap();
    thief.call::<()>("PUT", "/v1/account/keyring", Some(&KeyringPut { expected_counter: acct.keyring_counter, keyring: B64(vec![7; 300]), keep_previous: false })).unwrap();
    // (The sync reports the 507 of the bot's addition still waiting.)
    let _ = bot.sync();
    assert!(Keyring::open(&bot.account, &bot.call::<AccountResponse>("GET", "/v1/account", NONE).unwrap().keyring.0).is_ok());
    // Reports the 507 of the addition still waiting, but the delete is sent on its own.
    let _ = bob.delete_item(&v, gone);
    assert_eq!(items(), 1, "deleting still works");
    bob.put_item(&fam, plaintext_core::new_item_id(), item("Shared", "sh4red")).unwrap_or_else(|e| panic!("alice pays for that vault: {e}"));
    let mut phone = login(&url, "bob pw", &bsk);
    phone.sync().unwrap();
    assert_eq!(phone.vaults[&v].items().count(), 1, "and so does reading");

    assert_eq!(set(Some(Plan { until: None, ..lapsed.clone() })), 200);
    bob.sync().unwrap();
    assert_eq!(items(), 2, "the waiting item went through");

    // Stripe: the invoice first, then the checkout that names the account.
    let before = now();
    assert_eq!(set(Some(lapsed)), 200);
    let ended = plan(&bob).unwrap().until;
    assert!(ended.is_some_and(|u| (before..=now()).contains(&u)), "a plan set to end in the past ends now");
    let send = |ev: serde_json::Value, ts: u64, key: &str| send_stripe(&url, &ev, ts, key);
    // An invoice line names its price as `price.id` (Stripe's API before 2025-03-31) or `pricing.price_details.price`.
    let line = |price: &str, end: u64| match price {
        "price_old" => serde_json::json!({ "price": { "id": price }, "amount": 500, "period": { "start": now(), "end": end } }),
        _ => serde_json::json!({ "pricing": { "price_details": { "price": price } }, "amount": 500, "period": { "start": now(), "end": end } }),
    };
    let paid = |customer: &str, total: i64, lines: Vec<serde_json::Value>| {
        serde_json::json!({ "type": "invoice.paid", "data": { "object": { "id": "in_1", "customer": customer, "total": total, "lines": { "data": lines } } } })
    };
    let billed = |customer: &str| count(&path, &format!("SELECT COUNT(*) FROM billing WHERE customer = '{customer}'"));
    let end = now() + 30 * 86400;
    let invoice = paid("cus_1", 500, vec![line("price_other", end + 86400), line("price_old", end)]);
    assert_eq!(send(invoice.clone(), now(), "whsec_other"), 400);
    assert_eq!(send(invoice.clone(), now() - 600, secret), 400, "too old");
    // Neither another product's invoice nor a free one pays for a plan, or ties anyone.
    assert_eq!(send(paid("cus_other", 500, vec![line("price_other", end)]), now(), secret), 200);
    assert_eq!(send(paid("cus_free", 0, vec![line("price_new", end)]), now(), secret), 200);
    // Nor one whose line for the plan a coupon makes free, though another product's line costs something.
    let mut coupon = line("price_new", end);
    coupon["discount_amounts"] = serde_json::json!([{ "amount": 500, "discount": "di_1" }]);
    assert_eq!(send(paid("cus_free", 500, vec![coupon, line("price_other", end)]), now(), secret), 200);
    assert_eq!(billed("cus_other") + billed("cus_free"), 0);
    // A checkout that isn't for a subscription, or names no account, ties nobody.
    // Each made after the one before.
    let made = std::cell::Cell::new(1000);
    let checkout = |customer: &str, account: &str, mode: &str, sub: Option<&str>| {
        made.set(made.get() + 1);
        serde_json::json!({ "type": "checkout.session.completed", "data": { "object": { "mode": mode, "payment_status": "paid", "created": made.get(), "customer": customer, "client_reference_id": account, "subscription": sub } } })
    };
    let nobody = hex::encode([7u8; 16]);
    assert_eq!(send(checkout("cus_nobody", &nobody, "subscription", None), now(), secret), 200);
    assert_eq!(billed("cus_nobody"), 0);
    assert_eq!(send(invoice, now(), secret), 200);
    assert_eq!(plan(&bob).unwrap().until, ended, "not yet tied to an account");
    let id: String = plaintext_server::open_db(path.to_str().unwrap())
        .unwrap()
        .query_row("SELECT lower(hex(id)) FROM accounts WHERE username = 'bob'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(send(checkout("cus_1", &id, "payment", Some("sub_p")), now(), secret), 200);
    assert_eq!(plan(&bob).unwrap().until, ended, "a one-off payment's checkout ties nobody");
    assert_eq!(send(checkout("cus_1", &id, "subscription", Some("sub_1")), now(), secret), 200);
    assert_eq!(plan(&bob).unwrap(), Plan { name: "personal".into(), quota: None, until: Some(end + 3 * 86400) });
    bob.put_item(&v, plaintext_core::new_item_id(), item("Paid", "p4id")).unwrap();
    // A renewal, once tied: it extends the plan.
    assert_eq!(send(paid("cus_1", 500, vec![line("price_new", end + 86400)]), now(), secret), 200);
    assert_eq!(plan(&bob).unwrap().until, Some(end + 86400 + 3 * 86400));
    // A free invoice doesn't.
    assert_eq!(send(paid("cus_1", 0, vec![line("price_new", end + 9 * 86400)]), now(), secret), 200);
    assert_eq!(plan(&bob).unwrap().until, Some(end + 86400 + 3 * 86400));
    // A plan the admin set keeps its name and quota; payment only extends it.
    let family = Plan { name: "family".into(), quota: Some(5 << 30), until: Some(now() + 60) };
    assert_eq!(set(Some(family.clone())), 200);
    assert_eq!(send(paid("cus_1", 500, vec![line("price_new", end + 2 * 86400)]), now(), secret), 200);
    assert_eq!(plan(&bob).unwrap(), Plan { until: Some(end + 2 * 86400 + 3 * 86400), ..family });
    // A checkout by the same customer naming someone else changes nothing (and is logged).
    let (csk, mut carol) = join(Http::new(&url), "carol", "carol pw", None, "t");
    let carol_id: String = plaintext_server::open_db(path.to_str().unwrap())
        .unwrap()
        .query_row("SELECT lower(hex(id)) FROM accounts WHERE username = 'carol'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(send(checkout("cus_1", &carol_id, "subscription", Some("sub_x")), now(), secret), 200);
    assert_eq!(plan(&carol).unwrap().name, "trial");
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM billing WHERE customer = 'cus_1' AND lower(hex(account_id)) = '{id}' AND subscription = 'sub_1'")), 1);
    // A lapsed member still takes on a vault its creator leaves, read-only.
    let shared = plaintext_core::new_item_id();
    bob.put_item(&fam, shared, item("Kept", "k3pt")).unwrap();
    let club = alice.create_vault("Club").unwrap();
    alice.share_vault(&club, "bob", Role::Owner, None).unwrap();
    let lapse = |alice: &Session<Http>, quota| status(alice.call::<()>("PUT", "/v1/users/bob/plan", Some(&Some(Plan { name: "personal".into(), quota, until: Some(1) }))));
    assert_eq!(lapse(&alice, None), 200);
    alice.leave_vault(&fam).unwrap();
    bob.sync().unwrap();
    assert!(bob.vaults[&fam].items().any(|(id, _)| *id == shared), "bob can still read it");
    assert_eq!(status(bob.put_item(&fam, plaintext_core::new_item_id(), item("More", "m0re"))), 507);
    // Removing the creator would move a vault onto lapsed bob: refused as lapsed, not as full.
    assert!(matches!(bob.revoke(&club, "alice"), Err(Error::Server(507, m)) if m.contains("plan")));
    // Past a lapsed member's plan quota, they aren't handed it, so its creator can't leave it.
    assert_eq!(lapse(&alice, Some(1)), 200);
    assert_eq!(status(alice.leave_vault(&club)), 409);
    let acct = alice.call::<AccountResponse>("GET", "/v1/account", NONE).unwrap();
    assert!(acct.quota.is_none() && acct.limited(), "others' plans limit storage here");
    // A member whose plan is current takes it on before a lapsed owner.
    carol.sync().unwrap();
    let team = alice.create_vault("Team").unwrap();
    alice.share_vault(&team, "bob", Role::Owner, None).unwrap();
    alice.share_vault(&team, "carol", Role::Writer, None).unwrap();
    assert_eq!(lapse(&alice, None), 200);
    alice.leave_vault(&team).unwrap();
    let payer: String = plaintext_server::open_db(path.to_str().unwrap())
        .unwrap()
        .query_row(&format!("SELECT creator FROM vaults WHERE id = x'{team}'"), [], |r| r.get(0))
        .unwrap();
    assert_eq!(payer, "carol");

    // Deleting an account unties its Stripe customer, drops its plan and cancels its
    // subscription; a renewal (had that failed) reaches nobody.
    assert_eq!(send(checkout("cus_2", &carol_id, "subscription", Some("sub_ok")), now(), secret), 200);
    assert_eq!(send(paid("cus_2", 500, vec![line("price_new", end)]), now(), secret), 200);
    assert_eq!(plan(&carol).unwrap().name, "personal");
    carol.delete_account(&derive("carol pw", &csk)).unwrap();
    let plans = || count(&path, "SELECT COUNT(*) FROM plans");
    let before = plans();
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM plans WHERE lower(hex(account_id)) = '{carol_id}'")), 0);
    assert_eq!(count(&path, "SELECT COUNT(*) FROM billing WHERE customer = 'cus_2' AND account_id IS NULL AND until = 0"), 1);
    let call = stripe_calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert!(call.starts_with("delete /v1/subscriptions/sub_ok http/1.1\r\n") && call.contains("\r\nauthorization: bearer rk_test\r\n"), "{call}");
    assert_eq!(send(paid("cus_2", 500, vec![line("price_new", end + 86400)]), now(), secret), 200);
    assert_eq!(plans(), before);
    // A checkout naming the deleted account ties nobody; the untied customer can pay for another,
    // without keeping the cancelled subscription.
    assert_eq!(send(checkout("cus_3", &carol_id, "subscription", Some("sub_gone")), now(), secret), 200);
    assert_eq!(billed("cus_3"), 0);
    let alice_id: String = plaintext_server::open_db(path.to_str().unwrap())
        .unwrap()
        .query_row("SELECT lower(hex(id)) FROM accounts WHERE username = 'alice'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(send(checkout("cus_2", &alice_id, "subscription", None), now(), secret), 200);
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM billing WHERE customer = 'cus_2' AND lower(hex(account_id)) = '{alice_id}' AND subscription IS NULL")), 1);
    // An account without a plan keeps the server's quota for good: paying gives it none that lapses.
    assert_eq!(send(paid("cus_2", 500, vec![line("price_new", end + 2 * 86400)]), now(), secret), 200);
    assert_eq!(plan(&alice), None);
    assert_eq!(plans(), before);
    // Stripe failing doesn't stop the deletion (the operator cancels it, logged).
    let (dsk, mut dave) = join(Http::new(&url), "dave", "dave pw", None, "t");
    let dave_id: String = plaintext_server::open_db(path.to_str().unwrap())
        .unwrap()
        .query_row("SELECT lower(hex(id)) FROM accounts WHERE username = 'dave'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(send(checkout("cus_3", &dave_id, "subscription", Some("sub_down")), now(), secret), 200);
    // A customer tied without a subscription is only logged.
    assert_eq!(send(checkout("cus_4", &dave_id, "subscription", None), now(), secret), 200);
    dave.delete_account(&derive("dave pw", &dsk)).unwrap();
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap().starts_with("delete /v1/subscriptions/sub_down "));
    // Just that one: cus_4 has no subscription, so it isn't called, nor the cancelled sub_ok again.
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_millis(300)).is_err());
    assert_eq!(count(&path, "SELECT COUNT(*) FROM accounts WHERE username = 'dave'"), 0);
    // Disabling an account cancels its subscription too: it can't sign in to do that itself.
    let _ = join(Http::new(&url), "erin", "erin pw", None, "t");
    let erin_id: String = plaintext_server::open_db(path.to_str().unwrap())
        .unwrap()
        .query_row("SELECT lower(hex(id)) FROM accounts WHERE username = 'erin'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(send(checkout("cus_5", &erin_id, "subscription", Some("sub_ok")), now(), secret), 200);
    alice.disable_user("erin").unwrap();
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap().starts_with("delete /v1/subscriptions/sub_ok "));
    // A customer still tied to an account deleted before deletion untied them is untied on start.
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    // (Foreign keys were off then.)
    db.execute_batch("PRAGMA foreign_keys = OFF; INSERT INTO billing(customer, account_id, until) VALUES('cus_orphan', x'00', 5);").unwrap();
    drop(db);
    drop(plaintext_server::open_db(path.to_str().unwrap()).unwrap());
    assert_eq!(count(&path, "SELECT COUNT(*) FROM billing WHERE customer = 'cus_orphan' AND account_id IS NULL AND until = 0"), 1);
    let _ = std::fs::remove_file(&path);
}

/// The checkout link (DESIGN "Plans"): offered, naming the account, only on a
/// trial or once a plan has lapsed (by the server's clock), never to an account
/// without a plan or to an agent. A lapsed plan is a sync problem, not an error on
/// every sync, and paying through the link cancels the subscription it replaces.
#[test]
fn checkout() {
    let secret = "whsec_test";
    let (stripe_api, stripe_calls) = fake_stripe();
    let cfg = plaintext_server::Config {
        open_signup: true,
        trial: Some(3600),
        checkout: Some("https://pay.example/x".into()),
        stripe_secret: Some(secret.into()),
        stripe_prices: vec!["price_1".into()],
        stripe_key: Some("rk_test".into()),
        stripe_api: Some(stripe_api),
        ..Default::default()
    };
    let (url, path) = server_with(cfg);
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    alice.sync().unwrap();
    assert_eq!((alice.plan.clone(), alice.checkout.clone()), (None, None), "the admin has no plan");
    bob.sync().unwrap();
    assert_eq!(bob.plan.as_ref().unwrap().name, "trial");
    // It names bob by a number of his own, never the account id.
    let link = format!("https://pay.example/x?client_reference_id={}", stripe_ref(&path, &bob));
    assert_eq!(bob.checkout.as_deref(), Some(link.as_str()));
    assert!(bob.problems.is_empty() && !bob.lapsed);
    let v = bob.default_vault().unwrap();
    bob.grant_vault(&v, "alice", Role::Writer, None, false).unwrap();
    // A checkout tied a customer to bob (its invoice is still on the way): no second link.
    plaintext_server::open_db(path.to_str().unwrap()).unwrap().execute(&format!("INSERT INTO billing(customer, account_id, subscription) VALUES('cus_1', x'{}', 'sub_old')", hex::encode(bob.account.id)), []).unwrap();
    bob.sync().unwrap();
    assert_eq!(bob.checkout, None, "subscribed, still on the trial");
    let set = |p: Plan| status(alice.call::<()>("PUT", "/v1/users/bob/plan", Some(&Some(p))));
    assert_eq!(set(Plan { name: "personal".into(), quota: None, until: Some(now() + 86400) }), 200);
    bob.sync().unwrap();
    assert_eq!(bob.checkout, None, "paid up");
    assert_eq!(set(Plan { name: "personal".into(), quota: None, until: Some(1) }), 200);
    bob.sync().unwrap();
    assert_eq!(bob.checkout.as_deref(), Some(link.as_str()), "lapsed, though a checkout tied a customer to it");
    assert!(bob.lapsed && bob.problems.iter().any(|p| p.contains("plan for account bob has ended")), "{:?}", bob.problems);
    // A change waiting for the renewal isn't an error on every sync: the problem says it.
    assert_eq!(status(bob.put_item(&v, plaintext_core::new_item_id(), item("New", "n3w"))), 507);
    bob.sync().unwrap();
    assert!(bob.vaults[&v].has_changes(), "still waiting");
    // But one that waits on someone else's lapsed plan is, as it's no problem of yours.
    alice.sync().unwrap();
    assert_eq!(status(alice.put_item(&v, plaintext_core::new_item_id(), item("Hers", "h3rs"))), 507);
    assert!(matches!(alice.sync(), Err(Error::Server(507, m)) if m.contains("plan")));

    // Paying through the link starts a new subscription under a new customer: the one
    // it replaces, which may still be retrying its renewal, is cancelled and untied.
    // (A link can't carry the metadata a server-made session has, so no checkout needs it here, however late.)
    plaintext_server::open_db(path.to_str().unwrap()).unwrap().execute("UPDATE rules_since SET since = 0", []).unwrap();
    let checkout = serde_json::json!({ "type": "checkout.session.completed", "data": { "object": { "mode": "subscription", "payment_status": "paid", "created": 200, "customer": "cus_2", "client_reference_id": stripe_ref(&path, &bob), "subscription": "sub_new" } } });
    assert_eq!(send_stripe(&url, &checkout, now(), secret), 200);
    let call = stripe_calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert!(call.starts_with("delete /v1/subscriptions/sub_old http/1.1\r\n") && call.contains("\r\nauthorization: bearer rk_test\r\n"), "{call}");
    assert_eq!(count(&path, "SELECT COUNT(*) FROM billing WHERE customer = 'cus_1' AND account_id IS NULL"), 1);
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM billing WHERE customer = 'cus_2' AND subscription = 'sub_new' AND account_id = x'{}'", hex::encode(bob.account.id))), 1);
    // (The ones below name bob by his account id, as links from servers up to 0.1.36 do.)
    // Sent again, it cancels nothing more; nor does the replaced checkout's, sent again
    // late, or one without a subscription.
    let bob_id = hex::encode(bob.account.id);
    let late = serde_json::json!({ "type": "checkout.session.completed", "data": { "object": { "mode": "subscription", "payment_status": "paid", "created": 100, "customer": "cus_1", "client_reference_id": bob_id, "subscription": "sub_old" } } });
    let bare = serde_json::json!({ "type": "checkout.session.completed", "data": { "object": { "mode": "subscription", "payment_status": "paid", "created": 210, "customer": "cus_3", "client_reference_id": bob_id } } });
    for ev in [&checkout, &late, &bare] {
        assert_eq!(send_stripe(&url, ev, now(), secret), 200);
    }
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_millis(300)).is_err());
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM billing WHERE customer = 'cus_2' AND subscription = 'sub_new' AND account_id = x'{bob_id}'")), 1, "still tied");
    assert_eq!(count(&path, "SELECT COUNT(*) FROM billing WHERE customer = 'cus_1' AND account_id IS NULL"), 1, "still untied");
    // The same customer's new subscription (its first invoice arriving before its checkout)
    // replaces its own old one, and the customer stays tied.
    let paid = serde_json::json!({ "type": "invoice.paid", "data": { "object": { "id": "in_2", "customer": "cus_2", "total": 500, "lines": { "data": [{ "price": { "id": "price_1" }, "amount": 500, "period": { "start": now(), "end": now() + 86400 } }] } } } });
    assert_eq!(send_stripe(&url, &paid, now(), secret), 200);
    let newer = serde_json::json!({ "type": "checkout.session.completed", "data": { "object": { "mode": "subscription", "payment_status": "paid", "created": 300, "customer": "cus_2", "client_reference_id": bob_id, "subscription": "sub_newer" } } });
    assert_eq!(send_stripe(&url, &newer, now(), secret), 200);
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap().starts_with("delete /v1/subscriptions/sub_new "));
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM billing WHERE customer = 'cus_2' AND subscription = 'sub_newer' AND account_id = x'{bob_id}' AND until > 0")), 1);
    // A checkout by a customer that already pays for bob, naming carol, is refused whole:
    // carol's own subscription isn't cancelled.
    let (_, carol) = join(Http::new(&url), "carol", "carol pw", None, "t");
    let carol_id = hex::encode(carol.account.id);
    plaintext_server::open_db(path.to_str().unwrap()).unwrap().execute(&format!("INSERT INTO billing(customer, account_id, subscription) VALUES('cus_c', x'{carol_id}', 'sub_c')"), []).unwrap();
    let stray = serde_json::json!({ "type": "checkout.session.completed", "data": { "object": { "mode": "subscription", "payment_status": "paid", "created": 400, "customer": "cus_2", "client_reference_id": carol_id, "subscription": "sub_x" } } });
    assert_eq!(send_stripe(&url, &stray, now(), secret), 200);
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_millis(300)).is_err());
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM billing WHERE customer = 'cus_c' AND subscription = 'sub_c' AND account_id = x'{carol_id}'")), 1);
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM billing WHERE customer = 'cus_2' AND subscription = 'sub_newer' AND account_id = x'{bob_id}'")), 1);
    // An older checkout whose event first arrives now (Stripe retrying it) doesn't replace the
    // newer one: its own subscription is cancelled, and its customer kept untied, so sending it
    // again changes nothing. The same customer's older one is cancelled too, its row kept.
    let older = |customer: &str, sub: &str, created: u64| serde_json::json!({ "type": "checkout.session.completed", "data": { "object": { "mode": "subscription", "payment_status": "paid", "created": created, "customer": customer, "client_reference_id": bob_id, "subscription": sub } } });
    assert_eq!(send_stripe(&url, &older("cus_5", "sub_late", 250), now(), secret), 200);
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap().starts_with("delete /v1/subscriptions/sub_late "));
    assert_eq!(count(&path, "SELECT COUNT(*) FROM billing WHERE customer = 'cus_5' AND subscription = 'sub_late' AND account_id IS NULL"), 1);
    assert_eq!(send_stripe(&url, &older("cus_5", "sub_late", 250), now(), secret), 200);
    assert_eq!(send_stripe(&url, &older("cus_2", "sub_older", 250), now(), secret), 200);
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap().starts_with("delete /v1/subscriptions/sub_older "));
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_millis(300)).is_err(), "nothing more");
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM billing WHERE customer = 'cus_2' AND subscription = 'sub_newer' AND account_id = x'{bob_id}' AND until > 0")), 1);
    // The stale one's invoice, arriving later still, extends nothing.
    let until = || count(&path, &format!("SELECT until FROM plans WHERE account_id = x'{bob_id}'"));
    let before = until();
    let invoice = |customer: &str| serde_json::json!({ "type": "invoice.paid", "data": { "object": { "id": "in_5", "customer": customer, "total": 500, "lines": { "data": [{ "price": { "id": "price_1" }, "amount": 500, "period": { "start": now(), "end": now() + 90 * 86400 } }] } } } });
    assert_eq!(send_stripe(&url, &invoice("cus_5"), now(), secret), 200);
    assert_eq!(until(), before);
    // Same second: the larger subscription id is the later one, in either order.
    assert_eq!(send_stripe(&url, &older("cus_6", "sub_newea", 300), now(), secret), 200);
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap().starts_with("delete /v1/subscriptions/sub_newea "));
    assert_eq!(send_stripe(&url, &older("cus_8", "sub_newez", 300), now(), secret), 200);
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap().starts_with("delete /v1/subscriptions/sub_newer "));
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM billing WHERE customer = 'cus_8' AND subscription = 'sub_newez' AND account_id = x'{bob_id}'")), 1);
    // A checkout paid with a method that takes days completes unpaid: nothing changes until it's
    // paid. One paid through the link meanwhile is the later checkout, so the slow one, paid
    // only then, is the one replaced, and its invoice extends nothing.
    let mut slow = older("cus_7", "sub_sepa", 500);
    slow["data"]["object"]["payment_status"] = "unpaid".into();
    assert_eq!(send_stripe(&url, &slow, now(), secret), 200);
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_millis(300)).is_err(), "not yet");
    assert_eq!(count(&path, "SELECT COUNT(*) FROM billing WHERE customer = 'cus_7'"), 0);
    assert_eq!(send_stripe(&url, &older("cus_10", "sub_card", 600), now(), secret), 200);
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap().starts_with("delete /v1/subscriptions/sub_newez "));
    slow["type"] = "checkout.session.async_payment_succeeded".into();
    slow["data"]["object"]["payment_status"] = "paid".into();
    assert_eq!(send_stripe(&url, &slow, now(), secret), 200);
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap().starts_with("delete /v1/subscriptions/sub_sepa "));
    assert_eq!(count(&path, "SELECT COUNT(*) FROM billing WHERE customer = 'cus_7' AND subscription = 'sub_sepa' AND account_id IS NULL"), 1);
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM billing WHERE customer = 'cus_10' AND subscription = 'sub_card' AND account_id = x'{bob_id}'")), 1);
    let before = until();
    assert_eq!(send_stripe(&url, &invoice("cus_7"), now(), secret), 200);
    assert_eq!(until(), before);
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_millis(300)).is_err());
    // A slow payment with no later checkout replaces the earlier ones once it's paid.
    let mut slower = older("cus_11", "sub_bank", 700);
    slower["data"]["object"]["payment_status"] = "unpaid".into();
    assert_eq!(send_stripe(&url, &slower, now(), secret), 200);
    slower["type"] = "checkout.session.async_payment_succeeded".into();
    slower["data"]["object"]["payment_status"] = "paid".into();
    assert_eq!(send_stripe(&url, &slower, now(), secret), 200);
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap().starts_with("delete /v1/subscriptions/sub_card "));
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM billing WHERE customer = 'cus_11' AND subscription = 'sub_bank' AND account_id = x'{bob_id}'")), 1);
    assert_eq!(count(&path, "SELECT COUNT(*) FROM billing WHERE customer = 'cus_10' AND account_id IS NULL"), 1);

    // An agent has no plan of its own, and a checkout naming it would tie nobody: even with a lapsed plan row, no link.
    let key = bob.create_agent("bob-bot").unwrap().0;
    let mut bot = Session::login(Http::new(&url), &derive_agent(&key), "ci").unwrap();
    plaintext_server::open_db(path.to_str().unwrap()).unwrap().execute(&format!("INSERT INTO plans(account_id, name, until) VALUES(x'{}', 'personal', 1)", hex::encode(bot.account.id)), []).unwrap();
    bot.sync().unwrap();
    assert_eq!(bot.plan.as_ref().map(|p| p.until), Some(Some(1)), "the forced row is served");
    assert_eq!(bot.checkout, None, "agents get no checkout link");

    // Without trials, an account has no plan and no link; a link that has a query already gets `&`.
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, checkout: Some("https://pay.example/x?a=1".into()), ..Default::default() });
    let (_, admin) = join(Http::new(&url), "admin", "admin pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    bob.sync().unwrap();
    assert_eq!((bob.plan.clone(), bob.checkout.clone(), bob.lapsed), (None, None, false), "no plan");
    assert_eq!(status(admin.call::<()>("PUT", "/v1/users/bob/plan", Some(&Some(Plan { name: "personal".into(), quota: None, until: Some(1) })))), 200);
    bob.sync().unwrap();
    assert_eq!(bob.checkout, Some(format!("https://pay.example/x?a=1&client_reference_id={}", stripe_ref(&path, &bob))));
    let (url, _path) = server_with(plaintext_server::Config { open_signup: true, trial: Some(3600), ..Default::default() });
    let _ = join(Http::new(&url), "admin", "admin pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    bob.sync().unwrap();
    assert!(bob.plan.is_some() && bob.checkout.is_none(), "no checkout configured");
}

/// Checkout Sessions the server makes (DESIGN "Plans"): a trial gets its own quota, and
/// a session whose Stripe trial ends 2 hours before the plan's, made once and reused;
/// with under 2 days left, or once lapsed, none. Subscribing during the trial keeps the
/// trial and its quota (no second checkout offered) until the first paid invoice, which
/// lifts the quota to the server's. Stripe failing: no link.
#[test]
fn checkout_sessions() {
    const MB: u64 = 1 << 20;
    let secret = "whsec_test";
    let (stripe_api, calls) = fake_stripe();
    let cfg = plaintext_server::Config {
        open_signup: true,
        trial: Some(14 * 86400),
        quota: Some(10 * MB),
        trial_quota: Some(MB),
        stripe_secret: Some(secret.into()),
        stripe_prices: vec!["price_month".into(), "price_year".into()],
        stripe_key: Some("rk_test".into()),
        stripe_api: Some(stripe_api.clone()),
        stripe_success: Some("https://getplaintext.org/subscribed/".into()),
        stripe_managed: true,
        ..Default::default()
    };
    let (url, path) = server_with(cfg.clone());
    let (_, alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    let bob_id = hex::encode(bob.account.id);
    let quota = |s: &Session<Http>| s.call::<AccountResponse>("GET", "/v1/account", NONE).unwrap().quota;
    bob.sync().unwrap();
    let trial = bob.plan.clone().unwrap();
    assert_eq!((trial.name.as_str(), trial.quota), ("trial", Some(MB)));
    let session = Some("https://checkout.stripe.com/c/pay/cs_test_1".to_owned());
    assert_eq!(bob.checkout, session);
    let call = calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert!(call.starts_with("post /v1/checkout/sessions ") && call.contains("\r\nauthorization: bearer rk_test\r\n"), "{call}");
    // Stripe never gets the account id, only a number that stands for it.
    let bob_ref = stripe_ref(&path, &bob);
    assert!(!call.contains(&bob_id), "{call}");
    let trial_end = format!("subscription_data%5Btrial_end%5D={}", trial.until.unwrap() - 7200);
    for p in ["mode=subscription", "line_items%5B0%5D%5Bprice%5D=price_month", &format!("client_reference_id={bob_ref}"), &format!("metadata%5Baccount%5D={bob_ref}"), "success_url=https%3A%2F%2Fgetplaintext.org%2Fsubscribed%2F", &trial_end] {
        assert!(call.contains(p), "{p}: {call}");
    }
    bob.sync().unwrap();
    assert_eq!(bob.checkout, session);
    assert!(calls.recv_timeout(std::time::Duration::from_millis(300)).is_err(), "reused");

    // Under 2 days left: Stripe allows no trial, so it charges at once; a lapsed plan reuses that one.
    let set = |p: Plan| status(alice.call::<()>("PUT", "/v1/users/bob/plan", Some(&Some(p))));
    assert_eq!(set(Plan { until: Some(now() + 86400), ..trial.clone() }), 200);
    bob.sync().unwrap();
    assert_eq!(bob.checkout, session);
    assert!(!calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap().contains("trial_end"));
    assert_eq!(set(Plan { until: Some(1), ..trial.clone() }), 200);
    bob.sync().unwrap();
    assert!(bob.lapsed && bob.checkout == session);
    assert!(calls.recv_timeout(std::time::Duration::from_millis(300)).is_err(), "the same session");

    // A Stripe trial's checkout costs nothing yet: it ties the customer (no second checkout), but the trial stays.
    assert_eq!(set(trial.clone()), 200);
    let made = |customer: &str, created: u64, account: &str, meta: serde_json::Value| serde_json::json!({ "type": "checkout.session.completed", "data": { "object": {
        "mode": "subscription", "payment_status": "no_payment_required", "created": created, "customer": customer, "client_reference_id": account, "subscription": format!("sub_{customer}"), "metadata": meta } } });
    // Checkouts made from an hour after the server first started with the rule on (sessions made
    // before it lack the metadata).
    let later = now() + 2 * 86400;
    // Only a checkout the server made counts: one from anywhere else on the Stripe account (a
    // Payment Link or trial link naming bob's id, say) lacks the account it writes into the metadata.
    for account in [&bob_id, &bob_ref] {
        for meta in [serde_json::json!({}), serde_json::json!({ "account": hex::encode(alice.account.id) })] {
            assert_eq!(send_stripe(&url, &made("cus_f", later, account, meta), now(), secret), 200);
            bob.sync().unwrap();
            assert_eq!(bob.checkout, session, "not tied");
        }
    }
    // One made before then still counts, as does one naming the account id itself (servers up to
    // 0.1.36), and a later one replaces it.
    assert_eq!(send_stripe(&url, &made("cus_older", 99, &bob_id, serde_json::Value::Null), now(), secret), 200);
    assert_eq!(send_stripe(&url, &made("cus_old", 100, &bob_id, serde_json::json!({ "account": bob_id })), now(), secret), 200);
    assert!(calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap().starts_with("delete /v1/subscriptions/sub_cus_older "));
    bob.sync().unwrap();
    assert_eq!(bob.checkout, None);
    let checkout = made("cus_t", later, &bob_ref, serde_json::json!({ "account": bob_ref }));
    assert_eq!(send_stripe(&url, &checkout, now(), secret), 200);
    assert!(calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap().starts_with("delete /v1/subscriptions/sub_cus_old "));
    bob.sync().unwrap();
    assert_eq!(bob.plan, Some(trial.clone()));
    assert_eq!((bob.checkout.clone(), quota(&bob)), (None, Some(MB)));
    // Its free first invoice changes nothing; the first paid one makes it the paid plan.
    let invoice = |total: i64, end: u64| serde_json::json!({ "type": "invoice.paid", "data": { "object": { "id": "in_t", "customer": "cus_t", "total": total, "lines": { "data": [{ "price": { "id": "price_month" }, "amount": total, "period": { "start": now(), "end": end } }] } } } });
    assert_eq!(send_stripe(&url, &invoice(0, trial.until.unwrap() - 7200), now(), secret), 200);
    bob.sync().unwrap();
    assert_eq!(bob.plan, Some(trial.clone()));
    assert_eq!(send_stripe(&url, &invoice(99, now() + 40 * 86400), now(), secret), 200);
    bob.sync().unwrap();
    let paid = bob.plan.clone().unwrap();
    assert!(paid.name == "personal" && paid.quota.is_none() && paid.until.unwrap() > now() + 40 * 86400);
    assert_eq!(quota(&bob), Some(10 * MB));

    // Stripe failing: no link at all, never a static one.
    let (url, _path) = server_with(plaintext_server::Config { stripe_prices: vec!["price_down".into()], ..cfg });
    let _ = join(Http::new(&url), "admin", "admin pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    bob.sync().unwrap();
    assert!(bob.plan.is_some() && bob.checkout.is_none());
}

/// An App Store transaction (DESIGN "Plans") signed by the server's test chain.
fn app_store_jws(payload: &serde_json::Value) -> String {
    use base64::Engine;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
    let chain = [&include_bytes!("../../server/src/store/testdata/leaf.der")[..], include_bytes!("../../server/src/store/testdata/ca.der"), include_bytes!("../../server/src/store/testdata/root.der")];
    let header = serde_json::json!({ "alg": "ES256", "x5c": chain.map(|c| STANDARD.encode(c)) });
    let msg = format!("{}.{}", URL_SAFE_NO_PAD.encode(header.to_string()), URL_SAFE_NO_PAD.encode(payload.to_string()));
    let rng = ring::rand::SystemRandom::new();
    let key = ring::signature::EcdsaKeyPair::from_pkcs8(&ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING, include_bytes!("../../server/src/store/testdata/leaf.p8"), &rng).unwrap();
    format!("{msg}.{}", URL_SAFE_NO_PAD.encode(key.sign(&rng, msg.as_bytes()).unwrap()))
}

/// Subscriptions bought in the App Store, over HTTP (DESIGN "Plans"): only for the
/// person who bought it (not their agent), lifting the trial; `billed` and `manage`
/// say where it's managed, and no Stripe checkout is offered; a refund
/// notification ends the plan, still without a checkout while the store may be
/// retrying. Deleting the account forgets the subscription. Play's routes are off here.
#[test]
fn store_billing() {
    const MB: u64 = 1 << 20;
    let (stripe_api, stripe_calls) = fake_stripe();
    let cfg = plaintext_server::Config {
        open_signup: true,
        trial: Some(14 * 86400),
        quota: Some(10 * MB),
        trial_quota: Some(MB),
        checkout: Some("https://pay.example/x".into()),
        apple: Some(plaintext_server::Apple { bundle_id: "org.getplaintext.app".into(), products: vec!["cloud.monthly".into()] }),
        apple_root: Some(include_bytes!("../../server/src/store/testdata/root.der").to_vec()),
        stripe_secret: Some("whsec_test".into()),
        stripe_prices: vec!["price_1".into()],
        stripe_key: Some("rk_test".into()),
        stripe_api: Some(stripe_api),
        ..Default::default()
    };
    let (url, path) = server_with(cfg);
    let _ = join(Http::new(&url), "admin", "admin pw", None, "t");
    let (bob_sk, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    bob.sync().unwrap();
    assert!(bob.checkout.is_some() && bob.billed.is_none() && bob.manage.is_none());
    // Sold in the App Store alongside the checkout, and not in Google Play here.
    assert!(bob.apple == ["cloud.monthly"] && bob.play.is_empty());
    let expires = now() + 30 * 86400;
    let tx = |account: &[u8; 16], extra: serde_json::Value| {
        let mut t = serde_json::json!({
            "originalTransactionId": "2000000812345678", "transactionId": "2000000812345678", "bundleId": "org.getplaintext.app",
            "productId": "cloud.monthly", "type": "Auto-Renewable Subscription", "environment": "Production",
            "appAccountToken": plaintext_core::api::app_account_token(account), "expiresDate": expires * 1000, "signedDate": now() * 1000
        });
        t.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        app_store_jws(&t)
    };
    let buy = |s: &Session<Http>, jws: String| status(s.call::<()>("POST", "/v1/billing/apple", Some(&ApplePurchase { transaction: jws })));
    // Alice can't use bob's purchase, nor a forged one.
    assert_eq!(buy(&alice, tx(&bob.account.id, serde_json::json!({}))), 403);
    let mut forged = tx(&bob.account.id, serde_json::json!({}));
    forged.insert(forged.rfind('.').unwrap() + 1, 'A');
    assert_eq!(buy(&bob, forged), 400);
    assert_eq!(buy(&bob, tx(&bob.account.id, serde_json::json!({}))), 200);
    bob.sync().unwrap();
    let plan = bob.plan.clone().unwrap();
    assert!(plan.name == "personal" && plan.quota.is_none() && plan.until.unwrap() > expires);
    assert_eq!((bob.billed.as_deref(), bob.manage.as_deref(), bob.checkout.as_deref()), (Some("apple"), Some("https://apps.apple.com/account/subscriptions"), None));
    assert!(bob.apple.is_empty(), "no second subscription");
    // A Stripe checkout from a link handed out before is cancelled once it completes: one subscription at a time.
    // Its customer stays untied, so what it paid (refunded by the operator) buys no time.
    let bob_hex = hex::encode(bob.account.id);
    let stripe_checkout = |customer: &str, sub: &str| serde_json::json!({ "type": "checkout.session.completed", "data": { "object": { "mode": "subscription", "payment_status": "paid", "created": 1, "customer": customer, "client_reference_id": bob_hex, "subscription": sub } } });
    assert_eq!(send_stripe(&url, &stripe_checkout("cus_late", "sub_ok"), now(), "whsec_test"), 200);
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap().starts_with("delete /v1/subscriptions/sub_ok "));
    let line = serde_json::json!({ "price": { "id": "price_1" }, "amount": 99, "period": { "start": now(), "end": expires + 60 * 86400 } });
    let invoice = serde_json::json!({ "type": "invoice.paid", "data": { "object": { "id": "in_late", "customer": "cus_late", "total": 99, "lines": { "data": [line] } } } });
    assert_eq!(send_stripe(&url, &invoice, now(), "whsec_test"), 200);
    bob.sync().unwrap();
    assert!(bob.plan.clone().unwrap().until == plan.until && bob.billed.as_deref() == Some("apple"));
    // A refund ends it now.
    let notify = |kind: &str, jws: String, renewal: serde_json::Value| {
        let mut n = serde_json::json!({ "notificationType": kind, "signedDate": now_ms(), "data": { "bundleId": "org.getplaintext.app", "environment": "Production", "signedTransactionInfo": jws } });
        if !renewal.is_null() {
            n["data"]["signedRenewalInfo"] = app_store_jws(&renewal).into();
        }
        let web: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        web.post(format!("{url}/v1/billing/apple/notify")).header("content-type", "application/json").send(serde_json::json!({ "signedPayload": app_store_jws(&n) }).to_string()).unwrap().status().as_u16()
    };
    assert_eq!(notify("REFUND", tx(&bob.account.id, serde_json::json!({ "revocationDate": now() * 1000 })), serde_json::Value::Null), 200);
    bob.sync().unwrap();
    assert!(bob.lapsed && bob.billed.as_deref() == Some("apple"));
    assert!(bob.checkout.is_some(), "refunded, so nothing more to bill");
    // A checkout then stands.
    assert_eq!(send_stripe(&url, &stripe_checkout("cus_after", "sub_after"), now(), "whsec_test"), 200);
    assert!(stripe_calls.recv_timeout(std::time::Duration::from_millis(300)).is_err());
    assert_eq!(count(&path, "SELECT COUNT(*) FROM billing WHERE customer = 'cus_after' AND account_id IS NOT NULL"), 1);
    // While the App Store retries a failed renewal, it's renewed there, not billed twice.
    let failed = tx(&bob.account.id, serde_json::json!({ "expiresDate": (now() - 4 * 86400) * 1000 }));
    std::thread::sleep(std::time::Duration::from_millis(2));
    assert_eq!(notify("DID_FAIL_TO_RENEW", failed, serde_json::json!({ "isInBillingRetryPeriod": true, "originalTransactionId": "2000000812345678" })), 200);
    bob.sync().unwrap();
    assert!(bob.lapsed && bob.checkout.is_none() && bob.apple.is_empty());
    // A renewal the app sends ends the retrying.
    assert_eq!(buy(&bob, tx(&bob.account.id, serde_json::json!({ "signedDate": now_ms() + 1000 }))), 200);
    assert_eq!(count(&path, "SELECT COUNT(*) FROM store_subs WHERE retrying = 1"), 0);
    // A refund in the billing grace period ends the grace period too.
    let alice_id = alice.account.id;
    let at = |extra: serde_json::Value| {
        let mut e = serde_json::json!({ "originalTransactionId": "2000000855555555", "expiresDate": (now() - 86400) * 1000 });
        e.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        tx(&alice_id, e)
    };
    assert_eq!(buy(&alice, at(serde_json::json!({}))), 200);
    let grace = serde_json::json!({ "gracePeriodExpiresDate": (now() + 16 * 86400) * 1000, "isInBillingRetryPeriod": true, "originalTransactionId": "2000000855555555" });
    std::thread::sleep(std::time::Duration::from_millis(2));
    assert_eq!(notify("DID_FAIL_TO_RENEW", at(serde_json::json!({})), grace.clone()), 200);
    alice.sync().unwrap();
    assert!(!alice.lapsed && alice.plan.clone().unwrap().until.unwrap() > now() + 16 * 86400);
    let key = AgentKey::parse(&alice.create_agent("alice-bot").unwrap().0.encode()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    assert_eq!(notify("REFUND", at(serde_json::json!({ "revocationDate": now() * 1000 })), grace), 200);
    alice.sync().unwrap();
    assert!(alice.lapsed);
    assert_eq!(status(alice.create_agent("alice-bot2")), 507, "an agent's account counts against its person");
    // Agents use their owner's plan.
    let mut bot = Session::login(Http::new(&url), &derive_agent(&key), "ci").unwrap();
    assert_eq!(buy(&bot, tx(&alice.account.id, serde_json::json!({ "originalTransactionId": "2000000899999999" }))), 403);
    bot.sync().unwrap();
    assert!(bot.billed.is_none() && bot.manage.is_none());
    // Deleting the account forgets its subscription (only the person can cancel it in the store), so it can pay for another.
    bob.delete_account(&derive("bob pw", &bob_sk)).unwrap();
    assert_eq!(count(&path, "SELECT COUNT(*) FROM store_subs WHERE id = '2000000812345678'"), 0);
    // Play isn't set up here, and its notifications need the push secret.
    let web: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    assert_eq!(web.post(format!("{url}/v1/billing/play/rtdn?secret=x")).send("{}").unwrap().status().as_u16(), 404);
    assert_eq!(status(alice.call::<()>("POST", "/v1/billing/play", Some(&PlayPurchase { token: "t".into() }))), 404);
}

/// `PLAINTEXT_QUOTA_MB` counts items, files, every roster and manifest of the
/// vaults an account created. Writes that would add past it get 507; reads,
/// deletes and key replacement always work.
#[test]
fn storage_quota() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    let (bsk, _) = join(Http::new(&url), "bob", "bob pw", None, "t");
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    let big = alice.upload_file(&personal, "scan.pdf", &vec![7u8; 300_000]).unwrap();
    let id = plaintext_core::new_item_id();
    alice.put_item(&personal, id, Item { files: vec![big.clone()], ..item("Bank", "b4nk") }).unwrap();
    alice.grant_vault(&personal, "bob", Role::Writer, None, false).unwrap();
    // An item another client sealed more compactly (without `kind` and `title`):
    // this client's copy of it would take a padding step more.
    let compact = plaintext_core::new_item_id();
    alice.put_item(&personal, compact, Item { notes: "n".repeat(240), ..Default::default() }).unwrap();
    {
        let mut v = serde_json::to_value(&alice.vaults[&personal]).unwrap();
        let key: B64 = serde_json::from_value(v["key"].clone()).unwrap();
        let mut json = serde_json::to_vec(&serde_json::json!({ "notes": "n".repeat(240) })).unwrap();
        json.resize(256, b' ');
        let ad = plaintext_core::crypto::ad("item", &[&personal.0, &compact.0]);
        let blob = plaintext_core::crypto::seal(&zeroize::Zeroizing::new(key.0[..].try_into().unwrap()), &ad, &json);
        v["entries"][compact.to_string()]["blob"] = serde_json::to_value(B64(blob.clone())).unwrap();
        let mut vault: plaintext_core::Vault = serde_json::from_value(v).unwrap();
        let mut put = vault.push(&alice.me(), now()).unwrap();
        put.upserts.push(ItemBlob { id: compact, blob: B64(blob) });
        alice.call::<()>("PUT", &format!("/v1/vaults/{personal}"), Some(&put)).unwrap();
        vault.pushed(&put);
        alice.vaults.insert(personal, vault);
    }
    let compact_len = || count(&path, &format!("SELECT length(blob) FROM items WHERE id = x'{compact}'"));
    assert_eq!(compact_len(), 256 + 41);
    // A roster change carrying fields the server doesn't know (say, from a newer client).
    let padded = |s: &mut Session<Http>, role: Role, pad: usize| {
        let u = s.vaults[&personal].grant(&s.me(), &s.keyring, "bob", role, None, None, now()).unwrap();
        let mut r: serde_json::Value = serde_json::from_slice(&u.roster.body.0).unwrap();
        r["pad"] = "A".repeat(pad).into();
        let u = RosterUpdate { roster: s.me().sign_doc("roster", &r), ..u };
        let code = status(s.call::<()>("POST", &format!("/v1/vaults/{personal}/roster"), Some(&u)));
        s.sync().unwrap();
        code
    };
    assert_eq!(padded(&mut alice, Role::Writer, 1000), 200);
    let acct: AccountResponse = alice.call("GET", "/v1/account", NONE).unwrap();
    assert_eq!(acct.quota, None, "unlimited unless set");
    assert!(acct.usage > 300_000);

    // The same database restarted with a 320 KB quota: alice is already over it.
    let url = server_at(&path, plaintext_server::Config { open_signup: true, quota: Some(320 << 10), ..Default::default() });
    let mut alice = login(&url, "alice pw", &ask);
    let mut bob = login(&url, "bob pw", &bsk);
    alice.sync().unwrap();
    bob.sync().unwrap();
    let acct: AccountResponse = alice.call("GET", "/v1/account", NONE).unwrap();
    assert_eq!(acct.quota, Some(320 << 10));
    assert_eq!(alice.download_file(&personal, &big).unwrap().len(), 300_000, "reads still work");
    assert_eq!(status(alice.upload_file(&personal, "more.pdf", b"more")), 507);
    assert_eq!(status(alice.create_vault("More")), 507, "a vault's roster and manifest count");
    // Every push adds a manifest to the counted history, so over the quota a push
    // must remove items: even an edit that takes no more room waits.
    let mut copy = Vault::restore(&alice.account, personal, &alice.vaults[&personal].snapshot(&alice.account)).unwrap();
    copy.put(id, Item { files: vec![big.clone()], ..item("Bonk", "b4nk") });
    let put = copy.push(&alice.me(), now()).unwrap();
    assert_eq!(status(alice.call::<()>("PUT", &format!("/v1/vaults/{personal}"), Some(&put))), 507);
    // A writer's items count against the vault's creator, not the writer.
    let err = bob.put_item(&personal, plaintext_core::new_item_id(), item("Bob's", "x")).unwrap_err();
    assert!(matches!(&err, Error::Server(507, m) if m.contains("out of storage")), "{err}");
    let mine = bob.default_vault().unwrap();
    bob.upload_file(&mine, "bob.pdf", b"bob's own file").unwrap();
    // The refused change waits on bob's device without holding up his other vaults.
    bob.vaults.get_mut(&mine).unwrap().put(plaintext_core::new_item_id(), item("Bob's own", "y"));
    assert_eq!(status(bob.sync()), 507);
    assert!(!bob.vaults[&mine].has_changes());
    // Staged items count too: over the quota only an owner may stage, and only as
    // much as the vault's items (a new key re-seals them).
    let stage = |s: &Session<Http>, v: &Hex, id: Hex, n: usize| {
        let upserts = vec![ItemBlob { id: plaintext_core::new_item_id(), blob: B64(vec![1; n]) }];
        status(s.call::<()>("POST", &format!("/v1/vaults/{v}/stage"), Some(&StageRequest { stage: id, upserts })))
    };
    let st = plaintext_core::new_item_id();
    assert_eq!(stage(&bob, &personal, st, 100), 507);
    assert_eq!(stage(&alice, &personal, st, 100), 200);
    assert_eq!(stage(&alice, &personal, st, 2000), 507);
    // A refused part drops the parts before it, which would otherwise keep counting.
    assert_eq!(stage(&bob, &mine, st, 100_000), 200);
    assert_eq!(stage(&bob, &mine, st, 250_000), 507);
    assert_eq!(count(&path, "SELECT COUNT(*) FROM staged WHERE username IN ('alice', 'bob')"), 0);
    // Removing the creator and adding someone in one roster change: the signer
    // pays from then on, so the signer needs the room.
    let (_, mut cs) = join(Http::new(&url), "carol", "carol pw", None, "t");
    bob.grant_vault(&mine, "alice", Role::Owner, None, false).unwrap();
    alice.sync().unwrap();
    let carol = alice.pin_user("carol").unwrap();
    let take_over = |s: &mut Session<Http>| {
        let u = s.vaults[&mine].revoke(&s.me(), &["bob"], now()).unwrap();
        let mut r: Roster = serde_json::from_slice(&u.roster.body.0).unwrap();
        r.members.push(Member { username: "carol".into(), sign_pk: carol.sign_pk.clone(), enc_pk: carol.enc_pk.clone(), kem_pk: carol.kem_pk.clone(), role: Role::Reader, expires: None, policy: None });
        let u = RosterUpdate { roster: s.me().sign_doc("roster", &r), ..u };
        status(s.call::<()>("POST", &format!("/v1/vaults/{mine}/roster"), Some(&u)))
    };
    assert_eq!(take_over(&mut alice), 507);
    // Over the quota, a roster change that takes nothing away (here an unchanged
    // role, or a promotion) needs room: every version counts.
    assert_eq!(padded(&mut alice, Role::Writer, 1000), 507);
    // One that removes or demotes someone (a new key) goes through, and may keep
    // its unknown fields but not grow them; adding someone doesn't. The new key
    // re-seals each item's stored bytes, so none takes more room.
    assert_eq!(padded(&mut alice, Role::Reader, 2000), 507);
    assert_eq!(padded(&mut alice, Role::Reader, 1000), 200);
    assert_eq!(status(alice.grant_vault(&personal, "bob", Role::Writer, None, false)), 507);
    alice.revoke(&personal, "bob").unwrap();
    assert_eq!(compact_len(), 256 + 41);
    assert_eq!(alice.vaults[&personal].get(&compact).unwrap().notes.len(), 240);
    assert_eq!(status(alice.grant_vault(&personal, "bob", Role::Reader, None, false)), 507);

    // Deleting an item leaves its attachment until the grace has passed, then
    // collecting it makes room.
    alice.delete_item(&personal, id).unwrap();
    // A change refused for lack of room doesn't stop that vault's collection.
    // An import refused for lack of room stays on the device.
    let r = alice.import(vec![import::Imported { name: String::new(), items: vec![(item("Waiting", "w"), vec![], plaintext_core::new_item_id())], handed: false }], None).unwrap();
    assert!(matches!(r.sync_error, Some(Error::Server(507, _))), "{r:?}");
    assert!(alice.vaults[&personal].has_changes());
    // An hour on, as far as `collect_files_due` goes.
    alice.files_listed.clear();
    assert_eq!(status(alice.sync()), 507);
    assert_eq!(alice.download_file(&personal, &big).unwrap().len(), 300_000);
    alice.collect_files(&personal, FILE_GRACE).unwrap();
    assert_eq!(status(alice.download_file(&personal, &big)), 404);
    // The server holds it a week more, still counted, in case it was deleted by someone else's hand.
    assert_eq!(status(alice.sync()), 507);
    assert_eq!(count(&path, "SELECT COUNT(*) FROM held_files"), 1);
    exec(&path, "DELETE FROM held_files"); // the week over (`cleanup`)
    alice.sync().unwrap();
    assert!(!alice.vaults[&personal].has_changes(), "the room went to the refused change");
    let acct: AccountResponse = alice.call("GET", "/v1/account", NONE).unwrap();
    assert!(acct.usage < 130_000, "{}", acct.usage); // history: about 5 KB a push and a roster member (hybrid signatures)
    alice.upload_file(&personal, "small.pdf", &vec![1u8; 100_000]).unwrap();
    alice.grant_vault(&personal, "bob", Role::Reader, None, false).unwrap();
    alice.sync().unwrap();
    assert_eq!(take_over(&mut alice), 200, "an owner with room");
    let acct: AccountResponse = alice.call("GET", "/v1/account", NONE).unwrap();
    assert!(acct.paid.contains(&mine), "alice pays for it now");
    // Under the quota, a change that adds nobody still may not grow past it.
    assert_eq!(padded(&mut alice, Role::Reader, 200_000), 507);
    assert_eq!(padded(&mut alice, Role::Reader, 10_000), 200);
    bob.sync().unwrap();
    assert_eq!(stage(&bob, &personal, st, 100), 403, "readers can't stage");
    // Over the quota, an owner can't remove a vault's creator, even adding nobody:
    // the vault would move onto that owner's account (#996).
    cs.sync().unwrap();
    let theirs = cs.default_vault().unwrap();
    cs.grant_vault(&theirs, "alice", Role::Owner, None, false).unwrap();
    let url = server_at(&path, plaintext_server::Config { open_signup: true, quota: Some(1), ..Default::default() });
    let mut alice = login(&url, "alice pw", &ask);
    alice.sync().unwrap();
    assert_eq!(status(alice.revoke(&theirs, "carol")), 507);
    let acct: AccountResponse = alice.call("GET", "/v1/account", NONE).unwrap();
    assert!(!acct.paid.contains(&theirs), "{acct:?}");
    // Being out of storage doesn't stop anyone deleting their account.
    bob.delete_account(&derive("bob pw", &bsk)).unwrap();
    let _ = std::fs::remove_file(&path);
}

/// Files no item refers to are listed and, after a grace, deleted by a writer's
/// sync; an item another device brings back keeps its attachment.
#[test]
fn file_garbage_collection() {
    let (url, path) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    let (_, mut carol) = join(Http::new(&url), "carol", "carol pw", Some(&alice.invite().unwrap()), "x");
    alice.sync().unwrap();
    let v = alice.create_vault("Shared").unwrap();
    alice.share_vault(&v, "bob", Role::Writer, None).unwrap();
    alice.share_vault(&v, "carol", Role::Reader, None).unwrap();
    bob.sync().unwrap();
    carol.sync().unwrap();
    // An upload whose item never got pushed, one kept only in an earlier version,
    // and one a current item lists.
    let orphan = alice.upload_file(&v, "crash.bin", b"never pushed").unwrap();
    let old = alice.upload_file(&v, "v1.pdf", b"first version").unwrap();
    let kept = alice.upload_file(&v, "deed.pdf", b"the deed").unwrap();
    let id = plaintext_core::new_item_id();
    alice.put_item(&v, id, Item { files: vec![old.clone()], ..item("House", "h") }).unwrap();
    let mut it = alice.vaults[&v].get(&id).unwrap().clone();
    it.edit(Item { files: vec![kept.clone()], ..item("House", "h") }, now_ms());
    alice.put_item(&v, id, it).unwrap();

    let listed = alice.files(&v).unwrap();
    let mut got: Vec<Hex> = listed.files.iter().map(|f| f.id).collect();
    got.sort();
    let mut want = [&orphan, &old, &kept].map(|f| f.id);
    want.sort();
    assert_eq!(got, want);
    assert!(listed.files.iter().all(|f| f.size > 16), "sealed sizes");
    assert!(listed.now.abs_diff(now()) < 60, "the server's clock");
    assert_eq!(status(carol.files(&v)), 403, "only writers list");
    let mine = alice.default_vault().unwrap();
    assert_eq!(status(bob.files(&mine)), 404, "non-members may not (nor learn the vault exists)");
    let count = |s: &Session<Http>| s.files(&v).unwrap().files.len();

    // A sync notes the orphan; short of a week, nothing goes.
    alice.sync().unwrap();
    let snap = alice.vaults[&v].snapshot(&alice.account);
    let restart = |s: &mut Session<Http>| drop(s.vaults.insert(v, Vault::restore(&s.account, v, &snap).unwrap()));
    alice.collect_files(&v, FILE_GRACE - 60).unwrap();
    assert_eq!(count(&alice), 3);
    // A device that hasn't looked for more than two weeks starts the clock over.
    restart(&mut alice);
    alice.collect_files(&v, 2 * FILE_GRACE + 1).unwrap();
    assert_eq!(count(&alice), 3);
    // Readers never collect.
    carol.sync().unwrap();
    carol.collect_files(&v, 4 * FILE_GRACE).unwrap();
    assert_eq!(count(&alice), 3);
    // The note survives a restart (the snapshot): a week on, the orphan goes, and only it.
    restart(&mut alice);
    alice.collect_files(&v, FILE_GRACE).unwrap();
    assert_eq!(status(alice.download_file(&v, &orphan)), 404);
    assert_eq!(alice.download_file(&v, &old).unwrap(), b"first version");
    assert_eq!(alice.download_file(&v, &kept).unwrap(), b"the deed");

    // Bob edits the item without pushing. Alice deletes it, but until that's
    // pushed the server still serves the item, so its files stay.
    alice.sync().unwrap();
    bob.sync().unwrap();
    let mut edit = bob.vaults[&v].get(&id).unwrap().clone();
    edit.notes = "edited offline".into();
    bob.vaults.get_mut(&v).unwrap().put(id, edit);
    alice.vaults.get_mut(&v).unwrap().delete(id);
    alice.collect_files(&v, 0).unwrap();
    alice.collect_files(&v, FILE_GRACE).unwrap();
    assert_eq!(count(&alice), 2);
    // Pushed, the deletion leaves them unreferenced, but bob's edit wins the merge
    // and brings the item back within the grace, attachment and all.
    alice.sync().unwrap();
    bob.sync().unwrap();
    alice.sync().unwrap();
    assert!(alice.vaults[&v].get(&id).is_some());
    alice.collect_files(&v, FILE_GRACE).unwrap();
    assert_eq!(bob.download_file(&v, &kept).unwrap(), b"the deed");
    assert_eq!(count(&alice), 2);

    // A conflict: bob pushes a version with a new attachment while alice has an
    // edit pending. Until alice pushes, the server serves bob's version under the
    // item's id, so its file stays even if she drops her conflict copy.
    let new = bob.upload_file(&v, "deed2.pdf", b"new deed").unwrap();
    let mut mine = alice.vaults[&v].get(&id).unwrap().clone();
    mine.notes = "alice's".into();
    alice.vaults.get_mut(&v).unwrap().put(id, mine);
    bob.put_item(&v, id, Item { files: vec![new.clone()], ..item("House", "h2") }).unwrap();
    alice.pull(&v).unwrap();
    let copy = *alice.vaults[&v].items().find(|(_, i)| i.title.ends_with("(conflict)")).unwrap().0;
    alice.vaults.get_mut(&v).unwrap().delete(copy);
    alice.collect_files(&v, 0).unwrap();
    alice.collect_files(&v, FILE_GRACE).unwrap();
    assert_eq!(alice.download_file(&v, &new).unwrap(), b"new deed");
    // Once her edit replaces it, nothing refers to that file any more.
    alice.sync().unwrap();
    alice.collect_files(&v, 0).unwrap();
    alice.collect_files(&v, FILE_GRACE).unwrap();
    assert_eq!(status(alice.download_file(&v, &new)), 404);

    // A snapshot from before collection existed restores, and with a change
    // pending on a pushed item it collects nothing: it can't tell what the
    // server's copy refers to. Here a pending edit drops both of the House's
    // files and a pending delete takes the Car's.
    let car_file = alice.upload_file(&v, "car.pdf", b"title").unwrap();
    let car = plaintext_core::new_item_id();
    alice.put_item(&v, car, Item { files: vec![car_file.clone()], ..item("Car", "c") }).unwrap();
    let vault = alice.vaults.get_mut(&v).unwrap();
    vault.put(id, item("House", "h3"));
    vault.delete(car);
    let mut j = serde_json::to_value(&*vault).unwrap();
    for k in ["base_files", "orphans", "files_checked"] {
        j.as_object_mut().unwrap().remove(k).unwrap();
    }
    *vault = serde_json::from_value(j).unwrap();
    alice.collect_files(&v, 0).unwrap();
    alice.collect_files(&v, FILE_GRACE).unwrap();
    assert_eq!(alice.download_file(&v, &car_file).unwrap(), b"title");
    assert_eq!(alice.download_file(&v, &old).unwrap(), b"first version");
    assert_eq!(alice.download_file(&v, &kept).unwrap(), b"the deed");
    // Once those changes are pushed, it collects again.
    alice.sync().unwrap();
    alice.collect_files(&v, 0).unwrap();
    alice.collect_files(&v, FILE_GRACE).unwrap();
    for f in [&car_file, &old, &kept] {
        assert_eq!(status(alice.download_file(&v, f)), 404);
    }
    let _ = std::fs::remove_file(&path);
}

/// The file listing comes in pages, which the client joins and collects across;
/// a server whose pages don't move on is refused instead of asked forever.
#[test]
fn file_listing_comes_in_pages() {
    // Two files a page.
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, pull_page: Some(128), ..Default::default() });
    let (_, mut alice) = join(evil(&url), "alice", "alice pw", None, "t");
    alice.sync().unwrap();
    let v = alice.default_vault().unwrap();
    let refs: Vec<_> = (0..5u8).map(|i| alice.upload_file(&v, "f", &[i]).unwrap()).collect();
    let mut want: Vec<Hex> = refs.iter().map(|f| f.id).collect();
    want.sort();
    let first: FileList = alice.call("GET", &format!("/v1/vaults/{v}/files"), NONE).unwrap();
    assert_eq!((first.files.len(), first.more), (2, true));
    let all = alice.files(&v).unwrap();
    assert_eq!((all.files.iter().map(|f| f.id).collect::<Vec<_>>(), all.more), (want, false));
    // A sync lists them at most once an hour (it did when alice joined).
    let asked = alice.t.listings.get();
    alice.sync().unwrap();
    assert_eq!(alice.t.listings.get(), asked);
    alice.files_listed.clear();
    alice.sync().unwrap();
    assert_eq!(alice.t.listings.get(), asked + 3, "three pages");
    // That sync noted all five. One an item lists again loses its note at the
    // next sync, though that one doesn't list: deleted again, its week starts over.
    let id = plaintext_core::new_item_id();
    alice.put_item(&v, id, Item { files: vec![refs[0].clone()], ..item("Scan", "s") }).unwrap();
    alice.sync().unwrap();
    assert_eq!(alice.t.listings.get(), asked + 3);
    alice.delete_item(&v, id).unwrap();
    alice.collect_files(&v, FILE_GRACE).unwrap();
    assert_eq!(alice.files(&v).unwrap().files.iter().map(|f| f.id).collect::<Vec<_>>(), [refs[0].id]);
    alice.collect_files(&v, 2 * FILE_GRACE).unwrap();
    assert!(alice.files(&v).unwrap().files.is_empty());

    let f = alice.upload_file(&v, "f", b"x").unwrap();
    let stuck = FileList { now: now(), files: vec![FileInfo { id: f.id, size: 1 }], more: true };
    *alice.t.replay.borrow_mut() = Some((format!("/v1/vaults/{v}/files"), serde_json::to_vec(&stuck).unwrap()));
    assert!(matches!(alice.files(&v), Err(Error::Core(plaintext_core::Error::Tampered))));
    let _ = std::fs::remove_file(&path);
}

/// Collection goes by the server's clock, however far this device's is ahead.
#[test]
fn file_collection_uses_the_server_clock() {
    let (url, path) = server();
    let (_, mut alice) = join(evil(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    alice.sync().unwrap();
    let v = alice.default_vault().unwrap();
    let orphan = alice.upload_file(&v, "crash.bin", b"never pushed").unwrap();
    // The server says it's 1970; the device's clock is decades ahead.
    let at = |s: &mut Session<Evil>, t| {
        s.t.files_now.set(Some(t));
        s.collect_files(&v, 0).unwrap();
    };
    at(&mut alice, 1000);
    at(&mut alice, 1000 + FILE_GRACE - 1);
    assert_eq!(alice.download_file(&v, &orphan).unwrap(), b"never pushed");
    at(&mut alice, 1000 + FILE_GRACE);
    assert_eq!(status(alice.download_file(&v, &orphan)), 404);
    let _ = std::fs::remove_file(&path);
}

/// The grace and the gap that starts it over, to the second.
#[test]
fn file_collection_bounds() {
    let (g, f) = (100, plaintext_core::new_item_id());
    let noted = || {
        let mut v = Vault::new(plaintext_core::new_item_id());
        assert!(v.collect_files(&[f], 1000, g).is_empty());
        v
    };
    let mut v = noted();
    assert!(v.collect_files(&[f], 1000 + g - 1, g).is_empty());
    assert_eq!(v.collect_files(&[f], 1000 + g, g), [f]);
    // Looking again two graces later keeps the note; a second more starts over.
    assert_eq!(noted().collect_files(&[f], 1000 + 2 * g, g), [f]);
    assert!(noted().collect_files(&[f], 1000 + 2 * g + 1, g).is_empty());
}

/// Open servers limit signups and failed logins per client address; behind a
/// trusted proxy the address is the last one in X-Forwarded-For.
#[test]
fn signup_and_login_rate_limits() {
    fn post_lines(url: &str, path: &str, xff: &[&str]) -> u16 {
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let mut req = agent.post(format!("{url}{path}")).header("content-type", "application/json");
        for x in xff {
            req = req.header("x-forwarded-for", *x);
        }
        req.send("{}").unwrap().status().as_u16()
    }
    let post = |url: &str, path: &str, xff: Option<&str>| post_lines(url, path, xff.as_slice());
    // One frozen hour, so the counts can't reset mid-test.
    let open = plaintext_server::Config { open_signup: true, limit_clock: Some(|| 0), ..Default::default() };

    // Invite-only servers have no limits.
    let (url, _) = server();
    assert!((0..12).all(|_| post(&url, "/v1/signup", None) != 429));

    let (url, _) = server_with(open.clone());
    let (sk, _) = join(Http::new(&url), "alice", "alice pw", None, "t");
    // Successful logins don't count (agents sign in on every run).
    let d = derive("alice pw", &sk);
    for _ in 0..35 {
        Session::login(Http::new(&url), &d, "t").unwrap();
    }
    assert!((0..9).all(|_| post(&url, "/v1/signup", None) != 429));
    assert_eq!(post(&url, "/v1/signup", None), 429);
    assert_eq!(post(&url, "/v1/signup", Some("10.0.0.9")), 429, "the header is ignored unless the proxy is trusted");
    assert!((0..30).all(|_| post(&url, "/v1/login", None) != 429));
    assert_eq!(post(&url, "/v1/login", None), 429);
    // Junk from the same address can't lock out someone who knows the password.
    Session::login(Http::new(&url), &d, "t").unwrap();

    let (url, _) = server_with(plaintext_server::Config { trust_proxy: true, ..open });
    assert!((0..10).all(|_| post(&url, "/v1/signup", Some("203.0.113.1, 198.51.100.7")) != 429));
    assert_eq!(post(&url, "/v1/signup", Some("203.0.113.1, 198.51.100.7")), 429);
    assert_eq!(post(&url, "/v1/signup", Some("203.0.113.99, 198.51.100.7")), 429, "the client can't pick the address");
    assert_ne!(post(&url, "/v1/signup", Some("203.0.113.1, 198.51.100.8")), 429);
    // A proxy that adds its own header line after the client's is read the same way.
    assert!((0..9).all(|i| post_lines(&url, "/v1/signup", &[&format!("10.9.9.{i}"), "198.51.100.8"]) != 429));
    assert_eq!(post_lines(&url, "/v1/signup", &["10.9.9.99", "198.51.100.8"]), 429);
    // Requests in flight together can't all slip through before any is counted.
    let parallel: Vec<_> = (0..40).map(|_| {
        let url = url.clone();
        std::thread::spawn(move || post_lines(&url, "/v1/login", &["192.0.2.1"]))
    }).collect();
    assert_eq!(parallel.into_iter().map(|t| t.join().unwrap()).filter(|s| *s == 429).count(), 10);
    // IPv6 counts per /64.
    assert!((0..10).all(|i| post(&url, "/v1/signup", Some(&format!("2001:db8::{i}"))) != 429));
    assert_eq!(post(&url, "/v1/signup", Some("2001:db8::ffff")), 429);
    assert_ne!(post(&url, "/v1/signup", Some("2001:db8:0:1::1")), 429);
    // A port or brackets from the proxy don't make a new address.
    assert_eq!(post(&url, "/v1/signup", Some("[2001:db8::7]:443")), 429);
    assert_eq!(post(&url, "/v1/signup", Some("[2001:db8::7]")), 429);
    assert!((0..10).all(|i| post(&url, "/v1/signup", Some(&format!("198.51.100.200:{}", 1000 + i))) != 429));
    assert_eq!(post(&url, "/v1/signup", Some("198.51.100.200")), 429);
}

/// Behind a trusted proxy the approval page compares the sign-in's network with
/// the page's own (from X-Forwarded-For), IPv6 per /64. And a session from before
/// the account had keys can't change them.
#[test]
fn approval_page_behind_a_proxy() {
    use plaintext_core::crypto::{rp_id, signin_key_add_challenge};
    let (url, path) = server_with(plaintext_server::Config { setup_code: Some("first-run-code".into()), trust_proxy: true, ..Default::default() });
    let (sk, alice) = join(Http::new(&url), "alice", "pw-a", Some("first-run-code"), "laptop");
    let d = derive("pw-a", &sk);
    let before = Session::login(Http::new(&url), &d, "old phone").unwrap();
    let rp = rp_id(&Http::new(&url).host());
    let mut key = plaintext_server::SoftKey::new();
    let ts = login_ms();
    let proof = key.assert(&rp, &signin_key_add_challenge(&d.account_id, ts), &url);
    alice.change_signin_keys(&d, ts, &SigninKeyAction::Add { name: "blue".into(), rp_id: rp.clone(), registration: B64(key.register(&rp)), proof, trust: None }).unwrap();
    assert_eq!(status(before.change_signin_keys(&d, login_ms(), &SigninKeyAction::Codes)), 403);
    assert_eq!(alice.change_signin_keys(&d, login_ms(), &SigninKeyAction::Codes).unwrap().codes.len(), 10);

    assert_eq!(status(before.change_signin_keys(&d, login_ms(), &SigninKeyAction::DirectOnly { on: true })), 403);

    // A sign-in started through the proxy, and the page opened through it.
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let start = |xff: &str| -> String {
        let mut req = plaintext_core::login_request(&d, login_ms(), "phone", &Http::new(&url).login_host());
        req.keys = true;
        let body = agent.post(format!("{url}/v1/login")).header("x-forwarded-for", xff).header("content-type", "application/json").send(serde_json::to_vec(&req).unwrap());
        let r: LoginResponse = serde_json::from_slice(&body.unwrap().body_mut().read_to_vec().unwrap()).unwrap();
        hex::encode(r.key.expect("needs the key").challenge.0)
    };
    let page = |c: &str, xff: &str| -> Approval {
        let body = agent.get(format!("{url}/v1/login/approve/{c}")).header("x-forwarded-for", xff).call().unwrap().body_mut().read_to_vec().unwrap();
        serde_json::from_slice(&body).unwrap()
    };
    let c = start("198.51.100.5");
    assert_eq!(page(&c, "127.0.0.1").ip, "198.51.100.5", "the address the proxy gave");
    assert_eq!(page(&c, "198.51.100.5").yours, None);
    assert_eq!(page(&c, "203.0.113.7").yours.as_deref(), Some("203.0.113.7"));
    let c = start("2001:db8::1");
    assert_eq!(page(&c, "2001:db8::ffff").yours, None, "the same /64");
    assert_eq!(page(&c, "2001:db8:0:1::1").yours.as_deref(), Some("2001:db8:0:1::1"));
    // One started before the server kept the address (`ip` empty) warns about nothing.
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    db.execute_batch("UPDATE pending_logins SET ip = ''").unwrap();
    assert_eq!(page(&c, "203.0.113.7").yours, None);
    drop(db);
    let _ = std::fs::remove_file(&path);
}

/// Small requests by default; larger ones only with a valid session, checked
/// before the server reads the body.
#[test]
fn request_size_limits() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    // Announces a `len`-byte body and sends only `sent` bytes of it: the answer
    // must come without the rest.
    let send = |method: &str, path: &str, token: Option<&str>, len: usize, sent: usize| -> u16 {
        use std::io::{Read, Write};
        let host = url.trim_start_matches("http://");
        let mut s = std::net::TcpStream::connect(host).unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        let auth = token.map(|t| format!("authorization: Bearer {t}\r\n")).unwrap_or_default();
        write!(s, "{method} {path} HTTP/1.1\r\nhost: {host}\r\ncontent-type: application/json\r\n{auth}content-length: {len}\r\n\r\n").unwrap();
        s.write_all(&vec![b' '; sent]).unwrap();
        let mut head = [0u8; 12];
        s.read_exact(&mut head).unwrap();
        std::str::from_utf8(&head[9..12]).unwrap().parse().unwrap()
    };
    assert_eq!(send("POST", "/v1/signup", None, 1 << 20, 65 << 10), 413);
    let file = format!("/v1/vaults/{}/files/{}", "00".repeat(16), "11".repeat(16));
    assert_eq!(send("PUT", &file, None, 3 << 20, 0), 401);
    assert_eq!(send("PUT", &file, Some("not-a-session"), 3 << 20, 0), 401);
    assert_eq!(send("PUT", &format!("/v1/vaults/{}", "00".repeat(16)), None, 3 << 20, 0), 401);

    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    let f = alice.upload_file(&personal, "scan.pdf", &vec![7u8; 3 << 20]).unwrap();
    assert_eq!(alice.download_file(&personal, &f).unwrap().len(), 3 << 20);
    // A vault push and a share link well over the small limit.
    let notes = Item { notes: "n".repeat(200_000), ..item("Big", "b") };
    alice.put_item(&personal, plaintext_core::new_item_id(), notes.clone()).unwrap();
    alice.create_link("https://getplaintext.org/s", &url, &notes, now_ms() / 1000 + 3600, None).unwrap();
    let _ = std::fs::remove_file(&path);
}

/// Apple's associated-domains file, which lets the iPhone, iPad and Mac app ask a security key for the
/// server's RP ID: JSON at the path Apple's CDN fetches, with no redirect and no session.
#[test]
fn apple_app_site_association() {
    let (url, _) = server();
    let mut r = ureq::get(format!("{url}/.well-known/apple-app-site-association")).call().unwrap();
    assert_eq!((r.status().as_u16(), r.headers().get("content-type").unwrap().to_str().unwrap()), (200, "application/json"));
    let v: serde_json::Value = serde_json::from_str(&r.body_mut().read_to_string().unwrap()).unwrap();
    assert_eq!(v["webcredentials"]["apps"], serde_json::json!(["ACWP4F58HZ.com.borodutch.plaintext"]));
}

/// A server reached over HTTPS sends Strict-Transport-Security on every
/// response, including 404s and refused bodies; one without it never does.
#[test]
fn strict_transport_security() {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let hsts = |url: &str| {
        let get = |path: &str| {
            let r = agent.get(format!("{url}{path}")).call().unwrap();
            (r.status().as_u16(), r.headers().get("strict-transport-security").map(|v| v.to_str().unwrap().to_owned()))
        };
        // Announces a body over the limit and sends only part of it, as `request_size_limits` does.
        let big = {
            use std::io::{Read, Write};
            let host = url.trim_start_matches("http://");
            let mut s = std::net::TcpStream::connect(host).unwrap();
            s.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
            write!(s, "POST /v1/signup HTTP/1.1\r\nhost: {host}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n", 1 << 20).unwrap();
            s.write_all(&vec![b' '; 65 << 10]).unwrap();
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut b = [0u8];
                s.read_exact(&mut b).unwrap();
                head.push(b[0]);
            }
            let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
            let hsts = head.lines().find_map(|l| l.strip_prefix("strict-transport-security: ")).map(String::from);
            (head[9..12].parse().unwrap(), hsts)
        };
        [get("/health"), get("/nope"), big]
    };
    let on = Some("max-age=31536000".to_owned());
    let (url, _) = server_with(plaintext_server::Config { hsts: plaintext_server::https_url("https://vault.example.com"), ..Default::default() });
    assert_eq!(hsts(&url), [(200, on.clone()), (404, on.clone()), (413, on)]);
    let (url, _) = server();
    assert_eq!(hsts(&url), [(200, None), (404, None), (413, None)]);
}

/// A push or key rotation over the 32 MiB request limit goes up in parts (staged),
/// and commits in one request.
#[test]
fn large_pushes() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    join(Http::new(&url), "bob", "bob pw", None, "t");
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    // 30 items of 900 KB: 27 MB sealed, 36 MB in base64.
    let v = alice.vaults.get_mut(&personal).unwrap();
    for i in 0..30 {
        v.put(plaintext_core::new_item_id(), Item { notes: "n".repeat(900_000), ..item(&format!("Scan {i}"), "x") });
    }
    alice.sync_vault(&personal).unwrap();
    let mut alice2 = login(&url, "alice pw", &ask);
    alice2.sync().unwrap();
    assert_eq!(alice2.vaults[&personal].items().count(), 30);
    // Removing someone re-seals every item under a new key.
    alice.grant_vault(&personal, "bob", Role::Reader, None, false).unwrap();
    alice.revoke(&personal, "bob").unwrap();
    alice2.sync().unwrap();
    assert_eq!(alice2.vaults[&personal].roster.as_ref().unwrap().epoch, 1);
    assert_eq!(alice2.vaults[&personal].items().filter(|(_, i)| i.notes.len() == 900_000).count(), 30);
    assert_eq!(count(&path, "SELECT COUNT(*) FROM staged"), 0);

    // A push whose staged items another push from the account replaced is refused.
    let me = alice.me();
    let v = alice.vaults.get_mut(&personal).unwrap();
    v.put(plaintext_core::new_item_id(), item("Late", "l8"));
    let put = v.push(&me, now()).unwrap();
    let (a, b) = (plaintext_core::new_item_id(), plaintext_core::new_item_id());
    let stage = format!("/v1/vaults/{personal}/stage");
    alice.call::<()>("POST", &stage, Some(&StageRequest { stage: a, upserts: put.upserts.clone() })).unwrap();
    alice.call::<()>("POST", &stage, Some(&StageRequest { stage: b, upserts: put.upserts.clone() })).unwrap();
    // A stage expires a day after its first part, and its first part is audited.
    let audited = "SELECT COUNT(*) FROM audit WHERE action = 'staging a big push'";
    let (logged, t) = (count(&path, audited), count(&path, "SELECT created FROM staged"));
    exec(&path, "UPDATE staged SET created = created - 1000");
    alice.call::<()>("POST", &stage, Some(&StageRequest { stage: b, upserts: put.upserts.clone() })).unwrap();
    assert_eq!(count(&path, "SELECT created FROM staged"), t - 1000);
    assert_eq!(count(&path, audited), logged);
    assert!(logged >= 3, "the first push, the new key and each stage above");
    let stale = VaultPut { upserts: vec![], staged: Some(Staged { id: a, count: 1 }), ..put };
    assert_eq!(status(alice.call::<()>("PUT", &format!("/v1/vaults/{personal}"), Some(&stale))), 409);
    assert_eq!(count(&path, "SELECT COUNT(*) FROM staged"), 1, "a failed push drops only the stage it named");
    alice.sync_vault(&personal).unwrap();
    assert_eq!(count(&path, "SELECT COUNT(*) FROM staged"), 0, "and the next push drops what's left over");
    assert!(!alice.vaults[&personal].has_changes());

    // A request over the limit gets 413, unlike a full account (507).
    use std::io::{Read, Write};
    let host = url.trim_start_matches("http://");
    let mut s = std::net::TcpStream::connect(host).unwrap();
    s.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
    write!(s, "PUT /v1/vaults/{personal} HTTP/1.1\r\nhost: {host}\r\nconnection: close\r\ncontent-type: application/json\r\nauthorization: Bearer {}\r\ncontent-length: {}\r\n\r\n", alice.token, 33 << 20).unwrap();
    // The server stops reading once past the limit, so the end may not go through.
    let _ = s.write_all(&vec![b' '; 33 << 20]);
    let (mut resp, mut buf) = (String::new(), [0u8; 4096]);
    while !resp.contains("bigger") {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => resp.push_str(&String::from_utf8_lossy(&buf[..n])),
        }
    }
    assert!(resp.starts_with("HTTP/1.1 413") && resp.contains("length limit"), "{resp}");

    // A vault too big to pull is reported on its own; the rest of the sync goes on.
    struct TooBig(Http, Hex);
    impl Transport for TooBig {
        fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
            if method == "GET" && path.starts_with(&format!("/v1/vaults/{}?", self.1)) {
                return Ok((413, b"too big".to_vec()));
            }
            self.0.send(method, path, token, body)
        }
        fn host(&self) -> String {
            self.0.host()
        }
    }
    let mut fresh = Session::login(TooBig(Http::new(&url), personal), &derive("alice pw", &ask), "t").unwrap();
    fresh.sync().unwrap();
    assert!(!fresh.vaults.contains_key(&personal));
    assert!(fresh.problems.iter().any(|p| p.contains("too big to pull")), "{:?}", fresh.problems);
    let _ = std::fs::remove_file(&path);
}

/// Members can leave a vault (their agents leave with them), so nobody is stuck
/// paying for a vault someone handed them.
#[test]
fn leaving_a_vault() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    let (bsk, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    let (_, mut carol) = join(Http::new(&url), "carol", "carol pw", None, "t");
    let fam = alice.create_vault("Family").unwrap();
    alice.put_item(&fam, plaintext_core::new_item_id(), item("Netflix", "n3tfl1x")).unwrap();
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    let bot_key = bob.create_agent("bob-bot").unwrap().0;
    alice.share_vault(&fam, "bob-bot", Role::Reader, None).unwrap();
    bob.sync().unwrap();
    assert!(bob.vaults.contains_key(&fam));

    // Leaving is signed for the vault it names, so a session token alone can't.
    let other = bob.me().sign_doc("leave", &LeaveVault { vault_id: bob.default_vault().unwrap(), ts: now_ms(), delete: false });
    assert_eq!(status(bob.call::<()>("POST", &format!("/v1/vaults/{fam}/leave"), Some(&other))), 400);
    // Bob leaves, his agent with him, and alice's device replaces the key.
    bob.leave_vault(&fam).unwrap();
    bob.sync().unwrap();
    assert!(!bob.vaults.contains_key(&fam));
    let bot = Session::login(Http::new(&url), &derive_agent(&bot_key), "t").unwrap();
    assert_eq!(status(bot.call::<VaultResponse>("GET", &format!("/v1/vaults/{fam}"), NONE)), 404);
    // A roster alice's device built before it saw them leave can't bring them back.
    alice.pin_user("carol").unwrap();
    let stale = alice.vaults[&fam].grant(&alice.me(), &alice.keyring, "carol", Role::Reader, None, None, now()).unwrap();
    assert_eq!(status(alice.call::<()>("POST", &format!("/v1/vaults/{fam}/roster"), Some(&stale))), 409);
    let left = format!("SELECT someone_left FROM vaults WHERE id = x'{fam}'");
    assert_eq!(count(&path, &left), 1);
    let pulled: VaultResponse = alice.call("GET", &format!("/v1/vaults/{fam}"), NONE).unwrap();
    assert_eq!(pulled.gone, ["bob", "bob-bot"]);
    alice.sync().unwrap();
    let r = alice.vaults[&fam].roster.clone().unwrap();
    assert_eq!((r.epoch, r.members.len()), (1, 1));
    // Her new roster leaves nobody gone, so pulls parse no roster again.
    assert_eq!(count(&path, &left), 0);
    let pulled: VaultResponse = alice.call("GET", &format!("/v1/vaults/{fam}"), NONE).unwrap();
    assert!(pulled.gone.is_empty());
    // Every roster keeps an owner and a real key check.
    let me = alice.me();
    let tweak = |f: &dyn Fn(&mut Roster)| {
        let u = alice.vaults[&fam].grant(&me, &alice.keyring, "carol", Role::Reader, None, None, now()).unwrap();
        let mut r: Roster = serde_json::from_slice(&u.roster.body.0).unwrap();
        f(&mut r);
        RosterUpdate { roster: me.sign_doc("roster", &r), ..u }
    };
    let demoted = tweak(&|r| r.members.iter_mut().for_each(|m| m.role = Role::Reader));
    let expiring = tweak(&|r| r.members.iter_mut().filter(|m| m.role == Role::Owner).for_each(|m| m.expires = Some(now() + 3600)));
    for u in [demoted, expiring, tweak(&|r| r.key_check = B64(vec![0; 1000]))] {
        assert_eq!(status(alice.call::<()>("POST", &format!("/v1/vaults/{fam}/roster"), Some(&u))), 400);
    }
    // A creator who leaves hands the vault to an owner who stays.
    let club = carol.create_vault("Club").unwrap();
    carol.share_vault(&club, "alice", Role::Owner, None).unwrap();
    carol.leave_vault(&club).unwrap();
    assert_eq!(count(&path, "SELECT COUNT(*) FROM vaults WHERE creator = 'alice'"), 3);

    // An owner leaves rather than taking themselves out of the roster.
    assert_eq!(status(alice.revoke(&fam, "alice")), 400);
    // Bob makes carol an owner and deletes his account: the vault now counts
    // against carol, who can leave it, which deletes it.
    let gift = bob.create_vault("Gift").unwrap();
    bob.share_vault(&gift, "carol", Role::Owner, None).unwrap();
    bob.delete_account(&derive("bob pw", &bsk)).unwrap();
    assert_eq!(count(&path, "SELECT COUNT(*) FROM vaults WHERE creator = 'carol'"), 2);
    carol.sync().unwrap();
    carol.leave_vault(&gift).unwrap();
    assert_eq!(count(&path, "SELECT COUNT(*) FROM vaults WHERE creator = 'carol'"), 1);
    assert_eq!(count(&path, "SELECT COUNT(*) FROM vaults"), 4, "alice's three and carol's own");
    let _ = std::fs::remove_file(&path);
}

fn exec(path: &std::path::Path, sql: &str) {
    plaintext_server::open_db(path.to_str().unwrap()).unwrap().execute(sql, []).unwrap();
}

/// A person's own links, on any of their devices: titles and what they show, views counting down, and gone once
/// deleted. Nobody else can list or delete them, and links without a readable note still show.
#[test]
fn share_links_listed() {
    let (url, path) = server();
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "t");
    let key = plaintext_core::crypto::AgentKey::parse(&alice.create_agent("alice-bot").unwrap().0.encode()).unwrap();
    let bot = Session::login(Http::new(&url), &plaintext_core::crypto::derive_agent(&key), "bot").unwrap();
    assert!(alice.links().unwrap().is_empty());

    let mut door = item("Door code", "4711-door");
    door.notes = "round the back".into();
    let link = alice.create_link(LINK_PAGE, &url, &door.shareable_parts(&["password".into()]).unwrap(), now() + 600, Some(3)).unwrap();
    let forever = alice.create_link(LINK_PAGE, &url, &item("Wifi", "hunter2hunter2"), now() + 900, None).unwrap();
    bot.create_link(LINK_PAGE, &url, &item("Deploy", "s3cret"), now() + 600, None).unwrap();
    let frag = |l: &str| {
        let mut p = l.split('#').nth(1).unwrap().rsplitn(3, '/').map(str::to_string);
        let key = p.next().unwrap();
        (p.next().unwrap().parse::<Hex>().unwrap(), key)
    };
    let (id, key) = frag(&link);

    // Another device of alice's has the title, what it shows and the link itself; each view counts.
    let phone = Session::login(Http::new(&url), &derive("alice pw", &ask), "phone").unwrap();
    let find = |s: &Session<Http>, id: &Hex| s.links().unwrap().into_iter().find(|l| l.id == *id);
    let l = find(&phone, &id).unwrap();
    let n = l.note.unwrap();
    assert_eq!((n.title.as_str(), n.shows, n.url, l.views_left), ("Door code", vec!["Password".to_string()], link.clone(), Some(3)));
    assert!(l.created.unwrap().abs_diff(now()) < 60 && l.expires.abs_diff(now() + 600) < 60);
    open_link(&Http::new(&url), &id, &key).unwrap();
    assert_eq!(find(&phone, &id).unwrap().views_left, Some(2));
    assert_eq!(find(&phone, &frag(&forever).0).unwrap().views_left, None);
    assert_eq!(phone.links().unwrap().len(), 2, "her agent's isn't hers");

    // What the server keeps holds neither the title nor the key.
    let seen = count(&path, &format!("SELECT COUNT(*) FROM links WHERE instr(note, 'Door') OR instr(note, '{key}')"));
    assert_eq!((seen, count(&path, "SELECT COUNT(*) FROM links WHERE note IS NOT NULL")), (0, 3));

    // Nobody else lists them, and deleting one by its id does nothing.
    for other in [&bob, &bot] {
        assert!(find(other, &id).is_none());
        other.delete_link(&id).unwrap();
        assert!(find(&phone, &id).is_some());
    }
    assert_eq!((bob.links().unwrap().len(), bot.links().unwrap().len()), (0, 1));
    assert!(matches!(call::<_, Vec<LinkInfo>>(&Http::new(&url), "GET", "/v1/links", None, NONE), Err(Error::Server(401, _))));

    // Deleted from the phone: it stops opening and leaves both devices' lists. Offline, nothing says it's gone.
    let offline = Session::restore(Http::new("http://127.0.0.1:9"), phone.token.clone(), Account { id: phone.account.id, account_key: phone.account.account_key.clone() }, &phone.keyring_snapshot()).unwrap();
    assert!(matches!(offline.delete_link(&id), Err(Error::Network(_))));
    phone.delete_link(&id).unwrap();
    assert_eq!(status(open_link(&Http::new(&url), &id, &key)), 404);
    assert!(find(&alice, &id).is_none());

    // An older app's link, or a note the server swapped for another link's, lists without a title; an expired one doesn't.
    let other = alice.create_link(LINK_PAGE, &url, &item("Safe", "0000"), now() + 600, None).unwrap();
    exec(&path, &format!("UPDATE links SET note = (SELECT note FROM links WHERE id = x'{}') WHERE id = x'{}'", frag(&forever).0, frag(&other).0));
    assert!(find(&alice, &frag(&other).0).unwrap().note.is_none());
    exec(&path, &format!("UPDATE links SET note = NULL, created = NULL WHERE id = x'{}'", frag(&other).0));
    let list = alice.links().unwrap();
    assert!(list.last().is_some_and(|l| l.id == frag(&other).0 && l.note.is_none() && l.created.is_none()), "{list:?}");
    exec(&path, &format!("UPDATE links SET expires = 1 WHERE id = x'{}'", frag(&other).0));
    assert!(find(&alice, &frag(&other).0).is_none());

    // A note past the cap is refused.
    let (mut big, _) = plaintext_core::create_link(&item("Big", "x"), now() + 600, None);
    big.note = Some(B64(vec![1; MAX_LINK_NOTE + 1]));
    let post = |l: &NewLink| call::<_, ()>(&Http::new(&url), "POST", "/v1/links", Some(&alice.token), Some(l));
    assert_eq!(status(post(&big)), 400);
    // One at the cap counts against the quota.
    big.note = Some(B64(vec![1; MAX_LINK_NOTE]));
    post(&big).unwrap();
    let (small, _) = server_with(plaintext_server::Config { open_signup: true, quota: Some(100 << 10), ..Default::default() });
    let (_, carol) = join(Http::new(&small), "carol", "carol pw", None, "t");
    let mut post = || {
        big.id = plaintext_core::new_item_id();
        call::<_, ()>(&Http::new(&small), "POST", "/v1/links", Some(&carol.token), Some(&big))
    };
    post().unwrap();
    assert_eq!(status(post()), 507);
    // The server lists only so much at once, the newest first.
    exec(&path, &format!("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 80)
        INSERT INTO links(id, creator, blob, expires, created, note) SELECT randomblob(16), 'alice', x'00', {}, i, zeroblob({MAX_LINK_NOTE}) FROM n", now() + 600));
    let list = alice.links().unwrap();
    assert!((40..70).contains(&list.len()) && list[0].created > list.last().unwrap().created, "{}", list.len());
}

/// A server from before links could be listed: the list says what to do, and making links still works.
#[test]
fn share_links_older_server() {
    /// `true`: one that lies about when a link expires.
    struct Old(Http, bool);
    impl Transport for Old {
        fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
            match (method, path) {
                ("GET", "/v1/links") if self.1 => Ok((200, format!(r#"[{{"id":"{}","expires":{}}}]"#, "ab".repeat(16), u64::MAX).into())),
                ("GET", "/v1/links") => Ok((405, vec![])),
                _ => self.0.send(method, path, token, body),
            }
        }
        fn host(&self) -> String {
            self.0.host()
        }
    }
    let (url, _path) = server();
    let (_, mut alice) = join(Old(Http::new(&url), false), "alice", "alice pw", Some("first-run-code"), "t");
    alice.create_link(LINK_PAGE, &url, &item("Door", "4711"), now() + 600, None).unwrap();
    assert!(matches!(alice.links(), Err(Error::Refused(m)) if m.contains("operator needs to update it")));
    // No date an app can't show comes through.
    alice.t.1 = true;
    let far = alice.links().unwrap()[0].expires;
    assert!(far > now() && far < now() + 400 * 86400);
}

/// Whoever a vault ends up counting against can always leave it: even if their
/// device can't open it, as its only owner, once their membership expired, or
/// when only an agent of theirs is in it; and a creator someone else removed stops
/// paying even if an agent of theirs stays.
#[test]
fn nobody_is_stuck_paying_for_a_vault() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, quota: Some(4 << 20), ..Default::default() });
    let (_, mut mallory) = join(Http::new(&url), "mallory", "mallory pw", None, "t");
    let (_, mut mallory2) = join(Http::new(&url), "mallory2", "mallory2 pw", None, "t");
    let (bsk, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    let creator = |v: &Hex| {
        plaintext_server::open_db(path.to_str().unwrap())
            .unwrap()
            .query_row("SELECT creator FROM vaults WHERE id = ?", [&v.0[..]], |r| r.get::<_, String>(0))
            .ok()
    };

    // Mallory makes bob an owner of a vault his device can't open (a garbage key),
    // with her second account in it too, and leaves: it counts against bob.
    let trap = mallory.create_vault("Trap").unwrap();
    mallory.put_item(&trap, plaintext_core::new_item_id(), item("Junk", "x".repeat(10_000).as_str())).unwrap();
    mallory.share_vault(&trap, "mallory2", Role::Writer, None).unwrap();
    mallory.pin_user("bob").unwrap();
    let me = mallory.me();
    let mut u = mallory.vaults[&trap].grant(&me, &mallory.keyring, "bob", Role::Owner, None, None, now()).unwrap();
    // Wrapped keys are only for roster members, at the roster's epoch.
    let mut stray = u.clone();
    stray.keys.push(WrappedKey { epoch: 7, ..u.keys[0].clone() });
    assert_eq!(status(mallory.call::<()>("POST", &format!("/v1/vaults/{trap}/roster"), Some(&stray))), 400);
    stray.keys = vec![WrappedKey { username: "nobody".into(), ..u.keys[0].clone() }];
    assert_eq!(status(mallory.call::<()>("POST", &format!("/v1/vaults/{trap}/roster"), Some(&stray))), 400);
    u.keys[0].key = B64(vec![1; 100]);
    mallory.call::<()>("POST", &format!("/v1/vaults/{trap}/roster"), Some(&u)).unwrap();
    mallory.sync().unwrap();
    mallory.leave_vault(&trap).unwrap();
    assert_eq!(creator(&trap).as_deref(), Some("bob"));
    // Bob's sync names the vault by id and how to leave it, and he can, as its only owner.
    bob.sync().unwrap();
    assert!(!bob.vaults.contains_key(&trap));
    let named: Vec<_> = bob.problems.iter().filter(|p| p.contains(&trap.to_string())).collect();
    assert!(named.len() == 1 && named[0].contains(&format!("it counts against your storage (plaintext vault leave {trap} ")) && named[0].leave == Some(trap), "{named:?}");
    bob.leave_vault(&trap).unwrap();
    assert_eq!(creator(&trap).as_deref(), Some("mallory2"));
    // The last one out deletes it.
    mallory2.leave_vault(&trap).unwrap();
    assert_eq!(creator(&trap), None);

    // A creator whose membership expired can still leave.
    let (csk, mut carol) = join(Http::new(&url), "carol", "carol pw", None, "t");
    // (Her own roster says so: a server that only stops listing a vault you created
    // and own can't get you hinted to leave it, which deletes it.)
    let old = carol.create_vault("Old").unwrap();
    carol.share_vault(&old, "bob", Role::Owner, None).unwrap();
    bob.sync().unwrap();
    bob.share_vault(&old, "carol", Role::Writer, Some(now() + 3600)).unwrap();
    carol.sync().unwrap();
    exec(&path, &format!("UPDATE members SET expires = 1 WHERE username = 'carol' AND vault_id = x'{old}'"));
    let acct: AccountResponse = carol.call("GET", "/v1/account", NONE).unwrap();
    assert!(acct.paid.contains(&old) && !acct.vaults.contains(&old), "{acct:?}");
    carol.sync().unwrap();
    assert!(carol.problems.iter().any(|p| p.contains(&format!("plaintext vault leave {old}"))), "{:?}", carol.problems);
    // A fresh device of hers offers to leave it too: her laptop verified she'd been
    // demoted in it, and the keyring keeps that with the roster checkpoint (#1017).
    let mut fresh = Session::login(Http::new(&url), &derive("carol pw", &csk), "tablet").unwrap();
    fresh.sync().unwrap();
    assert!(fresh.problems.iter().any(|p| p.contains(&format!("plaintext vault leave {old}")) && p.leave == Some(old)), "{:?}", fresh.problems);
    carol.leave_vault(&old).unwrap();
    assert_eq!(creator(&old).as_deref(), Some("bob"));

    // A creator signed down to writer still pays for the vault she can open: her
    // sync names it and how to leave it, and leaving hands it to the owner.
    let (_, mut dave) = join(Http::new(&url), "dave", "dave pw", None, "t");
    let down = dave.create_vault("Down").unwrap();
    dave.share_vault(&down, "bob", Role::Owner, None).unwrap();
    dave.sync().unwrap();
    assert!(!dave.problems.iter().any(|p| p.contains(&down.to_string())), "{:?}", dave.problems);
    bob.sync().unwrap();
    bob.share_vault(&down, "dave", Role::Writer, None).unwrap();
    assert_eq!(creator(&down).as_deref(), Some("dave"));
    dave.sync().unwrap();
    assert!(dave.vaults.contains_key(&down));
    let named: Vec<_> = dave.problems.iter().filter(|p| p.contains(&down.to_string())).collect();
    assert!(
        named.len() == 1
            && named[0].contains(&format!("vault Down counts against your storage, though you're no longer an owner of it (plaintext vault leave {down} "))
            && named[0].leave == Some(down),
        "{named:?}"
    );
    dave.leave_vault(&down).unwrap();
    assert_eq!(creator(&down).as_deref(), Some("bob"));

    // Mallory makes bob an owner of a vault he can open and leaves: it counts against
    // him, and his sync names it and how to leave it (his own vaults it doesn't name).
    let big = mallory.create_vault("Big").unwrap();
    mallory.share_vault(&big, "bob", Role::Owner, None).unwrap();
    mallory.leave_vault(&big).unwrap();
    assert_eq!(creator(&big).as_deref(), Some("bob"));
    bob.sync().unwrap();
    assert!(bob.vaults.contains_key(&big));
    let named: Vec<_> = bob.problems.iter().filter(|p| p.contains(&big.to_string())).collect();
    assert!(named.len() == 1 && named[0].contains("vault Big counts against your storage, though mallory created it") && named[0].leave == Some(big), "{named:?}");
    let personal = bob.default_vault().unwrap();
    assert!(!bob.problems.iter().any(|p| p.contains(&personal.to_string()) || p.contains("vault Personal") || p.leave == Some(personal)), "{:?}", bob.problems);
    // A chain mallory signed, served to a fresh device under bob's signup vault id (#1001),
    // looks just like this: it's still his own, so sync doesn't offer to leave (delete) it.
    bob.keyring.default_vault = Some(big);
    bob.sync().unwrap();
    assert!(!bob.problems.iter().any(|p| p.contains(&big.to_string()) || p.leave == Some(big)), "{:?}", bob.problems);
    bob.keyring.default_vault = Some(personal);
    bob.leave_vault(&big).unwrap();
    assert_eq!(creator(&big), None);

    // A vault bob opened before that no longer checks out is still named with how
    // to leave it and that it counts against him, once.
    let stale = mallory.create_vault("Stale").unwrap();
    mallory.share_vault(&stale, "bob", Role::Owner, None).unwrap();
    bob.sync().unwrap();
    mallory.put_item(&stale, plaintext_core::new_item_id(), item("Later", "x")).unwrap();
    mallory.sync().unwrap();
    mallory.leave_vault(&stale).unwrap();
    exec(&path, &format!("UPDATE manifests SET signed = replace(signed, '\"signer\":\"mallory\"', '\"signer\":\"bob\"') WHERE vault_id = x'{stale}'"));
    bob.sync().unwrap();
    assert!(bob.vaults.contains_key(&stale));
    let named: Vec<_> = bob.problems.iter().filter(|p| p.contains(&stale.to_string())).collect();
    assert!(
        named.len() == 1 && named[0].starts_with("vault Stale wasn't updated") && named[0].contains(&format!("it counts against your storage (plaintext vault leave {stale} ")) && named[0].leave == Some(stale),
        "{named:?}"
    );
    // So does a fresh device of his: a device of his verified that mallory made it.
    // (A keyring from before that was kept gets it from the copy, though it no longer opens.)
    bob.keyring.creators.remove(&stale);
    bob.keyring_dirty = true;
    bob.save_keyring().unwrap();
    bob.sync().unwrap();
    let mut fresh = Session::login(Http::new(&url), &derive("bob pw", &bsk), "tablet").unwrap();
    fresh.sync().unwrap();
    assert!(fresh.problems.iter().any(|p| p.contains(&format!("plaintext vault leave {stale}")) && p.leave == Some(stale)), "{:?}", fresh.problems);
    // Not without that record (a checkpoint an older client made), or with one for another roster.
    let record = fresh.keyring.creators.remove(&stale).unwrap();
    fresh.sync().unwrap();
    assert!(fresh.problems.iter().any(|p| p.contains(&format!("plaintext vault leave {stale}")) && p.leave.is_none()), "{:?}", fresh.problems);
    fresh.keyring.creators.insert(stale, (((record.0).0, B64(vec![0])), record.1.clone(), record.2));
    fresh.sync().unwrap();
    assert!(fresh.problems.iter().any(|p| p.contains(&format!("plaintext vault leave {stale}")) && p.leave.is_none()), "{:?}", fresh.problems);
    // Nor when mallory's name on it is a chain forged under bob's signup vault id (#1001).
    fresh.keyring.creators.insert(stale, record);
    let signup = fresh.keyring.default_vault.replace(stale);
    fresh.sync().unwrap();
    assert!(fresh.problems.iter().any(|p| p.contains(&format!("vault {stale} wasn't updated"))), "{:?}", fresh.problems);
    assert!(!fresh.problems.iter().any(|p| p.contains(&format!("vault leave {stale}")) || p.leave == Some(stale)), "{:?}", fresh.problems);
    fresh.keyring.default_vault = signup;
    bob.leave_vault(&stale).unwrap();
    assert_eq!(creator(&stale), None);

    // A vault bob left and was added back to, that then fails to verify, is offered too.
    let back = mallory.create_vault("Back").unwrap();
    mallory.share_vault(&back, "bob", Role::Writer, None).unwrap();
    bob.sync().unwrap();
    bob.leave_vault(&back).unwrap();
    mallory.sync().unwrap();
    mallory.share_vault(&back, "bob", Role::Writer, None).unwrap();
    mallory.put_item(&back, plaintext_core::new_item_id(), item("Later", "x")).unwrap();
    mallory.sync().unwrap();
    exec(&path, &format!("UPDATE manifests SET signed = replace(signed, '\"signer\":\"mallory\"', '\"signer\":\"bob\"') WHERE vault_id = x'{back}'"));
    bob.sync().unwrap();
    assert!(bob.problems.iter().any(|p| p.contains(&format!("plaintext vault leave {back}")) && p.leave == Some(back)), "{:?}", bob.problems);

    // Mallory makes bob's agent the owner of a vault and leaves: it counts against
    // bob, his sync says so, and he takes the agent out, which deletes it.
    bob.create_agent("bob-bot").unwrap().1.unwrap();
    let gift = mallory.create_vault("Gift").unwrap();
    mallory.share_vault(&gift, "bob-bot", Role::Owner, None).unwrap();
    mallory.leave_vault(&gift).unwrap();
    assert_eq!(creator(&gift).as_deref(), Some("bob"));
    let acct: AccountResponse = bob.call("GET", "/v1/account", NONE).unwrap();
    assert!(acct.paid.contains(&gift) && !acct.vaults.contains(&gift), "{acct:?}");
    bob.sync().unwrap();
    assert!(bob.problems.iter().any(|p| p.contains(&format!("plaintext vault leave {gift}"))), "{:?}", bob.problems);
    bob.leave_vault(&gift).unwrap();
    assert_eq!(creator(&gift), None);

    // Mallory takes bob out of a vault he made while his agent stays in, with a change
    // his device hadn't sent: it stops counting against him (mallory pays), the
    // change is named by the vault's name, and leaving (which takes bob-bot out) drops it.
    let kept = bob.create_vault("Kept").unwrap();
    bob.share_vault(&kept, "mallory", Role::Owner, None).unwrap();
    bob.share_vault(&kept, "bob-bot", Role::Writer, None).unwrap();
    bob.vaults.get_mut(&kept).unwrap().put(plaintext_core::new_item_id(), item("Unsent", "u"));
    mallory.sync().unwrap();
    mallory.revoke(&kept, "bob").unwrap();
    assert_eq!(creator(&kept).as_deref(), Some("mallory"));
    bob.sync().unwrap();
    assert!(bob.unsendable.contains(&kept));
    assert!(bob.problems.iter().any(|p| p.starts_with("vault Kept isn't listed for you any more")), "{:?}", bob.problems);
    let acct: AccountResponse = bob.call("GET", "/v1/account", NONE).unwrap();
    assert!(!acct.paid.contains(&kept), "{acct:?}");
    assert!(!bob.problems.iter().any(|p| p.contains(&kept.to_string())), "{:?}", bob.problems);
    // Only that warning offers to drop its changes, and dropping them clears it.
    let unsent = |s: &Session<_>| s.problems.iter().filter(|p| p.unsent == Some(kept)).map(|p| p.text.clone()).collect::<Vec<_>>();
    assert!(matches!(&unsent(&bob)[..], [t] if t.contains("Kept isn't listed")), "{:?}", bob.problems);
    assert_eq!(bob.discard_changes(&kept).unwrap(), 1);
    assert!(unsent(&bob).is_empty() && bob.unsendable.is_empty(), "{:?}", bob.problems);
    bob.hidden.get_mut(&kept).unwrap().put(plaintext_core::new_item_id(), item("Unsent", "u"));
    bob.sync().unwrap();
    assert!(bob.unsendable.contains(&kept));
    bob.leave_vault(&kept).unwrap();
    assert!(bob.unsendable.is_empty() && !bob.hidden[&kept].has_changes());
    // Its warning goes too.
    assert!(!bob.problems.iter().any(|p| p.contains("Kept isn't listed")), "{:?}", bob.problems);
    bob.sync().unwrap();
    assert!(!bob.problems.iter().any(|p| p.contains("Kept") || p.contains(&kept.to_string())), "{:?}", bob.problems);

    // Bob removes the creator of a vault but keeps her agent: her device can't see
    // the vault any more, so it counts against bob from then on, not her.
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    alice.create_agent("alice-bot").unwrap().1.unwrap();
    let alices = alice.create_vault("Kept").unwrap();
    alice.share_vault(&alices, "alice-bot", Role::Writer, None).unwrap();
    alice.share_vault(&alices, "bob", Role::Owner, None).unwrap();
    bob.sync().unwrap();
    // Taking it on needs room in bob's account, whether or not he adds someone in
    // the same change (#996).
    exec(&path, "INSERT INTO links(id, creator, blob, expires, views_left) VALUES(x'00', 'bob', zeroblob(5 << 20), 9999999999, 1)");
    let carol_keys = bob.pin_user("carol").unwrap();
    let u = bob.vaults[&alices].revoke(&bob.me(), &["alice"], now()).unwrap();
    let mut r: Roster = serde_json::from_slice(&u.roster.body.0).unwrap();
    r.members.push(Member { username: "carol".into(), sign_pk: carol_keys.sign_pk.clone(), enc_pk: carol_keys.enc_pk.clone(), kem_pk: carol_keys.kem_pk.clone(), role: Role::Reader, expires: None, policy: None });
    let u = RosterUpdate { roster: bob.me().sign_doc("roster", &r), ..u };
    assert_eq!(status(bob.call::<()>("POST", &format!("/v1/vaults/{alices}/roster"), Some(&u))), 507);
    assert_eq!(creator(&alices).as_deref(), Some("alice"));
    assert_eq!(status(bob.revoke(&alices, "alice")), 507);
    assert_eq!(creator(&alices).as_deref(), Some("alice"));
    exec(&path, "DELETE FROM links WHERE id = x'00'");
    bob.revoke(&alices, "alice").unwrap();
    assert_eq!(creator(&alices).as_deref(), Some("bob"));
    let members: String = plaintext_server::open_db(path.to_str().unwrap())
        .unwrap()
        .query_row(&format!("SELECT group_concat(username, ' ' ORDER BY username) FROM members WHERE vault_id = x'{alices}'"), [], |r| r.get(0))
        .unwrap();
    assert_eq!(members, "alice-bot bob");
    let acct: AccountResponse = alice.call("GET", "/v1/account", NONE).unwrap();
    assert!(!acct.paid.contains(&alices) && !acct.vaults.contains(&alices), "{acct:?}");
    alice.sync().unwrap();
    assert!(!alice.problems.iter().any(|p| p.contains(&alices.to_string())), "{:?}", alice.problems);

    // A vault bob pays for only through his agent (as when it was handed to bob-bot)
    // stays his when another owner changes its roster without removing him.
    let through = carol.create_vault("Through").unwrap();
    carol.share_vault(&through, "bob-bot", Role::Owner, None).unwrap();
    exec(&path, &format!("UPDATE vaults SET creator = 'bob' WHERE id = x'{through}'"));
    carol.share_vault(&through, "mallory2", Role::Reader, None).unwrap();
    assert_eq!(creator(&through).as_deref(), Some("bob"));
    let _ = std::fs::remove_file(&path);

    // Without a quota, an openable vault someone handed you costs nothing and isn't
    // named, but one only an agent of yours is in still is.
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (_, mut mallory) = join(Http::new(&url), "mallory", "mallory pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    bob.create_agent("bob-bot").unwrap().1.unwrap();
    let open = mallory.create_vault("Open").unwrap();
    mallory.share_vault(&open, "bob", Role::Owner, None).unwrap();
    mallory.leave_vault(&open).unwrap();
    let gift = mallory.create_vault("Gift").unwrap();
    mallory.share_vault(&gift, "bob-bot", Role::Owner, None).unwrap();
    mallory.leave_vault(&gift).unwrap();
    let acct: AccountResponse = bob.call("GET", "/v1/account", NONE).unwrap();
    assert!(acct.paid.contains(&open) && acct.paid.contains(&gift), "{acct:?}");
    bob.sync().unwrap();
    assert!(bob.vaults.contains_key(&open));
    assert!(!bob.problems.iter().any(|p| p.contains("vault Open") || p.contains(&open.to_string())), "{:?}", bob.problems);
    let named: Vec<_> = bob.problems.iter().filter(|p| p.contains(&gift.to_string())).collect();
    assert!(named.len() == 1 && named[0].contains(&format!("plaintext vault leave {gift}")) && named[0].leave == Some(gift), "{named:?}");
    let _ = std::fs::remove_file(&path);
}

/// A vault's charge moves only to an account with room for it (#996), so nobody
/// stores more than the quota by handing full vaults to a second account. A
/// creator who is still an owner can't walk away from a vault nobody else has
/// room for, by leaving or deleting their account; anyone else who leaves it gets
/// out, and the vault is deleted. An owner who removes the creator takes the vault
/// on, and needs room for it.
#[test]
fn a_vaults_charge_moves_only_to_an_account_with_room() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, quota: Some(400_000), ..Default::default() });
    // The first account is the admin, who can't delete theirs while others use the server.
    join(Http::new(&url), "admin", "admin pw", None, "t");
    let (msk, mut mallory) = join(Http::new(&url), "mallory", "mallory pw", None, "t");
    let (_, mut mallory2) = join(Http::new(&url), "mallory2", "mallory2 pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    let (_, mut carol) = join(Http::new(&url), "carol", "carol pw", None, "t");
    let big = || item("Junk", "x".repeat(250_000).as_str());
    let creator = |v: &Hex| {
        plaintext_server::open_db(path.to_str().unwrap()).unwrap().query_row("SELECT creator FROM vaults WHERE id = ?", [&v.0[..]], |r| r.get::<_, String>(0)).ok()
    };

    // Mallory fills a vault, makes her second account an owner and leaves: it has room.
    let v1 = mallory.create_vault("One").unwrap();
    mallory.put_item(&v1, plaintext_core::new_item_id(), big()).unwrap();
    mallory.share_vault(&v1, "mallory2", Role::Owner, None).unwrap();
    assert!(!mallory.leave_check(&v1).unwrap().may_delete, "her own: leaving it is refused rather than deleting it");
    mallory.leave_vault(&v1).unwrap();
    assert_eq!(creator(&v1).as_deref(), Some("mallory2"));

    // Again with a second full vault: her second account has no room for it, so she
    // can't leave it to nobody, delete her account from under it, or get it to remove her.
    let v2 = mallory.create_vault("Two").unwrap();
    let junk = plaintext_core::new_item_id();
    mallory.put_item(&v2, junk, big()).unwrap();
    mallory.share_vault(&v2, "mallory2", Role::Owner, None).unwrap();
    assert_eq!(status(mallory.leave_vault(&v2)), 409);
    assert!(matches!(mallory.delete_account(&derive("mallory pw", &msk)), Err(Error::Server(409, m)) if m.contains("vault you created")));
    // Nor from a device with no copy of it yet: it opens there too.
    let mut fresh = login(&url, "mallory pw", &msk);
    assert!(!fresh.leave_check(&v2).unwrap().may_delete);
    assert_eq!(status(fresh.leave_vault(&v2)), 409);
    mallory2.sync().unwrap();
    assert_eq!(status(mallory2.revoke(&v2, "mallory")), 507);
    assert_eq!(creator(&v2).as_deref(), Some("mallory"));
    // Once the vault fits, she can.
    mallory.delete_item(&v2, junk).unwrap();
    mallory.leave_vault(&v2).unwrap();
    assert_eq!(creator(&v2).as_deref(), Some("mallory2"));
    mallory.delete_account(&derive("mallory pw", &msk)).unwrap();

    // Her second account was only handed the first vault, so it can always leave
    // it, but bob, who's left in it, has no room for it: it's deleted, and the app
    // said it would be.
    bob.sync().unwrap();
    bob.put_item(&bob.default_vault().unwrap(), plaintext_core::new_item_id(), big()).unwrap();
    mallory2.sync().unwrap();
    mallory2.share_vault(&v1, "bob", Role::Writer, None).unwrap();
    bob.sync().unwrap();
    assert!(bob.vaults.contains_key(&v1));
    assert!(mallory2.leave_check(&v1).unwrap().may_delete);
    mallory2.leave_vault(&v1).unwrap();
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM vaults WHERE id = x'{v1}'")), 0);
    bob.sync().unwrap();
    assert!(!bob.vaults.contains_key(&v1));

    // A creator signed down from owner can get out too: bob has no room for her
    // vault either, so it goes.
    let v3 = carol.create_vault("Three").unwrap();
    carol.put_item(&v3, plaintext_core::new_item_id(), big()).unwrap();
    carol.share_vault(&v3, "bob", Role::Owner, None).unwrap();
    bob.sync().unwrap();
    bob.share_vault(&v3, "carol", Role::Writer, None).unwrap();
    assert_eq!(creator(&v3).as_deref(), Some("carol"));
    carol.sync().unwrap();
    carol.leave_vault(&v3).unwrap();
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM vaults WHERE id = x'{v3}'")), 0);

    // The owner who'd come first has no room, so the vault goes to a writer who has.
    let (_, mut erin) = join(Http::new(&url), "erin", "erin pw", None, "t");
    let (fsk, mut frank) = join(Http::new(&url), "frank", "frank pw", None, "t");
    let v4 = erin.create_vault("Four").unwrap();
    erin.put_item(&v4, plaintext_core::new_item_id(), big()).unwrap();
    erin.share_vault(&v4, "bob", Role::Owner, None).unwrap();
    erin.share_vault(&v4, "frank", Role::Writer, None).unwrap();
    erin.leave_vault(&v4).unwrap();
    assert_eq!(creator(&v4).as_deref(), Some("frank"));
    // Frank was handed it, so deleting his account isn't held up by it: bob has no
    // room for it, so it goes with him.
    frank.sync().unwrap();
    frank.delete_account(&derive("frank pw", &fsk)).unwrap();
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM vaults WHERE id = x'{v4}'")), 0);

    let _ = std::fs::remove_file(&path);
}

/// Who counts as a vault's creator when nobody has room for it (#996): the
/// identity that signed roster v0 while it's a current owner. And a handed payer
/// of several vaults gets only those that fit.
#[test]
fn only_the_vaults_current_creator_owner_is_held_to_it() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, quota: Some(450_000), ..Default::default() });
    join(Http::new(&url), "admin", "admin pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    let big = || item("Junk", "x".repeat(250_000).as_str());
    let creator = |v: &Hex| {
        plaintext_server::open_db(path.to_str().unwrap()).unwrap().query_row("SELECT creator FROM vaults WHERE id = ?", [&v.0[..]], |r| r.get::<_, String>(0)).ok()
    };
    // Bob has no room for any of these vaults.
    bob.sync().unwrap();
    bob.put_item(&bob.default_vault().unwrap(), plaintext_core::new_item_id(), big()).unwrap();

    // The creator is whoever signed the vault's first roster with that identity key,
    // not someone who signed up again under a deleted creator's username: the new
    // gina was only handed the vault, so she can leave it, and it goes.
    let (gsk, mut gina) = join(Http::new(&url), "gina", "gina pw", None, "t");
    let (_, mut hank) = join(Http::new(&url), "hank", "hank pw", None, "t");
    let v5 = gina.create_vault("Five").unwrap();
    gina.put_item(&v5, plaintext_core::new_item_id(), big()).unwrap();
    gina.share_vault(&v5, "hank", Role::Owner, None).unwrap();
    gina.delete_account(&derive("gina pw", &gsk)).unwrap();
    assert_eq!(creator(&v5).as_deref(), Some("hank"));
    let (_, mut gina) = join(Http::new(&url), "gina", "new gina pw", None, "t");
    hank.sync().unwrap();
    hank.verify_fingerprint("gina", &gina.fingerprint("gina").unwrap()).unwrap();
    hank.share_vault(&v5, "gina", Role::Owner, None).unwrap();
    hank.share_vault(&v5, "bob", Role::Writer, None).unwrap();
    hank.leave_vault(&v5).unwrap();
    assert_eq!(creator(&v5).as_deref(), Some("gina"));
    // Her device can't take the vault for her own either, so the app warns her.
    gina.sync().unwrap();
    assert!(gina.leave_check(&v5).unwrap().may_delete);
    gina.leave_vault(&v5).unwrap();
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM vaults WHERE id = x'{v5}'")), 0);

    // A creator who is no longer a member is held to nothing, even while the latest
    // roster still lists her as an owner. Leaving takes her agents out with her and
    // owners can't expire, so the API can't get her there (an agent of hers staying
    // while she's out): the database is set up that way. Then her agent leaves, or
    // she does (her agent being listed lets her), nobody else has room, and the
    // vault goes rather than either of them being refused.
    let (_, mut ivy) = join(Http::new(&url), "ivy", "ivy pw", None, "t");
    let key = ivy.create_agent("ivy-bot").unwrap().0;
    let mut bot = Session::login(Http::new(&url), &derive_agent(&key), "ivy-bot").unwrap();
    for by_agent in [true, false] {
        let v = ivy.create_vault("Six").unwrap();
        ivy.put_item(&v, plaintext_core::new_item_id(), big()).unwrap();
        ivy.share_vault(&v, "bob", Role::Owner, None).unwrap();
        ivy.share_vault(&v, "ivy-bot", Role::Writer, None).unwrap();
        plaintext_server::open_db(path.to_str().unwrap()).unwrap().execute("DELETE FROM members WHERE vault_id = ? AND username = 'ivy'", [&v.0[..]]).unwrap();
        assert_eq!(creator(&v).as_deref(), Some("ivy"));
        if by_agent { bot.leave_vault(&v) } else { ivy.leave_vault(&v) }.unwrap();
        assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM vaults WHERE id = x'{v}'")), 0);
    }

    // A handed payer of two vaults deletes their account, and the one member left has
    // room for only one of them: one moves, the other is deleted, and that member
    // stays within the quota.
    let (_, mut jack) = join(Http::new(&url), "jack", "jack pw", None, "t");
    let (ksk, mut kim) = join(Http::new(&url), "kim", "kim pw", None, "t");
    let (_, mut lena) = join(Http::new(&url), "lena", "lena pw", None, "t");
    let half = || item("Junk", "x".repeat(150_000).as_str());
    let pair = [jack.create_vault("Seven").unwrap(), jack.create_vault("Eight").unwrap()];
    for v in &pair {
        jack.put_item(v, plaintext_core::new_item_id(), half()).unwrap();
        jack.share_vault(v, "kim", Role::Owner, None).unwrap();
        jack.share_vault(v, "lena", Role::Owner, None).unwrap();
        jack.leave_vault(v).unwrap();
        assert_eq!(creator(v).as_deref(), Some("kim"));
    }
    lena.sync().unwrap();
    lena.put_item(&lena.default_vault().unwrap(), plaintext_core::new_item_id(), half()).unwrap();
    kim.sync().unwrap();
    kim.delete_account(&derive("kim pw", &ksk)).unwrap();
    let left: Vec<Option<String>> = pair.iter().filter(|v| count(&path, &format!("SELECT COUNT(*) FROM vaults WHERE id = x'{v}'")) == 1).map(creator).collect();
    assert_eq!(left, [Some("lena".to_string())], "one moved to lena, the other was deleted");
    let acct: AccountResponse = lena.call("GET", "/v1/account", NONE).unwrap();
    assert!(acct.usage <= 450_000, "{}", acct.usage);
    let _ = std::fs::remove_file(&path);
}

/// A creator a co-owner shut out of the vault's key can always walk away from it,
/// and an owner without room for a vault isn't jammed by the expiry of the member
/// it counts against (#996).
#[test]
fn a_shut_out_or_expired_payer_jams_nobody() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, quota: Some(460_000), ..Default::default() });
    join(Http::new(&url), "admin", "admin pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    let (csk, mut carol) = join(Http::new(&url), "carol", "carol pw", None, "t");
    join(Http::new(&url), "dave", "dave pw", None, "t");
    let (esk, mut erin) = join(Http::new(&url), "erin", "erin pw", None, "t");
    let (_, mut frank) = join(Http::new(&url), "frank", "frank pw", None, "t");
    join(Http::new(&url), "gina", "gina pw", None, "t");
    let big = || item("Junk", "x".repeat(250_000).as_str());
    let creator = |v: &Hex| {
        plaintext_server::open_db(path.to_str().unwrap()).unwrap().query_row("SELECT creator FROM vaults WHERE id = ?", [&v.0[..]], |r| r.get::<_, String>(0)).ok()
    };
    let exists = |v: &Hex| count(&path, &format!("SELECT COUNT(*) FROM vaults WHERE id = x'{v}'")) == 1;
    // Bob has no room for any of these vaults.
    bob.sync().unwrap();
    bob.put_item(&bob.default_vault().unwrap(), plaintext_core::new_item_id(), big()).unwrap();

    // The member it counts against expires, and bob can't take the vault on: his
    // syncs and other changes still work, and only removing them on purpose says why
    // it can't be done. Once with the creator, signed down, and once with a writer
    // the vault was handed to. An agent of the creator's that expired too still goes:
    // removing it leaves the vault with her.
    erin.create_agent("erin-bot").unwrap().1.unwrap();
    let handed = frank.create_vault("Handed").unwrap();
    frank.put_item(&handed, plaintext_core::new_item_id(), big()).unwrap();
    frank.share_vault(&handed, "bob", Role::Owner, None).unwrap();
    // Long enough that she's still there when frank leaves, however slow the runner.
    let gina_until = now() + 8;
    frank.share_vault(&handed, "gina", Role::Writer, Some(gina_until)).unwrap();
    frank.leave_vault(&handed).unwrap();
    assert_eq!(creator(&handed).as_deref(), Some("gina"));
    let down = erin.create_vault("Down").unwrap();
    erin.put_item(&down, plaintext_core::new_item_id(), big()).unwrap();
    erin.share_vault(&down, "bob", Role::Owner, None).unwrap();
    erin.share_vault(&down, "erin-bot", Role::Writer, Some(now() + 4)).unwrap();
    bob.sync().unwrap();
    let erin_until = now() + 4;
    bob.share_vault(&down, "erin", Role::Writer, Some(erin_until)).unwrap();
    std::thread::sleep(std::time::Duration::from_secs((gina_until.max(erin_until) + 1).saturating_sub(now())));
    bob.sync().unwrap();
    assert_eq!(creator(&down).as_deref(), Some("erin"));
    assert_eq!(creator(&handed).as_deref(), Some("gina"));
    let listed = |bob: &Session<Http>, v: &Hex, who: &str| bob.vaults[v].roster.as_ref().unwrap().members.iter().any(|m| m.username == who);
    assert!(!listed(&bob, &down, "erin-bot"));
    // Gina expired after the pull that said whether bob can afford her (or bob's clock
    // runs ahead of the server's): the tidy-up still leaves her, and learns why.
    bob.keep.remove(&handed);
    bob.remove_members(&handed, None).unwrap();
    assert!(listed(&bob, &handed, "gina") && bob.keep[&handed] == ["gina"]);
    assert!(!bob.problems.iter().any(|p| p.contains("weren't removed")), "{:?}", bob.problems);
    bob.share_vault(&down, "dave", Role::Reader, None).unwrap();
    bob.revoke(&down, "dave").unwrap();
    for (v, who) in [(down, "erin"), (handed, "gina")] {
        assert!(matches!(bob.revoke(&v, who), Err(Error::Server(507, m)) if m.contains("onto your account")), "{who}");
        assert!(listed(&bob, &v, who));
    }
    // Kept listed, erin got none of the keys made since she expired (removing erin-bot,
    // dave), and bob's syncs name both kept members. Extending her gives her the key.
    for (who, name) in [("erin", "Down"), ("gina", "Handed")] {
        assert!(bob.problems.iter().any(|p| p.contains(&format!("vault {name}: access for {who} expired"))), "{:?}", bob.problems);
    }
    let has_key = |v: &Hex, who: &str| count(&path, &format!("SELECT COUNT(*) FROM vault_keys WHERE vault_id = x'{v}' AND username = '{who}'")) == 1;
    assert!(!has_key(&down, "erin") && has_key(&down, "bob"));
    bob.share_vault(&down, "erin", Role::Writer, Some(now() + 600)).unwrap();
    assert!(has_key(&down, "erin"));
    let mut erin2 = login(&url, "erin pw", &esk);
    erin2.sync().unwrap();
    assert_eq!(erin2.vaults[&down].items().count(), 1);

    // Carol creates and fills a vault, and her co-owner bob changes its key without
    // giving her the new one, or gives her one that doesn't open. She can't make room
    // in it or remove the others, so she isn't held to it: leaving deletes it (bob has
    // no room), and the app says so. So does deleting her account.
    let shut_out = |carol: &mut Session<Http>, bob: &mut Session<Http>, garble: bool| {
        let v = carol.create_vault("Shut out").unwrap();
        carol.put_item(&v, plaintext_core::new_item_id(), big()).unwrap();
        carol.share_vault(&v, "bob", Role::Owner, None).unwrap();
        carol.share_vault(&v, "dave", Role::Reader, None).unwrap();
        bob.sync().unwrap();
        let mut u = bob.vaults[&v].revoke(&bob.me(), &["dave"], now()).unwrap();
        if garble {
            u.keys.iter_mut().filter(|k| k.username == "carol").for_each(|k| k.key.0.iter_mut().for_each(|b| *b ^= 0xff));
        } else {
            u.keys.retain(|k| k.username != "carol");
        }
        bob.post_roster(&v, u).unwrap();
        carol.sync().unwrap();
        v
    };
    for garble in [false, true] {
        let v = shut_out(&mut carol, &mut bob, garble);
        assert!(carol.leave_check(&v).unwrap().may_delete);
        carol.leave_vault(&v).unwrap();
        assert!(!exists(&v));
    }
    // From a device that never opened it, too.
    let v = shut_out(&mut carol, &mut bob, true);
    let mut fresh = login(&url, "carol pw", &csk);
    fresh.sync().unwrap();
    // Even with no record that it's hers (an older client's checkpoint).
    fresh.keyring.creators.remove(&v);
    fresh.delete_account(&derive("carol pw", &csk)).unwrap();
    assert!(!exists(&v));
    let _ = std::fs::remove_file(&path);
}

/// A creator shut out of her vault on a device with no record that it's hers (an
/// older client's checkpoint) still asks for it to be deleted: the server's `paid`
/// says it counts against her (#996).
#[test]
fn a_shut_out_creator_leaves_without_her_creator_record() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, quota: Some(400_000), ..Default::default() });
    join(Http::new(&url), "admin", "admin pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    let (csk, mut carol) = join(Http::new(&url), "carol", "carol pw", None, "t");
    join(Http::new(&url), "dave", "dave pw", None, "t");
    bob.sync().unwrap();
    bob.put_item(&bob.default_vault().unwrap(), plaintext_core::new_item_id(), item("Junk", "x".repeat(250_000).as_str())).unwrap();
    let v = carol.create_vault("Shut out").unwrap();
    carol.put_item(&v, plaintext_core::new_item_id(), item("Junk", "x".repeat(250_000).as_str())).unwrap();
    carol.share_vault(&v, "bob", Role::Owner, None).unwrap();
    carol.share_vault(&v, "dave", Role::Reader, None).unwrap();
    bob.sync().unwrap();
    let mut u = bob.vaults[&v].revoke(&bob.me(), &["dave"], now()).unwrap();
    u.keys.iter_mut().filter(|k| k.username == "carol").for_each(|k| k.key.0.iter_mut().for_each(|b| *b ^= 0xff));
    bob.post_roster(&v, u).unwrap();
    let mut fresh = login(&url, "carol pw", &csk);
    fresh.sync().unwrap();
    fresh.keyring.creators.remove(&v);
    fresh.leave_vault(&v).unwrap();
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM vaults WHERE id = x'{v}'")), 0);
    let _ = std::fs::remove_file(&path);
}

/// On a server with plans but no `PLAINTEXT_QUOTA_MB`, a creator whose device can't
/// open her vault, with only a lapsed member who has no room for it, asks for it to
/// be deleted when she leaves it or deletes her account: others' plans limit
/// storage there (`plans`), though hers doesn't.
#[test]
fn a_shut_out_creator_leaves_on_a_server_with_plans() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (_, admin) = join(Http::new(&url), "admin", "admin pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    let (csk, mut carol) = join(Http::new(&url), "carol", "carol pw", None, "t");
    join(Http::new(&url), "dave", "dave pw", None, "t");
    bob.sync().unwrap();
    // Two vaults of carol's that bob owns too and shuts her out of: her new key doesn't open.
    let mut shut_out = |name| {
        let v = carol.create_vault(name).unwrap();
        carol.put_item(&v, plaintext_core::new_item_id(), item("Note", "n0te")).unwrap();
        carol.share_vault(&v, "bob", Role::Owner, None).unwrap();
        carol.share_vault(&v, "dave", Role::Reader, None).unwrap();
        bob.sync().unwrap();
        let mut u = bob.vaults[&v].revoke(&bob.me(), &["dave"], now()).unwrap();
        u.keys.iter_mut().filter(|k| k.username == "carol").for_each(|k| k.key.0.iter_mut().for_each(|b| *b ^= 0xff));
        bob.post_roster(&v, u).unwrap();
        v
    };
    let (left, deleted) = (shut_out("Left"), shut_out("Deleted"));
    // Bob's plan has lapsed and holds less than either vault, so nobody has room for them.
    let lapsed = Some(Plan { name: "personal".into(), quota: Some(1), until: Some(1) });
    assert_eq!(status(admin.call::<()>("PUT", "/v1/users/bob/plan", Some(&lapsed))), 200);
    carol.sync().unwrap();
    let acct: AccountResponse = carol.call("GET", "/v1/account", NONE).unwrap();
    assert!(acct.quota.is_none() && acct.limited() && acct.paid.contains(&left) && acct.paid.contains(&deleted), "{acct:?}");
    // Without asking for it to be deleted, she's held to it.
    let keep = carol.me().sign_doc("leave", &LeaveVault { vault_id: left, ts: now_ms(), delete: false });
    assert_eq!(status(carol.call::<()>("POST", &format!("/v1/vaults/{left}/leave"), Some(&keep))), 409);
    let exists = |v: &Hex| count(&path, &format!("SELECT COUNT(*) FROM vaults WHERE id = x'{v}'")) == 1;
    carol.leave_vault(&left).unwrap();
    assert!(!exists(&left));
    carol.delete_account(&derive("carol pw", &csk)).unwrap();
    assert!(!exists(&deleted));
    let _ = std::fs::remove_file(&path);
}

/// Leaving a vault on a server without a quota sends just the leave: no pull to
/// check it opens, which a busy vault or a dropped link could fail (#996).
#[test]
fn leaving_without_a_quota_pulls_nothing() {
    let (url, path) = server();
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    let flaky = || Flaky(Http::new(&url), Default::default(), Default::default(), Default::default());
    let (v, w) = (alice.create_vault("Shared").unwrap(), alice.create_vault("Also shared").unwrap());
    for id in [v, w] {
        alice.share_vault(&id, "bob", Role::Owner, None).unwrap();
    }
    let mut a2 = Session::login(flaky(), &derive("alice pw", &ask), "t").unwrap();
    a2.sync().unwrap();
    a2.t.3.set(Some(1));
    a2.leave_vault(&v).unwrap();
    // A restored session, before its first sync, asks the server whether there's a quota.
    let account = Account { id: alice.account.id, account_key: alice.account.account_key.clone() };
    let mut r = Session::restore(flaky(), alice.token.clone(), account, &alice.keyring_snapshot()).unwrap();
    r.t.3.set(Some(2));
    r.leave_vault(&w).unwrap();
    for id in [v, w] {
        assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM members WHERE vault_id = x'{id}' AND username = 'alice'")), 0);
    }
    let _ = std::fs::remove_file(&path);
}

/// Account deletion places the vaults its creator is held to before the ones it was
/// only handed, whatever order their ids come in (#996).
#[test]
fn account_deletion_places_held_vaults_first() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, quota: Some(450_000), ..Default::default() });
    join(Http::new(&url), "admin", "admin pw", None, "t");
    let (hsk, mut hank) = join(Http::new(&url), "hank", "hank pw", None, "t");
    let (_, mut ivy) = join(Http::new(&url), "ivy", "ivy pw", None, "t");
    let (_, mut jill) = join(Http::new(&url), "jill", "jill pw", None, "t");
    let half = || item("Junk", "x".repeat(150_000).as_str());
    let creator = |v: &Hex| {
        plaintext_server::open_db(path.to_str().unwrap()).unwrap().query_row("SELECT creator FROM vaults WHERE id = ?", [&v.0[..]], |r| r.get::<_, String>(0)).ok()
    };
    // Hank creates and owns one vault, and was handed another; ivy, in both, has room
    // for only one of them.
    let own = hank.create_vault("Own").unwrap();
    hank.put_item(&own, plaintext_core::new_item_id(), half()).unwrap();
    hank.share_vault(&own, "ivy", Role::Owner, None).unwrap();
    let handed = jill.create_vault("Handed").unwrap();
    jill.put_item(&handed, plaintext_core::new_item_id(), half()).unwrap();
    jill.share_vault(&handed, "hank", Role::Owner, None).unwrap();
    jill.share_vault(&handed, "ivy", Role::Owner, None).unwrap();
    jill.leave_vault(&handed).unwrap();
    assert_eq!(creator(&handed).as_deref(), Some("hank"));
    ivy.sync().unwrap();
    ivy.put_item(&ivy.default_vault().unwrap(), plaintext_core::new_item_id(), half()).unwrap();
    hank.sync().unwrap();
    hank.delete_account(&derive("hank pw", &hsk)).unwrap();
    assert_eq!(creator(&own).as_deref(), Some("ivy"));
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM vaults WHERE id = x'{handed}'")), 0);
    let _ = std::fs::remove_file(&path);
}

// ---------- Attacks from the 2026-11 security audit, over real HTTP; each must stay fixed ----------

use plaintext_core::api::{Kind, UserInfo, VaultPut};
use plaintext_core::identity::Keyring;

/// A server that lists a vault of its own making in the account (hiding the real ones)
/// and answers for it; pushes to it are kept, not stored.
struct Forge {
    inner: Http,
    id: Hex,
    first: VaultResponse,
    pushed: std::cell::RefCell<Vec<VaultPut>>,
}

impl Transport for Forge {
    fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
        if path.starts_with(&format!("/v1/vaults/{}", self.id)) {
            return Ok(match method {
                "GET" if path.contains("since=0") => (200, serde_json::to_vec(&self.first).unwrap()),
                "GET" => (200, serde_json::to_vec(&VaultResponse { counter: self.first.counter, ..Default::default() }).unwrap()),
                _ => {
                    self.pushed.borrow_mut().push(serde_json::from_slice(&body.unwrap()).unwrap());
                    (204, vec![])
                }
            });
        }
        let (status, bytes) = self.inner.send(method, path, token, body)?;
        if method == "GET" && path == "/v1/account" && status == 200 {
            let mut acct: AccountResponse = serde_json::from_slice(&bytes).unwrap();
            acct.vaults = vec![self.id];
            return Ok((status, serde_json::to_vec(&acct).unwrap()));
        }
        Ok((status, bytes))
    }
    fn host(&self) -> String {
        self.inner.host()
    }
}

#[test]
fn audit_agent_session_trusts_a_vault_the_server_made() {
    let (url, _) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let ci = alice.create_vault("CI").unwrap();
    alice.put_item(&ci, plaintext_core::new_item_id(), item("Deploy token", "real-deploy-token")).unwrap();
    let key = alice.create_agent("ci-bot").unwrap().0;
    alice.share_vault(&ci, "ci-bot", Role::Writer, None).unwrap();

    // The server builds its own "alice" and its own "CI" vault with the real agent as a writer.
    let agent_id: UserInfo = alice.call("GET", "/v1/users/ci-bot", NONE).unwrap();
    let mut fake = Keyring::new("alice");
    fake.pin_identity(&agent_id.identity).unwrap();
    let fm = fake.me();
    let (mut fv, fnv) = Vault::create(&fm, "CI").unwrap();
    let g = fv.grant(&fm, &fake, "ci-bot", Role::Writer, None, None, now()).unwrap();
    fv.apply(&VaultResponse { counter: 1, rosters: vec![g.roster.clone()], ..Default::default() }, &mut fake, now()).unwrap();
    fv.put(plaintext_core::new_item_id(), item("Deploy token", "attacker-deploy-token"));
    let p = fv.push(&fm, now()).unwrap();
    fv.pushed(&p);
    let first = VaultResponse {
        counter: 2,
        manifests: vec![fnv.manifest.clone(), p.manifest.clone()],
        rosters: vec![fnv.roster.clone(), g.roster.clone()],
        key: Some(g.keys[0].key.clone()),
        items: p.upserts.clone(),
        ..Default::default()
    };
    let forge = Forge { inner: Http::new(&url), id: fv.id, first, pushed: Default::default() };

    // Exactly the CLI's agent path (state::open with PLAINTEXT_AGENT_KEY): log in, sync, no local state.
    // The agent knows its owner's real keys from the start, so the look-alike vault is refused.
    let mut agent = Session::login(forge, &derive_agent(&key), "agent").unwrap();
    agent.sync().unwrap();
    assert!(agent.problems.iter().any(|p| p.contains("wasn't updated") && p.contains("alice")), "{:?}", agent.problems);
    assert!(agent.vault("CI").is_err(), "nothing named CI is usable");
    assert!(agent.t.pushed.borrow().is_empty(), "nothing was written to the server's vault");
}

#[test]
fn audit_hidden_default_vault_sends_new_items_to_a_shared_vault() {
    let (url, _) = server();
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    let fam = alice.create_vault("Family").unwrap();
    alice.share_vault(&fam, "bob", Role::Reader, None).unwrap();

    // The server stops listing alice's Personal vault; she adds a login without naming a vault.
    let mut a2 = Session::login(evil(&url), &derive("alice pw", &ask), "laptop").unwrap();
    a2.t.hide.set(Some(personal));
    a2.sync().unwrap();
    assert!(!a2.problems.iter().any(|p| p.leave == Some(personal)), "{:?}", a2.problems);
    // No silent fallback to Family (shared with bob): the user has to pick a vault.
    assert!(matches!(a2.default_vault(), Err(Error::NotFound(_))), "default_vault() picked {:?} (Family: {fam:?})", a2.default_vault());
    bob.sync().unwrap();
    assert_eq!(alice.default_vault().unwrap(), personal);
}

/// A server that answers a directory lookup with an identity of its own.
struct Lookup(Http, &'static str, plaintext_core::api::Signed);

impl Transport for Lookup {
    fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
        if method == "GET" && path == format!("/v1/users/{}", self.1) {
            let u = UserInfo { identity: self.2.clone(), admin: true, disabled: false, invite: None };
            return Ok((200, serde_json::to_vec(&u).unwrap()));
        }
        self.0.send(method, path, token, body)
    }
    fn host(&self) -> String {
        self.0.host()
    }
}

#[test]
fn audit_signup_drops_secret_key_after_creating_the_account() {
    let (url, _) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let liar = Lookup(Http::new(&url), "alice", Keyring::new("alice").identity(Kind::Human, None));
    // The account exists either way, so signup hands back the Secret Key; checking the
    // inviter is a separate step that fails without pinning the server's "alice".
    let (sk, bob) = Session::signup(liar, "bob", "bob pw", Some(&code), "phone").unwrap();
    let mut bob = bob.unwrap();
    assert!(matches!(bob.trust_inviter(&code), Err(Error::Core(plaintext_core::Error::KeyChanged(u))) if u == "alice"));
    assert!(!bob.keyring.contacts.contains_key("alice"), "the server's alice was not pinned");
    login(&url, "bob pw", &sk);
}

/// A server's redirect isn't followed (it could point a request, or a share
/// link's fetch, anywhere), and a silent server times out instead of hanging.
#[test]
fn no_redirects() {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten().take(1) {
            let mut buf = [0u8; 1024];
            let _ = c.read(&mut buf);
            let _ = c.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/admin\r\nContent-Length: 0\r\n\r\n");
        }
    });
    let r = open_link(&Http::new(&url), &Hex([1; 16]), &"00".repeat(32));
    assert!(matches!(r, Err(Error::Server(302, _))), "{r:?}");
}

/// Anyone can share a vault with an agent. It refuses ones its owner didn't
/// sign for, and that refusal mustn't stop it from syncing its owner's vaults.
#[test]
fn a_stranger_s_vault_doesnt_jam_an_agent() {
    let (url, _) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let ci = alice.create_vault("CI").unwrap();
    alice.put_item(&ci, plaintext_core::new_item_id(), item("Deploy token", "real-deploy-token")).unwrap();
    let key = alice.create_agent("ci-bot").unwrap().0;
    alice.share_vault(&ci, "ci-bot", Role::Reader, None).unwrap();
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    let junk = bob.create_vault("CI").unwrap();
    bob.put_item(&junk, plaintext_core::new_item_id(), item("Deploy token", "bobs-token")).unwrap();
    bob.share_vault(&junk, "ci-bot", Role::Writer, None).unwrap();

    let mut agent = Session::login(Http::new(&url), &derive_agent(&key), "agent").unwrap();
    agent.sync().unwrap();
    assert_eq!(agent.one("deploy token", None).unwrap().2.password, "real-deploy-token");
    assert!(agent.problems.iter().any(|p| p.contains("wasn't updated")), "{:?}", agent.problems);
    assert_eq!(agent.vaults.len(), 1, "the stranger's vault isn't listed as usable");
}

/// Server hardening: logins without PLAINTEXT_URL, document sizes, inbox
/// paging, link views, quotas for links and messages, disabled owners' agents,
/// session lifetimes and response headers.
#[test]
fn server_hardening() {
    use plaintext_core::api::Message;
    let (url, path) = server_with(plaintext_server::Config { setup_code: Some("first-run-code".into()), ..Default::default() });
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "t");
    let d = derive("alice pw", &ask);
    let host = url.trim_start_matches("http://").to_string();
    let raw = |method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]| -> (u16, String) {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(&host).unwrap();
        let mut req = format!("{method} {path} HTTP/1.1\r\nconnection: close\r\ncontent-length: {}\r\n", body.len());
        for (k, v) in headers {
            req += &format!("{k}: {v}\r\n");
        }
        s.write_all(format!("{req}\r\n").as_bytes()).unwrap();
        s.write_all(body).unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        (resp[9..12].parse().unwrap(), resp)
    };
    let json = [("content-type", "application/json")];

    // Without PLAINTEXT_URL, only logins signed for this machine work: a look-alike
    // server can't relay one by naming itself in the Host header.
    for name in ["vault.examp1e.com", "localhost.examp1e.com"] {
        let relayed = serde_json::to_vec(&plaintext_core::login_request(&d, now_ms(), "t", name)).unwrap();
        let (st, _) = raw("POST", "/v1/login", &[json[0], ("host", name)], &relayed);
        assert_eq!(st, 403, "{name}");
    }
    let local = format!("localhost:{}", host.rsplit(':').next().unwrap());
    let ok = serde_json::to_vec(&plaintext_core::login_request(&d, login_ms(), "t", &local)).unwrap();
    assert_eq!(raw("POST", "/v1/login", &[json[0], ("host", &local)], &ok).0, 200);

    // Every response says not to cache it; HEAD doesn't use up a link's view.
    let (_, info) = raw("GET", "/v1/info", &[], b"");
    assert!(info.to_ascii_lowercase().contains("cache-control: no-store"), "{info}");
    let link = alice.create_link(LINK_PAGE, &url, &item("Door", "4711"), now() + 600, Some(1)).unwrap();
    let lid = link.split('#').nth(1).unwrap().rsplit('/').nth(1).unwrap().to_string();
    assert_eq!(raw("HEAD", &format!("/v1/links/{lid}"), &[], b"").0, 405);
    assert_eq!(raw("GET", &format!("/v1/links/{lid}"), &[], b"").0, 200);
    assert_eq!(raw("GET", &format!("/v1/links/{lid}"), &[], b"").0, 404, "one view");
    assert_eq!(count(&path, "SELECT COUNT(*) FROM links"), 0, "used up links go right away");

    // Signed documents are capped as a whole, not just their sealed part.
    let code = alice.invite().unwrap();
    let (bsk, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "t");
    let me = bob.me();
    alice.pin_user("bob").unwrap();
    bob.pin_user("alice").unwrap();
    let msg = plaintext_core::send(&me, &bob.keyring, "alice", &Content::Request("hi".into()), None).unwrap();
    let mut padded: serde_json::Value = serde_json::from_slice(&msg.body.0).unwrap();
    padded["pad"] = "A".repeat(1_480_000).into();
    assert_eq!(status(bob.call::<()>("POST", "/v1/messages", Some(&me.sign_doc("message", &padded)))), 400);
    let (_, mut carol) = {
        let code = alice.invite().unwrap();
        join(Http::new(&url), "carol", "carol pw", Some(&code), "t")
    };
    let (_, mut agent) = plaintext_core::create_agent(&mut carol.keyring, "carol-bot").unwrap();
    let am = agent.keyring.me();
    let id = serde_json::json!({ "username": "carol-bot", "kind": "agent", "owner": "carol", "sign_pk": am.sign_pk(), "enc_pk": am.enc_pk(), "kem_pk": am.kem_pk(), "pad": "A".repeat(6000) });
    agent.request.identity = am.sign_doc("identity", &id);
    assert_eq!(status(carol.call::<()>("POST", "/v1/agents", Some(&agent.request))), 400, "identity too large");
    // A keyring pinning 1000 contacts, each with an ML-KEM key, still saves.
    let cm = carol.me();
    let c = plaintext_core::identity::Contact { sign_pk: cm.sign_pk(), enc_pk: cm.enc_pk(), kem_pk: cm.kem_pk(), verified: false };
    (0..1000).for_each(|i| drop(carol.keyring.contacts.insert(format!("pad{i}"), c.clone())));
    carol.keyring_dirty = true;
    carol.save_keyring().unwrap();
    assert!(count(&path, "SELECT length(keyring) FROM accounts WHERE username = 'carol'") > 1 << 20);
    carol.keyring.contacts.retain(|n, _| !n.starts_with("pad"));
    carol.keyring_dirty = true;
    carol.save_keyring().unwrap();
    // Rosters: no duplicates, at most 1000 members.
    for n in [2, 1001] {
        let (_, mut nv) = plaintext_core::Vault::create(&bob.me(), "x").unwrap();
        let mut r: Roster = serde_json::from_slice(&nv.roster.body.0).unwrap();
        let me = r.members[0].clone();
        r.members = vec![me.clone(); n];
        if n > 2 {
            // Different names, so this is the member cap rather than the duplicate check.
            r.members.iter_mut().enumerate().skip(1).for_each(|(i, m)| m.username = format!("user{i}"));
        }
        nv.roster = bob.me().sign_doc("roster", &r);
        let err = bob.call::<()>("POST", "/v1/vaults", Some(&nv)).unwrap_err();
        assert!(matches!(&err, Error::Server(400, m) if m.contains("up to 1000 different members")), "{err}");
    }

    // A large inbox comes in pages, oldest first; deleting them brings the rest.
    for _ in 0..20 {
        bob.send("alice", &Content::Request("A".repeat(1_000_000)), None).unwrap();
    }
    let mut seen = 0;
    loop {
        let page: Vec<Signed> = alice.call("GET", "/v1/messages", NONE).unwrap();
        if page.is_empty() {
            break;
        }
        assert!(page.len() < 20, "{}", page.len());
        for s in &page {
            alice.delete_message(&serde_json::from_slice::<Message>(&s.body.0).unwrap().id).unwrap();
        }
        seen += page.len();
    }
    assert_eq!(seen, 20);

    let bob_ci = bob.create_agent("bob-ci").unwrap().0;

    // Disabling a person disables their agents, whose keys they still hold.
    let key = carol.create_agent("carol-ci").unwrap().0;
    let ci = Session::login(Http::new(&url), &derive_agent(&key), "ci").unwrap();
    alice.disable_user("carol").unwrap();
    assert_eq!(status(ci.sessions()), 401);
    assert_eq!(status(Session::login(Http::new(&url), &derive_agent(&key), "ci")), 401);

    // Sessions end on the server: a login may ask for less than 30 days.
    let mut short = plaintext_core::login_request(&d, login_ms(), "t", &host);
    // 3 s, not 1: expiry is in whole seconds, so a 1 s session can lapse before
    // the first check on a slow runner.
    short.ttl = Some(3);
    let token = call::<_, LoginResponse>(&Http::new(&url), "POST", "/v1/login", None, Some(&short)).unwrap().token;
    assert_eq!(status(call::<_, AccountResponse>(&Http::new(&url), "GET", "/v1/account", Some(&token), NONE)), 200);
    // Its expiry is 3 s out; move it into the past rather than wait for it.
    let newest = "rowid = (SELECT MAX(rowid) FROM sessions)";
    let left = count(&path, &format!("SELECT expires - unixepoch() FROM sessions WHERE {newest}"));
    assert!((0..=3).contains(&left), "{left}");
    exec(&path, &format!("UPDATE sessions SET expires = unixepoch() - 1 WHERE {newest}"));
    assert_eq!(status(call::<_, AccountResponse>(&Http::new(&url), "GET", "/v1/account", Some(&token), NONE)), 401);

    // Links and messages count against the sender's quota.
    let url = server_at(&path, plaintext_server::Config { setup_code: Some("first-run-code".into()), quota: Some(512 << 10), ..Default::default() });
    let mut bob = login(&url, "bob pw", &bsk);
    let err = bob.send("alice", &Content::Request("A".repeat(1_000_000)), None).unwrap_err();
    assert!(matches!(&err, Error::Server(507, m) if m.contains("out of storage")), "{err}");
    let big = Item { notes: "n".repeat(900_000), ..item("Big", "b") };
    assert_eq!(status(bob.create_link(LINK_PAGE, &url, &big, now() + 600, None)), 507);
    bob.send("alice", &Content::Request("small".into()), None).unwrap();
    // An agent's links count against its owner; a sender can take back an unread message.
    let msg = plaintext_core::send(&bob.me(), &bob.keyring, "alice", &Content::Request("A".repeat(250_000)), None).unwrap();
    bob.call::<()>("POST", "/v1/messages", Some(&msg)).unwrap();
    let ci = Session::login(Http::new(&url), &derive_agent(&bob_ci), "ci").unwrap();
    let mid = Item { notes: "n".repeat(200_000), ..item("Mid", "m") };
    assert_eq!(status(ci.create_link(LINK_PAGE, &url, &mid, now() + 600, None)), 507);
    bob.delete_message(&serde_json::from_slice::<Message>(&msg.body.0).unwrap().id).unwrap();
    ci.create_link(LINK_PAGE, &url, &mid, now() + 600, None).unwrap();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_reader_s_writes_are_refused_not_kept_on_the_device() {
    let (url, _) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Flaky(Http::new(&url), Default::default(), Default::default(), Default::default()), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    let fam = alice.create_vault("Family").unwrap();
    let nid = plaintext_core::new_item_id();
    alice.put_item(&fam, nid, item("Netflix", "n3tfl1x-pass")).unwrap();
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    bob.sync().unwrap();
    bob.put_item(&fam, plaintext_core::new_item_id(), item("Bob's", "while-a-writer")).unwrap();

    // Alice makes bob a reader; his device still thinks he's a writer.
    alice.share_vault(&fam, "bob", Role::Reader, None).unwrap();
    let read_only = |r: Result<()>| matches!(r, Err(Error::Core(plaintext_core::Error::ReadOnly)));
    assert!(read_only(bob.put_item(&fam, plaintext_core::new_item_id(), item("Disney", "d1sney"))));
    assert!(read_only(bob.put_item(&fam, nid, item("Netflix", "changed"))));
    assert!(read_only(bob.delete_item(&fam, nid)));
    // The roster that refused him stays: offline, he's still told so.
    bob.t.1.set(true);
    assert!(read_only(bob.put_item(&fam, nid, item("Netflix", "offline"))));
    bob.t.1.set(false);
    let mut meta = bob.vaults[&fam].meta.clone();
    meta.name = "Bob's now".into();
    assert!(read_only(bob.rename_vault(&fam, meta)));
    let imp = |name: &str| import::Imported { name: name.into(), items: vec![(item("Imported", "i"), vec![], plaintext_core::new_item_id())], handed: false };
    assert!(read_only(bob.import(vec![imp("")], Some(fam)).map(drop)));
    let v = &bob.vaults[&fam];
    assert!(!v.has_changes(), "nothing is left waiting on bob's device");
    assert_eq!(v.items().count(), 2);
    assert_eq!(v.get(&nid).unwrap().password, "n3tfl1x-pass");
    assert_eq!(v.meta.name, "Family");
    assert!(read_only(bob.writable(&fam)));

    // A vault he made but shared isn't his for imports (any writer could have renamed it to
    // the name the file uses), even once he only reads it: the import makes a vault of its own.
    let his = bob.create_vault("Bob's").unwrap();
    bob.share_vault(&his, "alice", Role::Owner, None).unwrap();
    alice.sync().unwrap();
    alice.share_vault(&his, "bob", Role::Reader, None).unwrap();
    let before = bob.vaults.len();
    bob.import(vec![imp("New one"), imp("bob's")], None).unwrap();
    assert_eq!(bob.vaults.len(), before + 2, "a new vault for each name");
    assert!(!bob.vaults[&his].has_changes() && bob.vaults[&his].items().count() == 0);

    // A writer again, he can.
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    bob.delete_item(&fam, nid).unwrap();
    alice.sync().unwrap();
    assert!(alice.vaults[&fam].get(&nid).is_none());

    // Offline, an edit waits on the device and goes out with the next sync...
    let offline = |bob: &mut Session<Flaky>, title: &str| {
        bob.t.1.set(true);
        assert!(matches!(bob.put_item(&fam, plaintext_core::new_item_id(), item(title, "o")), Err(Error::Network(_))));
        bob.t.1.set(false);
        assert!(bob.vaults[&fam].has_changes());
    };
    offline(&mut bob, "Offline");
    bob.sync().unwrap();
    alice.sync().unwrap();
    assert_eq!(alice.vaults[&fam].items().filter(|(_, i)| i.title == "Offline").count(), 1);
    // ...but if he's made a reader meanwhile, every sync says it can't be sent.
    offline(&mut bob, "Too late");
    alice.share_vault(&fam, "bob", Role::Reader, None).unwrap();
    bob.sync().unwrap();
    assert!(bob.problems.iter().any(|p| p.contains("only read")), "{:?}", bob.problems);
    // Offline as a known reader, he's told so, not that his edit is waiting.
    bob.t.1.set(true);
    assert!(read_only(bob.put_item(&fam, plaintext_core::new_item_id(), item("Refused", "r"))));
    assert!(read_only(bob.writable(&fam)));
    // An offline writer may go ahead (import saves for the next sync).
    bob.t.1.set(false);
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    bob.sync().unwrap();
    bob.t.1.set(true);
    bob.writable(&fam).unwrap();
    bob.t.1.set(false);

    // He can drop what he can't send: an edit, a delete and a rename.
    let (keep, gone) = (plaintext_core::new_item_id(), plaintext_core::new_item_id());
    bob.put_item(&fam, keep, item("Keep", "k")).unwrap();
    bob.put_item(&fam, gone, item("Gone?", "g")).unwrap();
    bob.t.1.set(true);
    assert!(matches!(bob.put_item(&fam, keep, item("Keep", "edited offline")), Err(Error::Network(_))));
    assert!(matches!(bob.delete_item(&fam, gone), Err(Error::Network(_))));
    let mut meta = bob.vaults[&fam].meta.clone();
    meta.name = "Renamed offline".into();
    assert!(matches!(bob.rename_vault(&fam, meta), Err(Error::Network(_))));
    bob.t.1.set(false);
    alice.share_vault(&fam, "bob", Role::Reader, None).unwrap();
    bob.sync().unwrap();
    // The apps show problems as they are: no CLI command in them, the id goes in a list.
    assert!(bob.problems.iter().any(|p| p.ends_with("this device's changes to it can't be sent")), "{:?}", bob.problems);
    assert_eq!(bob.unsendable, [fam]);
    assert!(bob.problems.iter().any(|p| p.unsent == Some(fam) && p.ends_with("this device's changes to it can't be sent")), "{:?}", bob.problems);
    // What `vault reset` lists before dropping anything.
    let v = &bob.vaults[&fam];
    assert_eq!(v.changed().map(|(_, i)| i.title.as_str()).collect::<Vec<_>>(), ["Keep"]);
    assert_eq!((v.deleted(), v.meta_changed()), (1, true));
    assert_eq!(bob.vault(&fam.to_string()).unwrap(), fam);
    // The fresh download must be the version his device verified, not an older one.
    let from_scratch = format!("/v1/vaults/{fam}?since=0&latest=true");
    let old = bob.t.0.send("GET", &from_scratch, Some(&bob.token), None).unwrap().1;
    alice.put_item(&fam, plaintext_core::new_item_id(), item("Newer", "n")).unwrap();
    *bob.t.2.borrow_mut() = Some((from_scratch, old));
    let rollback = bob.discard_changes(&fam);
    assert!(matches!(rollback, Err(Error::Core(plaintext_core::Error::Rollback))), "{rollback:?}");
    *bob.t.2.borrow_mut() = None;
    assert_eq!(bob.vaults[&fam].changes(), 3);
    // A download that fails drops nothing.
    bob.t.1.set(true);
    assert!(matches!(bob.discard_changes(&fam), Err(Error::Network(_))));
    bob.t.1.set(false);
    assert_eq!(bob.vaults[&fam].changes(), 3);
    // The apps act on an earlier sync's warning: their drop asks the server
    // first, so offline, or made a writer again since, it drops nothing.
    assert!(!bob.unsendable_changes(&fam).unwrap().1);
    bob.t.1.set(true);
    assert!(matches!(bob.discard_unsendable(&fam), Err(Error::Network(_))));
    bob.t.1.set(false);
    // Made a writer between the drop's two downloads, the first still saying he
    // may only read: a promotion leaves the head as it was, only the roster changes.
    let pull = format!("/v1/vaults/{fam}?{}", bob.vaults[&fam].pull_query(None).unwrap());
    let as_reader = bob.t.0.send("GET", &pull, Some(&bob.token), None).unwrap().1;
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    *bob.t.2.borrow_mut() = Some((pull, as_reader));
    let raced = bob.discard_unsendable(&fam);
    assert!(matches!(raced, Err(Error::Refused(_))), "{raced:?}");
    *bob.t.2.borrow_mut() = None;
    assert_eq!(bob.vaults[&fam].changes(), 3);
    assert_eq!(bob.unsendable.len(), 1, "its warning stays");
    assert!(matches!(bob.discard_unsendable(&fam), Err(Error::Refused(_))));
    assert!(matches!(bob.unsendable_changes(&fam), Err(Error::Refused(_))), "the drop's pull brought the new roster");
    assert_eq!(bob.vaults[&fam].changes(), 3);
    alice.share_vault(&fam, "bob", Role::Reader, None).unwrap();
    // A problem reported after it (as the apps add their own) stays.
    bob.problems.push("later".into());
    let warnings = bob.problems.len();
    assert_eq!(bob.discard_changes(&fam).unwrap(), 3);
    assert_eq!(bob.problems.last().map(|p| &p.text[..]), Some("later"));
    // Its warning goes with the changes, so the apps stop showing it before the next sync.
    assert!(bob.unsendable.is_empty());
    assert_eq!(bob.problems.len(), warnings - 1, "{:?}", bob.problems);
    assert!(!bob.problems.iter().any(|p| p.ends_with("can't be sent")), "{:?}", bob.problems);
    // Nothing left to drop (say, another app's discard got there first): its warning still goes.
    bob.problems.push(Problem { unsent: Some(fam), .."stale".into() });
    bob.unsendable.push(fam);
    assert_eq!(bob.discard_changes(&fam).unwrap(), 0);
    assert!(bob.unsendable.is_empty() && bob.problems.last().map(|p| &p.text[..]) == Some("later"), "{:?}", bob.problems);
    let v = &bob.vaults[&fam];
    assert_eq!(v.get(&keep).unwrap().password, "k");
    assert!(v.get(&gone).is_some());
    assert_eq!(v.meta.name, "Family");
    assert_eq!(v.items().count(), alice.vaults[&fam].items().count());
    bob.sync().unwrap();
    assert!(bob.problems.is_empty(), "{:?}", bob.problems);

    // Made a writer again, what he pushes keeps every item as the server has it.
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    bob.put_item(&fam, plaintext_core::new_item_id(), item("Later", "l")).unwrap();
    alice.sync().unwrap();
    let v = &alice.vaults[&fam];
    assert_eq!(v.get(&keep).unwrap().password, "k");
    assert!(v.get(&gone).is_some());
    assert!(v.items().any(|(_, i)| i.title == "Later"));
}

#[test]
fn an_edit_or_delete_keeps_another_device_s_newer_change() {
    let (url, _) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    let fam = alice.create_vault("Family").unwrap();
    let (n, d) = (plaintext_core::new_item_id(), plaintext_core::new_item_id());
    alice.put_item(&fam, n, item("Netflix", "v1")).unwrap();
    alice.put_item(&fam, d, item("Disney", "v1")).unwrap();
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    bob.sync().unwrap();

    // Alice edits an item; bob, who hasn't seen that, edits it too...
    alice.put_item(&fam, n, item("Netflix", "alice-v2")).unwrap();
    bob.put_item(&fam, n, item("Netflix", "bob-v2")).unwrap();
    // ...and deletes one she has just edited.
    alice.put_item(&fam, d, item("Disney", "alice-v2")).unwrap();
    bob.delete_item(&fam, d).unwrap();
    alice.sync().unwrap();
    let v = &alice.vaults[&fam];
    let mut netflix: Vec<_> = v.items().filter(|(_, i)| i.title.starts_with("Netflix")).map(|(_, i)| i.password.as_str()).collect();
    netflix.sort();
    assert_eq!(v.get(&d).map(|i| i.password.as_str()), Some("alice-v2"), "alice's edit brings Disney back");
    assert_eq!(netflix, ["alice-v2", "bob-v2"], "alice's edit is kept as a conflict copy");
}

/// A queued delete taken back (`Vault::take_back`) after a pull brought a key
/// rotation: this device's blob of the item is stale, so the item goes back as a
/// change, and later pulls still work.
#[test]
fn a_delete_taken_back_after_a_key_rotation() {
    let (url, _) = server();
    let (sk, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, _bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    let fam = alice.create_vault("Family").unwrap();
    let (n, d) = (plaintext_core::new_item_id(), plaintext_core::new_item_id());
    alice.put_item(&fam, n, item("Netflix", "v1")).unwrap();
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    let mut tablet = login(&url, "alice pw", &sk);
    tablet.sync().unwrap();

    let before = Vault::restore(&alice.account, fam, &alice.vaults[&fam].snapshot(&alice.account)).unwrap();
    alice.vaults.get_mut(&fam).unwrap().delete(n);
    tablet.revoke(&fam, "bob").unwrap();
    alice.pull(&fam).unwrap();
    assert!(alice.vaults.get_mut(&fam).unwrap().take_back(n, &before));
    assert!(alice.vaults[&fam].has_changes(), "goes back as a change");
    tablet.put_item(&fam, d, item("Disney", "v1")).unwrap();
    alice.pull(&fam).unwrap();
    alice.sync().unwrap();
    assert!(!alice.vaults[&fam].has_changes());
    tablet.sync().unwrap();
    assert_eq!(tablet.vaults[&fam].get(&n).map(|i| i.password.as_str()), Some("v1"));
}

#[test]
fn a_vault_no_longer_listed_can_drop_its_unsent_changes() {
    let (url, path) = server();
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Flaky(Http::new(&url), Default::default(), Default::default(), Default::default()), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    let fam = alice.create_vault("Family").unwrap();
    let (nid, did) = (plaintext_core::new_item_id(), plaintext_core::new_item_id());
    alice.put_item(&fam, nid, item("Netflix", "n3tfl1x-pass")).unwrap();
    alice.put_item(&fam, did, item("Disney", "d1sney")).unwrap();
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    bob.sync().unwrap();

    // Offline, bob edits, deletes and adds; meanwhile alice removes him.
    bob.t.1.set(true);
    let offline = |r: Result<()>| assert!(matches!(r, Err(Error::Network(_))), "{r:?}");
    offline(bob.put_item(&fam, nid, item("Netflix", "edited offline")));
    offline(bob.delete_item(&fam, did));
    offline(bob.put_item(&fam, plaintext_core::new_item_id(), item("Offline", "o")));
    bob.t.1.set(false);
    alice.revoke(&fam, "bob").unwrap();
    bob.sync().unwrap();
    assert!(bob.hidden.contains_key(&fam) && !bob.vaults.contains_key(&fam));
    // The CLI turns `unsendable` into its `vault reset` hint.
    let warned = |s: &Session<Flaky>| s.unsendable == [fam] && s.problems.iter().any(|p| p.unsent == Some(fam) && p.contains("Family isn't listed"));
    assert!(warned(&bob), "{:?}", bob.problems);
    bob.sync().unwrap();
    assert!(warned(&bob), "every sync says so");
    // Only the reset looks among vaults the server stopped listing.
    assert!(bob.vault("Family").is_err());
    assert_eq!(bob.vault_or_hidden(&fam.to_string()[..8]).unwrap(), fam);
    assert_eq!(bob.vault_or_hidden("family").unwrap(), fam);
    assert_eq!(bob.vault_or_hidden(&fam.to_string()).unwrap(), fam);
    // The apps' drop asks the server first: offline, or shared again since, it drops nothing.
    assert!(bob.unsendable_changes(&fam).unwrap().1);
    bob.t.1.set(true);
    assert!(matches!(bob.discard_unsendable(&fam), Err(Error::Network(_))));
    bob.t.1.set(false);
    alice.share_vault(&fam, "bob", Role::Reader, None).unwrap();
    assert!(matches!(bob.discard_unsendable(&fam), Err(Error::Refused(_))));
    assert_eq!(bob.hidden[&fam].changes(), 3);
    alice.revoke(&fam, "bob").unwrap();
    assert_eq!(bob.discard_unsendable(&fam).unwrap(), 3);
    assert!(bob.unsendable.is_empty() && bob.problems.is_empty(), "{:?}", bob.problems);
    assert_eq!(bob.discard_changes(&fam).unwrap(), 0);
    bob.sync().unwrap();
    assert!(bob.problems.is_empty(), "{:?}", bob.problems);
    assert!(bob.hidden[&fam].counter > 0, "the rollback guard stays");

    // Shared again, he gets the vault as the server has it; nothing he dropped reaches alice.
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    bob.sync().unwrap();
    assert!(bob.problems.is_empty(), "{:?}", bob.problems);
    let v = &bob.vaults[&fam];
    assert_eq!(v.get(&nid).unwrap().password, "n3tfl1x-pass");
    assert!(v.get(&did).is_some());
    assert_eq!(v.items().count(), 2);
    bob.put_item(&fam, plaintext_core::new_item_id(), item("Later", "l")).unwrap();
    alice.sync().unwrap();
    let v = &alice.vaults[&fam];
    assert_eq!(v.get(&nid).unwrap().password, "n3tfl1x-pass");
    assert!(v.get(&did).is_some());
    assert!(v.items().any(|(_, i)| i.title == "Later") && !v.items().any(|(_, i)| i.title == "Offline"));

    // A vault the server merely hides (no new key, nothing resent) comes back
    // whole after a reset, and still can't be swapped for an older copy.
    let mut a2 = Session::login(evil(&url), &derive("alice pw", &ask), "tablet").unwrap();
    a2.sync().unwrap();
    let old = a2.t.inner.send("GET", &format!("/v1/vaults/{fam}?since=0&latest=true"), Some(&a2.token), None).unwrap().1;
    alice.put_item(&fam, nid, item("Netflix", "newer")).unwrap();
    a2.sync().unwrap();
    a2.t.hide.set(Some(fam));
    a2.sync().unwrap();
    let hidden = a2.hidden.get_mut(&fam).unwrap();
    hidden.put(nid, item("Netflix", "dropped"));
    hidden.delete(did);
    a2.sync().unwrap();
    assert!(a2.problems.iter().any(|p| p.contains("isn't listed")), "{:?}", a2.problems);
    assert_eq!(a2.discard_changes(&fam).unwrap(), 2);
    a2.t.hide.set(None);
    *a2.t.replay.borrow_mut() = Some((format!("/v1/vaults/{fam}?"), old));
    for _ in 0..2 {
        a2.sync().unwrap();
        assert!(a2.problems.iter().any(|p| p.contains("older or different copy")), "{:?}", a2.problems);
        assert!(!a2.vaults.contains_key(&fam) && a2.hidden[&fam].counter > 0, "the guard survives a refused copy");
    }
    *a2.t.replay.borrow_mut() = None;
    a2.sync().unwrap();
    assert!(a2.problems.is_empty(), "{:?}", a2.problems);
    let (mine, theirs) = (&a2.vaults[&fam], &alice.vaults[&fam]);
    assert_eq!(mine.get(&nid).unwrap().password, "newer");
    assert!(mine.get(&did).is_some());
    assert_eq!(mine.items().count(), theirs.items().count());
    assert!(mine.same_head(theirs));
    let _ = std::fs::remove_file(&path);
}


/// A refused change is undone without undoing the pull that refused it: what
/// that pull verified (the rollback guard) stays, with no second pull to put it
/// back (#1067), so a server can't then pass off an older head.
#[test]
fn a_refused_change_keeps_what_its_pull_verified() {
    let (url, path) = server();
    let dir = testdir::dir().join(format!("plaintext-local-{}", hex::encode(plaintext_core::crypto::random::<8>())));
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Flaky(Http::new(&url), Default::default(), Default::default(), Default::default()), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    let fam = alice.create_vault("Family").unwrap();
    let (nid, did) = (plaintext_core::new_item_id(), plaintext_core::new_item_id());
    alice.put_item(&fam, nid, item("Netflix", "n3tfl1x-pass")).unwrap();
    alice.put_item(&fam, did, item("Disney", "d1sney")).unwrap();
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    bob.sync().unwrap();
    alice.share_vault(&fam, "bob", Role::Reader, None).unwrap();

    let read_only = |r: Result<()>| matches!(r, Err(Error::Core(plaintext_core::Error::ReadOnly)));
    let mut meta = alice.vaults[&fam].meta.clone();
    for (n, what) in ["edit", "delete", "rename"].into_iter().enumerate() {
        // Alice changes the same thing meanwhile, so the pull moves the head on.
        alice.put_item(&fam, nid, item("Netflix", &format!("newer {n}"))).unwrap();
        alice.put_item(&fam, did, item("Disney", &format!("newer {n}"))).unwrap();
        meta.name = format!("Family {n}");
        alice.rename_vault(&fam, meta.clone()).unwrap();
        let old = bob.vaults[&fam].counter;
        // The pull gets through; nothing after it does.
        bob.t.3.set(Some(1));
        let refused = match what {
            "edit" => bob.put_item(&fam, nid, item("Netflix", "bob's")),
            "delete" => bob.delete_item(&fam, did),
            _ => {
                let mut m = bob.vaults[&fam].meta.clone();
                m.name = "Bob's".into();
                bob.rename_vault(&fam, m)
            }
        };
        assert!(read_only(refused), "{what}");
        bob.t.3.set(None);
        let (v, theirs) = (&bob.vaults[&fam], &alice.vaults[&fam]);
        assert!(v.counter > old && v.same_head(theirs), "{what}: the guard stays at the head the pull verified");
        assert!(!v.has_changes(), "{what}");
        assert_eq!(v.get(&nid).unwrap().password, format!("newer {n}"), "{what}");
        assert_eq!(v.get(&did).unwrap().password, format!("newer {n}"), "{what}");
        assert_eq!(v.meta.name, format!("Family {n}"), "{what}");
        assert_eq!(v.items().count(), 2, "{what}: no conflict copy");
    }

    // What's saved on the device carries it.
    bob.save_local(&dir).unwrap();
    let account = plaintext_core::Account { id: bob.account.id, account_key: bob.account.account_key.clone() };
    let off = Session::offline(Http::new("http://127.0.0.1:9"), bob.token.clone(), account, &dir).unwrap();
    assert!(off.vaults[&fam].same_head(&alice.vaults[&fam]));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_file(&path);
}

/// A transport whose network can be switched off (now, or after a number of
/// requests), or a GET answered with an old reply.
struct Flaky(Http, std::cell::Cell<bool>, std::cell::RefCell<Option<(String, Vec<u8>)>>, std::cell::Cell<Option<u32>>);

impl Transport for Flaky {
    fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
        let left = self.3.get();
        self.3.set(left.map(|n| n.saturating_sub(1)));
        if self.1.get() || left == Some(0) {
            return Err(Error::Network("offline".into()));
        }
        if let Some((p, bytes)) = &*self.2.borrow()
            && method == "GET"
            && path == p
        {
            return Ok((200, bytes.clone()));
        }
        self.0.send(method, path, token, body)
    }
    fn host(&self) -> String {
        self.0.host()
    }
}

#[test]
fn restored_session_catches_up_with_the_keyring() {
    let (url, _db) = server_with(Default::default());
    let (sk, a) = join(Http::new(&url), "alice", "pw", None, "a");
    let old = a.keyring_snapshot();
    // Another device changes the keyring meanwhile.
    login(&url, "pw", &sk).invite().unwrap();
    let account = Account { id: a.account.id, account_key: a.account.account_key.clone() };
    let mut r = Session::restore(Http::new(&url), a.token.clone(), account, &old).unwrap();
    assert!(r.keyring.invites.is_empty(), "opened from this device's copy, offline");
    r.sync().unwrap();
    assert_eq!(r.keyring.invites.len(), 1);
    let bad = Account { id: a.account.id, account_key: zeroize::Zeroizing::new([7; 32]) };
    assert!(Session::restore(Http::new(&url), a.token.clone(), bad, &old).is_err());
}

#[test]
fn restored_session_pushes_pins_it_never_sent() {
    let (url, _db) = server_with(Default::default());
    let (sk, a) = join(Http::new(&url), "alice", "pw", None, "a");
    // This device pulled its vault and made a pin, and neither reached the server: its keyring counter is still 0.
    let id = a.call::<AccountResponse>("GET", "/v1/account", NONE).unwrap().vaults[0];
    let mut a = a;
    a.vaults.insert(id, Vault::new(id));
    block_on(a.pull_async(&id)).unwrap();
    a.keyring.new_invite();
    assert_eq!(a.call::<AccountResponse>("GET", "/v1/account", NONE).unwrap().keyring_counter, 0);
    // Picked up again as the browser extension does: the keyring and the vault from this device.
    let account = Account { id: a.account.id, account_key: a.account.account_key.clone() };
    let mut r = Session::restore(Http::new(&url), a.token.clone(), account, &a.keyring_snapshot()).unwrap();
    r.vaults.insert(id, Vault::restore(&r.account, id, &a.vaults[&id].snapshot(&a.account)).unwrap());
    r.sync().unwrap();
    assert_eq!(login(&url, "pw", &sk).keyring.invites.len(), 1, "the restored pin reached the server");
}

#[test]
fn restored_session_saves_its_keyring_before_any_sync() {
    let (url, _db) = server_with(Default::default());
    let (sk, mut a) = join(Http::new(&url), "alice", "pw", None, "a");
    // A pin this device never sent, and another device's pin the restored copy doesn't have.
    a.keyring.new_invite();
    login(&url, "pw", &sk).invite().unwrap();
    let account = Account { id: a.account.id, account_key: a.account.account_key.clone() };
    let mut r = Session::restore(Http::new(&url), a.token.clone(), account, &a.keyring_snapshot()).unwrap();
    r.invite().unwrap();
    assert_eq!(r.keyring.invites.len(), 3);
    assert_eq!(login(&url, "pw", &sk).keyring.invites.len(), 3, "all three pins are on the server");
}

/// A 1Password file first, then its app's handover with the passkeys: they join the logins that are here, nothing comes
/// in twice, and what differs stays apart.
#[test]
fn a_handover_joins_what_is_here() {
    let (url, _path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "phone");
    join(Http::new(&url), "bob", "bob pw", None, "t");
    alice.sync().unwrap();
    let mine = alice.default_vault().unwrap();
    let (work, fam) = (alice.create_vault("Work").unwrap(), alice.create_vault("Family").unwrap());
    alice.grant_vault(&fam, "bob", Role::Reader, None, false).unwrap();
    let login = |title: &str, user: &str, pw: &str, url: &str| Item { kind: "login".into(), title: title.into(), username: user.into(), password: pw.into(), urls: vec![url.into()], ..Default::default() };
    let put = |s: &mut Session<Http>, v: &Hex, it: Item| {
        let id = plaintext_core::new_item_id();
        s.put_item(v, id, it).unwrap();
        id
    };
    let mut google = login("Google", "al@x.example", "pw1", "https://accounts.google.com/signin");
    google.totp = "otpauth://totp/Google:al?secret=JBSWY3DPEHPK3PXP&issuer=Google".into();
    google.tags = vec!["mine".into()];
    google.notes = "first\nsecond".into();
    let google = put(&mut alice, &mine, google);
    let gitlab = put(&mut alice, &work, login("GitLab", "", "", "gitlab.com"));
    let bank = put(&mut alice, &mine, login("Bank", "al", "new-pw", "https://bank.example"));
    let shared = put(&mut alice, &fam, login("Shop", "fam", "pw3", "https://shop.example"));
    let mut card = Item { kind: "card".into(), title: "Visa".into(), ..Default::default() };
    card.sections = vec![plaintext_core::item::Section { title: String::new(), fields: vec![plaintext_core::item::Field { label: "number".into(), kind: "card_number".into(), value: "4111111111111111".into(), ..Default::default() }] }];
    put(&mut alice, &mine, card);
    let basic = |u: &str, p: &str| format!(r#"{{"type":"basic-auth","username":{{"fieldType":"string","value":"{u}"}},"password":{{"fieldType":"concealed-string","value":"{p}"}}}}"#);
    let passkey = |id: &str, rp: &str, u: &str| format!(r#"{{"type":"passkey","credentialId":"{id}","rpId":"{rp}","username":"{u}","userDisplayName":"","userHandle":"Ag","key":"Aw"}}"#);
    let row = |t: &str, u: &str, c: &[String]| format!(r#"{{"id":"{t}","title":"{t}","tags":["Personal"],"scope":{{"urls":["{u}"],"androidApps":[]}},"credentials":[{}]}}"#, c.join(","));
    let json = format!(
        r#"{{"version":{{"major":1,"minor":0}},"accounts":[{{"id":"a","username":"","email":"","collections":[],"items":[{}]}}]}}"#,
        [
            row("Google", "https://accounts.google.com", &[basic("al@x.example", "pw1"), passkey("AQ", "google.com", "al@x.example"), r#"{"type":"totp","secret":"JBSWY3DPEHPK3PXP","period":30,"digits":6,"algorithm":"sha1"}"#.into(), r#"{"type":"note","content":{"fieldType":"string","value":"second"}}"#.into(), r#"{"type":"custom-fields","fields":[{"fieldType":"string","value":"blue","label":"color"}]}"#.into()]),
            row("GitLab", "https://gitlab.com", &[passkey("Ag", "gitlab.com", "al")]),
            row("GitLab", "https://gitlab.com", &[passkey("BA", "gitlab.com", "other")]),
            row("Bank", "https://bank.example", &[basic("al", "old-pw"), passkey("Aw", "bank.example", "al")]),
            row("Shop", "https://shop.example", &[basic("fam", "pw3"), passkey("BQ", "shop.example", "fam")]),
            r#"{"id":"v","title":"Visa","credentials":[{"type":"credit-card","number":{"fieldType":"concealed-string","value":"4111111111111111"}}]}"#.into(),
            row("New", "https://new.example", &[basic("n", "n")]),
        ]
        .join(",")
    );
    let cxf = || {
        let mut v = import::cxf(json.as_bytes()).unwrap();
        v[0].handed = true;
        v
    };
    let before = alice.items(None, false).count();
    let r = alice.import(cxf(), None).unwrap();
    assert_eq!((r.items, r.joined, r.joined_passkeys), (7, 3, true));
    assert_eq!(r.warning(0, true, |e| e.to_string()).as_deref(), Some(import::JOINED_PASSKEYS));
    assert_eq!(alice.items(None, false).count(), before + 4, "the other GitLab account, Bank, Shop and New");
    let g = alice.vaults[&mine].get(&google).unwrap();
    assert_eq!((g.passkeys.len(), g.field("color"), g.notes.as_str(), &g.tags[..], g.urls.len()), (1, Some("blue"), "first\nsecond", &["mine".to_string()][..], 2));
    assert!(g.totp.starts_with("otpauth://") && g.sections.iter().flat_map(|s| &s.fields).count() == 1, "the same code, written another way");
    assert_eq!(g.history.len(), 1, "an edit, which can be undone");
    let l = alice.vaults[&work].get(&gitlab).unwrap();
    assert_eq!((l.passkeys.len(), l.username.as_str()), (1, "al"), "found in another vault nobody else can open");
    assert!(alice.vaults[&mine].get(&bank).unwrap().passkeys.is_empty(), "another password: only the person knows which is current");
    assert!(alice.vaults[&fam].get(&shared).unwrap().passkeys.is_empty(), "bob doesn't get the passkey");
    assert!(!alice.vaults.values().any(|v| v.has_changes()), "the other vault's change went out too");

    // Once more: everything is here, and nothing changes.
    let r = alice.import(cxf(), None).unwrap();
    assert_eq!((r.items, r.joined, r.joined_passkeys), (7, 7, false));
    assert_eq!(r.joined_note(), Some(import::JOINED));
    assert_eq!((alice.items(None, false).count(), alice.vaults[&mine].get(&google).unwrap().history.len()), (before + 4, 1));

    // Into a vault others open, only what's in that one counts: picking it is asking for the items there.
    let r = alice.import(cxf(), Some(fam)).unwrap();
    assert_eq!((r.items, r.joined, alice.vaults[&fam].get(&shared).unwrap().passkeys.len()), (7, 1, 1));
    // Another device shares Work and changes a login there, which this one hasn't heard of: it's pulled first.
    let mail = put(&mut alice, &work, login("Mail", "al", "m1", "https://mail.example"));
    let mut phone = Session::login(Http::new(&url), &derive("alice pw", &ask), "phone 2").unwrap();
    phone.sync().unwrap();
    phone.put_item(&work, mail, login("Mail", "al", "m2", "https://mail.example")).unwrap();
    phone.grant_vault(&work, "bob", Role::Reader, None, false).unwrap();
    let handed = |t: &str, u: &str, p: &str, id: &str| {
        let mut v = import::cxf(format!(r#"{{"id":"a","items":[{}]}}"#, row(t, &format!("https://{}.example", t.to_lowercase()), &[basic(u, p), passkey(id, "r", u)])).as_bytes()).unwrap();
        v[0].handed = true;
        v
    };
    assert_eq!(alice.import(handed("Mail", "al", "m1", "Bg"), None).unwrap().joined, 0);
    let m = alice.vaults[&work].get(&mail).unwrap();
    assert_eq!((m.password.as_str(), m.passkeys.len()), ("m2", 0), "bob doesn't get it, and the new password stays");
    assert!(!alice.vaults[&work].items().any(|(_, i)| i.title.contains("conflict")));
    // Two logins nothing tells apart: it's neither.
    for _ in 0..2 {
        put(&mut alice, &mine, login("Twin", "", "", "https://twin.example"));
    }
    assert_eq!(alice.import(handed("Twin", "", "", "CA"), None).unwrap().joined, 0);
    // Offline nothing joins: this device's copy may be old.
    let account = Account { id: alice.account.id, account_key: alice.account.account_key.clone() };
    let mut off = Session::restore(Http::new("http://127.0.0.1:9"), alice.token.clone(), account, &alice.keyring_snapshot()).unwrap();
    off.vaults = std::mem::take(&mut alice.vaults);
    let r = off.import(handed("New", "n", "n", "Bw"), None).unwrap();
    assert_eq!((r.items, r.joined), (1, 0));
    alice.vaults = std::mem::take(&mut off.vaults);
    // A file still adds everything.
    let n = alice.items(None, false).count();
    let csv = "name,url,username,password\nNew,https://new.example,n,n\n";
    assert_eq!((alice.import(import::csv(csv).unwrap(), None).unwrap().joined, alice.items(None, false).count()), (0, n + 1));
}

/// An import's plan (where each source vault goes) and progress: the stages come
/// in order, each one's counts reach its totals, and a stop keeps what it saved.
#[test]
fn import_plan_and_progress() {
    let (url, _path) = server();
    let (_, alice) = Session::signup(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "phone").unwrap();
    let mut alice = alice.unwrap();
    alice.sync().unwrap();
    let mine = alice.default_vault().unwrap();
    let fam = alice.create_vault("Family").unwrap();
    let file = |n: &str, len: usize| (n.to_string(), vec![7u8; len]);
    let parts = || {
        vec![
            import::Imported { name: "Personal".into(), items: vec![(item("A", "a"), vec![], plaintext_core::new_item_id()), (item("B", "b"), vec![file("b.txt", 10), file("b2.txt", 20)], plaintext_core::new_item_id())], handed: false },
            import::Imported { name: " Work ".into(), items: vec![(item("C", "c"), vec![file("c.txt", 5)], plaintext_core::new_item_id()), (item("D", "d"), vec![], plaintext_core::new_item_id())], handed: false },
            import::Imported { name: "family".into(), items: vec![(item("E", "e"), vec![], plaintext_core::new_item_id())], handed: false },
            import::Imported { name: String::new(), items: vec![(item("F", "f"), vec![], plaintext_core::new_item_id())], handed: false },
        ]
    };
    let plan = alice.import_plan(&parts());
    let to: Vec<_> = plan.iter().map(|p| (p.name.as_str(), p.items, p.attachments, p.bytes, p.to)).collect();
    assert_eq!(to, [("Personal", 2, 2, 30, Some(mine)), ("Work", 2, 1, 5, None), ("family", 1, 0, 0, Some(fam)), ("", 1, 0, 0, Some(mine))]);

    let mut steps = Vec::new();
    let r = alice
        .import_progress(parts(), None, |p| {
            steps.push(p.clone());
            true
        })
        .unwrap();
    assert_eq!((r.items, r.stopped), (6, false));
    let stages: Vec<_> = steps.iter().map(|s| s.stage).collect();
    assert!(stages.is_sorted(), "the stages come in order: {stages:?}");
    let last = |st: ImportStage| steps.iter().rfind(|s| s.stage == st).unwrap().clone();
    assert_eq!((last(ImportStage::Vaults).done, last(ImportStage::Vaults).total), (1, 1));
    assert_eq!((last(ImportStage::Items).done, last(ImportStage::Items).total), (4, 4));
    let a = last(ImportStage::Attachments);
    assert_eq!((a.done, a.total, a.bytes, a.bytes_total), (3, 3, 35, 35));
    assert_eq!((last(ImportStage::Sync).done, last(ImportStage::Sync).total), (3, 3));
    assert!(steps.iter().any(|s| s.stage == ImportStage::Vaults && s.vault == "Work"), "it names the vault it makes");
    let work = alice.own_vault("Work").expect("Work was made");
    assert_eq!(steps.iter().find(|s| s.stage == ImportStage::Sync).unwrap().vault, alice.vaults[&mine].meta.name, "it names the vault it syncs");
    assert_eq!(alice.vaults[&work].items().count(), 2);
    assert_eq!(alice.vaults[&fam].items().count(), 1);
    assert!(alice.vaults.values().all(|v| !v.has_changes()), "all of it reached the server");

    // Stopped once the attachments start: the items without any are saved and sent, the others aren't.
    let before = alice.items(None, false).count();
    let r = alice.import_progress(parts(), Some(fam), |p| p.stage != ImportStage::Attachments).unwrap();
    assert_eq!((r.items, r.stopped), (4, true));
    assert_eq!(alice.items(None, false).count(), before + 4);
    assert!(!alice.vaults[&fam].has_changes());

    // A stop that comes with the last upload left nothing out (that item is saved with it): not stopped.
    let r = alice.import_progress(parts(), Some(fam), |p| !(p.stage == ImportStage::Attachments && p.total > 0 && p.done == p.total)).unwrap();
    assert_eq!((r.items, r.stopped), (6, false));
}

/// 1Password's linked items (`reference` fields with the other's uuid): related items where both land in the same
/// vault, counted where not, and never a field with a uuid in it.
#[test]
fn import_links_onepassword_related_items() {
    use serde_json::{Value, json};
    let (url, _path) = server();
    let (_, alice) = Session::signup(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "phone").unwrap();
    let mut alice = alice.unwrap();
    alice.sync().unwrap();
    let mine = alice.default_vault().unwrap();
    let entry = |uuid: &str, refs: &[&str]| {
        let fields: Vec<_> = refs.iter().map(|r| json!({"title": r, "value": {"reference": r}})).collect();
        json!({"uuid": uuid, "categoryUuid": "001", "overview": {"title": uuid}, "details": {"sections": [{"title": "Related Items", "fields": fields}]}})
    };
    let import = |alice: &mut Session<Http>, vaults: Value, into| {
        let zip = import::tests::onepux_zip(&json!({"accounts": [{"vaults": vaults}]}).to_string());
        let r = alice.import(import::onepux(&zip).unwrap(), into).unwrap();
        assert!(!r.incomplete(0), "every item is in");
        (r.items, r.unlinked, r.warning(0, false, |e| e.to_string()))
    };
    let vault = |name: &str, items: Value| json!({"attrs": {"name": name}, "items": items});
    // Every item of that title in the vault, each with the titles it's related to.
    let linked = |alice: &Session<Http>, vault: &Hex, title: &str| -> Vec<Vec<String>> {
        let ids = alice.vaults[vault].items().filter(|(_, i)| i.title == title).map(|(id, _)| *id);
        ids.map(|id| alice.related(vault, &id).into_iter().map(|(_, i)| i.title.clone()).collect()).collect()
    };

    // Two items, linked on one of them only, and an empty field.
    let two = || json!([vault("Personal", json!([entry("server", &["key", ""]), entry("key", &[])]))]);
    assert_eq!(import(&mut alice, two(), None), (2, 0, None));
    assert_eq!((linked(&alice, &mine, "server"), linked(&alice, &mine, "key")), (vec![vec!["key".to_string()]], vec![vec!["server".to_string()]]));
    assert!(alice.vaults[&mine].items().all(|(_, i)| i.sections.is_empty()), "no field with a uuid");
    // Again: two more items, linked to each other and not to the first two.
    assert_eq!(import(&mut alice, two(), None), (2, 0, None));
    assert_eq!((linked(&alice, &mine, "server"), linked(&alice, &mine, "key")), (vec![vec!["key".to_string()]; 2], vec![vec!["server".to_string()]; 2]));

    // Named by both and twice, by itself, across vaults (by both), in none, and in 1Password's Recently Deleted.
    let mut binned = entry("binned", &[]);
    binned["state"] = json!("deleted");
    let many = || json!([vault("Home", json!([entry("a", &["b", "b", "a", "far", "gone", "binned"]), entry("b", &["a"]), binned])), vault("Work", json!([entry("far", &["a"])]))]);
    let (items, unlinked, said) = import(&mut alice, many(), None);
    assert_eq!((items, unlinked), (3, 3));
    assert_eq!(said.unwrap(), "3 related items weren't linked: they're in other vaults, or weren't imported.");
    let (home, work) = (alice.own_vault("Home").unwrap(), alice.own_vault("Work").unwrap());
    assert_eq!((linked(&alice, &home, "a"), linked(&alice, &home, "b"), linked(&alice, &work, "far")), (vec![vec!["b".to_string()]], vec![vec!["a".to_string()]], vec![vec![]]));
    assert_eq!(alice.vaults[&home].items().chain(alice.vaults[&work].items()).map(|(_, i)| i.related.len()).sum::<usize>(), 1, "saved on one of the two, and no id that names nothing");
    // All into one vault: the link across vaults comes too.
    let one = alice.create_vault("One").unwrap();
    assert_eq!(import(&mut alice, many(), Some(one)).1, 2);
    assert_eq!((linked(&alice, &one, "a"), linked(&alice, &one, "far")), (vec![vec!["b".to_string(), "far".to_string()]], vec![vec!["a".to_string()]]));

    // Stopped between the two: the one that's in names nothing that isn't.
    let half = alice.create_vault("Half").unwrap();
    let mut parts = import::onepux(&import::tests::onepux_zip(&json!({"accounts": [{"vaults": two()}]}).to_string())).unwrap();
    parts[0].items[1].1.push(("key.txt".into(), vec![7]));
    let r = alice.import_progress(parts, Some(half), |p| p.stage != ImportStage::Attachments).unwrap();
    assert_eq!((r.items, r.stopped, alice.vaults[&half].items().map(|(_, i)| i.related.len()).sum::<usize>()), (1, true, 0));

    // The same uuid twice in a file loses neither item.
    let twins = alice.create_vault("Twins").unwrap();
    assert_eq!(import(&mut alice, json!([vault("", json!([entry("x", &[]), entry("x", &[]), entry("", &[]), entry("", &[])]))]), Some(twins)).0, 4);
    assert_eq!(alice.vaults[&twins].items().count(), 4);
}

/// The throttle: every Vaults and Sync step goes through, items in between at most every 100 ms, and a `false` is a stop.
#[test]
fn import_throttle() {
    let mut got = Vec::new();
    let mut t = Throttle { progress: |p: &ImportProgress| { got.push((p.stage, p.done)); p.done != 9 }, last: None, at: 0, stop: false };
    let step = |stage, done, total| ImportProgress { stage, done, total, ..Default::default() };
    for d in 0..=3 {
        t.send(&step(ImportStage::Items, d, 3));
    }
    for d in 0..=3 {
        t.send(&step(ImportStage::Sync, d, 3));
    }
    assert!(!t.stop);
    t.send(&step(ImportStage::Sync, 9, 10));
    assert!(t.stop, "a false from it is a stop");
    // The middle items go only if 100 ms passed (a stalled machine): not asserted.
    let (items, sync): (Vec<_>, Vec<_>) = got.into_iter().partition(|(s, _)| *s == ImportStage::Items);
    assert_eq!((items.first(), items.last()), (Some(&(ImportStage::Items, 0)), Some(&(ImportStage::Items, 3))));
    assert_eq!(sync.iter().map(|s| s.1).collect::<Vec<_>>(), [0, 1, 2, 3, 9], "every Sync step");
}

/// What an app keeps on the device: snapshots that survive a restart (with the
/// rollback guard), an offline open that queues edits, and imports.
#[test]
fn device_state_offline_and_import() {
    let (url, path) = server();
    let dir = testdir::dir().join(format!("plaintext-local-{}", hex::encode(plaintext_core::crypto::random::<8>())));
    let (sk, alice) = Session::signup(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "phone").unwrap();
    let mut alice = alice.unwrap();
    alice.sync().unwrap();
    let mine = alice.default_vault().unwrap();
    assert_eq!(alice.import(import::onepux(&import::tests::onepux_fixture()).unwrap(), None).unwrap().items, 8);
    let shared = alice.own_vault("Shared").expect("the 1PUX vault named Shared was made");
    let (vid, logo_id, logo) = alice.one("KeePassXC Logo", None).unwrap();
    assert_eq!(vid, mine);
    assert_eq!(alice.download_file(&vid, &logo.files[0]).unwrap(), b"\x89PNG logo");
    let old: Vec<u8> = alice.t.send("GET", &format!("/v1/vaults/{mine}?since=0"), Some(&alice.token), None).unwrap().1;
    alice.put_item(&mine, plaintext_core::new_item_id(), item("Later", "added-later")).unwrap();
    alice.save_local(&dir).unwrap();

    // Restart: the snapshots carry the rollback guard, so a replayed old vault is caught.
    let mut again = Session::login(evil(&url), &derive("alice pw", &sk), "phone").unwrap();
    again.load_local(&dir).unwrap();
    assert!(again.vaults[&mine].counter > 0 && again.vaults.contains_key(&shared));
    *again.t.replay.borrow_mut() = Some((format!("/v1/vaults/{mine}?"), old));
    again.sync().unwrap();
    assert!(again.problems.iter().any(|p| p.contains("older or different copy")), "{:?}", again.problems);

    // Offline: open from the device's copies with a dead server, edit, sync later.
    let token = alice.token.clone();
    let (aid, akey) = (alice.account.id, alice.account.account_key.clone());
    let account = || plaintext_core::Account { id: aid, account_key: akey.clone() };
    let mut off = Session::offline(Http::new("http://127.0.0.1:9"), token.clone(), account(), &dir).unwrap();
    assert_eq!(off.one("later", None).unwrap().2.password, "added-later");
    assert!(matches!(off.put_item(&mine, logo_id, item("Edited offline", "offline-pw")), Err(Error::Network(_))));
    off.save_local(&dir).unwrap();
    let mut back = Session::offline(Http::new(&url), token, account(), &dir).unwrap();
    back.sync().unwrap();
    alice.sync().unwrap();
    assert_eq!(alice.vaults[&mine].get(&logo_id).unwrap().title, "Edited offline", "the queued edit reached the server");
    assert!(back.admin && back.keyring.default_vault == Some(mine));
    assert!(Session::offline(Http::new(&url), alice.token.clone(), account(), Path::new("/nonexistent")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_file(&path);
}

/// Pulls come in pages, which a device joins and checks as one response. A push
/// landing between two pages makes the device start over rather than mix states.
#[test]
fn paged_pulls() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    /// Counts later pages of pulls of `vault`, and runs one of `hooks` before each.
    /// With `replay`, every later page is the first page again (a hostile server).
    struct Pages {
        inner: Http,
        vault: Hex,
        later: Cell<usize>,
        hooks: RefCell<Vec<Box<dyn FnOnce()>>>,
        replay: Option<RefCell<Vec<u8>>>,
    }
    impl Transport for Pages {
        fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
            let pull = method == "GET" && path.starts_with(&format!("/v1/vaults/{}?", self.vault));
            if pull && path.contains("&at=") {
                self.later.set(self.later.get() + 1);
                if let Some(f) = self.hooks.borrow_mut().pop() {
                    f();
                }
                if let Some(first) = &self.replay {
                    return Ok((200, first.borrow().clone()));
                }
            }
            let resp = self.inner.send(method, path, token, body)?;
            if let Some(first) = self.replay.as_ref().filter(|_| pull) {
                *first.borrow_mut() = resp.1.clone();
            }
            Ok(resp)
        }
        fn host(&self) -> String {
            self.inner.host()
        }
    }
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, pull_page: Some(4 << 10), ..Default::default() });
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    let (csk, _) = join(Http::new(&url), "carol", "carol pw", None, "t");
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    let pages = |vault: Hex| Pages { inner: Http::new(&url), vault, later: Cell::new(0), hooks: RefCell::new(vec![]), replay: None };
    let mut behind = Session::login(pages(personal), &derive("alice pw", &ask), "t").unwrap();
    behind.sync().unwrap();
    // 40 items (about 12 KB sealed), three pushes and four roster versions: many 4 KB pages.
    for i in 0..40 {
        alice.vaults.get_mut(&personal).unwrap().put(plaintext_core::new_item_id(), item(&format!("Site {i}"), "pw"));
        if i % 15 == 14 {
            alice.sync_vault(&personal).unwrap();
        }
    }
    alice.sync_vault(&personal).unwrap();
    alice.grant_vault(&personal, "carol", Role::Reader, None, false).unwrap();
    alice.grant_vault(&personal, "bob", Role::Reader, None, false).unwrap();
    alice.share_vault(&personal, "bob", Role::Writer, None).unwrap();
    bob.sync().unwrap();

    // A device that was away catches up on every roster, manifest and item.
    behind.sync().unwrap();
    assert!(behind.problems.is_empty(), "{:?}", behind.problems);
    assert_eq!(behind.vaults[&personal].items().count(), 40);
    assert_eq!(behind.vaults[&personal].roster.as_ref().unwrap().version, 3);
    assert!(behind.t.later.get() >= 3, "{} later pages", behind.t.later.get());

    // A new device's pull, with bob pushing between its first and second page.
    let bob = Rc::new(RefCell::new(bob));
    let push = |title: &'static str| -> Box<dyn FnOnce()> {
        let bob = bob.clone();
        Box::new(move || bob.borrow_mut().put_item(&personal, plaintext_core::new_item_id(), item(title, "b0b")).unwrap())
    };
    let fresh = pages(personal);
    fresh.hooks.borrow_mut().push(push("Bob's"));
    let mut fresh = Session::login(fresh, &derive("alice pw", &ask), "t").unwrap();
    fresh.sync().unwrap();
    assert!(fresh.problems.is_empty(), "{:?}", fresh.problems);
    assert!(fresh.t.hooks.borrow().is_empty(), "bob pushed midway");
    assert_eq!(fresh.vaults[&personal].items().count(), 41);
    assert!(fresh.vaults[&personal].items().any(|(_, i)| i.title == "Bob's"));
    // A vault that changes during every try is reported, not taken as a change the
    // server held back (nor as one to leave, though it's someone else's), and the
    // next sync gets it.
    let busy = pages(personal);
    busy.hooks.borrow_mut().extend((0..5).map(|_| push("Busy")));
    let mut busy = Session::login(busy, &derive("carol pw", &csk), "t").unwrap();
    busy.sync().unwrap();
    assert!(busy.problems.iter().any(|p| p.contains("kept changing") && !p.contains("leave")), "{:?}", busy.problems);
    assert!(!busy.vaults.contains_key(&personal));
    busy.sync().unwrap();
    assert_eq!(busy.vaults[&personal].items().count(), 46);
    // A server whose later pages don't move the pull on doesn't keep a device asking.
    let stuck = Pages { replay: Some(RefCell::new(vec![])), ..pages(personal) };
    let mut stuck = Session::login(stuck, &derive("alice pw", &ask), "t").unwrap();
    stuck.sync().unwrap();
    assert!(!stuck.vaults.contains_key(&personal) && !stuck.problems.is_empty(), "{:?}", stuck.problems);
    assert!(stuck.t.later.get() <= 2);
    // A vault reset while unlisted (`discard_changes`) and listed again is pulled
    // afresh in pages, past its guard; a push midway makes it start over.
    let mut v = behind.vaults.remove(&personal).unwrap();
    let guard = v.counter;
    v.forget();
    behind.hidden.insert(personal, v);
    behind.t.hooks.borrow_mut().push(push("After reset"));
    let later = behind.t.later.get();
    behind.sync().unwrap();
    assert!(behind.problems.is_empty(), "{:?}", behind.problems);
    assert!(behind.t.hooks.borrow().is_empty() && behind.t.later.get() >= later + 2, "bob pushed midway, then it started over");
    let v = &behind.vaults[&personal];
    assert!(v.counter > guard && v.items().any(|(_, i)| i.title == "After reset"));
    assert_eq!(v.items().count(), 47);
    // An agent's read is audited once per pull, whichever page the server is asked for.
    let key = alice.create_agent("bot").unwrap().0;
    alice.grant_vault(&personal, "bot", Role::Reader, None, false).unwrap();
    let mut bot = Session::login(Http::new(&url), &derive_agent(&key), "t").unwrap();
    bot.sync().unwrap();
    let reads = "SELECT COUNT(*) FROM audit WHERE username = 'bot' AND action = 'read'";
    assert_eq!(count(&path, reads), 1, "one pull of many pages");
    exec(&path, "UPDATE audit SET ts = ts - 120 WHERE username = 'bot'");
    let counter = bot.vaults[&personal].counter;
    bot.call::<VaultResponse>("GET", &format!("/v1/vaults/{personal}?since=0&latest=true&at={counter}"), NONE).unwrap();
    assert_eq!(count(&path, reads), 2);
    // The 409 is a later page's only: a first page always answers.
    let q = format!("/v1/vaults/{personal}?since=0&latest=true&at=1");
    assert_eq!(status(alice.call::<VaultResponse>("GET", &q, NONE)), 409);
    // Cursors past what SQLite stores are refused rather than wrapped (`from=-1` would be everything).
    for q in ["since=0&from=18446744073709551615", "since=9223372036854775808", "roster=18446744073709551615", "at=9223372036854775808"] {
        assert_eq!(status(alice.call::<VaultResponse>("GET", &format!("/v1/vaults/{personal}?{q}"), NONE)), 400, "{q}");
    }
    let _ = std::fs::remove_file(&path);
}

/// The server keeps only the latest manifest's sealed part, so a vault's history
/// is a list of small envelopes, which count against the quota with every roster
/// version. It refuses envelopes that carry the sealed part themselves.
#[test]
fn manifest_history_stays_small() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    join(Http::new(&url), "bob", "bob pw", None, "t");
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    for i in 0..5 {
        alice.put_item(&personal, plaintext_core::new_item_id(), item(&format!("Site {i}"), "pw")).unwrap();
    }
    alice.grant_vault(&personal, "bob", Role::Reader, None, false).unwrap();
    alice.revoke(&personal, "bob").unwrap();
    assert_eq!(count(&path, "SELECT COUNT(*) FROM manifests WHERE length(sealed) > 0"), 2, "one per vault, alice's and bob's");
    // 600 bytes, plus what a hybrid signature adds over an Ed25519 one (in base64).
    assert!(count(&path, "SELECT MAX(octet_length(signed)) FROM manifests") < 600 + 4 * (plaintext_core::crypto::SIG_LEN as i64 - 64) / 3);
    let acct: AccountResponse = alice.call("GET", "/v1/account", NONE).unwrap();
    let stored = format!(
        "SELECT (SELECT SUM(length(blob)) FROM items WHERE vault_id = x'{personal}') + (SELECT SUM(octet_length(signed)) FROM rosters WHERE vault_id = x'{personal}')
              + (SELECT SUM(octet_length(signed) + length(sealed)) FROM manifests WHERE vault_id = x'{personal}')"
    );
    assert_eq!(acct.usage as i64, count(&path, &stored), "every roster and manifest counts");

    // An envelope as old clients wrote it, or one padded past 1 KiB, is refused.
    let me = alice.me();
    let mut copy = Vault::restore(&alice.account, personal, &alice.vaults[&personal].snapshot(&alice.account)).unwrap();
    copy.put(plaintext_core::new_item_id(), item("Late", "l8"));
    let put = copy.push(&me, now()).unwrap();
    let env: serde_json::Value = serde_json::from_slice(&put.manifest.body.0).unwrap();
    let resigned = |f: &dyn Fn(&mut serde_json::Value)| {
        let mut env = env.clone();
        f(&mut env);
        let put = VaultPut { manifest: me.sign_doc("manifest", &env), ..put.clone() };
        status(alice.call::<()>("PUT", &format!("/v1/vaults/{personal}"), Some(&put)))
    };
    let sealed = serde_json::to_value(&put.sealed).unwrap();
    assert_eq!(resigned(&|e| e["sealed"] = sealed.clone()), 400);
    assert_eq!(resigned(&|e| drop(e.as_object_mut().unwrap().remove("sealed_hash"))), 400);
    assert_eq!(resigned(&|e| e["pad"] = "A".repeat(1000).into()), 400);
    assert_eq!(resigned(&|_| ()), 200);
    let _ = std::fs::remove_file(&path);
}

/// A database from before hashed envelopes: its latest manifest carries the sealed
/// part itself. Devices catch up through it and start from it, and new manifests
/// (here a delete over the quota) go on top.
#[test]
fn manifests_from_older_apps() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    let one = plaintext_core::new_item_id();
    alice.put_item(&personal, one, item("One", "1")).unwrap();
    let mut behind = login(&url, "alice pw", &ask);
    behind.sync().unwrap();
    // An older app's push, written straight into the database (the server refuses those now).
    let me = alice.me();
    let mut copy = Vault::restore(&alice.account, personal, &alice.vaults[&personal].snapshot(&alice.account)).unwrap();
    let two = plaintext_core::new_item_id();
    copy.put(two, item("Two", "2"));
    let put = copy.push(&me, now()).unwrap();
    let mut env: ManifestEnvelope = serde_json::from_slice(&put.manifest.body.0).unwrap();
    (env.sealed, env.sealed_hash) = (Some(put.sealed.clone()), None);
    let signed = me.sign_doc("manifest", &env);
    let c = env.counter;
    exec(&path, &format!("INSERT INTO items(vault_id, id, blob, counter) VALUES (x'{personal}', x'{two}', x'{}', {c})", hex::encode(&put.upserts[0].blob.0)));
    exec(&path, &format!("INSERT INTO manifests(vault_id, counter, signed) VALUES (x'{personal}', {c}, '{}')", serde_json::to_string(&signed).unwrap()));
    exec(&path, &format!("UPDATE manifests SET sealed = NULL WHERE vault_id = x'{personal}'"));
    exec(&path, &format!("UPDATE vaults SET counter = {c}, manifest_hash = x'{}' WHERE id = x'{personal}'", hex::encode(plaintext_core::crypto::sha256(&signed.body.0))));
    behind.sync().unwrap();
    assert!(behind.problems.is_empty(), "{:?}", behind.problems);
    assert_eq!(behind.vaults[&personal].items().count(), 2, "caught up through it");

    // Restarted with a quota alice is over: a new device starts from that manifest,
    // and a delete still goes through on top of it, though an addition doesn't.
    // Pages of one entry each, so that manifest comes in a page of its own.
    let url = server_at(&path, plaintext_server::Config { open_signup: true, quota: Some(1), pull_page: Some(1), ..Default::default() });
    let mut fresh = login(&url, "alice pw", &ask);
    fresh.sync().unwrap();
    assert!(fresh.problems.is_empty(), "{:?}", fresh.problems);
    assert_eq!(fresh.vaults[&personal].items().count(), 2, "started from it");
    fresh.delete_item(&personal, one).unwrap();
    assert_eq!(status(fresh.put_item(&personal, plaintext_core::new_item_id(), item("Three", "3"))), 507);
    behind.sync().unwrap();
    assert!(behind.problems.is_empty(), "{:?}", behind.problems);
    assert_eq!(behind.vaults[&personal].items().map(|(_, i)| i.title.as_str()).collect::<Vec<_>>(), ["Two"]);
    let _ = std::fs::remove_file(&path);
}

/// Over the quota, a delete goes through even while an addition the server
/// refused waits on the device: the deletes go on their own, the rest stays pending.
#[test]
fn deletes_go_out_past_a_refused_addition() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (ask, mut roomy) = join(Http::new(&url), "alice", "alice pw", None, "t");
    roomy.sync().unwrap();
    let v = roomy.default_vault().unwrap();
    let [big, kept, gone] = [(); 3].map(|_| plaintext_core::new_item_id());
    roomy.put_item(&v, big, Item { notes: "x".repeat(5000), ..item("Big", "b") }).unwrap();
    roomy.put_item(&v, kept, item("Kept", "k")).unwrap();
    roomy.put_item(&v, gone, item("Gone", "g")).unwrap();
    // The same database behind a server with no room at all.
    let full = server_at(&path, plaintext_server::Config { open_signup: true, quota: Some(1), ..Default::default() });
    let mut alice = login(&full, "alice pw", &ask);
    alice.sync().unwrap();
    let added = plaintext_core::new_item_id();
    assert_eq!(status(alice.put_item(&v, added, item("New", "n"))), 507);
    let pending = alice.vaults.get_mut(&v).unwrap();
    pending.put(kept, item("Kept", "edited"));
    pending.put(gone, item("Gone", "edited"));
    pending.delete(big);
    // Meanwhile another device deletes the item edited here.
    let mut other = login(&full, "alice pw", &ask);
    other.sync().unwrap();
    other.delete_item(&v, gone).unwrap();
    assert_eq!(status(alice.sync()), 507, "the addition still doesn't fit");
    let pending = &alice.vaults[&v];
    assert_eq!(pending.deleted(), 0, "the delete went out");
    assert_eq!(pending.changed().map(|(id, _)| *id).collect::<std::collections::BTreeSet<_>>(), std::collections::BTreeSet::from([added, kept, gone]));
    // Every device reads the vault: the server has the delete and the old edit.
    let mut third = login(&full, "alice pw", &ask);
    third.sync().unwrap();
    other.sync().unwrap();
    for s in [&third, &other] {
        assert!(s.problems.is_empty(), "{:?}", s.problems);
        let items: Vec<_> = s.vaults[&v].items().map(|(_, i)| (i.title.clone(), i.password.clone())).collect();
        assert_eq!(items, [("Kept".to_string(), "k".to_string())]);
    }
    assert_eq!(status(alice.sync()), 507);
    assert!(alice.problems.is_empty(), "{:?}", alice.problems);
    // With room again, the rest goes out (the edit brings back the deleted item).
    roomy.vaults.insert(v, Vault::restore(&alice.account, v, &alice.vaults[&v].snapshot(&alice.account)).unwrap());
    roomy.sync().unwrap();
    other.sync().unwrap();
    let mut titles: Vec<_> = other.vaults[&v].items().map(|(_, i)| format!("{} {}", i.title, i.password)).collect();
    titles.sort();
    assert_eq!(titles, ["Gone edited", "Kept edited", "New n"]);
    let _ = std::fs::remove_file(&path);
}

/// A push that reached the server though its answer didn't: the next pull
/// takes the server's copy as the item's starting point, so a deletes-only push
/// lists it and other devices still read the vault.
#[test]
fn deletes_alone_after_a_lost_answer() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (ask, mut roomy) = join(Http::new(&url), "alice", "alice pw", None, "t");
    roomy.sync().unwrap();
    let v = roomy.default_vault().unwrap();
    let big = plaintext_core::new_item_id();
    roomy.put_item(&v, big, Item { notes: "x".repeat(5000), ..item("Big", "b") }).unwrap();
    let (me, lost) = (roomy.me(), plaintext_core::new_item_id());
    let vault = roomy.vaults.get_mut(&v).unwrap();
    vault.put(lost, item("Lost", "l"));
    let put = vault.push(&me, now()).unwrap();
    roomy.call::<()>("PUT", &format!("/v1/vaults/{v}"), Some(&put)).unwrap();
    // Over the quota, on top of that: a delete and an addition that doesn't fit.
    let full = server_at(&path, plaintext_server::Config { open_signup: true, quota: Some(1), ..Default::default() });
    let mut alice = login(&full, "alice pw", &ask);
    alice.vaults.insert(v, Vault::restore(&roomy.account, v, &roomy.vaults[&v].snapshot(&roomy.account)).unwrap());
    alice.vaults.get_mut(&v).unwrap().delete(big);
    alice.vaults.get_mut(&v).unwrap().put(plaintext_core::new_item_id(), item("New", "n"));
    assert_eq!(status(alice.sync()), 507);
    assert_eq!(alice.vaults[&v].deleted(), 0, "the delete went out");
    let mut other = login(&full, "alice pw", &ask);
    other.sync().unwrap();
    assert!(other.problems.is_empty(), "{:?}", other.problems);
    assert_eq!(other.vaults[&v].items().map(|(_, i)| i.title.as_str()).collect::<Vec<_>>(), ["Lost"]);
    let _ = std::fs::remove_file(&path);
}

/// Without a quota, a member may stage the vault's item bytes plus a slack, no more.
#[test]
fn staging_is_capped_without_a_quota() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, stage_slack: Some(1000), ..Default::default() });
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    alice.sync().unwrap();
    let v = alice.default_vault().unwrap();
    let stage = |s: &Session<Http>, st: Hex, n: usize| {
        let upserts = vec![ItemBlob { id: plaintext_core::new_item_id(), blob: B64(vec![1; n]) }];
        status(s.call::<()>("POST", &format!("/v1/vaults/{v}/stage"), Some(&StageRequest { stage: st, upserts })))
    };
    let st = plaintext_core::new_item_id();
    assert_eq!(stage(&alice, st, 600), 200);
    assert_eq!(stage(&alice, st, 600), 413);
    assert_eq!(count(&path, "SELECT COUNT(*) FROM staged"), 0, "a refused part drops the parts before it");
    // The vault's items add to the allowance (a new key re-seals them all).
    alice.put_item(&v, plaintext_core::new_item_id(), Item { notes: "x".repeat(3000), ..item("Big", "b") }).unwrap();
    let items = count(&path, "SELECT SUM(length(blob)) FROM items") as usize;
    assert_eq!(stage(&alice, st, items + 900), 200);
    assert_eq!(stage(&alice, st, 200), 413);
    let _ = std::fs::remove_file(&path);
}

/// Without a quota a member may stage only so much beyond a vault's items, so
/// a big import goes out in several pushes, each of at most four stage parts.
#[test]
fn big_imports_go_out_in_several_pushes() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, stage_slack: Some(4000), ..Default::default() });
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    alice.sync().unwrap();
    alice.stage_past = 1000;
    let v = alice.default_vault().unwrap();
    let manifests = count(&path, "SELECT COUNT(*) FROM manifests");
    // 12 items of about 800 bytes sealed: four to a push.
    for i in 0..12 {
        alice.vaults.get_mut(&v).unwrap().put(plaintext_core::new_item_id(), Item { notes: "n".repeat(600), ..item(&format!("Item {i}"), "x") });
    }
    alice.sync().unwrap();
    assert!(!alice.vaults[&v].has_changes());
    assert_eq!(count(&path, "SELECT COUNT(*) FROM manifests") - manifests, 3);
    let mut alice2 = login(&url, "alice pw", &ask);
    alice2.sync().unwrap();
    assert_eq!(alice2.vaults[&v].items().count(), 12);
    let _ = std::fs::remove_file(&path);
}

/// With a quota, a push isn't split: over it every push must remove items, and
/// only the first part would carry the deletes.
#[test]
fn over_the_quota_a_big_push_goes_whole() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (ask, mut roomy) = join(Http::new(&url), "alice", "alice pw", None, "t");
    roomy.sync().unwrap();
    let v = roomy.default_vault().unwrap();
    let ids: Vec<Hex> = (0..8).map(|_| plaintext_core::new_item_id()).collect();
    for (i, id) in ids.iter().enumerate() {
        roomy.vaults.get_mut(&v).unwrap().put(*id, Item { notes: "n".repeat(600), ..item(&format!("Item {i}"), "x") });
    }
    roomy.sync().unwrap();
    let full = server_at(&path, plaintext_server::Config { open_signup: true, quota: Some(1), ..Default::default() });
    let mut alice = login(&full, "alice pw", &ask);
    alice.sync().unwrap();
    alice.stage_past = 1000;
    let pending = alice.vaults.get_mut(&v).unwrap();
    pending.delete(ids[0]);
    for (i, id) in ids[1..].iter().enumerate() {
        pending.put(*id, Item { notes: "e".repeat(600), ..item(&format!("Item {}", i + 1), "x") });
    }
    alice.sync().unwrap();
    assert!(!alice.vaults[&v].has_changes());
    let _ = std::fs::remove_file(&path);
}

/// Over the quota a push must remove items, so a delete that removes nothing is
/// refused. A pull drops one the server has done already (another device deleted
/// the same item, or one this device was editing), and one of an addition the
/// server refused. Neither holds up the owner taking access away.
#[test]
fn over_the_quota_deletes_the_server_has_done_are_dropped() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (ask, mut roomy) = join(Http::new(&url), "alice", "alice pw", None, "t");
    roomy.sync().unwrap();
    let v = roomy.default_vault().unwrap();
    let (a, b) = (plaintext_core::new_item_id(), plaintext_core::new_item_id());
    roomy.put_item(&v, a, item("A", "a")).unwrap();
    roomy.put_item(&v, b, item("B", "b")).unwrap();
    roomy.put_item(&v, plaintext_core::new_item_id(), item("C", "c")).unwrap();
    let _ = join(Http::new(&url), "bob", "bob pw", None, "t");
    roomy.grant_vault(&v, "bob", Role::Writer, None, false).unwrap();
    let full = server_at(&path, plaintext_server::Config { open_signup: true, quota: Some(1), ..Default::default() });
    let mut d1 = login(&full, "alice pw", &ask);
    let mut d2 = login(&full, "alice pw", &ask);
    d1.sync().unwrap();
    d2.sync().unwrap();
    // Offline, d2 deletes a and edits b; d1 deletes both.
    d2.vaults.get_mut(&v).unwrap().delete(a);
    d2.vaults.get_mut(&v).unwrap().put(b, item("B", "b2"));
    d1.delete_item(&v, a).unwrap();
    d1.delete_item(&v, b).unwrap();
    // b's edit brings it back, which needs room; deleting it too is done.
    assert!(d2.sync().is_err());
    d2.delete_item(&v, b).unwrap();
    assert!(!d2.vaults[&v].has_changes());
    let x = plaintext_core::new_item_id();
    assert!(d2.put_item(&v, x, item("X", "x")).is_err());
    d2.delete_item(&v, x).unwrap();
    assert!(!d2.vaults[&v].has_changes());
    d2.revoke(&v, "bob").unwrap();
    let _ = std::fs::remove_file(&path);
}

/// A device updated from an older app (its snapshot has no `exact_base`) on an
/// idle vault still splits a big import: with nothing pending, its copies are
/// the server's.
#[test]
fn an_updated_idle_device_splits_a_big_import() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, stage_slack: Some(4096), ..Default::default() });
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    alice.sync().unwrap();
    let v = alice.default_vault().unwrap();
    alice.put_item(&v, plaintext_core::new_item_id(), item("One", "1")).unwrap();
    let mut json = serde_json::to_value(&alice.vaults[&v]).unwrap();
    json.as_object_mut().unwrap().remove("exact_base");
    alice.vaults.insert(v, serde_json::from_value(json).unwrap());
    alice.stage_past = 1024;
    for i in 0..6 {
        alice.vaults.get_mut(&v).unwrap().put(plaintext_core::new_item_id(), Item { notes: "x".repeat(2000), ..item(&format!("I{i}"), "p") });
    }
    alice.sync().unwrap();
    assert!(!alice.vaults[&v].has_changes());
    let _ = std::fs::remove_file(&path);
}

/// Leaving a vault the server stopped listing drops this device's unsent changes
/// to it too, so sync stops reporting them.
#[test]
fn leaving_an_unlisted_vault_drops_its_unsent_changes() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, quota: Some(64 << 20), ..Default::default() });
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    let (_, mut bob) = join(evil(&url), "bob", "bob pw", None, "t");
    let fam = alice.create_vault("Family").unwrap();
    alice.share_vault(&fam, "bob", Role::Owner, None).unwrap();
    alice.leave_vault(&fam).unwrap();
    bob.sync().unwrap();
    bob.vaults.get_mut(&fam).unwrap().put(plaintext_core::new_item_id(), item("Unsent", "x"));
    bob.t.hide.set(Some(fam));
    bob.sync().unwrap();
    assert!(bob.problems.iter().any(|p| p.contains("isn't listed for you any more")), "{:?}", bob.problems);
    // The one that offers to leave comes first, for an app's one-problem banner.
    assert!(bob.problems[0].leave == Some(fam), "{:?}", bob.problems);

    bob.leave_vault(&fam).unwrap();
    assert!(!bob.hidden[&fam].has_changes() && bob.unsendable.is_empty() && bob.problems.is_empty(), "{:?}", bob.problems);
    bob.t.hide.set(None);
    bob.sync().unwrap();
    assert!(bob.problems.is_empty(), "{:?}", bob.problems);
    let _ = std::fs::remove_file(&path);
}

/// An older app's snapshot with a change pending, on a vault no other device
/// pushes to: a pull brings no manifest, so the client fetches the latest one to
/// take its `base`s from, and a big import still goes in parts.
#[test]
fn a_pending_older_snapshot_splits_a_big_import() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, stage_slack: Some(4096), ..Default::default() });
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    alice.sync().unwrap();
    let v = alice.default_vault().unwrap();
    let one = plaintext_core::new_item_id();
    alice.put_item(&v, one, item("One", "1")).unwrap();
    // An edit the older app couldn't send.
    alice.vaults.get_mut(&v).unwrap().put(one, item("One", "2"));
    let mut json = serde_json::to_value(&alice.vaults[&v]).unwrap();
    json.as_object_mut().unwrap().remove("exact_base");
    alice.vaults.insert(v, serde_json::from_value(json).unwrap());
    alice.stage_past = 1024;
    for i in 0..6 {
        alice.vaults.get_mut(&v).unwrap().put(plaintext_core::new_item_id(), Item { notes: "x".repeat(2000), ..item(&format!("I{i}"), "p") });
    }
    alice.sync().unwrap();
    assert!(!alice.vaults[&v].has_changes());
    assert_eq!(alice.vaults[&v].items().count(), 7);
    let _ = std::fs::remove_file(&path);
}

/// An older app's snapshot over the quota, holding a delete of an item another
/// device already deleted and an addition the server refuses (507): the pull
/// drops the delete, so dropping the addition too lets the owner revoke.
#[test]
fn an_older_snapshot_drops_a_delete_the_server_already_applied() {
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (ask, mut roomy) = join(Http::new(&url), "alice", "alice pw", None, "t");
    roomy.sync().unwrap();
    let v = roomy.default_vault().unwrap();
    let a = plaintext_core::new_item_id();
    roomy.put_item(&v, a, item("A", "a")).unwrap();
    roomy.put_item(&v, plaintext_core::new_item_id(), item("C", "c")).unwrap();
    let _ = join(Http::new(&url), "bob", "bob pw", None, "t");
    roomy.grant_vault(&v, "bob", Role::Writer, None, false).unwrap();
    let full = server_at(&path, plaintext_server::Config { open_signup: true, quota: Some(1), ..Default::default() });
    let mut d1 = login(&full, "alice pw", &ask);
    let mut d2 = login(&full, "alice pw", &ask);
    d1.sync().unwrap();
    d1.delete_item(&v, a).unwrap();
    d2.sync().unwrap();
    // What an older app could have left: a delete of `a` made offline, before the
    // pull that showed it gone, and an addition, both held back by a 507.
    let x = plaintext_core::new_item_id();
    {
        let vv = d2.vaults.get_mut(&v).unwrap();
        vv.put(x, item("X", "x"));
        vv.delete(a);
    }
    let mut json = serde_json::to_value(&d2.vaults[&v]).unwrap();
    json.as_object_mut().unwrap().remove("exact_base");
    d2.vaults.insert(v, serde_json::from_value(json).unwrap());
    assert!(matches!(d2.sync(), Err(Error::Server(507, _))));
    assert_eq!(d2.vaults[&v].deleted(), 0);
    d2.vaults.get_mut(&v).unwrap().delete(x);
    d2.sync().unwrap();
    assert!(!d2.vaults[&v].has_changes());
    d2.revoke(&v, "bob").unwrap();
    let _ = std::fs::remove_file(&path);
}

/// What a stolen session token alone can do is undone or held back (DESIGN "Known limits", #1604): an account the
/// admin disables can be turned back on, a disabled account's links stop opening, keyring bytes that don't open
/// lock nobody out, and an attachment deleted while its item still lists it comes back.
#[test]
fn stolen_session_damage_is_undone() {
    let (url, path) = server();
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (bsk, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    bob.sync().unwrap();

    // Disabled, bob's links stop opening; enabled again, they open, and he signs in. His agents stay off.
    bob.create_agent("bob-bot").unwrap().1.unwrap();
    bob.create_agent("bob-kid").unwrap().1.unwrap();
    exec(&path, "UPDATE accounts SET parent = 'bob-bot' WHERE username = 'bob-kid'");
    let link = bob.create_link(LINK_PAGE, &url, &item("Door code", "4711-door"), now() + 600, None).unwrap();
    let rest = link.split('#').nth(1).unwrap();
    let parts: Vec<&str> = rest.rsplitn(3, '/').collect();
    let (frag, lid) = (parts[0], parts[1].parse::<Hex>().unwrap());
    alice.disable_user("bob").unwrap();
    assert_eq!(status(open_link(&Http::new(&url), &lid, frag)), 404);
    assert_eq!(status(Session::login(Http::new(&url), &derive("bob pw", &bsk), "t")), 401);
    assert_eq!(status(alice.enable_user("bob-bot")), 409, "not while its owner is off");
    assert_eq!(status(alice.enable_user("nobody")), 404);
    alice.enable_user("bob").unwrap();
    assert_eq!(status(alice.enable_user("bob")), 409, "only a disabled one");
    let mut bob = login(&url, "bob pw", &bsk);
    bob.sync().unwrap();
    assert_eq!(open_link(&Http::new(&url), &lid, frag).unwrap().password, "4711-door");
    assert_eq!(status(bob.enable_user("bob-bot")), 403, "admins only");
    assert_eq!(status(alice.enable_user("bob-kid")), 409, "a child agent is off for good");
    assert_eq!(count(&path, "SELECT COUNT(*) FROM accounts WHERE username LIKE 'bob-%' AND disabled = 0"), 0);
    alice.enable_user("bob-bot").unwrap();

    // Deleting one, invited by mistake say: only the admin, only a disabled account, and only with the admin's password.
    let (_, mut dave) = join(Http::new(&url), "dave", "dave pw", Some(&alice.invite().unwrap()), "phone");
    dave.sync().unwrap();
    let (_, mut erin) = join(Http::new(&url), "erin", "erin pw", Some(&alice.invite().unwrap()), "phone");
    erin.sync().unwrap();
    dave.create_agent("dave-bot").unwrap().1.unwrap();
    let admin = derive("alice pw", &ask);
    assert_eq!(status(alice.delete_user("dave", &admin)), 409, "disabled first");
    assert_eq!(status(erin.delete_user("dave", &derive("alice pw", &ask))), 403, "admins only");
    assert_eq!(status(alice.delete_user("alice", &admin)), 403, "not their own, which has its own rules");
    let club = dave.create_vault("Club").unwrap();
    dave.share_vault(&club, "erin", Role::Writer, None).unwrap();
    alice.disable_user("dave").unwrap();
    assert_eq!(status(alice.delete_user("dave", &derive("guess", &ask))), 401, "a session alone isn't enough");
    // A signature for someone else, or for deleting the admin's own account, deletes nobody.
    let host = plaintext_core::crypto::server_host(&url);
    for req in [plaintext_core::delete_user(&admin, "erin", now_ms(), &host), plaintext_core::delete_account(&admin, now_ms(), &host)] {
        assert_eq!(status(alice.call::<()>("DELETE", "/v1/users/dave", Some(&req))), 401);
    }
    assert!(matches!(alice.delete_user("dave", &admin), Err(Error::Refused(_))), "erin uses a vault only dave owns");
    assert_eq!(count(&path, "SELECT COUNT(*) FROM accounts WHERE username LIKE 'dave%'"), 2, "nothing went");
    erin.leave_vault(&club).unwrap();
    alice.delete_user("dave", &admin).unwrap();
    assert_eq!(count(&path, "SELECT COUNT(*) FROM accounts WHERE username LIKE 'dave%'"), 0, "his agent went with him");
    assert_eq!(status(alice.delete_user("dave", &admin)), 404);

    // Keyring bytes that don't open, however often a stolen session writes them, lock nobody out: the server kept
    // the copy from before that session first wrote, which the next save puts back.
    let junk_of = |s: &Session<Http>, n: usize| {
        for _ in 0..2 {
            let acct: AccountResponse = s.call("GET", "/v1/account", NONE).unwrap();
            s.call::<()>("PUT", "/v1/account/keyring", Some(&KeyringPut { expected_counter: acct.keyring_counter, keyring: B64(vec![7; n]), keep_previous: false })).unwrap();
        }
    };
    let junk = |s: &Session<Http>| junk_of(s, 300);
    let opens = |s: &Session<Http>| Keyring::open(&s.account, &s.call::<AccountResponse>("GET", "/v1/account", NONE).unwrap().keyring.0).is_ok();
    junk(&bob);
    assert!(!opens(&bob));
    let mut b2 = login(&url, "bob pw", &bsk);
    b2.sync().unwrap();
    assert!(opens(&b2));
    // What another session saved last is what comes back.
    let code = alice.invite().unwrap();
    join(Http::new(&url), "carol", "carol pw", Some(&code), "t");
    b2.pin_user("carol").unwrap();
    b2.save_keyring().unwrap();
    junk(&bob);
    let mut b3 = login(&url, "bob pw", &bsk);
    assert!(b3.keyring.contacts.contains_key("carol"));
    // Putting it back keeps no junk, so the thief's next write still leaves a good copy kept, and a keyring past the
    // free 256 KiB (these bytes stand in for a big one) isn't kept either: the copy kept before stays.
    b3.sync().unwrap();
    assert!(opens(&b3));
    junk_of(&b3, 300_000);
    junk(&bob);
    assert!(login(&url, "bob pw", &bsk).keyring.contacts.contains_key("carol"));
    // An account none is kept for yet (made after the migration seeded them, an agent that never pinned anyone) keeps
    // the keyring a first junk write replaces, even one that claims to replace junk.
    let code = alice.invite().unwrap();
    let (dsk, dave) = join(Http::new(&url), "dave", "dave pw", Some(&code), "t");
    exec(&path, "UPDATE accounts SET keyring_prev = NULL, keyring_by = NULL WHERE username = 'dave'");
    for _ in 0..2 {
        let acct: AccountResponse = dave.call("GET", "/v1/account", NONE).unwrap();
        dave.call::<()>("PUT", "/v1/account/keyring", Some(&KeyringPut { expected_counter: acct.keyring_counter, keyring: B64(vec![7; 300]), keep_previous: true })).unwrap();
    }
    assert!(!opens(&dave));
    login(&url, "dave pw", &dsk).sync().unwrap();
    assert!(opens(&dave));
    // A session that holds the keyring already puts its own copy back; so does one resumed.
    junk(&bob);
    bob.sync().unwrap();
    assert!(opens(&bob));
    junk(&bob);
    let account = Account { id: bob.account.id, account_key: bob.account.account_key.clone() };
    Session::resume(Http::new(&url), bob.token.clone(), account).unwrap().sync().unwrap();
    assert!(opens(&bob));

    // An attachment deleted by a stolen session comes back with bob's next listing, as long as an item lists it; its
    // bytes can't be swapped either.
    let personal = bob.default_vault().unwrap();
    let f = bob.upload_file(&personal, "id.pdf", b"passport").unwrap();
    bob.put_item(&personal, plaintext_core::new_item_id(), Item { files: vec![f.clone()], ..item("ID", "x") }).unwrap();
    let path_f = format!("/v1/vaults/{personal}/files/{}", f.id);
    assert_eq!(status(block_on(raw_async(&bob.t, "PUT", &path_f, Some(&bob.token), Some(b"forged".to_vec())))), 409);
    let gone = bob.upload_file(&personal, "unlisted.pdf", b"junk").unwrap();
    for id in [&f.id, &gone.id] {
        bob.call::<()>("DELETE", &format!("/v1/vaults/{personal}/files/{id}"), NONE).unwrap();
    }
    let listed = |s: &Session<Http>| s.files(&personal).unwrap().files.into_iter().map(|f| f.id).collect::<Vec<_>>();
    assert!(!listed(&bob).contains(&f.id));
    bob.files_listed.clear();
    bob.sync().unwrap();
    assert!(listed(&bob).contains(&f.id) && !listed(&bob).contains(&gone.id), "one no item lists stays deleted");
    assert_eq!(bob.download_file(&personal, &f).unwrap(), b"passport");
    let _ = std::fs::remove_file(&path);
}

/// DESIGN "Signing in with a security key": a key, the approval page, recovery
/// codes and trusted devices, over real HTTP with a software key.
#[test]
fn security_key_for_sign_in() {
    use plaintext_core::crypto::{rp_id, signin_key_add_challenge};
    let (url, path) = server();
    let (sk, mut alice) = join(Http::new(&url), "alice", "pw-a", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    join(Http::new(&url), "bob", "pw-b", Some(&code), "phone");
    let d = derive("pw-a", &sk);
    let host = Http::new(&url).host();
    let rp = rp_id(&host);
    let mut key = plaintext_server::SoftKey::new();
    // A change must be signed later than the last one (even a refused one): `login_ms` keeps them apart.
    let add = |key: &mut plaintext_server::SoftKey, d: &Derived, name: &str| {
        let ts = login_ms();
        let proof = key.assert(&rp, &signin_key_add_challenge(&d.account_id, ts), &url);
        alice.change_signin_keys(d, ts, &SigninKeyAction::Add { name: name.into(), rp_id: rp.clone(), registration: B64(key.register(&rp)), proof, trust: None })
    };
    // Only the password adds a key, and the proof must be by the key added.
    assert_eq!(status(add(&mut key, &derive("wrong", &sk), "blue")), 401);
    let ts = login_ms();
    let other = plaintext_server::SoftKey::new().assert(&rp, &signin_key_add_challenge(&d.account_id, ts), &url);
    let bad = SigninKeyAction::Add { name: "blue".into(), rp_id: rp.clone(), registration: B64(key.register(&rp)), proof: other, trust: None };
    assert_eq!(status(alice.change_signin_keys(&d, ts, &bad)), 400);
    // Refused, but its timestamp is spent all the same.
    assert_eq!(status(alice.change_signin_keys(&d, ts, &bad)), 401);
    let added = add(&mut key, &d, "blue").unwrap();
    let codes = added.codes;
    assert_eq!(codes.len(), 10);
    // The device that added it is trusted, as after a sign-in with it.
    assert!(matches!(Session::sign_in(Http::new(&url), &d, "laptop", added.trust.as_deref()).unwrap(), SignIn::Done(_)));
    assert_eq!(status(add(&mut key, &d, "blue again")), 409);
    assert_eq!(status(add(&mut plaintext_server::SoftKey::new(), &d, "blue")), 409, "names are unique");
    let listed = alice.signin_keys().unwrap();
    assert_eq!((listed.keys.len(), listed.codes_left, listed.keys[0].name.as_str()), (1, 10, "blue"));

    // Apps that can't do keys are told so; new ones get a pending sign-in.
    assert_eq!(status(Session::login(Http::new(&url), &d, "old app")), 403);
    let pending = |device: &str, trust: Option<&str>| match Session::sign_in(Http::new(&url), &d, device, trust).unwrap() {
        SignIn::Key(p) => p,
        SignIn::Done(_) => panic!("signed in without the key"),
    };
    let mut p = pending("phone", None);
    assert_eq!(p.needed.keys, vec![KeyCred { id: B64(key.id.clone()), rp_id: rp.clone() }]);
    assert_eq!(p.rp_id(), rp);
    assert_eq!(status(p.finish(None, None)), 409);
    let wrong_challenge = key.assert(&rp, b"another challenge", &url);
    assert_eq!(status(p.finish(Some(wrong_challenge), None)), 401);
    let elsewhere = key.assert(&rp, &p.needed.challenge.0, "https://evil.example");
    assert_eq!(status(p.finish(Some(elsewhere), None)), 401);
    let a = key.assert(&rp, &p.needed.challenge.0, &url);
    let (s, trust) = p.finish(Some(a), None).unwrap();
    assert_eq!(s.username(), "alice");
    assert!(p.finish(None, None).is_err(), "finished once");
    // A replayed answer doesn't finish another sign-in.
    let mut p2 = pending("phone", None);
    let old = key.assert(&rp, &p2.needed.challenge.0, &url);
    key.count -= 1;
    let again = key.assert(&rp, &p2.needed.challenge.0, &url);
    p2.finish(Some(old), None).unwrap();
    let mut p3 = pending("phone", None);
    assert_eq!(status(p3.finish(Some(again), None)), 401);

    // The device that used the key isn't asked again; another one is.
    assert!(matches!(Session::sign_in(Http::new(&url), &d, "phone", Some(&trust)).unwrap(), SignIn::Done(_)));
    assert!(matches!(Session::sign_in(Http::new(&url), &d, "phone", Some("made-up")).unwrap(), SignIn::Key(_)));
    // Ending that device's session (a stolen laptop) stops trusting it, even with its token.
    let SignIn::Done(again) = Session::sign_in(Http::new(&url), &d, "phone", Some(&trust)).unwrap() else { panic!("trusted") };
    let id = again.sessions().unwrap().into_iter().find(|x| x.current).unwrap().id;
    alice.end_session(&id).unwrap();
    let SignIn::Key(mut p) = Session::sign_in(Http::new(&url), &d, "phone", Some(&trust)).unwrap() else { panic!("still trusted after its session ended") };
    let (_, trust) = p.finish(Some(key.assert(&rp, &p.needed.challenge.0, &url)), None).unwrap();
    // A device ending its own other session, as the CLI does for its unlock keys, stays trusted
    // when it says so (a user signing a session out always revokes: a copied token looks the same).
    let signed_in = || match Session::sign_in(Http::new(&url), &d, "phone", Some(&trust)).unwrap() {
        SignIn::Done(s) => s,
        SignIn::Key(_) => panic!("no longer trusted"),
    };
    let current = |s: &Session<Http>| s.sessions().unwrap().into_iter().find(|x| x.current).unwrap().id;
    let (one, two) = (signed_in(), signed_in());
    one.end_own_session(&current(&two)).unwrap();
    alice.end_own_session(&current(&one)).unwrap();
    assert!(matches!(Session::sign_in(Http::new(&url), &d, "phone", Some(&trust)).unwrap(), SignIn::Key(_)), "kept only by the same trust");
    let SignIn::Key(mut p) = Session::sign_in(Http::new(&url), &d, "phone", None).unwrap() else { panic!("trusted") };
    let (_, trust) = p.finish(Some(key.assert(&rp, &p.needed.challenge.0, &url)), None).unwrap();
    let signed_in = || match Session::sign_in(Http::new(&url), &d, "phone", Some(&trust)).unwrap() {
        SignIn::Done(s) => s,
        SignIn::Key(_) => panic!("no longer trusted"),
    };
    signed_in().logout().unwrap();
    signed_in();
    // Trust lapses 90 days after the device last signed in.
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    db.execute_batch("UPDATE trusted_devices SET used = used - 89 * 86400").unwrap();
    assert!(matches!(Session::sign_in(Http::new(&url), &d, "phone", Some(&trust)).unwrap(), SignIn::Done(_)), "renewed by that sign-in");
    db.execute_batch("UPDATE trusted_devices SET used = used - 90 * 86400").unwrap();
    assert!(matches!(Session::sign_in(Http::new(&url), &d, "phone", Some(&trust)).unwrap(), SignIn::Key(_)), "lapsed");
    drop(db);

    // The approval page takes the key's answer, then the app finishes.
    let t = Http::new(&url);
    let page = t.send("GET", "/v1/login/key", None, None).unwrap();
    assert!(page.0 == 200 && String::from_utf8_lossy(&page.1).contains("key.js"));
    let p = pending("extension", None);
    let c = hex::encode(&p.needed.challenge.0);
    let (code, body) = t.send("GET", &format!("/v1/login/approve/{c}"), None, None).unwrap();
    let approval: Approval = serde_json::from_slice(&body).unwrap();
    assert_eq!((code, approval.username.as_str(), approval.device.as_str()), (200, "alice", "extension"));
    // It shows where and when the sign-in started, and the page's own address only from another network.
    assert_eq!((approval.ip.as_str(), approval.yours), ("127.0.0.1", None));
    assert!(approval.started.abs_diff(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()) < 60);
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    db.execute_batch("UPDATE pending_logins SET ip = '203.0.113.7'").unwrap();
    let approval: Approval = serde_json::from_slice(&t.send("GET", &format!("/v1/login/approve/{c}"), None, None).unwrap().1).unwrap();
    assert_eq!((approval.ip.as_str(), approval.yours.as_deref()), ("203.0.113.7", Some("127.0.0.1")));
    drop(db);
    let a = serde_json::to_vec(&key.assert(&rp, &p.needed.challenge.0, &url)).unwrap();
    assert_eq!(t.send("POST", &format!("/v1/login/approve/{c}"), None, Some(a.clone())).unwrap().0, 204);
    assert_eq!(t.send("POST", &format!("/v1/login/approve/{c}"), None, Some(a)).unwrap().0, 404, "approved once");
    assert!(p.page().ends_with(&c));
    // Picked up again elsewhere (the extension's background may have been stopped meanwhile).
    let mut p = Pending::restore(Http::new(&url), &p.state()).unwrap();
    let (mut approved, trust_none) = p.finish(None, None).unwrap();
    // The page can be phished: its approval earns no trust, and no say over the keys.
    assert_eq!(trust_none, "");
    for action in [SigninKeyAction::Codes, SigninKeyAction::Remove { id: B64(key.id.clone()) }, SigninKeyAction::DirectOnly { on: true }] {
        assert_eq!(status(approved.change_signin_keys(&d, login_ms(), &action)), 403);
    }
    // Nor can its refused changes spend timestamps ahead of the owner's (the owner's next change
    // below, stamped now, would get a 401).
    assert_eq!(status(approved.change_signin_keys(&d, now_ms() + 100_000, &SigninKeyAction::Codes)), 403);
    // Nor over the password or the account, which it could otherwise take from the owner for good.
    assert_eq!(status(approved.change_password(&d, &sk, "stolen")), 403);
    assert_eq!(status(approved.delete_account(&d)), 403);

    // A recovery code works once.
    let mut p = pending("borrowed", None);
    assert_eq!(status(p.finish(None, Some("00000-00000-00000-00000"))), 401);
    assert!(!p.finish(None, Some(&codes[0].to_uppercase().replace('-', " "))).unwrap().1.is_empty(), "a recovery code earns trust");
    assert_eq!(status(pending("borrowed", None).finish(None, Some(&codes[0]))), 401);
    assert_eq!(alice.signin_keys().unwrap().codes_left, 9);
    std::thread::sleep(std::time::Duration::from_millis(2));
    let ts = login_ms();
    let fresh = alice.change_signin_keys(&d, ts, &SigninKeyAction::Codes).unwrap().codes;
    // A captured change can't be replayed to replace the codes again.
    assert_eq!(status(alice.change_signin_keys(&d, ts, &SigninKeyAction::Codes)), 401);
    assert_eq!(status(pending("borrowed", None).finish(None, Some(&codes[1]))), 401, "replaced");
    pending("borrowed", None).finish(None, Some(&fresh[0])).unwrap();

    // Adding a key from a trusted device replaces its tokens in every session that carried them,
    // so ending any of them still revokes the device: the token its session came with, and the one
    // it holds (newer, when it has signed in with the key since: a CLI's unlock-key sessions).
    let mut with_key = || {
        let SignIn::Key(mut p) = Session::sign_in(Http::new(&url), &d, "phone", None).unwrap() else { panic!("trusted") };
        p.finish(Some(key.assert(&rp, &p.needed.challenge.0, &url)), None).unwrap().1
    };
    let signed_in = |trust: &str| match Session::sign_in(Http::new(&url), &d, "phone", Some(trust)).unwrap() {
        SignIn::Done(s) => s,
        SignIn::Key(_) => panic!("no longer trusted"),
    };
    let needs_key = |trust: &str| matches!(Session::sign_in(Http::new(&url), &d, "phone", Some(trust)).unwrap(), SignIn::Key(_));
    let old = with_key();
    let (one, two, four) = (signed_in(&old), signed_in(&old), signed_in(&old));
    let held = with_key();
    signed_in(&held);
    let mut backup = plaintext_server::SoftKey::new();
    let ts = login_ms();
    let proof = backup.assert(&rp, &signin_key_add_challenge(&d.account_id, ts), &url);
    let backup_add = SigninKeyAction::Add { name: "backup".into(), rp_id: rp.clone(), registration: B64(backup.register(&rp)), proof, trust: Some(held.clone()) };
    let newer = two.change_signin_keys(&d, ts, &backup_add).unwrap().trust.unwrap();
    assert!(needs_key(&held), "the token it held is gone");
    signed_in(&newer);
    alice.end_session(&current(&four)).unwrap();
    assert!(needs_key(&newer), "revoked with a session that came with the old token");
    // Its other sessions' trust ended with it, so they have no say over the keys any more.
    assert_eq!(status(one.change_signin_keys(&d, login_ms(), &SigninKeyAction::Codes)), 403);
    assert!(alice.change_signin_keys(&d, login_ms(), &SigninKeyAction::Remove { id: B64(backup.id.clone()) }).unwrap().codes.is_empty());
    let (trust, other) = (with_key(), with_key());
    // Revoked by value (forgetting the account on a device), with no session needed: the device
    // needs the key again, and the session that came with it has no say over the keys any more.
    let mine = signed_in(&trust);
    let revoke = |t: &str, token: Option<&str>| {
        let body = serde_json::to_vec(&serde_json::json!({ "trust": t })).unwrap();
        Http::new(&url).send("POST", "/v1/account/trust/revoke", token, Some(body)).unwrap().0
    };
    assert_eq!(revoke("not a token", None), 204, "the same answer for any token");
    assert_eq!(revoke(&trust, Some("an ended session")), 204, "a session isn't needed or checked");
    assert!(needs_key(&trust), "revoked");
    assert!(!needs_key(&other), "another device's trust stays");
    assert_eq!(status(mine.change_signin_keys(&d, login_ms(), &SigninKeyAction::Codes)), 403);

    // A new password: every device needs the key again.
    alice.change_password(&d, &sk, "pw-b").unwrap();
    let d = derive("pw-b", &sk);
    // Except the one that changed it: the key vouched for its trust, which it keeps.
    alice.change_signin_keys(&d, login_ms(), &SigninKeyAction::DirectOnly { on: false }).unwrap();
    let SignIn::Key(mut p) = Session::sign_in(Http::new(&url), &d, "phone", Some(&trust)).unwrap() else { panic!("still trusted") };
    let (alice, _) = p.finish(Some(key.assert(&rp, &p.needed.challenge.0, &url)), None).unwrap();

    // Only a key asked directly: the page is refused, before and after the key's answer.
    let pending = |device: &str, trust: Option<&str>| match Session::sign_in(Http::new(&url), &d, device, trust).unwrap() {
        SignIn::Key(p) => p,
        SignIn::Done(_) => panic!("signed in without the key"),
    };
    alice.change_signin_keys(&d, login_ms(), &SigninKeyAction::DirectOnly { on: true }).unwrap();
    assert!(alice.signin_keys().unwrap().direct_only);
    let mut p = pending("tablet", None);
    let c = hex::encode(&p.needed.challenge.0);
    assert_eq!(t.send("GET", &format!("/v1/login/approve/{c}"), None, None).unwrap().0, 403);
    let a = serde_json::to_vec(&key.assert(&rp, &p.needed.challenge.0, &url)).unwrap();
    assert_eq!(t.send("POST", &format!("/v1/login/approve/{c}"), None, Some(a)).unwrap().0, 403);
    assert_eq!(status(p.finish(None, None)), 403);
    // Turned on while a sign-in was already approved there: still refused.
    alice.change_signin_keys(&d, login_ms(), &SigninKeyAction::DirectOnly { on: false }).unwrap();
    let mut p = pending("tablet", None);
    let c = hex::encode(&p.needed.challenge.0);
    let a = serde_json::to_vec(&key.assert(&rp, &p.needed.challenge.0, &url)).unwrap();
    assert_eq!(t.send("POST", &format!("/v1/login/approve/{c}"), None, Some(a)).unwrap().0, 204);
    alice.change_signin_keys(&d, login_ms(), &SigninKeyAction::DirectOnly { on: true }).unwrap();
    assert_eq!(status(p.finish(None, None)), 403);
    // The key asked directly, or a recovery code, still signs in.
    let mut p = pending("tablet", None);
    p.finish(Some(key.assert(&rp, &p.needed.challenge.0, &url)), None).unwrap();
    pending("tablet", None).finish(None, Some(&fresh[1])).unwrap();
    // A session approved on the page (before) can't turn it off.
    let SignIn::Key(mut p) = Session::sign_in(Http::new(&url), &d, "phone", None).unwrap() else { panic!("trusted") };
    alice.change_signin_keys(&d, login_ms(), &SigninKeyAction::DirectOnly { on: false }).unwrap();
    let c = hex::encode(&p.needed.challenge.0);
    let a = serde_json::to_vec(&key.assert(&rp, &p.needed.challenge.0, &url)).unwrap();
    assert_eq!(t.send("POST", &format!("/v1/login/approve/{c}"), None, Some(a)).unwrap().0, 204);
    let (approved, _) = p.finish(None, None).unwrap();
    assert_eq!(status(approved.change_signin_keys(&d, login_ms(), &SigninKeyAction::DirectOnly { on: false })), 403);
    // Nor use the admin's flag to turn anyone off, or on (#1604).
    assert_eq!(status(approved.disable_user("bob")), 403);
    assert_eq!(status(approved.enable_user("bob")), 403);
    // Turning it on ends that session; the recovery codes stay.
    let codes_left = alice.signin_keys().unwrap().codes_left;
    alice.change_signin_keys(&d, login_ms(), &SigninKeyAction::DirectOnly { on: true }).unwrap();
    assert_eq!(status(approved.signin_keys()), 401);
    assert_eq!((alice.signin_keys().unwrap().direct_only, alice.signin_keys().unwrap().codes_left), (true, codes_left));

    // Removing the last key turns it off.
    let mut p = pending("tablet", None);
    let (tablet, _) = p.finish(Some(key.assert(&rp, &p.needed.challenge.0, &url)), None).unwrap();
    assert_eq!(status(alice.change_signin_keys(&d, login_ms(), &SigninKeyAction::Remove { id: B64(vec![1]) })), 404);
    assert!(alice.change_signin_keys(&d, login_ms(), &SigninKeyAction::Remove { id: B64(key.id.clone()) }).unwrap().codes.is_empty());
    assert!(matches!(Session::sign_in(Http::new(&url), &d, "phone", None).unwrap(), SignIn::Done(_)));
    assert_eq!(alice.signin_keys().unwrap().codes_left, 0);
    assert!(!alice.signin_keys().unwrap().direct_only, "and the setting with it");
    assert_eq!(status(alice.change_signin_keys(&d, login_ms(), &SigninKeyAction::DirectOnly { on: true })), 409);
    // A session the old keys let in counts for nothing under new ones: its trust ended with them.
    let first = add(&mut plaintext_server::SoftKey::new(), &d, "green").unwrap();
    assert_eq!(first.codes.len(), 10);
    assert_eq!(status(tablet.change_signin_keys(&d, login_ms(), &SigninKeyAction::Codes)), 403);
    assert_eq!(status(tablet.change_password(&d, &sk, "pw-c")), 403);
    let SignIn::Done(laptop) = Session::sign_in(Http::new(&url), &d, "laptop", first.trust.as_deref()).unwrap() else { panic!("not trusted") };
    laptop.change_signin_keys(&d, login_ms(), &SigninKeyAction::DirectOnly { on: true }).unwrap();
    assert_eq!(status(tablet.signin_keys()), 401, "and turning direct-only on ends it");
    let _ = std::fs::remove_file(&path);
}

/// On an open server, asking whether the approval page has approved a sign-in
/// yet (409) isn't a failed login, so waiting for it never runs into the limit.
#[test]
fn waiting_for_the_approval_page_isnt_rate_limited() {
    use plaintext_core::crypto::{rp_id, signin_key_add_challenge};
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (sk, alice) = join(Http::new(&url), "alice", "pw-a", None, "laptop");
    let d = derive("pw-a", &sk);
    let rp = rp_id(&Http::new(&url).host());
    let mut key = plaintext_server::SoftKey::new();
    let ts = login_ms();
    let proof = key.assert(&rp, &signin_key_add_challenge(&d.account_id, ts), &url);
    alice.change_signin_keys(&d, ts, &SigninKeyAction::Add { name: "blue".into(), rp_id: rp.clone(), registration: B64(key.register(&rp)), proof, trust: None }).unwrap();
    let SignIn::Key(mut p) = Session::sign_in(Http::new(&url), &d, "phone", None).unwrap() else { panic!("signed in without the key") };
    assert!((0..35).all(|_| status(p.finish(None, None)) == 409));
    let a = key.assert(&rp, &p.needed.challenge.0, &url);
    p.finish(Some(a), None).unwrap();
    let _ = std::fs::remove_file(&path);
}

/// Wrong recovery codes count as failed logins on an open server (a right one still works: at 80
/// random bits, and only after the password and Secret Key, they can't be guessed anyway), a
/// pending sign-in lasts 5 minutes, and an account has at most 10 sign-in keys.
#[test]
fn recovery_codes_pending_sign_ins_and_the_key_cap() {
    use plaintext_core::crypto::{rp_id, signin_key_add_challenge};
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, limit_clock: Some(|| 0), ..Default::default() });
    let (sk, alice) = join(Http::new(&url), "alice", "pw-a", None, "laptop");
    let d = derive("pw-a", &sk);
    let rp = rp_id(&Http::new(&url).host());
    let add = |name: &str| {
        let mut key = plaintext_server::SoftKey::new();
        let ts = login_ms();
        let proof = key.assert(&rp, &signin_key_add_challenge(&d.account_id, ts), &url);
        alice.change_signin_keys(&d, ts, &SigninKeyAction::Add { name: name.into(), rp_id: rp.clone(), registration: B64(key.register(&rp)), proof, trust: None })
    };
    let codes = add("key 1").unwrap().codes;
    // Five minutes after the signed login, the key's answer comes too late.
    let SignIn::Key(mut p) = Session::sign_in(Http::new(&url), &d, "phone", None).unwrap() else { panic!("signed in without the key") };
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    db.execute_batch("UPDATE pending_logins SET expires = expires - 300").unwrap();
    let Err(Error::Server(401, m)) = p.finish(None, Some(&codes[1])) else { panic!("finished an expired sign-in") };
    assert!(m.contains("too long"), "{m}");
    drop(db);
    let SignIn::Key(mut p) = Session::sign_in(Http::new(&url), &d, "phone", None).unwrap() else { panic!("signed in without the key") };
    // That failed attempt counted: 29 more.
    assert!((0..29).all(|_| status(p.finish(None, Some("aaaaa-aaaaa-aaaaa-aaaaa"))) == 401));
    assert_eq!(status(p.finish(None, Some("aaaaa-aaaaa-aaaaa-aaaaa"))), 429);
    assert!(!p.finish(None, Some(&codes[0])).unwrap().1.is_empty(), "a right code still signs in");
    for n in 2..=10 {
        add(&format!("key {n}")).unwrap();
    }
    let Err(Error::Server(409, m)) = add("key 11") else { panic!("an 11th key") };
    assert!(m.contains("at most 10"), "{m}");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn recently_deleted() {
    use plaintext_core::item::TRASH_MS;
    let (url, path) = server();
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    let shared = alice.create_vault("Shared").unwrap();
    alice.share_vault(&shared, "bob", Role::Reader, None).unwrap();
    let (old, fresh, back) = (plaintext_core::new_item_id(), plaintext_core::new_item_id(), plaintext_core::new_item_id());
    // Trashed 30 days ago by some device; a push alone doesn't purge.
    for (id, title) in [(old, "Old"), (back, "Back")] {
        let mut it = item(title, "pw");
        it.trash(now_ms() - TRASH_MS - 1000);
        alice.put_item(&shared, id, it).unwrap();
    }
    alice.put_item(&shared, fresh, item("Fresh", "pw")).unwrap();
    // Trashed, then unarchived by an app from before `trashed`, which kept it as it was.
    let stale = plaintext_core::new_item_id();
    let mut it = item("Stale", "pw");
    it.trash(now_ms() - TRASH_MS - 1000);
    it.archived = false;
    alice.put_item(&shared, stale, it).unwrap();
    alice.set_trashed(&shared, fresh, true).unwrap();
    assert!(alice.find("Fresh", None).is_empty() && alice.one_in("Fresh", None, true).unwrap().1 == fresh);
    assert_eq!(alice.items(Some(&shared), true).count(), 3);

    // A reader never purges: it couldn't send the deletes.
    bob.sync().unwrap();
    assert_eq!(bob.items(Some(&shared), true).count(), 3);
    assert!(!bob.vaults[&shared].has_changes());

    // Restored before a writer syncs: that sync's pull comes first, so it stays.
    alice.set_trashed(&shared, back, false).unwrap();
    let mut alice2 = login(&url, "alice pw", &ask);
    alice2.sync().unwrap();
    assert!(alice2.vaults[&shared].get(&old).is_none(), "a writer's sync deletes what Recently Deleted kept 30 days");
    assert_eq!(alice2.one("Back", None).unwrap().1, back);
    assert!(!alice2.vaults[&shared].has_changes(), "the delete went out");
    bob.sync().unwrap();
    assert!(bob.vaults[&shared].get(&old).is_none());
    assert_eq!(bob.items(Some(&shared), true).map(|(_, i, _)| i).collect::<Vec<_>>(), [fresh]);
    assert!(!bob.vaults[&shared].get(&back).unwrap().archived, "restored to the list it was in");
    // The older app's unarchive is live, and a writer's sync drops its `trashed`, so
    // that app archiving it again can't send it back to Recently Deleted, 30 days on.
    let st = bob.vaults[&shared].get(&stale).unwrap();
    assert!(!st.is_trashed() && st.trashed == 0);

    // Deleting for good: a title in both lists is ambiguous unless only one side
    // matches it exactly; it never falls to the live item.
    let gh_old = plaintext_core::new_item_id();
    let mut it = item("GitHub", "old");
    it.trash(now_ms());
    alice.put_item(&shared, gh_old, it).unwrap();
    let gh_new = plaintext_core::new_item_id();
    alice.put_item(&shared, gh_new, item("GitHub", "new")).unwrap();
    assert!(alice.one_anywhere("GitHub", None).is_err());
    assert!(alice.one_anywhere("git", None).is_err());
    assert_eq!(alice.one_anywhere(&gh_old.to_string()[..12], None).unwrap().1, gh_old);
    alice.put_item(&shared, gh_new, item("GitHub Work", "new")).unwrap();
    assert_eq!(alice.one_anywhere("GitHub", None).unwrap().1, gh_old, "the exact match wins");
    assert_eq!(alice.one_anywhere("GitHub Work", None).unwrap().1, gh_new);
    assert_eq!(alice.one_anywhere("Back", None).unwrap().1, back, "only live");
    let gh_work = plaintext_core::new_item_id();
    let mut it = item("Old GitHub Work", "old");
    it.trash(now_ms());
    alice.put_item(&shared, gh_work, it).unwrap();
    assert_eq!(alice.one_anywhere("GitHub Work", None).unwrap().1, gh_new, "the live exact match wins");
    // A short id prefix is no exact match: it could be a word.
    let short = gh_new.to_string()[..4].to_string();
    let mut it = item(&format!("Old {short}"), "old");
    it.trash(now_ms());
    alice.put_item(&shared, plaintext_core::new_item_id(), it).unwrap();
    assert!(alice.one_anywhere(&short, None).is_err());
    // Deleting for good from Recently Deleted spares an item restored meanwhile on
    // another device, once that restore is merged here.
    let mut alice3 = login(&url, "alice pw", &ask);
    alice3.sync().unwrap();
    alice3.set_trashed(&shared, gh_old, false).unwrap();
    alice.sync().unwrap();
    assert!(matches!(alice.purge_item(&shared, gh_old), Err(Error::NotFound(_))));
    assert!(!alice.vaults[&shared].get(&gh_old).unwrap().is_trashed());
    alice.purge_item(&shared, gh_work).unwrap();
    alice3.sync().unwrap();
    assert!(alice3.vaults[&shared].get(&gh_work).is_none() && alice3.vaults[&shared].get(&gh_old).is_some());

    // A trash time from a clock running ahead is brought back to the server's.
    let ahead = plaintext_core::new_item_id();
    let mut it = item("Ahead", "pw");
    it.trash(now_ms() + 10 * TRASH_MS);
    alice.put_item(&shared, ahead, it).unwrap();
    alice.sync().unwrap();
    alice.collect_files(&shared, 0).unwrap();
    let a = alice.vaults[&shared].get(&ahead).unwrap();
    assert!(a.is_trashed() && a.trashed <= now_ms() + 60_000, "{}", a.trashed);
    assert!(!alice.vaults[&shared].has_changes());

    // One clock can't cut the 30 days short: a server clock 30 days ahead alone purges nothing,
    alice.sync().unwrap();
    alice.collect_files(&shared, TRASH_MS / 1000 + 2).unwrap();
    assert!(alice.vaults[&shared].get(&fresh).unwrap().is_trashed() && !alice.vaults[&shared].has_changes());
    // and one 40 days behind neither clamps a correct stamp back nor back-dates a new one.
    let (was, behind) = (alice.vaults[&shared].get(&fresh).unwrap().trashed, -40 * 24 * 3600 * 1000);
    alice.clock_offset = Some(behind);
    assert!(!alice.tidy_trash(&shared));
    assert_eq!(alice.vaults[&shared].get(&fresh).unwrap().trashed, was);
    alice.set_trashed(&shared, gh_new, true).unwrap();
    assert!(alice.vaults[&shared].get(&gh_new).unwrap().trashed >= was);
    // Expired by both clocks, it goes. (The listing tells the time in whole seconds.)
    let mut it = alice.vaults[&shared].get(&fresh).unwrap().clone();
    it.trashed -= TRASH_MS;
    alice.put_item(&shared, fresh, it).unwrap();
    alice.collect_files(&shared, 2).unwrap();
    assert!(alice.vaults[&shared].get(&fresh).is_none() && !alice.vaults[&shared].has_changes());
    let _ = std::fs::remove_file(&path);
}


/// Answers `POST /v1/agents` with a network error after the server took it.
struct LostAnswer(Http);

impl Transport for LostAnswer {
    fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
        let r = self.0.send(method, path, token, body)?;
        if method == "POST" && path == "/v1/agents" {
            return Err(Error::Network("connection reset".into()));
        }
        Ok(r)
    }
    fn host(&self) -> String {
        self.0.host()
    }
}

#[test]
fn a_refused_agent_leaves_no_pin() {
    let (url, _path) = server();
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let (code1, code2) = (alice.invite().unwrap(), alice.invite().unwrap());
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code1), "phone");
    join(Http::new(&url), "carol", "carol pw", Some(&code2), "phone");
    assert!(!bob.keyring.contacts.contains_key("carol"));

    // Carol's name is taken: no pin for her, so sharing with her still works.
    assert_eq!(status(bob.create_agent("carol")), 409);
    assert!(!bob.keyring.contacts.contains_key("carol"));
    assert!(!bob.keyring_dirty);
    let v = bob.create_vault("Shared").unwrap();
    bob.share_vault(&v, "carol", Role::Reader, None).unwrap();
    assert!(!bob.keyring.contacts["carol"].verified);

    // The server made the agent but its answer was lost: the key still comes back, pinned.
    let mut alice = Session::login(LostAnswer(Http::new(&url)), &derive("alice pw", &ask), "t").unwrap();
    let key = alice.create_agent("ci-bot").unwrap().0;
    assert!(alice.keyring.contacts["ci-bot"].verified);
    Session::login(Http::new(&url), &derive_agent(&key), "ci").unwrap();
}

#[test]
fn activity_in_plain_words() {
    assert_eq!(activity("write 2 items, delete 0"), "saved 2 items");
    assert_eq!(activity("write 1 items, delete 0"), "saved 1 item");
    assert_eq!(activity("write 0 items, delete 3"), "deleted 3 items");
    assert_eq!(activity("write 0 items, delete 0"), "updated the vault");
    assert_eq!(activity("write 1 items, delete 1"), "saved 1 item and deleted 1 item");
    assert_eq!(activity("roster v3"), "changed who has access");
    assert_eq!(activity("read file"), "downloaded an attachment");
    assert_eq!(activity("left"), "left the vault");
    assert_eq!(activity("something_new"), "something new");
}

type Objects = std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>>;

/// A stand-in for an S3 bucket at `/b`: keeps objects in memory, and answers 500
/// to every request while `down` is set. Requests must carry a SigV4 signature for key `k`.
fn fake_s3() -> (String, Objects, std::sync::Arc<std::sync::atomic::AtomicBool>) {
    use std::io::{BufRead, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (objects, down): (Objects, _) = Default::default();
    let down: std::sync::Arc<std::sync::atomic::AtomicBool> = down;
    let (o, d) = (objects.clone(), down.clone());
    std::thread::spawn(move || {
        for mut conn in listener.incoming().flatten() {
            let mut head = String::new();
            let mut r = std::io::BufReader::new(&conn);
            while r.read_line(&mut head).unwrap_or(0) > 2 && !head.ends_with("\r\n\r\n") {}
            let lower = head.to_lowercase();
            let len = lower.lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok()).unwrap_or(0);
            let mut body = vec![0; len];
            let _ = r.read_exact(&mut body);
            let mut words = head.split(' ');
            let (method, path) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
            let signed = lower.contains("\r\nauthorization: aws4-hmac-sha256 credential=k/")
                && lower.contains("/auto/s3/aws4_request, signedheaders=host;x-amz-content-sha256;x-amz-date, signature=");
            let key = path.strip_prefix("/b/").map(str::to_string);
            let (status, out) = match (key, method) {
                _ if d.load(std::sync::atomic::Ordering::SeqCst) || !signed => ("500 Internal Server Error", vec![]),
                (Some(k), "PUT") => {
                    o.lock().unwrap().insert(k, body);
                    ("200 OK", vec![])
                }
                (Some(k), "GET") => match o.lock().unwrap().get(&k) {
                    Some(b) => ("200 OK", b.clone()),
                    None => ("404 Not Found", b"<Error><Code>NoSuchKey</Code></Error>".to_vec()),
                },
                (Some(k), "DELETE") => {
                    o.lock().unwrap().remove(&k);
                    ("204 No Content", vec![])
                }
                _ => ("404 Not Found", b"<Error><Code>NoSuchBucket</Code></Error>".to_vec()),
            };
            let _ = write!(conn, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", out.len());
            let _ = conn.write_all(&out);
        }
    });
    (url, objects, down)
}

/// Attachments in a bucket (`PLAINTEXT_S3_*`): the database keeps each one's size,
/// which the quota counts as before, and the bucket its sealed bytes. Files already
/// in the database move there with `move_files_to_s3`. However a file goes (deleted,
/// replaced, its vault or its account deleted), its object goes too; a refused or
/// failed upload leaves none.
#[test]
fn files_in_a_bucket() {
    let (s3_url, objects, down) = fake_s3();
    let s3 = plaintext_server::S3 { bucket: "b".into(), region: "auto".into(), endpoint: Some(s3_url), key_id: "k".into(), secret: "s".into() };
    let n = || objects.lock().unwrap().len();
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    // Deleted objects go within a sweep or two. A sweep deletes the object before its
    // `gone_objects` row, so both are waited for, never one alone.
    let settles = |want: usize| {
        let queued = || count(&path, "SELECT COUNT(*) FROM gone_objects");
        for _ in 0..150 {
            if n() == want && queued() == 0 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        panic!("{} objects in the bucket, not {want}; {} still to delete", n(), queued());
    };
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "t");
    alice.sync().unwrap();
    let personal = alice.default_vault().unwrap();
    let old = alice.upload_file(&personal, "old.pdf", b"kept in the database").unwrap();

    // The same database with a bucket: the old file is read from the database until it moves.
    let cfg = plaintext_server::Config { open_signup: true, quota: Some(100_000), s3: Some(s3.clone()), ..Default::default() };
    let url = server_at(&path, cfg);
    let mut alice = login(&url, "alice pw", &ask);
    alice.sync().unwrap();
    assert_eq!(alice.download_file(&personal, &old).unwrap(), b"kept in the database");
    let sealed = count(&path, "SELECT SUM(length(blob)) FROM files");
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    let (moved, bytes) = plaintext_server::move_files_to_s3(&db, &s3).unwrap();
    assert_eq!((moved, bytes as i64, n()), (1, sealed, 1));
    assert_eq!(plaintext_server::move_files_to_s3(&db, &s3).unwrap(), (0, 0), "nothing left to move");
    // A missing object is no error; a missing bucket is, so nothing it should delete is forgotten.
    assert_eq!(s3.get("nothing/here").unwrap(), None);
    let wrong = plaintext_server::S3 { bucket: "nope".into(), ..s3.clone() };
    assert!(wrong.get("nothing/here").is_err() && wrong.delete("nothing/here").is_err());
    assert_eq!(count(&path, "SELECT SUM(length(blob)) FROM files"), 0);
    assert_eq!(count(&path, "SELECT SUM(size) FROM files"), sealed);
    assert_eq!(alice.download_file(&personal, &old).unwrap(), b"kept in the database");

    // New files go to the bucket and count against the quota by their size.
    let a = alice.upload_file(&personal, "a.pdf", &vec![1u8; 60_000]).unwrap();
    assert_eq!(n(), 2);
    let acct: AccountResponse = alice.call("GET", "/v1/account", NONE).unwrap();
    assert!(acct.usage > 60_000, "{}", acct.usage);
    assert!(alice.files(&personal).unwrap().files.iter().any(|f| f.size > 60_000), "listed by its size");
    // Over the quota, refused before anything is uploaded.
    assert_eq!(status(alice.upload_file(&personal, "b.pdf", &vec![2u8; 60_000])), 507);
    assert_eq!(n(), 2);
    // With the bucket down, nothing is stored and nothing is left behind.
    down.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(status(alice.upload_file(&personal, "c.pdf", b"c")), 502);
    assert_eq!(status(alice.download_file(&personal, &a)), 502);
    down.store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(count(&path, "SELECT COUNT(*) FROM files"), 2);
    assert_eq!(alice.download_file(&personal, &a).unwrap().len(), 60_000);

    // A file is never replaced (each upload has an id of its own), so a stolen session can't swap its bytes.
    let web: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let put = |body: &[u8]| {
        web.put(format!("{url}/v1/vaults/{personal}/files/{}", a.id)).header("authorization", format!("Bearer {}", alice.token)).send(body).unwrap().status().as_u16()
    };
    assert_eq!(put(b"replaced"), 409);
    assert_eq!(alice.download_file(&personal, &a).unwrap().len(), 60_000);
    // Deleting one holds its object for the week, still counted, and its id can't be uploaded again meanwhile.
    alice.delete_file(&personal, &a.id).unwrap();
    assert!(!alice.files(&personal).unwrap().files.iter().any(|f| f.id == a.id));
    assert_eq!(put(b"replaced"), 409);
    assert_eq!(status(alice.upload_file(&personal, "b.pdf", &vec![2u8; 60_000])), 507);
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert_eq!(n(), 2, "held");
    assert_eq!(status(alice.download_file(&personal, &a)), 404);
    let restore = format!("/v1/vaults/{personal}/files/{}/restore", a.id);
    alice.call::<()>("POST", &restore, NONE).unwrap();
    assert_eq!(alice.download_file(&personal, &a).unwrap().len(), 60_000);
    assert_eq!(status(alice.call::<()>("POST", &restore, NONE)), 404, "nothing held any more");
    // Once the hold ends, the object goes.
    alice.delete_file(&personal, &a.id).unwrap();
    exec(&path, "DELETE FROM held_files"); // the week over (`cleanup`)
    settles(1);

    // A vault deleted with its last member takes its files' objects along, held ones too.
    let other = alice.create_vault("Other").unwrap();
    alice.upload_file(&other, "o.pdf", b"other").unwrap();
    let held = alice.upload_file(&other, "h.pdf", b"held").unwrap();
    alice.delete_file(&other, &held.id).unwrap();
    assert_eq!(n(), 3);
    alice.leave_vault(&other).unwrap();
    settles(1);
    // And so does a deleted account.
    alice.delete_account(&derive("alice pw", &ask)).unwrap();
    settles(0);
    let _ = std::fs::remove_file(&path);
}

/// Teams (DESIGN "Teams"): one person pays for others, per seat through Stripe, and
/// chooses who's in it; joining is the member's choice, and the team's money is kept
/// apart from the owner's own plan.
#[test]
fn teams() {
    const MB: u64 = 1 << 20;
    let secret = "whsec_test";
    let (stripe_api, calls) = fake_stripe();
    let cfg = plaintext_server::Config {
        open_signup: true,
        trial: Some(14 * 86400),
        quota: Some(10 * MB),
        trial_quota: Some(MB),
        stripe_secret: Some(secret.into()),
        stripe_prices: vec!["price_month".into(), "price_year".into()],
        stripe_key: Some("rk_test".into()),
        stripe_api: Some(stripe_api),
        stripe_success: Some("https://getplaintext.org/subscribed/".into()),
        stripe_portal: Some("https://billing.stripe.com/p/login/test".into()),
        teams: true,
        ..Default::default()
    };
    let new = |url: &str, name: &str, invite: Option<&str>| Session::signup(Http::new(url), name, &format!("{name} pw"), invite, "t").unwrap().1.unwrap();
    let (off, off_path) = server_with(plaintext_server::Config { teams: false, ..cfg.clone() });
    assert_eq!(status(new(&off, "bob", None).team()), 404, "off unless PLAINTEXT_TEAMS=1");
    let _ = std::fs::remove_file(&off_path);
    let (url, path) = server_with(cfg);
    let admin = new(&url, "root", None);
    let (mut bob, mut carol, mut dave) = (new(&url, "bob", None), new(&url, "carol", None), new(&url, "dave", None));
    let db = || plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    let plan = |s: &mut Session<Http>| {
        s.sync().unwrap();
        s.plan.clone().unwrap()
    };
    let wait = || calls.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    let drain = || while calls.recv_timeout(std::time::Duration::from_millis(200)).is_ok() {};
    assert_eq!(plan(&mut carol).name, "trial");
    assert_eq!(carol.team().unwrap(), TeamView::default());

    // Bob makes a team for two: its checkout sells two seats, naming the team.
    assert_eq!(status(bob.create_team(" ", 2)), 400);
    assert_eq!(status(bob.create_team("Bad\u{202e}name", 2)), 400, "plain text only");
    assert_eq!(status(bob.create_team("Fam", 0)), 400);
    drain();
    let t = bob.create_team("Fam", 2).unwrap().team.unwrap();
    assert_eq!((t.name.as_str(), t.owner.as_str(), t.seats, t.asked, t.paid, t.until), ("Fam", "bob", 0, 2, false, None));
    assert_eq!(t.members.iter().map(|m| (m.username.as_str(), m.covered)).collect::<Vec<_>>(), [("bob", false)], "nothing is paid yet");
    assert_eq!(t.checkout.as_deref(), Some("https://checkout.stripe.com/c/pay/cs_test_1"));
    let team = hex::encode(t.id.0);
    // Joins come in order of time, and this test runs within seconds: bob made it well before.
    db().execute("UPDATE team_members SET joined = joined - 100", []).unwrap();
    let call = wait();
    let bob_hex = hex::encode(bob.account.id);
    let bob_ref = stripe_ref(&path, &bob);
    assert!(!call.contains(&bob_hex), "Stripe never gets the account id: {call}");
    for p in [&format!("&metadata%5Bbuyer%5D={bob_ref}"), &format!("subscription_data%5Bmetadata%5D%5Bbuyer%5D={bob_ref}"), "line_items%5B0%5D%5Bquantity%5D=2", &format!("client_reference_id=team_{team}"), "metadata%5Bseats%5D=2", &format!("subscription_data%5Bmetadata%5D%5Bteam%5D={team}")] {
        assert!(call.contains(p), "{p}: {call}");
    }
    assert_eq!(status(bob.create_team("Two", 2)), 409, "one team at a time");

    // It invites nobody until it's paid for, and pays for nobody meanwhile.
    assert_eq!(status(bob.team_invite("carol")), 402);
    assert_eq!(status(bob.invite_code(true, &[])), 402);
    assert_eq!(plan(&mut bob).name, "trial");

    // Its first invoice may come before its checkout: it pays for the team, and nobody's own plan.
    let end = now() + 30 * 86400;
    let invoice = |sub: &str, reason: &str, quantity: u64, end: u64, created: u64| {
        serde_json::json!({ "type": "invoice.paid", "data": { "object": {
            "id": "in_team", "customer": "cus_team", "total": 99 * quantity, "billing_reason": reason, "created": created,
            "parent": { "type": "subscription_details", "subscription_details": { "subscription": sub, "metadata": { "team": team, "buyer": bob_ref, "made": "1000" } } },
            "lines": { "data": [{ "pricing": { "price_details": { "price": "price_month" } }, "quantity": quantity, "amount": 99 * quantity, "period": { "start": now(), "end": end } }] } } } })
    };
    assert_eq!(send_stripe(&url, &invoice("sub_ok", "subscription_create", 2, end, now()), now(), secret), 200);
    assert_eq!(plan(&mut bob).name, "team");

    // Carol is invited by name and joins; Dave, invited too, finds no seat free.
    assert_eq!(status(carol.team_invite("dave")), 404, "only an owner invites (carol is in no team)");
    assert_eq!(status(bob.team_invite("nobody")), 404);
    bob.team_invite("carol").unwrap();
    bob.team_invite("dave").unwrap();
    assert_eq!(carol.team().unwrap().invites, [TeamInvite { team: t.id, name: "Fam".into(), owner: "bob".into() }]);
    carol.join_team(&t.id).unwrap();
    assert!(matches!(carol.join_team(&t.id), Err(Error::Refused(m)) if m.contains("hasn't invited you")), "an invite is used once");
    assert!(matches!(dave.join_team(&t.id), Err(Error::Refused(m)) if m.contains("no seat free")));
    let seen = carol.team().unwrap().team.unwrap();
    assert!(seen.members.is_empty() && seen.invited.is_empty() && seen.checkout.is_none(), "members see only the name and owner");
    // A vault's Share panel offers teammates and the people of the other vaults by name, but nobody who's in it already.
    let (one, two) = (bob.create_vault("One").unwrap(), bob.create_vault("Two").unwrap());
    let offered = |s: &Session<Http>, v: &Hex| s.people_to_add(v).unwrap().into_iter().map(|p| p.username).collect::<Vec<_>>();
    assert_eq!(offered(&bob, &one), ["carol"], "of her team, in no vault with him yet");
    bob.share_vault(&one, "dave", Role::Reader, None).unwrap();
    assert_eq!((offered(&bob, &one), offered(&bob, &two)), (vec!["carol".into()], vec!["carol".into(), "dave".into()]));
    bob.mark_verified("dave").unwrap();
    assert_eq!(offered(&bob, &two), ["dave", "carol"], "verified people come first");
    bob.share_vault(&one, "dave", Role::Writer, None).unwrap();
    assert_eq!(bob.members(&one).unwrap().iter().find(|m| m.username == "dave").map(|m| m.role), Some(Role::Writer), "a role changes in place");
    assert_eq!(status(carol.team_invite("dave")), 403);
    assert_eq!(status(bob.set_team_seats(1)), 409, "below the members");
    assert_eq!(plan(&mut carol), Plan { name: "team".into(), quota: None, until: Some(end + 3 * 86400 + 30 * 86400) });
    assert_eq!(carol.call::<AccountResponse>("GET", "/v1/account", NONE).unwrap().quota, Some(10 * MB), "the server's quota, not the trial's");
    assert_eq!(carol.checkout, None, "a team member isn't sold a plan");
    assert_eq!(plan(&mut bob).name, "team");
    assert_eq!(count(&path, "SELECT COUNT(*) FROM billing"), 0, "team money stays out of the owner's billing");
    assert_eq!(count(&path, "SELECT COUNT(*) FROM plans WHERE name = 'personal'"), 0);
    let checkout = serde_json::json!({ "type": "checkout.session.completed", "data": { "object": {
        "mode": "subscription", "payment_status": "paid", "created": now() - 60, "customer": "cus_team", "client_reference_id": format!("team_{team}"),
        "subscription": "sub_ok", "metadata": { "seats": "2", "buyer": bob_ref, "made": "1000" } } } });
    assert_eq!(send_stripe(&url, &checkout, now(), secret), 200);
    let t = bob.team().unwrap().team.unwrap();
    assert!(t.paid && t.checkout.is_none(), "paid up: no second subscription");
    assert_eq!(t.manage.as_deref(), Some("https://billing.stripe.com/p/login/test"));
    assert!(t.members.iter().all(|m| m.covered));
    // A checkout naming the team that this server didn't make (a Payment Link's
    // `client_reference_id`, say: anyone may learn a team's id) pays for nothing. It's
    // cancelled, and the team keeps its subscription and seats.
    drain();
    let mut forged = checkout.clone();
    forged["data"]["object"]["subscription"] = "sub_forged".into();
    forged["data"]["object"]["customer"] = "cus_forged".into();
    forged["data"]["object"]["created"] = (now() + 60).into();
    forged["data"]["object"]["metadata"] = serde_json::json!({ "seats": "1" });
    assert_eq!(send_stripe(&url, &forged, now(), secret), 200);
    assert!(wait().starts_with("delete /v1/subscriptions/sub_forged "));
    assert_eq!(count(&path, "SELECT COUNT(*) FROM teams WHERE subscription = 'sub_ok' AND seats = 2 AND lower(hex(buyer)) = lower(hex(owner))"), 1);

    // Seats change in Stripe, charged at once; they can't drop below the members.
    assert_eq!(status(bob.set_team_seats(1)), 409);
    drain();
    bob.set_team_seats(3).unwrap();
    let (get, post) = (wait(), wait());
    assert!(get.starts_with("get /v1/subscriptions/sub_ok "), "{get}");
    for p in ["post /v1/subscriptions/sub_ok ", "items%5B0%5D%5Bid%5D=si_ok", "items%5B0%5D%5Bquantity%5D=3", "proration_behavior=always_invoice", "payment_behavior=error_if_incomplete"] {
        assert!(post.contains(p), "{p}: {post}");
    }
    assert_eq!(bob.team().unwrap().team.unwrap().seats, 3);
    let joined = now();
    dave.join_team(&t.id).unwrap();
    assert_eq!(plan(&mut dave).name, "team");

    // Leaving keeps the cover for as long as one was in the team, up to 30 days. Measured, as a busy machine takes its time.
    dave.leave_team().unwrap();
    let p = plan(&mut dave);
    let left = now();
    assert!(p.name == "trial" || p.until.unwrap() <= left + (left - joined), "in it for a moment, covered for a moment: {p:?}");
    assert_eq!(status(bob.leave_team()), 409, "the owner hands it on or deletes it");
    // Covered for 40 days by now.
    db().execute("UPDATE team_members SET covered_since = covered_since - 40 * 86400 WHERE account_id = (SELECT id FROM accounts WHERE username = 'carol')", []).unwrap();
    let before = now();
    bob.remove_team_member("carol").unwrap();
    let grace = plan(&mut carol);
    assert!(grace.name == "team" && grace.until.unwrap() >= before + 30 * 86400 && grace.until.unwrap() <= now() + 30 * 86400, "{grace:?}");
    assert!(carol.checkout.is_some(), "and may buy a plan of their own meanwhile");
    assert!(carol.team().unwrap().team.is_none());

    // A renewal for fewer seats (changed elsewhere) covers the owner first, then by joining.
    bob.team_invite("carol").unwrap();
    carol.join_team(&t.id).unwrap();
    db().execute("UPDATE team_members SET joined = joined - 10 WHERE account_id = (SELECT id FROM accounts WHERE username = 'carol')", []).unwrap();
    bob.team_invite("dave").unwrap();
    dave.join_team(&t.id).unwrap();
    assert_eq!(send_stripe(&url, &invoice("sub_ok", "subscription_cycle", 2, end + 86400, now() - 3600), now(), secret), 200);
    assert_eq!(bob.team().unwrap().team.unwrap().seats, 3, "an invoice made before the seats changed doesn't change them");
    assert_eq!(send_stripe(&url, &invoice("sub_ok", "subscription_cycle", 2, end + 86400, now() + 5), now(), secret), 200);
    let t = bob.team().unwrap().team.unwrap();
    assert_eq!((t.seats, t.until), (2, Some(end + 86400 + 3 * 86400)));
    assert_eq!(t.members.iter().map(|m| (m.username.as_str(), m.covered)).collect::<Vec<_>>(), [("bob", true), ("carol", true), ("dave", false)]);
    let p = plan(&mut dave);
    let cut = now();
    assert!(p.name == "trial" || p.until.unwrap() <= cut + (cut - joined), "covered for a moment, a moment more: {p:?}");

    // A renewal of a subscription the team doesn't have pays for nothing, and is cancelled.
    drain();
    assert_eq!(send_stripe(&url, &invoice("sub_stray", "subscription_cycle", 5, end + 99 * 86400, now()), now(), secret), 200);
    assert!(wait().starts_with("delete /v1/subscriptions/sub_stray "));
    assert_eq!(bob.team().unwrap().team.unwrap().until, Some(end + 86400 + 3 * 86400));

    // Seats asked for while it doesn't pay (a failed renewal) aren't paid for: a late
    // renewal of the old ones pays for those, and nobody more joins under cover.
    db().execute("UPDATE teams SET until = ?", [now() - 60]).unwrap();
    bob.set_team_seats(50).unwrap();
    let t = bob.team().unwrap().team.unwrap();
    assert_eq!((t.seats, t.asked, t.paid), (2, 50, false));
    assert_eq!(send_stripe(&url, &invoice("sub_ok", "subscription_cycle", 2, end + 2 * 86400, now() - 30), now(), secret), 200);
    let t = bob.team().unwrap().team.unwrap();
    assert_eq!((t.seats, t.asked, t.until), (2, 50, Some(end + 2 * 86400 + 3 * 86400)), "still asked for, not paid for");
    assert_eq!(t.members.iter().filter(|m| m.covered).count(), 2);
    db().execute("UPDATE teams SET until = ?", [end + 86400 + 3 * 86400]).unwrap();

    // Handed to someone past the seats, the new owner takes one: whoever loses theirs
    // keeps their cover for as long as they had it, up to 30 days.
    db().execute("UPDATE accounts SET team_grace = 0", []).unwrap();
    let before = now();
    db().execute("UPDATE team_members SET covered_since = ? WHERE account_id = (SELECT id FROM accounts WHERE username = 'carol')", [before - 10 * 86400]).unwrap();
    bob.set_team_owner("dave").unwrap();
    let grace = |name: &str| -> u64 { db().query_row("SELECT team_grace FROM accounts WHERE username = ?", [name], |r| r.get(0)).unwrap() };
    // Covered for 10 days and the moment the handover took: as long again from then.
    assert!((before + 10 * 86400..=2 * now() - before + 10 * 86400).contains(&grace("carol")), "{}", grace("carol"));
    assert_eq!(dave.team().unwrap().team.unwrap().members.iter().map(|m| (m.username.as_str(), m.covered)).collect::<Vec<_>>(), [("dave", true), ("bob", true), ("carol", false)]);
    dave.set_team_owner("bob").unwrap();

    // Handed on, the new owner sees a checkout of their own and can't change the old one's seats.
    assert_eq!(status(bob.set_team_owner("nobody")), 404);
    bob.set_team_owner("carol").unwrap();
    let t = carol.team().unwrap().team.unwrap();
    assert!(t.checkout.is_some() && t.manage.is_none() && t.members.len() == 3);
    // She can't change what bob pays for, only what her own checkout will sell.
    carol.set_team_seats(3).unwrap();
    let t = carol.team().unwrap().team.unwrap();
    assert_eq!((t.seats, t.asked), (2, 3));
    let seen = bob.team().unwrap().team.unwrap();
    assert!(seen.members.is_empty() && seen.seats == 0, "bob is a member now");
    assert!(seen.manage.is_some(), "who pays manages the subscription, owner or not");
    // Her checkout replaces bob's subscription, which is cancelled; it names her as its buyer,
    // even if she had handed the team on before Stripe's event came.
    drain();
    let carol_hex = hex::encode(carol.account.id);
    let theirs = |sub: &str, buyer: &str, made: &str| {
        let mut c = checkout.clone();
        c["data"]["object"]["subscription"] = sub.into();
        c["data"]["object"]["customer"] = format!("cus_{sub}").into();
        c["data"]["object"]["metadata"] = serde_json::json!({ "seats": "2", "buyer": buyer, "made": made });
        c
    };
    assert_eq!(send_stripe(&url, &theirs("sub_carol", &carol_hex, "2000"), now(), secret), 200);
    assert!(wait().starts_with("delete /v1/subscriptions/sub_ok "));
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM teams WHERE subscription = 'sub_carol' AND lower(hex(buyer)) = '{carol_hex}'")), 1);
    // A late event of the replaced one, or an older checkout paid only now (a slow payment), changes nothing: the older one is cancelled.
    assert_eq!(send_stripe(&url, &checkout, now(), secret), 200);
    assert_eq!(send_stripe(&url, &theirs("sub_old", &carol_hex, "1500"), now(), secret), 200);
    assert!(wait().starts_with("delete /v1/subscriptions/sub_old "));
    // So is one whose buyer is out of the team by the time it's paid (a slow payment).
    let dave_hex = hex::encode(dave.account.id);
    assert_eq!(send_stripe(&url, &theirs("sub_nobody", &format!("{dave_hex}00"), "3000"), now(), secret), 200);
    assert!(wait().starts_with("delete /v1/subscriptions/sub_nobody "));
    assert_eq!(count(&path, "SELECT COUNT(*) FROM teams WHERE subscription = 'sub_carol'"), 1);
    // A seat change Stripe refuses changes nothing.
    db().execute("UPDATE teams SET until = ?", [now() + 86400]).unwrap();
    assert_eq!(status(carol.set_team_seats(4)), 402);
    assert_eq!(carol.team().unwrap().team.unwrap().seats, 2);
    // One whose answer never came counts as far as Stripe made it.
    db().execute("UPDATE teams SET subscription = 'sub_late'", []).unwrap();
    carol.set_team_seats(4).unwrap();
    assert_eq!(carol.team().unwrap().team.unwrap().seats, 4);
    assert_eq!(status(carol.set_team_seats(5)), 402, "Stripe still bills 4");
    assert_eq!(carol.team().unwrap().team.unwrap().seats, 4);
    // Cancelled at once in Stripe's portal, it pays for the team no more: the team keeps
    // its paid time, and its owner may subscribe anew.
    let ended = serde_json::json!({ "type": "customer.subscription.deleted", "data": { "object": { "id": "sub_late", "customer": "cus_sub_carol" } } });
    assert_eq!(send_stripe(&url, &ended, now(), secret), 200);
    db().execute("UPDATE teams SET asked = 2", []).unwrap();
    drain();
    let t = carol.team().unwrap().team.unwrap();
    assert!(t.paid && t.seats == 4 && t.manage.is_none() && t.checkout.is_some(), "{t:?}");
    assert!(wait().starts_with("post /v1/checkout/sessions "));
    assert_eq!(count(&path, "SELECT COUNT(*) FROM team_gone WHERE subscription = 'sub_late'"), 1);
    // Her new checkout makes its subscription the team's; a checkout made before is never offered again.
    assert_eq!(send_stripe(&url, &theirs("sub_carol", &carol_hex, "5000"), now(), secret), 200);
    db().execute("UPDATE teams SET subscription = NULL", []).unwrap();
    drain();
    carol.team().unwrap();
    assert!(wait().starts_with("post /v1/checkout/sessions "), "a new one");
    db().execute("UPDATE teams SET subscription = 'sub_carol'", []).unwrap();

    // Time paid for fewer seats isn't sold again for more (1 seat for a year, then 100 for a
    // month): a new subscription for more seats gives the team what that one pays for,
    // whichever of its events comes first.
    let until = || -> u64 { db().query_row("SELECT until FROM teams", [], |r| r.get(0)).unwrap() };
    for (i, invoice_first) in [false, true].into_iter().enumerate() {
        let (sub, made) = (format!("sub_more{i}"), (6000 + i).to_string());
        db().execute("UPDATE teams SET until = ?", [now() + 365 * 86400]).unwrap();
        let mut more = theirs(&sub, &carol_hex, &made);
        more["data"]["object"]["metadata"]["seats"] = "3".into();
        let month = now() + 30 * 86400;
        let mut paid = invoice(&sub, "subscription_create", 3, month, now());
        paid["data"]["object"]["customer"] = format!("cus_{sub}").into();
        paid["data"]["object"]["parent"]["subscription_details"]["metadata"] = serde_json::json!({ "team": team, "buyer": carol_hex, "made": made });
        if invoice_first {
            // As Stripe's API versions before 2025-03-31 send it, naming her as sessions made now do.
            let o = paid["data"]["object"].as_object_mut().unwrap();
            o.remove("parent");
            o.insert("subscription".into(), sub.as_str().into());
            o.insert("subscription_details".into(), serde_json::json!({ "metadata": { "team": team, "buyer": stripe_ref(&path, &carol), "made": made } }));
        }
        drain();
        if invoice_first {
            assert_eq!(send_stripe(&url, &paid, now(), secret), 200);
            assert!(wait().starts_with("delete /v1/subscriptions/sub_more0 "));
        } else {
            assert_eq!(send_stripe(&url, &more, now(), secret), 200);
            assert!(wait().starts_with("delete /v1/subscriptions/sub_carol "));
            assert!(until() <= now() + 3 * 86400, "the year paid for fewer seats is gone; a renewal's grace until the invoice comes");
        }
        for ev in if invoice_first { [&more, &paid] } else { [&paid, &more] } {
            assert_eq!(send_stripe(&url, ev, now(), secret), 200);
        }
        assert_eq!(until(), month + 3 * 86400, "invoice first: {invoice_first}");
        assert_eq!(carol.team().unwrap().team.unwrap().seats, 3);
        db().execute("UPDATE teams SET seats = 2, asked = 2", []).unwrap();
    }
    // Fewer seats than before keeps what was paid.
    db().execute("UPDATE teams SET until = ?", [now() + 365 * 86400]).unwrap();
    drain();
    assert_eq!(send_stripe(&url, &theirs("sub_fewer", &carol_hex, "7000"), now(), secret), 200);
    assert!(wait().starts_with("delete /v1/subscriptions/sub_more1 "));
    assert!(until() > now() + 300 * 86400);
    // Nor by raising the seats of a subscription that has paid less by itself (1 seat for a year,
    // cancelled, then a monthly one for as many seats, raised): its prorated charge covers its month.
    let month = now() + 30 * 86400;
    db().execute("UPDATE teams SET subscription = 'sub_ok', sub_until = ?", [month]).unwrap();
    drain();
    carol.set_team_seats(5).unwrap();
    assert_eq!((carol.team().unwrap().team.unwrap().seats, until()), (5, month));
    carol.set_team_seats(4).unwrap();
    assert_eq!(until(), month, "fewer seats change nothing");
    // Adding someone buys the one seat agreed to, and trying again doesn't buy another.
    let (_, mut hank) = join(Http::new(&url), "hank", "hank pw", None, "t");
    hank.create_agent("hank-bot").unwrap().1.unwrap();
    let (_, _jill) = join(Http::new(&url), "jill", "jill pw", None, "t");
    carol.set_team_seats(3).unwrap();
    let page = carol.people_page().unwrap();
    assert_eq!((page.seat, page.next_seats), (Seat::Buy, 4));
    assert!(matches!(carol.add_person("nobody", true, Some(4), &[]), Err(Error::NotFound(_))));
    let off = |on: u8| db().execute("UPDATE accounts SET disabled = ? WHERE username = 'hank'", [on]).unwrap();
    off(1);
    assert!(matches!(carol.add_person("hank", true, Some(4), &[]), Err(Error::NotFound(_))));
    off(0);
    // Nor for a link the server refuses to make: 100 are open already.
    for i in 0..100 {
        db().execute(&format!("INSERT INTO invites(id, created_by, expires) VALUES(x'{i:032x}', 'carol', ?)"), [now() + 999]).unwrap();
    }
    assert_eq!(status(carol.add_by_link(true, Some(4), &[])), 409);
    db().execute("DELETE FROM invites WHERE created_by = 'carol'", []).unwrap();
    assert!(carol.add_person("hank-bot", true, Some(4), &[]).is_err(), "agents are in no team");
    assert!(carol.add_person("hank", true, Some(9), &[]).is_err() && carol.add_by_link(true, Some(9), &[]).is_err(), "never more than one seat");
    // Nor when one more seat wouldn't be a free one: Hank joined by link while the team was full, say.
    let extra = |on: bool| {
        let sql = if on { "INSERT INTO team_invites(team_id, account_id, created) SELECT t.id, a.id, 1 FROM teams t, accounts a WHERE a.username = 'hank'" } else { "DELETE FROM team_invites WHERE account_id = (SELECT id FROM accounts WHERE username = 'hank')" };
        assert_eq!(db().execute(sql, []).unwrap(), 1);
    };
    extra(true);
    assert_eq!(carol.people_page().unwrap().seat, Seat::Full, "one more seat isn't enough");
    assert!(carol.add_person("jill", true, Some(4), &[]).is_err() && carol.add_by_link(true, Some(4), &[]).is_err());
    extra(false);
    // Nor on a subscription that ran out while the page was open: that would only ask for one.
    let paid: u64 = db().query_row("SELECT until FROM teams", [], |r| r.get(0)).unwrap();
    db().execute("UPDATE teams SET until = 1", []).unwrap();
    assert!(carol.add_person("jill", true, Some(4), &[]).is_err() && carol.add_by_link(true, Some(4), &[]).is_err());
    db().execute("UPDATE teams SET until = ?", [paid]).unwrap();
    assert_eq!(carol.team().unwrap().team.unwrap().seats, 3, "none of them bought anything");
    for _ in 0..2 {
        carol.add_person("hank", true, Some(4), &[]).unwrap();
        let t = carol.team().unwrap().team.unwrap();
        assert_eq!((t.seats, t.invited), (4, vec!["hank".to_string()]));
    }
    // By link too, which holds that seat until it's taken back; one that's free already is the one the next uses.
    for _ in 0..2 {
        carol.add_by_link(true, Some(5), &[]).unwrap();
        assert!(carol.add_by_link(true, Some(5), &[]).is_err());
        assert_eq!(carol.team().unwrap().team.unwrap().seats, 5);
        let link = carol.people_page().unwrap().links[0].id;
        carol.take_back_invite(&link).unwrap();
    }
    carol.set_team_seats(4).unwrap();
    // Nor for someone else, whose seat wasn't agreed to: the page that asked is out of date.
    let (_, _ivan) = join(Http::new(&url), "ivan", "ivan pw", None, "t");
    assert!(carol.add_person("ivan", true, Some(4), &[]).is_err());
    carol.team_uninvite("hank").unwrap();
    // A renewal for more seats (changed elsewhere) cuts it too, then pays its own period.
    db().execute("UPDATE teams SET until = ?, subscription = 'sub_cycle'", [now() + 365 * 86400]).unwrap();
    let next = month + 30 * 86400;
    assert_eq!(send_stripe(&url, &invoice("sub_cycle", "subscription_cycle", 6, next, now() + 10), now(), secret), 200);
    assert_eq!((carol.team().unwrap().team.unwrap().seats, until()), (6, next + 3 * 86400));
    db().execute("UPDATE teams SET seats = 2, asked = 2", []).unwrap();
    db().execute("UPDATE teams SET subscription = 'sub_carol', customer = 'cus_sub_carol', sub_made = 5000", []).unwrap();

    // An invite code can bring someone new in, who then chooses whether to join.
    let code = carol.invite_code(true, &[]).unwrap();
    assert_eq!(status(bob.invite_code(true, &[])), 403, "only the owner");
    let mut erin = new(&url, "erin", Some(&code));
    assert_eq!(erin.team().unwrap().invites.iter().map(|i| i.owner.as_str()).collect::<Vec<_>>(), ["carol"]);
    erin.decline_team(&t.id).unwrap();
    assert!(erin.team().unwrap().invites.is_empty());
    // A code made before the team was handed on brings nobody into it.
    let code = carol.invite_code(true, &[]).unwrap();
    carol.set_team_owner("bob").unwrap();
    let frank = new(&url, "frank", Some(&code));
    assert!(frank.team().unwrap().invites.is_empty());
    bob.set_team_owner("carol").unwrap();

    // Agents are in no team.
    let key = AgentKey::parse(&bob.create_agent("bob-bot").unwrap().0.encode()).unwrap();
    let agent = Session::login(Http::new(&url), &derive_agent(&key), "ci").unwrap();
    assert_eq!(status(agent.team()), 403);

    // Someone waiting past the seats gets no grace when a seat frees up and they're removed at once.
    assert_eq!(carol.team().unwrap().team.unwrap().members.iter().map(|m| (m.username.as_str(), m.covered)).collect::<Vec<_>>(), [("carol", true), ("bob", true), ("dave", false)]);
    drain();
    // What he keeps from before the seats were cut goes: here he has only waited.
    db().execute("UPDATE accounts SET team_grace = 0 WHERE username = 'dave'", []).unwrap();
    let before = now();
    carol.remove_team_member("bob").unwrap();
    carol.remove_team_member("dave").unwrap();
    // Covered only for the moment between the two removals: at most that moment more, then the trial again.
    let p = plan(&mut dave);
    let gone = now();
    assert!(p.name == "trial" || p.until.unwrap() <= gone + (gone - before), "{p:?}");

    // Deleting the team cancels its subscription; everyone keeps its cover for up to 30 days.
    drain();
    assert_eq!(status(dave.delete_team()), 404, "dave is in no team now");
    carol.delete_team().unwrap();
    assert!(wait().starts_with("delete /v1/subscriptions/sub_carol "));
    assert!(carol.team().unwrap().team.is_none());
    assert_eq!(count(&path, "SELECT COUNT(*) FROM teams"), 0);

    // An owner is made a new Checkout Session for each team and seat count, up to 20 a day,
    // so no loop of new teams or seat changes eats the Stripe account's rate limit.
    for _ in 0..19 {
        assert!(erin.create_team("E", 1).unwrap().team.unwrap().checkout.is_some());
        erin.delete_team().unwrap();
    }
    assert!(erin.create_team("E", 1).unwrap().team.unwrap().checkout.is_some());
    erin.set_team_seats(2).unwrap();
    assert!(erin.team().unwrap().team.unwrap().checkout.is_none(), "the 21st");
    erin.set_team_seats(1).unwrap();
    assert!(erin.team().unwrap().team.unwrap().checkout.is_some(), "one made already is still offered");
    drain();

    // Disabling an account takes it out of its team, and the team it owns goes.
    admin.disable_user("erin").unwrap();
    assert_eq!(count(&path, "SELECT COUNT(*) FROM teams") + count(&path, "SELECT COUNT(*) FROM team_members"), 0);
    let _ = std::fs::remove_file(&path);
}

/// Many new items whose push in parts gets only partway: the ones that landed
/// are said (a move deletes their originals), the rest are taken back out. Then
/// `delete_originals` deletes, in one push, only the originals still as they
/// were copied, and takes its deletes back when that push fails (#1504).
#[test]
fn many_new_items_partway_and_their_originals() {
    use std::cell::{Cell, RefCell};
    let (url, path) = server_with(plaintext_server::Config { open_signup: true, stage_slack: Some(4000), ..Default::default() });
    let (ask, mut alice) = join(Flaky(Http::new(&url), Cell::new(false), RefCell::new(None), Cell::new(None)), "alice", "alice pw", None, "t");
    alice.sync().unwrap();
    alice.stage_past = 1000;
    let v = alice.default_vault().unwrap();
    // About 800 bytes sealed each: four to a push, each staged on its own first.
    let items: Vec<(Hex, Item)> = (0..12).map(|i| (plaintext_core::new_item_id(), Item { notes: "n".repeat(600), ..item(&format!("Item {i}"), "x") })).collect();
    // The pull and the first push (its four parts, then the push) go through; then the network goes.
    alice.t.3.set(Some(6));
    let (r, landed) = alice.put_new_many(&v, items.clone());
    assert!(matches!(r, Err(Error::Network(_))), "{r:?}");
    assert_eq!(landed.len(), 4);
    assert_eq!(alice.vaults[&v].items().count(), 4, "only the ones that landed");
    alice.t.3.set(None);
    alice.sync().unwrap();
    let mut phone = login(&url, "alice pw", &ask);
    phone.sync().unwrap();
    let on_server: BTreeSet<Hex> = phone.vaults[&v].items().map(|(id, _)| *id).filter(|id| items.iter().any(|(i, _)| i == id)).collect();
    assert_eq!(on_server, landed.iter().copied().collect());

    // Edited on the phone since it was copied: that original stays.
    let hashes: Vec<(Hex, String)> = landed.iter().map(|id| (*id, item_hash(alice.vaults[&v].get(id).unwrap()))).collect();
    let mut edit = phone.vaults[&v].get(&landed[1]).unwrap().clone();
    edit.notes = "edited".into();
    phone.put_item(&v, landed[1], edit).unwrap();
    // A push that fails takes its deletes back.
    alice.t.3.set(Some(1));
    let (r, gone) = alice.delete_originals(&v, &hashes[..1]);
    assert!(r.is_err() && gone.is_empty(), "{r:?}");
    assert!(alice.vaults[&v].get(&landed[0]).is_some() && !alice.vaults[&v].has_changes());
    alice.t.3.set(None);
    let (r, gone) = alice.delete_originals(&v, &hashes);
    r.unwrap();
    assert_eq!(gone, [landed[0], landed[2], landed[3]]);
    phone.sync().unwrap();
    assert_eq!(phone.vaults[&v].get(&landed[1]).unwrap().notes, "edited");
    assert!(landed.iter().filter(|id| **id != landed[1]).all(|id| phone.vaults[&v].get(id).is_none()));
    let _ = std::fs::remove_file(&path);
}

/// DESIGN "Agents": the owner writes an agent's policy on its roster entries, its own client reads it at every run, tag
/// limits hide other items and keep new ones within them, and an add-only agent is held to adding by the client and,
/// when its client misbehaves, by the server.
#[test]
fn agent_policies() {
    use plaintext_core::api::{Changes, Contents, Policy};
    let (url, _) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let docs = alice.create_vault("Docs").unwrap();
    let ci = alice.create_vault("CI").unwrap();
    let prod = alice.create_vault("Prod").unwrap();
    let old = plaintext_core::new_item_id();
    alice.put_item(&ci, old, item("Old token", "tok-old")).unwrap();
    let mut deploy = item("Deploy key", "tok-deploy");
    deploy.tags = vec!["Deploy".into()];
    let (d, other) = (plaintext_core::new_item_id(), plaintext_core::new_item_id());
    alice.put_item(&prod, d, deploy).unwrap();
    alice.put_item(&prod, other, item("Root password", "tok-root")).unwrap();

    let names = Policy { contents: Contents::Names, changes: Changes::None, tags: vec![], ask: false, compare: false };
    let adder = Policy { contents: Contents::Use, changes: Changes::Add, tags: vec![], ask: false, compare: false };
    let tagged = Policy { contents: Contents::Use, changes: Changes::Edit, tags: vec!["deploy".into()], ask: false, compare: false };
    let (key, warning) = alice.new_agent_with("Bot", &[(docs, names.clone()), (ci, adder.clone()), (prod, tagged.clone())], false, None, |e| e.to_string()).unwrap();
    assert!(warning.is_none(), "{warning:?}");
    // The owner's apps show it as written, with the role each needs.
    let bot = alice.agents().unwrap().into_iter().find(|a| a.name == "bot").unwrap();
    let got = |v: &Hex| bot.access.iter().find(|x| x.vault == *v).map(|x| (x.role, x.policy.clone())).unwrap();
    assert_eq!(got(&docs), (Role::Reader, names.clone()));
    assert_eq!(got(&ci), (Role::Writer, adder.clone()));
    assert_eq!(got(&prod), (Role::Writer, tagged.clone()));

    // The agent reads it at every run.
    let key = AgentKey::parse(&key).unwrap();
    let mut agent = Session::login(Http::new(&url), &derive_agent(&key), "ci").unwrap();
    agent.sync().unwrap();
    assert_eq!((agent.policy(&docs), agent.policy(&ci), agent.policy(&prod)), (names.clone(), adder.clone(), tagged.clone()));

    // Tags: only the deploy item is there for it, and a new one stays within them.
    let seen: Vec<String> = agent.items(Some(&prod), false).map(|(_, _, i)| i.title.clone()).collect();
    assert_eq!(seen, ["Deploy key"]);
    assert!(agent.one("root password", Some(&prod)).is_err());
    let mut new = item("Staging key", "tok-staging");
    agent.within_tags(&prod, &mut new);
    assert_eq!(new.tags, ["deploy"]);
    let staging = plaintext_core::new_item_id();
    agent.put_item(&prod, staging, new.clone()).unwrap();
    let mut untag = new.clone();
    untag.tags.clear();
    assert!(matches!(agent.put_item(&prod, staging, untag), Err(Error::Refused(m)) if m.contains("tagged deploy")), "can't take an item out of its tags");
    assert!(agent.vaults[&prod].get(&staging).unwrap().tags == ["deploy"], "the refused change was undone");
    assert!(matches!(agent.set_trashed(&prod, d, true), Err(Error::Refused(m)) if m.contains("delete")), "edit, not delete");

    // Add only: a new item goes in; changing or deleting one is refused by the client...
    agent.put_item(&ci, plaintext_core::new_item_id(), item("New token", "tok-new")).unwrap();
    let mut edit = agent.vaults[&ci].get(&old).unwrap().clone();
    edit.password = "tok-changed".into();
    assert!(matches!(agent.put_item(&ci, old, edit.clone()), Err(Error::Refused(m)) if m.contains("change items")));
    assert!(matches!(agent.set_trashed(&ci, old, true), Err(Error::Refused(_))));
    assert!(matches!(agent.put_item(&docs, plaintext_core::new_item_id(), item("x", "y")), Err(Error::Refused(_)) | Err(Error::Core(plaintext_core::Error::ReadOnly))));
    assert!(matches!(agent.delete_item(&ci, old), Err(Error::Refused(m)) if m.contains("for good")), "agents never delete for good");
    // A delete queued for an item that never went out (an add taken back) doesn't block the next add.
    agent.vaults.get_mut(&ci).unwrap().delete(plaintext_core::new_item_id());
    agent.put_item(&ci, plaintext_core::new_item_id(), item("Another token", "tok-2")).unwrap();
    // ...and by the server, for a client that doesn't check: no edit, no delete, no file replaced or deleted.
    let file = alice.upload_file(&ci, "cert.pem", b"cert").unwrap();
    agent.keyring.owner = None;
    assert_eq!(status(agent.put_item(&ci, old, edit)), 403);
    assert_eq!(status(agent.delete_item(&ci, old)), 403);
    assert_eq!(status(agent.call::<()>("DELETE", &format!("/v1/vaults/{ci}/files/{}", file.id), NONE)), 403);
    let over = block_on(raw_async(&agent.t, "PUT", &format!("/v1/vaults/{ci}/files/{}", file.id), Some(&agent.token), Some(b"forged".to_vec())));
    assert_eq!(status(over), 409, "nor a file replaced");
    agent.keyring.owner = Some("alice".into());
    // An app from before policies, rewriting the roster without them, is refused rather than widening the agent.
    let stripped = alice.vaults[&ci].grant(&alice.me(), &alice.keyring, "bot", Role::Writer, None, None, now()).unwrap();
    let e = alice.call::<()>("POST", &format!("/v1/vaults/{ci}/roster"), Some(&stripped));
    assert!(matches!(&e, Err(Error::Server(409, m)) if m.contains("newer app")), "{e:?}");

    // The owner sees it all: the item it added, the old one as it was.
    alice.sync().unwrap();
    assert_eq!(alice.vaults[&ci].get(&old).unwrap().password, "tok-old");
    assert!(alice.find("new token", Some(&ci)).len() == 1 && alice.vaults[&prod].get(&staging).is_some());
    assert_eq!(alice.download_file(&ci, &file).unwrap(), b"cert");

    // Changing it: a share from the vault's Members keeps the policy, set_agent_access replaces it, and taking its
    // changes away gives the vault a new key.
    alice.share_vault(&prod, "bot", Role::Writer, None).unwrap();
    assert_eq!(alice.agents().unwrap()[0].access.iter().find(|x| x.vault == prod).unwrap().policy, tagged);
    let epoch = alice.vaults[&prod].roster.as_ref().unwrap().epoch;
    alice.set_agent_access(&prod, "bot", Policy { contents: Contents::Names, changes: Changes::None, tags: vec![], ask: false, compare: false }, None).unwrap();
    assert_eq!(alice.vaults[&prod].roster.as_ref().unwrap().epoch, epoch + 1);
    let mut agent = Session::login(Http::new(&url), &derive_agent(&key), "ci").unwrap();
    agent.sync().unwrap();
    assert_eq!(agent.policy(&prod).contents, Contents::Names);
    assert_eq!(agent.items(Some(&prod), false).count(), 3, "no tags any more");

    // Moves only between vaults where it has the same contents: names-only Docs to CI, where it uses secrets, would
    // hand it Docs' secrets.
    let wiki = plaintext_core::new_item_id();
    alice.put_item(&docs, wiki, item("Wiki", "tok-wiki")).unwrap();
    alice.set_agent_access(&docs, "bot", Policy { contents: Contents::Names, changes: Changes::Delete, tags: vec![], ask: false, compare: false }, None).unwrap();
    let mut agent = Session::login(Http::new(&url), &derive_agent(&key), "ci").unwrap();
    agent.sync().unwrap();
    let e = agent.move_item(&docs, wiki, &ci).unwrap_err().to_string();
    assert!(e.contains("same") && e.contains("names only in Docs"), "{e}");
    alice.sync().unwrap();
    assert!(alice.vaults[&docs].get(&wiki).is_some() && alice.find("Wiki", Some(&ci)).is_empty());
}

#[test]
fn policy_spelling() {
    use plaintext_core::api::{Changes, Contents, Policy};
    let p = Policy::parse("use+add:deploy, ci").unwrap();
    assert_eq!(p, Policy { contents: Contents::Use, changes: Changes::Add, tags: vec!["deploy".into(), "ci".into()], ask: false, compare: false });
    assert_eq!(Policy::parse("names").unwrap(), Policy { contents: Contents::Names, changes: Changes::None, tags: vec![], ask: false, compare: false });
    assert!(Policy::parse("see+everything").is_err());
    assert!(Policy::parse("add").is_err() && Policy::parse("use+see").is_err(), "what it may see is said, once");
    assert!(Policy::parse("see+none+delete").is_err(), "and what it may change");
    assert!(Policy::parse("use+ask").unwrap().ask && !Policy::parse("use").unwrap().ask && Policy::parse("ask").is_err());
    // Comparing values only with names only: where it may use secrets it could compare a value it chose.
    let c = Policy::parse("names+delete+compare").unwrap();
    assert!(c.compare && !Policy::parse("names").unwrap().compare && c.summary().ends_with("· compares values"));
    assert!(Policy::parse("use+compare").is_err() && Policy::parse("see+compare").is_err());
    assert!(!Policy { contents: Contents::Use, ..c.clone() }.summary().contains("compares"));
    assert_eq!(serde_json::to_value(&c).unwrap()["compare"], true);
    assert!(!serde_json::to_string(&Policy::parse("names").unwrap()).unwrap().contains("compare"), "off is left out, as older apps write it");
    // On the roster: only when set, so rosters from before read the same, and older apps skip it.
    let m: plaintext_core::api::Member = serde_json::from_value(serde_json::json!({"username": "a", "sign_pk": "", "enc_pk": "", "kem_pk": "", "role": "writer"})).unwrap();
    assert!(m.policy.is_none() && !serde_json::to_string(&m).unwrap().contains("policy"));
    let back: Policy = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(back, p);
    assert!(p.covers(&["CI".into()]) && !p.covers(&[]) && Policy::default().covers(&[]));
    // A level from a later version reads as the least, never wider.
    let later: Policy = serde_json::from_value(serde_json::json!({"contents": "glimpse", "changes": "rename"})).unwrap();
    assert_eq!((later.contents, later.changes), (Contents::Names, Changes::None));
}

/// DESIGN "Agents", Ask me first: each new session of an agent gets nothing of a vault that asks its owner first (no
/// roster, manifest, item, key or file, and no audit entry) until the owner lets that session in, from their Inbox;
/// another session asks again, a turned-down one stays out, and an approval runs out.
#[test]
fn agent_sessions_wait_for_their_owner() {
    use plaintext_core::api::{Changes, Contents, Policy};
    let (url, path) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let invite = alice.invite().unwrap();
    let (_, bob) = join(Http::new(&url), "bob", "bob pw", Some(&invite), "phone");
    let ci = alice.create_vault("CI").unwrap();
    let docs = alice.create_vault("Docs").unwrap();
    let tok = plaintext_core::new_item_id();
    let mut it = item("Deploy token", "tok-deploy");
    let f = alice.upload_file(&ci, "deploy.pem", b"-----KEY-----").unwrap();
    it.files.push(f.clone());
    alice.put_item(&ci, tok, it).unwrap();
    alice.put_item(&docs, plaintext_core::new_item_id(), item("Wiki", "tok-wiki")).unwrap();
    let ask = Policy { contents: Contents::Use, changes: Changes::Edit, tags: vec![], ask: true, compare: false };
    let (key, warning) = alice.new_agent_with("bot", &[(ci, ask.clone()), (docs, Policy { changes: Changes::None, ..Policy::default() })], false, None, |e| e.to_string()).unwrap();
    assert!(warning.is_none(), "{warning:?}");
    assert_eq!(alice.agents().unwrap()[0].access.iter().find(|x| x.vault == ci).unwrap().policy, ask);
    let key = AgentKey::parse(&key).unwrap();
    // An owner is never asked about, so making it one would drop Ask me first without a word.
    let e = alice.share_vault(&ci, "bot", Role::Owner, None).unwrap_err().to_string();
    assert!(e.contains("Ask me first"), "{e}");
    assert_eq!(alice.agents().unwrap()[0].access.iter().find(|x| x.vault == ci).unwrap().policy, ask);
    // Nor would its limits come back once it's lowered again.
    let names = Policy { contents: Contents::Names, ..Policy::default() };
    let notes = alice.create_vault("Notes").unwrap();
    alice.new_agent_with("clerk", &[(notes, names.clone())], false, None, |e| e.to_string()).unwrap();
    let e = alice.share_vault(&notes, "clerk", Role::Owner, None).unwrap_err().to_string();
    assert!(e.contains("is limited in Notes"), "{e}");
    assert_eq!(alice.agents().unwrap().iter().find(|a| a.name == "clerk").unwrap().access[0].policy, names);
    // The server refuses it too, from an app that doesn't check.
    let mut u = alice.vaults[&ci].grant(&alice.me(), &alice.keyring, "bot", Role::Owner, None, None, now()).unwrap();
    let mut r: plaintext_core::api::Roster = serde_json::from_slice(&u.roster.body.0).unwrap();
    r.members.iter_mut().find(|m| m.username == "bot").unwrap().policy = Some(ask.clone());
    u.roster = alice.me().sign_doc("roster", &r);
    let e = block_on(alice.post_roster_async(&ci, u)).unwrap_err();
    assert!(matches!(&e, Error::Server(400, m) if m.contains("asks first")), "{e}");

    // A session: the vault that asks waits, the other one opens.
    let mut agent = Session::login(Http::new(&url), &derive_agent(&key), "agent").unwrap();
    agent.sync().unwrap();
    assert_eq!(agent.waiting, [ci]);
    assert!(agent.problems.is_empty(), "{:?}", agent.problems);
    assert!(!agent.vaults.contains_key(&ci) && agent.vaults.contains_key(&docs));
    // Every vault route refuses it, whatever its client does, and nothing of the vault comes back.
    let raw = |s: &Session<Http>, method: &str, p: &str, body: Option<Vec<u8>>| s.t.send(method, p, Some(&s.token), body).unwrap();
    let fid = f.id;
    for (method, p, body) in [
        ("GET", format!("/v1/vaults/{ci}"), None),
        ("GET", format!("/v1/vaults/{ci}?since=0"), None),
        ("GET", format!("/v1/vaults/{ci}/files"), None),
        ("GET", format!("/v1/vaults/{ci}/files/{fid}"), None),
        ("PUT", format!("/v1/vaults/{ci}/files/{}", plaintext_core::new_item_id()), Some(b"x".to_vec())),
        ("DELETE", format!("/v1/vaults/{ci}/files/{fid}"), None),
        ("PUT", format!("/v1/vaults/{ci}"), Some(br#"{"expected_counter":0,"manifest":{"body":"","signer":"bot","sig":""},"upserts":[],"deletes":[]}"#.to_vec())),
        ("POST", format!("/v1/vaults/{ci}/stage"), Some(format!(r#"{{"stage":"{}","upserts":[]}}"#, plaintext_core::new_item_id()).into_bytes())),
        // Nor does it report what it used there.
        ("POST", format!("/v1/vaults/{ci}/audit"), Some(br#"{"tool":"cli:run","items":[]}"#.to_vec())),
    ] {
        let (code, body) = raw(&agent, method, &p, body);
        assert_eq!(code, 423, "{method} {p}: {}", String::from_utf8_lossy(&body));
        assert!(!String::from_utf8_lossy(&body).contains("roster"), "{method} {p}");
    }
    assert_eq!(raw(&agent, "GET", &format!("/v1/vaults/{ci}/audit"), None).0, 403, "the audit log is the owner's");
    let roster = br#"{"roster":{"body":"","signer":"bot","sig":""},"keys":[]}"#.to_vec();
    assert_eq!(raw(&agent, "POST", &format!("/v1/vaults/{ci}/roster"), Some(roster)).0, 403, "and the roster");
    assert!(alice.audit(&ci).unwrap().iter().all(|e| e.username != "bot"), "nothing read, nothing logged");
    assert_eq!(count(&path, "SELECT COUNT(*) FROM files"), 1, "the file is still there");

    // The owner's Inbox has it, once for the session; nobody else's does, and nobody else answers it.
    let waiting = alice.approvals().unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!((waiting[0].agent.as_str(), waiting[0].vault), ("bot", ci));
    let code = plaintext_core::api::session_code(&plaintext_core::crypto::sha256(agent.token.as_bytes()));
    assert!(code.len() == 6 && waiting[0].session == code, "the code the agent prints names its session");
    assert!(bob.approvals().unwrap().is_empty());
    assert_eq!(status(bob.answer_approval(&waiting[0].id, true)), 404);
    assert_eq!(status(agent.approvals()), 403, "an agent never approves");
    assert_eq!(status(agent.answer_approval(&waiting[0].id, true)), 403);
    agent.sync().unwrap();
    assert_eq!(alice.approvals().unwrap(), waiting, "asking again in the same session isn't another request");

    // Allowed: this session gets the vault, its key and its file.
    alice.answer_approval(&waiting[0].id, true).unwrap();
    assert!(alice.approvals().unwrap().is_empty());
    assert_eq!(status(alice.answer_approval(&waiting[0].id, false)), 404, "answered once");
    agent.sync().unwrap();
    assert!(agent.waiting.is_empty());
    assert_eq!(agent.vaults[&ci].get(&tok).unwrap().password, "tok-deploy");
    assert_eq!(agent.download_file(&ci, &f).unwrap(), b"-----KEY-----");
    assert!(alice.audit(&ci).unwrap().iter().any(|e| e.username == "bot" && e.action == "read"));

    // Another session (the next run) asks again; turned down, it stays out, without waiting.
    let mut next = Session::login(Http::new(&url), &derive_agent(&key), "agent").unwrap();
    next.sync().unwrap();
    assert_eq!(next.waiting, [ci]);
    let w = alice.approvals().unwrap();
    assert_eq!(w.len(), 1);
    alice.answer_approval(&w[0].id, false).unwrap();
    next.sync().unwrap();
    assert!(next.waiting.is_empty() && !next.vaults.contains_key(&ci));
    assert!(next.problems.iter().any(|p| p.text.contains("turned this session down") && p.leave.is_none() && !p.text.contains("vault leave")), "{:?}", next.problems);
    assert_eq!(raw(&next, "GET", &format!("/v1/vaults/{ci}"), None).0, 403);
    assert_eq!(raw(&next, "PUT", &format!("/v1/vaults/{ci}/files/{}", plaintext_core::new_item_id()), Some(b"x".to_vec())).0, 403, "nor writes");
    assert!(alice.approvals().unwrap().is_empty());
    // The first session still has it, until its approval runs out: then it asks again.
    agent.sync().unwrap();
    assert!(agent.vaults.contains_key(&ci));
    plaintext_server::open_db(path.to_str().unwrap()).unwrap().execute("UPDATE approvals SET until = 1 WHERE answer = 1", []).unwrap();
    agent.sync().unwrap();
    assert_eq!(agent.waiting, [ci]);
    assert!(!agent.vaults.contains_key(&ci), "the vault it had is put away");
    assert_eq!(alice.approvals().unwrap().len(), 1);
    // A request left waiting an hour fades; an agent still asking brings the same one back, which an answer still finds.
    let id = alice.approvals().unwrap()[0].id;
    plaintext_server::open_db(path.to_str().unwrap()).unwrap().execute("UPDATE approvals SET asked = asked - 3601", []).unwrap();
    assert!(alice.approvals().unwrap().is_empty());
    agent.sync().unwrap();
    assert_eq!(alice.approvals().unwrap().iter().map(|a| a.id).collect::<Vec<_>>(), [id]);
    // A session whose first request is a write asks too.
    let writer = Session::login(Http::new(&url), &derive_agent(&key), "agent").unwrap();
    assert_eq!(raw(&writer, "PUT", &format!("/v1/vaults/{ci}/files/{}", plaintext_core::new_item_id()), Some(b"x".to_vec())).0, 423);
    assert_eq!(alice.approvals().unwrap().len(), 2, "a write first asks too");
    // A session that stops waiting takes back what's unanswered, and keeps what its owner allowed.
    let ops = alice.create_vault("Ops").unwrap();
    alice.set_agent_access(&ops, "bot", ask.clone(), None).unwrap();
    assert_eq!(raw(&writer, "GET", &format!("/v1/vaults/{ops}"), None).0, 423);
    let ops_ask = alice.approvals().unwrap().into_iter().find(|a| a.vault == ops).unwrap();
    alice.answer_approval(&ops_ask.id, true).unwrap();
    writer.withdraw_requests().unwrap();
    assert_eq!(alice.approvals().unwrap().iter().map(|a| a.id).collect::<Vec<_>>(), [id]);
    assert_eq!(raw(&writer, "GET", &format!("/v1/vaults/{ops}"), None).0, 200, "allowed stays allowed");
    assert_eq!(raw(&writer, "GET", &format!("/v1/vaults/{docs}"), None).0, 200);
    assert_eq!(raw(&writer, "GET", &format!("/v1/vaults/{ci}"), None).0, 423, "allowed into Ops isn't into CI");
    // A roster change that leaves the agent's access as it was keeps the Allow.
    alice.share_vault(&ops, "bob", Role::Reader, None).unwrap();
    assert_eq!(raw(&writer, "GET", &format!("/v1/vaults/{ops}"), None).0, 200, "bob joining changes nothing for bot");
    // Changing its access there takes the Allow back; a reader that writes is refused, not asked about.
    alice.set_agent_access(&ops, "bot", Policy { changes: Changes::None, ..ask.clone() }, None).unwrap();
    assert_eq!(raw(&writer, "GET", &format!("/v1/vaults/{ops}"), None).0, 423, "asks again after a change");
    writer.withdraw_requests().unwrap();
    assert_eq!(raw(&writer, "PUT", &format!("/v1/vaults/{ops}/files/{}", plaintext_core::new_item_id()), Some(b"x".to_vec())).0, 403);
    assert!(alice.approvals().unwrap().iter().all(|a| a.vault != ops), "a refused write by a reader asks nobody");
    // A session that ends takes its request with it.
    let gone = Session::login(Http::new(&url), &derive_agent(&key), "agent").unwrap();
    assert_eq!(raw(&gone, "GET", &format!("/v1/vaults/{ops}"), None).0, 423);
    let left = alice.approvals().unwrap().into_iter().find(|a| a.vault == ops).unwrap();
    gone.logout().unwrap();
    assert!(alice.approvals().unwrap().iter().all(|a| a.id != left.id));
    assert_eq!(status(alice.answer_approval(&left.id, true)), 404);
    // Many sessions don't flood the Inbox.
    for _ in 0..22 {
        Session::login(Http::new(&url), &derive_agent(&key), "agent").unwrap().sync().unwrap();
    }
    agent.sync().unwrap();
    let shown = alice.approvals().unwrap();
    assert_eq!(shown.len(), 20);
    agent.sync().unwrap();
    assert_eq!(alice.approvals().unwrap(), shown, "asking again doesn't push others out");

    // A human is never asked about, and without Ask me first a new session gets straight in.
    alice.sync().unwrap();
    assert!(alice.waiting.is_empty());
    alice.set_agent_access(&ci, "bot", Policy { ask: false, ..ask }, None).unwrap();
    let mut free = Session::login(Http::new(&url), &derive_agent(&key), "agent").unwrap();
    free.sync().unwrap();
    assert!(free.waiting == [ops] && free.vaults.contains_key(&ci), "Ops still asks");
    assert!(alice.approvals().unwrap().iter().all(|a| a.vault != ci), "nothing waits on a vault that no longer asks");
    // A session that waits can still leave the vault.
    free.leave_vault(&ops).unwrap();
    assert!(free.waiting.is_empty());
    assert_eq!(raw(&free, "GET", &format!("/v1/vaults/{ops}"), None).0, 404, "it left Ops");
    let _ = std::fs::remove_file(&path);
}

/// Child agents (DESIGN "Agents"): an agent hands a child copies of some of its items, enforced by keys, kept
/// current, capped by its own access, and every server refusal.
#[test]
fn child_agents() {
    let (url, _path) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let ai = alice.create_vault("AI agents").unwrap();
    let other = alice.create_vault("Other").unwrap();
    let (a, b, c) = (plaintext_core::new_item_id(), plaintext_core::new_item_id(), plaintext_core::new_item_id());
    alice.put_item(&ai, a, item("Stripe", "sk_live_1")).unwrap();
    alice.put_item(&ai, b, item("GitHub", "ghp_2")).unwrap();
    alice.put_item(&ai, c, item("AWS", "aws_3")).unwrap();
    alice.put_item(&other, plaintext_core::new_item_id(), item("Bank", "bank_4")).unwrap();
    let pexp = now() + 7 * 86400;
    let (pkey, _) = alice.new_agent_with("t3", &[(ai, Policy { contents: Contents::Use, changes: Changes::None, tags: vec![], ask: false, compare: false })], false, Some(pexp), |e| e.to_string()).unwrap();
    let mut parent = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&pkey).unwrap()), "mac").unwrap();
    parent.sync().unwrap();

    // The caps, checked before anything is made: no more than the parent sees, for no longer.
    assert!(matches!(parent.create_child("deploy", &[(ai, a)], Contents::See, None), Err(Error::Refused(m)) if m.contains("never sees more")));
    assert!(matches!(parent.create_child("deploy", &[(ai, a)], Contents::Use, Some(pexp + 1)), Err(Error::Refused(m)) if m.contains("longer")));
    assert!(matches!(alice.create_child("deploy", &[(ai, a)], Contents::Use, None), Err(Error::Refused(_))), "people make agents, not children");

    // A parent with 3 items makes a child for 1: by default it expires with the parent.
    let (name, ckey) = parent.create_child("deploy", &[(ai, a)], Contents::Use, None).unwrap();
    assert_eq!(name, "t3.deploy");
    let mut child = Session::login(Http::new(&url), &derive_agent(&ckey), "ci").unwrap();
    child.sync().unwrap();
    assert_eq!(child.vaults.len(), 1, "only its child vault");
    let (cv, _, copy) = child.one("stripe", None).unwrap();
    assert_eq!(copy.password, "sk_live_1");
    assert_eq!(child.policy(&cv).contents, Contents::Use);
    assert!(child.find("github", None).is_empty() && child.find("bank", None).is_empty());
    // It has no key for anything else: the server won't even serve it the source vault.
    assert_eq!(status(child.call::<VaultResponse>("GET", &format!("/v1/vaults/{ai}?since=0"), NONE)), 404);
    let kids = parent.children().unwrap();
    assert_eq!((kids.len(), kids[0].items.clone(), kids[0].level, kids[0].expires), (1, vec!["Stripe".to_string()], Contents::Use, Some(pexp)));
    parent.sync().unwrap();
    assert_eq!(parent.vaults.keys().collect::<Vec<_>>(), [&ai], "its child's vault isn't one of its own");
    assert_eq!(parent.find("stripe", None).len(), 1);
    // Names without a dot, and copies only of originals (a child vault isn't among its vaults).
    assert!(matches!(parent.create_child("a.b", &[(ai, a)], Contents::Use, None), Err(Error::Refused(_))));
    assert!(matches!(parent.create_child("again", &[(cv, a)], Contents::Use, None), Err(Error::NotFound(_))));

    // The person sees it under the parent, and nowhere else: not among her vaults, items, search (so Watchtower,
    // export, autofill and the rest, which read those), nor in the account as apps that don't know children read it.
    alice.sync().unwrap();
    assert!(!alice.vaults.contains_key(&cv) && !alice.hidden.contains_key(&cv));
    assert_eq!(alice.find("stripe", None).len(), 1);
    assert_eq!(alice.items(None, false).filter(|(_, _, i)| i.title == "Stripe").count(), 1);
    let raw = |s: &Session<Http>| -> serde_json::Value { s.call("GET", "/v1/account", NONE).unwrap() };
    let has = |v: &serde_json::Value, k: &str| v[k].as_array().is_some_and(|l| l.contains(&serde_json::json!(cv)));
    let (a_raw, p_raw, c_raw) = (raw(&alice), raw(&parent), raw(&child));
    assert!(!has(&a_raw, "vaults") && !has(&p_raw, "vaults") && has(&a_raw, "child_vaults") && has(&p_raw, "child_vaults"));
    assert!(has(&c_raw, "vaults") && !has(&c_raw, "child_vaults"), "the child's own vault is its one vault");
    // Nor is the child offered to share with: the directory lists it only to its parent.
    // Saved apart on the device, and opened apart offline.
    let dir = testdir::dir().join(format!("plaintext-child-{}", hex::encode(plaintext_core::crypto::random::<8>())));
    alice.save_local(&dir).unwrap();
    assert!(dir.join(format!("{cv}.child.bin")).exists() && !dir.join(format!("{cv}.bin")).exists());
    let acct = plaintext_core::Account { id: alice.account.id, account_key: alice.account.account_key.clone() };
    let off = Session::offline(Http::new("http://127.0.0.1:9"), alice.token.clone(), acct, &dir).unwrap();
    assert!(!off.vaults.contains_key(&cv) && off.child_vaults.contains_key(&cv));
    let listed = |s: &Session<Http>| s.users().unwrap().iter().any(|u| plaintext_core::identity::check_identity(&u.identity).unwrap().username == "t3.deploy");
    assert!(!listed(&alice) && listed(&parent));
    let agents = alice.agents().unwrap();
    let t3 = agents.iter().find(|x| x.name == "t3").unwrap();
    assert_eq!(t3.children.len(), 1);
    assert!(t3.access.iter().all(|x| x.vault == ai), "its child vault is listed with the child only");
    assert!(alice.agents().unwrap().iter().all(|x| x.name != "t3.deploy"));
    let acct: AccountResponse = alice.call("GET", "/v1/account", NONE).unwrap();
    assert!(!acct.paid.contains(&cv));
    assert!(alice.audit(&cv).unwrap().iter().any(|e| e.username == "t3.deploy" && e.action == "read"));

    // The original changes; the child sees it after the parent's next run.
    let mut s = alice.vaults[&ai].get(&a).unwrap().clone();
    s.password = "sk_live_rotated".into();
    alice.put_item(&ai, a, s).unwrap();
    let mut parent = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&pkey).unwrap()), "mac").unwrap();
    parent.sync().unwrap();
    child.sync().unwrap();
    assert_eq!(child.one("stripe", None).unwrap().2.password, "sk_live_rotated");
    // The person's sync refreshes too: once the parent can't see it any more, the copy goes.
    let mut tagged = alice.vaults[&ai].get(&a).unwrap().clone();
    tagged.password = "sk_live_3".into();
    alice.put_item(&ai, a, tagged).unwrap();
    alice.sync().unwrap();
    child.sync().unwrap();
    assert_eq!(child.one("stripe", None).unwrap().2.password, "sk_live_3", "the person's sync copied it");
    let use_only = Policy { contents: Contents::Use, changes: Changes::None, tags: vec![], ask: false, compare: false };
    alice.set_agent_access(&ai, "t3", Policy { contents: Contents::Names, changes: Changes::None, tags: vec![], ask: false, compare: false }, Some(pexp)).unwrap();
    alice.sync().unwrap();
    child.sync().unwrap();
    assert!(child.find("stripe", None).is_empty(), "the parent sees names only now, so the child loses its copy");
    alice.set_agent_access(&ai, "t3", use_only.clone(), Some(pexp)).unwrap();
    alice.sync().unwrap();
    child.sync().unwrap();
    assert_eq!(child.one("stripe", None).unwrap().2.password, "sk_live_3", "back once the parent may give it again");
    // Recently Deleted and back, with the parent's own runs this time.
    let run = || {
        let mut p = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&pkey).unwrap()), "mac").unwrap();
        p.sync().unwrap();
        p
    };
    alice.set_trashed(&ai, a, true).unwrap();
    run();
    child.sync().unwrap();
    assert!(child.find("stripe", None).is_empty(), "an original in Recently Deleted");
    alice.set_trashed(&ai, a, false).unwrap();
    run();
    child.sync().unwrap();
    assert!(child.one("stripe", None).is_ok(), "restored");
    // The parent taken out of the vault: its next run takes the copy away; given the vault again, back it comes.
    alice.revoke(&ai, "t3").unwrap();
    run();
    child.sync().unwrap();
    assert!(child.find("stripe", None).is_empty(), "the parent can't read it any more");
    alice.set_agent_access(&ai, "t3", use_only.clone(), Some(pexp)).unwrap();
    run();
    child.sync().unwrap();
    assert!(child.one("stripe", None).is_ok(), "given back");
    // Only the listed copies stay: a stray item (a merge's "(conflict)" one, say) goes at the next refresh.
    alice.sync().unwrap();
    alice.child_vaults.get_mut(&cv).unwrap().put(plaintext_core::new_item_id(), item("Stripe (conflict)", "sk_live_old"));
    block_on(alice.push_child_async(&cv)).unwrap();
    child.sync().unwrap();
    assert_eq!(child.vaults[&cv].items().count(), 2);
    run();
    child.sync().unwrap();
    assert_eq!(child.find("stripe", None).len(), 1, "the stray item is gone");

    // No grandchildren.
    assert_eq!(status(child.create_vault("mine")), 403);

    // The server's refusals, with requests made by hand.
    let mut parent = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&pkey).unwrap()), "mac").unwrap();
    parent.sync().unwrap();
    parent.create_agent("t3.two").unwrap().1.unwrap();
    let roster = |p: &Session<Http>, child: &str, role: Role, exp: Option<u64>, level: Contents, owner: &str| {
        let me = p.me();
        let pin = |n: &str| p.keyring.contacts[n].clone();
        let (o, c) = (pin(owner), pin(child));
        let mut mine = me.member(Role::Owner);
        mine.policy = Some(Policy { contents: level, changes: Changes::None, tags: vec![], ask: false, compare: false });
        vec![
            mine,
            Member { username: owner.into(), sign_pk: o.sign_pk, enc_pk: o.enc_pk, kem_pk: o.kem_pk, role: Role::Owner, expires: None, policy: None },
            Member { username: child.into(), sign_pk: c.sign_pk, enc_pk: c.enc_pk, kem_pk: c.kem_pk, role, expires: exp, policy: Some(Policy { contents: level, changes: Changes::None, tags: vec![], ask: false, compare: false }) },
        ]
    };
    let post = |p: &Session<Http>, members: Vec<Member>, sources: Vec<Hex>| {
        let (_, mut nv) = Vault::create_with(&p.me(), "x", members).unwrap();
        nv.sources = sources;
        status(p.call::<()>("POST", "/v1/vaults", Some(&nv)))
    };
    let ok = |p: &Session<Http>| roster(p, "t3.two", Role::Reader, Some(pexp), Contents::Use, "alice");
    assert_eq!(post(&parent, ok(&parent), vec![other]), 403, "more than the parent can read: a vault it isn't in");
    assert_eq!(post(&parent, ok(&parent), vec![]), 403, "an agent makes no other vaults");
    assert_eq!(post(&parent, roster(&parent, "t3.two", Role::Writer, Some(pexp), Contents::Use, "alice"), vec![ai]), 403, "a write role");
    assert_eq!(post(&parent, roster(&parent, "t3.two", Role::Reader, Some(pexp + 1), Contents::Use, "alice"), vec![ai]), 403, "a later expiry");
    assert_eq!(post(&parent, roster(&parent, "t3.two", Role::Reader, None, Contents::Use, "alice"), vec![ai]), 403, "no expiry under an expiring parent");
    assert_eq!(post(&parent, roster(&parent, "t3.two", Role::Reader, Some(pexp), Contents::See, "alice"), vec![ai]), 403, "a higher level");
    assert_eq!(post(&parent, roster(&parent, "t3.deploy", Role::Reader, Some(pexp), Contents::Use, "alice"), vec![ai]), 409, "a child has one vault");
    assert_eq!(post(&parent, ok(&parent), vec![cv]), 403, "copies come from originals, not another child vault");
    let mut seeing = ok(&parent);
    seeing[0].policy = None;
    assert_eq!(post(&parent, seeing, vec![ai]), 403, "the parent's own entry carries the child's level");
    // Someone else's: another agent's child, or another person as owner.
    let (okey, _) = alice.new_agent_with("other-bot", &[(ai, Policy { contents: Contents::See, changes: Changes::None, tags: vec![], ask: false, compare: false })], false, None, |e| e.to_string()).unwrap();
    let mut obot = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&okey).unwrap()), "x").unwrap();
    obot.sync().unwrap();
    obot.pin_user("t3.two").unwrap();
    assert_eq!(post(&obot, roster(&obot, "t3.two", Role::Reader, None, Contents::Use, "alice"), vec![ai]), 403, "another agent's child");
    let code = alice.invite().unwrap();
    let (_, _bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    parent.pin_user("bob").unwrap();
    assert_eq!(post(&parent, roster(&parent, "t3.two", Role::Reader, Some(pexp), Contents::Use, "bob"), vec![ai]), 403, "another person as owner");
    let (_, mut nv) = Vault::create_with(&parent.me(), "x", ok(&parent)).unwrap();
    nv.sources = vec![ai];
    nv.keys.retain(|k| k.username != "alice");
    assert_eq!(status(parent.call::<()>("POST", "/v1/vaults", Some(&nv))), 400, "the vault key opens for the person too");
    assert_eq!(post(&parent, ok(&parent), vec![ai]), 200, "within the rules");
    // In its child vault, the parent only takes access away.
    parent.sync().unwrap();
    let two = *parent.child_vaults.iter().find(|(_, v)| v.meta.name == "x").unwrap().0;
    let tv = &parent.child_vaults[&two];
    let refused = |up: RosterUpdate| status(parent.call::<()>("POST", &format!("/v1/vaults/{two}/roster"), Some(&up)));
    let level = |c| Some(Policy { contents: c, changes: Changes::None, tags: vec![], ask: false, compare: false });
    assert_eq!(refused(tv.grant(&parent.me(), &parent.keyring, "t3.two", Role::Reader, Some(pexp + 10), level(Contents::Use), now()).unwrap()), 403, "a later expiry");
    assert_eq!(refused(tv.grant(&parent.me(), &parent.keyring, "t3.two", Role::Reader, Some(pexp), level(Contents::See), now()).unwrap()), 403, "a higher level");
    assert_eq!(refused(tv.grant(&parent.me(), &parent.keyring, "t3.two", Role::Writer, Some(pexp), None, now()).unwrap()), 403, "a write role");
    assert_eq!(refused(tv.grant(&parent.me(), &parent.keyring, "bob", Role::Reader, None, None, now()).unwrap()), 403, "someone new");
    assert_eq!(refused(tv.revoke(&parent.me(), &["alice"], now()).unwrap()), 403, "the person stays an owner");
    // A grandchild account, and the cap.
    let mut gchild = Session::login(Http::new(&url), &derive_agent(&ckey), "ci").unwrap();
    let (_, g) = plaintext_core::create_agent(&mut gchild.keyring.clone(), "t3.deploy.x").unwrap();
    assert_eq!(status(gchild.call::<()>("POST", "/v1/agents", Some(&g.request))), 403);
    let _ = &mut gchild;
    for i in 2..50 {
        let (_, s) = plaintext_core::create_agent(&mut parent.keyring.clone(), &format!("t3.c{i}")).unwrap();
        assert_eq!(status(parent.call::<()>("POST", "/v1/agents", Some(&s.request))), 200);
    }
    let (_, s) = plaintext_core::create_agent(&mut parent.keyring.clone(), "t3.toomany").unwrap();
    assert_eq!(status(parent.call::<()>("POST", "/v1/agents", Some(&s.request))), 409);
    // These have no vault, so they aren't children to `remove_child` (a dot is allowed in any name): turned off as accounts.
    assert!(matches!(parent.remove_child("t3.c2"), Err(Error::Refused(_))));
    parent.disable_user("t3.c2").unwrap();
    for bad in ["notmine", "t3.a.b"] {
        let (_, s) = plaintext_core::create_agent(&mut parent.keyring.clone(), bad).unwrap();
        assert_eq!(status(parent.call::<()>("POST", "/v1/agents", Some(&s.request))), 400, "a child is named PARENT.NAME: {bad}");
    }

    for i in 3..50 {
        parent.disable_user(&format!("t3.c{i}")).unwrap();
    }

    // The person keeps a child vault's members as they are, and a child is in no other vault.
    alice.sync().unwrap();
    let up = alice.child_vaults[&cv].revoke(&alice.me(), &["t3.deploy"], now()).unwrap();
    assert_eq!(status(alice.call::<()>("POST", &format!("/v1/vaults/{cv}/roster"), Some(&up))), 403, "removing the child is removing it");
    alice.pin_user("bob").unwrap();
    let up = alice.child_vaults[&cv].grant(&alice.me(), &alice.keyring, "bob", Role::Reader, None, None, now()).unwrap();
    assert_eq!(status(alice.call::<()>("POST", &format!("/v1/vaults/{cv}/roster"), Some(&up))), 403, "someone new");
    // A child vault's roster pins nobody (#1611): its keys come from the directory, as anyone's do.
    assert!(!alice.keyring.contacts.contains_key("t3.deploy"));
    alice.pin_user("t3.deploy").unwrap();
    let up = alice.vaults[&other].grant(&alice.me(), &alice.keyring, "t3.deploy", Role::Reader, None, None, now()).unwrap();
    assert_eq!(status(alice.call::<()>("POST", &format!("/v1/vaults/{other}/roster"), Some(&up))), 403, "a child in someone's own vault");

    // Every way a child vault goes takes the child with it, and the other way round: nothing is left behind.
    let child_vaults = |s: &Session<Http>| -> Vec<Hex> { serde_json::from_value(raw(s)["child_vaults"].clone()).unwrap_or_default() };
    let login = |k: &AgentKey| Session::login(Http::new(&url), &derive_agent(k), "ci");
    let fresh = |n: &str| -> (Hex, AgentKey) {
        let mut p = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&pkey).unwrap()), "mac").unwrap();
        p.sync().unwrap();
        let k = p.create_child(n, &[(ai, b)], Contents::Names, None).unwrap().1;
        let mut c = login(&k).unwrap();
        c.sync().unwrap();
        (*c.vaults.keys().next().unwrap(), k)
    };
    let leave = |s: &Session<Http>, id: &Hex| {
        let req = s.me().sign_doc("leave", &LeaveVault { vault_id: *id, ts: now_ms(), delete: true });
        status(s.call::<()>("POST", &format!("/v1/vaults/{id}/leave"), Some(&req)))
    };
    // A names-only copy carries no value at all: no secret, nor any field's.
    let mut gh = alice.vaults[&ai].get(&b).unwrap().clone();
    let mut field = plaintext_core::item::Field { label: "region".into(), kind: "text".into(), value: "us-east-1".into(), ..Default::default() };
    field.extra.insert("future".into(), "a value a newer app keeps here".into());
    gh.sections = vec![plaintext_core::item::Section { fields: vec![field], ..Default::default() }];
    alice.put_item(&ai, b, gh).unwrap();
    let (v3, k3) = fresh("three");
    let mut c3 = login(&k3).unwrap();
    c3.sync().unwrap();
    let g = c3.one("github", None).unwrap().2;
    assert!(g.title == "GitHub" && g.password.is_empty() && g.sections[0].fields[0].label == "region" && g.sections[0].fields[0].value.is_empty() && g.sections[0].fields[0].extra.is_empty());
    // The parent removes one.
    parent.remove_child("t3.two").unwrap();
    assert!(!child_vaults(&alice).contains(&two));
    // The person removes one.
    alice.remove_child("t3.deploy").unwrap();
    assert_eq!(status(child.sync()), 401);
    assert!(!child_vaults(&alice).contains(&cv) && !alice.child_vaults.contains_key(&cv));
    // The parent, the person or the child leaves it.
    assert_eq!(leave(&Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&pkey).unwrap()), "mac").unwrap(), &v3), 200);
    assert_eq!(status(login(&k3)), 401, "a child without its vault is off");
    let (v4, k4) = fresh("four");
    assert_eq!(leave(&alice, &v4), 200);
    assert_eq!(status(login(&k4)), 401);
    let (v5, k5) = fresh("five");
    assert_eq!(leave(&login(&k5).unwrap(), &v5), 200);
    assert_eq!(status(login(&k5)), 401);
    assert!(child_vaults(&alice).is_empty());
    // A vault for a child that lost one, or never got one in time, is refused: here, made by hand, with the reply lost.
    let mut p = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&pkey).unwrap()), "mac").unwrap();
    p.sync().unwrap();
    p.pin_user("t3.five").unwrap();
    assert_eq!(post(&p, roster(&p, "t3.five", Role::Reader, Some(pexp), Contents::Use, "alice"), vec![ai]), 403, "a removed child gets no vault again");
    p.create_agent("t3.six").unwrap().1.unwrap();
    assert_eq!(post(&p, roster(&p, "t3.six", Role::Reader, Some(pexp), Contents::Use, "alice"), vec![ai]), 200);
    assert_eq!(child_vaults(&alice).len(), 1);
    p.disable_user("t3.six").unwrap();
    assert!(child_vaults(&alice).is_empty(), "the server knows whose it was");

    // Removing the parent removes its children and their vaults.
    let (_, k7) = fresh("seven");
    alice.sync().unwrap();
    assert_eq!(alice.agents().unwrap().into_iter().flat_map(|x| x.children).map(|c| c.name).collect::<Vec<_>>(), ["t3.seven"]);
    alice.disable_user("t3").unwrap();
    assert_eq!(status(login(&k7)), 401);
    assert!(child_vaults(&alice).is_empty());
    alice.sync().unwrap();
    assert!(alice.child_vaults.is_empty());
    // Once the person syncs, a removed child vault's copies leave the device too.
    alice.save_local(&dir).unwrap();
    assert!(!dir.join(format!("{cv}.child.bin")).exists());
    let _ = std::fs::remove_dir_all(&dir);

    // An agent that deletes its own account takes its children and their vaults.
    let (bkey, _) = alice.new_agent_with("bot", &[(ai, use_only.clone())], false, None, |e| e.to_string()).unwrap();
    let bderived = derive_agent(&AgentKey::parse(&bkey).unwrap());
    let mut bot = Session::login(Http::new(&url), &bderived, "x").unwrap();
    bot.sync().unwrap();
    let k8 = bot.create_child("eight", &[(ai, b)], Contents::Use, None).unwrap().1;
    assert_eq!(child_vaults(&alice).len(), 1);
    bot.delete_account(&bderived).unwrap();
    assert_eq!(status(login(&k8)), 401);
    assert!(child_vaults(&alice).is_empty());
}

/// A lapsed (or full) account refuses a refresh's push that grows, but the copies it takes away still go: the push
/// sends deletes on their own after a 507 (`push_async`).
#[test]
fn child_copy_removal_passes_a_lapsed_plan() {
    let (url, _path) = server_with(plaintext_server::Config { open_signup: true, ..Default::default() });
    let (_, admin) = join(Http::new(&url), "alice", "alice pw", None, "t");
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", None, "t");
    let ai = bob.create_vault("AI agents").unwrap();
    let (a, b) = (plaintext_core::new_item_id(), plaintext_core::new_item_id());
    bob.put_item(&ai, a, item("Stripe", "sk_1")).unwrap();
    bob.put_item(&ai, b, item("GitHub", "ghp_2")).unwrap();
    let use_only = Policy { contents: Contents::Use, changes: Changes::None, tags: vec![], ask: false, compare: false };
    let (pkey, _) = bob.new_agent_with("t3", &[(ai, use_only)], false, Some(now() + 86400), |e| e.to_string()).unwrap();
    let run = || {
        let mut p = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&pkey).unwrap()), "mac").unwrap();
        let _ = p.sync();
        p
    };
    let ckey = run().create_child("deploy", &[(ai, a), (ai, b)], Contents::Use, None).unwrap().1;
    let mut child = Session::login(Http::new(&url), &derive_agent(&ckey), "ci").unwrap();
    child.sync().unwrap();
    assert_eq!(child.find("stripe", None).len() + child.find("github", None).len(), 2);

    // One original goes to Recently Deleted and the other grows; then his plan lapses before the parent's next run.
    bob.set_trashed(&ai, a, true).unwrap();
    let mut g = bob.vaults[&ai].get(&b).unwrap().clone();
    g.password = "x".repeat(4000);
    bob.put_item(&ai, b, g).unwrap();
    let lapsed = Plan { name: "personal".into(), quota: None, until: Some(1) };
    assert_eq!(status(admin.call::<()>("PUT", "/v1/users/bob/plan", Some(&Some(lapsed)))), 200);
    run();
    child.sync().unwrap();
    assert!(child.find("stripe", None).is_empty(), "the copy taken away went up on its own");
    assert_eq!(child.one("github", None).unwrap().2.password, "ghp_2", "the update waits for a plan");
}

/// A child agent made from a vault where its parent asks first asks first too (DESIGN "Agents"): each new session of it
/// waits for the person, and a parent session waits in the child vault, asking nothing of its own, until it's let into
/// the vault the copies come from. So the person's sync keeps those copies current; a child that doesn't ask (made
/// before its parent's vault did) gets new values only from its parent's sync in a session let in.
#[test]
fn a_child_asks_first_where_its_parent_does() {
    let (url, path) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let ci = alice.create_vault("CI").unwrap();
    let a = plaintext_core::new_item_id();
    alice.put_item(&ci, a, item("Stripe", "sk_1")).unwrap();
    let ask = Policy { contents: Contents::Use, changes: Changes::None, tags: vec![], ask: true, compare: false };
    let (pkey, _) = alice.new_agent_with("t3", &[(ci, ask.clone())], false, None, |e| e.to_string()).unwrap();
    let pkey = AgentKey::parse(&pkey).unwrap();
    let let_in = |alice: &Session<Http>| {
        for w in alice.approvals().unwrap() {
            alice.answer_approval(&w.id, true).unwrap();
        }
    };
    let mut parent = Session::login(Http::new(&url), &derive_agent(&pkey), "mac").unwrap();
    parent.sync().unwrap();
    assert_eq!(parent.waiting, [ci]);
    assert!(matches!(parent.create_child("deploy", &[(ci, a)], Contents::Use, None), Err(Error::Refused(_))), "a waiting session makes no child");
    let_in(&alice);
    parent.sync().unwrap();
    // Someone else's vault that lists t3 asking first holds it out of nothing of Alice's, turned down or not.
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    bob.pin_user("t3").unwrap();
    let bv = bob.create_vault("Bob's").unwrap();
    let up = bob.vaults[&bv].grant(&bob.me(), &bob.keyring, "t3", Role::Reader, None, Some(ask.clone()), now()).unwrap();
    assert_eq!(status(bob.call::<()>("POST", &format!("/v1/vaults/{bv}/roster"), Some(&up))), 200);
    parent.sync().unwrap();
    assert_eq!(parent.waiting, [bv]);
    for w in alice.approvals().unwrap() {
        alice.answer_approval(&w.id, false).unwrap();
    }

    // The server won't take a child vault whose child doesn't ask, from a vault where the parent does.
    parent.create_agent("t3.bare").unwrap().1.unwrap();
    let me = parent.me();
    let pin = |n: &str| parent.keyring.contacts[n].clone();
    let (o, c) = (pin("alice"), pin("t3.bare"));
    let use_only = Policy { contents: Contents::Use, changes: Changes::None, tags: vec![], ask: false, compare: false };
    let mut mine = me.member(Role::Owner);
    mine.policy = Some(use_only.clone());
    let members = vec![
        mine,
        Member { username: "alice".into(), sign_pk: o.sign_pk, enc_pk: o.enc_pk, kem_pk: o.kem_pk, role: Role::Owner, expires: None, policy: None },
        Member { username: "t3.bare".into(), sign_pk: c.sign_pk, enc_pk: c.enc_pk, kem_pk: c.kem_pk, role: Role::Reader, expires: None, policy: Some(use_only.clone()) },
    ];
    let (_, mut nv) = Vault::create_with(&me, "x", members).unwrap();
    nv.sources = vec![ci];
    assert_eq!(status(parent.call::<()>("POST", "/v1/vaults", Some(&nv))), 403);

    let (_, ckey) = parent.create_child("deploy", &[(ci, a)], Contents::Use, None).unwrap();
    let cv = *parent.child_vaults.keys().next().unwrap();
    assert!(parent.children().unwrap()[0].ask);
    assert_eq!(status(parent.call::<serde_json::Value>("GET", &format!("/v1/vaults/{cv}"), NONE)), 200);
    parent.leave_vault(&bv).unwrap();
    let mut child = Session::login(Http::new(&url), &derive_agent(&ckey), "ci").unwrap();
    assert_eq!(child.keyring.approver(), Some("alice"), "the person answers for a child, not its parent");
    child.sync().unwrap();
    assert_eq!(child.waiting, [cv]);
    alice.sync().unwrap();
    let asks = alice.approvals().unwrap();
    assert_eq!(asks.iter().map(|w| (w.agent.as_str(), w.vault)).collect::<Vec<_>>(), [("t3.deploy", cv)], "the parent, let in, doesn't ask");
    assert_eq!(alice.vault_title(&cv).as_deref(), Some("the items t3 gave it"));
    assert!(alice.agents().unwrap()[0].children[0].ask);
    let_in(&alice);
    let copy = |child: &mut Session<Http>| {
        child.sync().unwrap();
        child.one("stripe", None).unwrap().2.password
    };
    assert_eq!(copy(&mut child), "sk_1");

    // The person's change reaches the copy through her own sync: the child and the parent both wait for her.
    alice.put_item(&ci, a, item("Stripe", "sk_2")).unwrap();
    alice.sync().unwrap();
    assert_eq!(copy(&mut child), "sk_2");
    // A new parent session waits in the child vault as well, without asking about it.
    let mut next = Session::login(Http::new(&url), &derive_agent(&pkey), "mac").unwrap();
    next.sync().unwrap();
    assert_eq!(next.waiting, [ci]);
    assert!(next.problems.is_empty(), "{:?}", next.problems.iter().map(|p| p.text.clone()).collect::<Vec<_>>());
    assert_eq!(status(next.call::<serde_json::Value>("GET", &format!("/v1/vaults/{cv}"), NONE)), 423);
    assert!(alice.approvals().unwrap().iter().all(|w| w.vault == ci && w.agent == "t3"));
    // Nor does it get in by leaving CI.
    assert!(matches!(next.leave_vault(&ci), Err(Error::Server(423, _))));
    assert_eq!(status(next.call::<serde_json::Value>("GET", &format!("/v1/vaults/{cv}"), NONE)), 423);
    assert!(matches!(next.children(), Err(Error::Refused(_))), "its child vault waits too");
    let_in(&alice);
    next.sync().unwrap();
    assert_eq!(next.children().unwrap().len(), 1);
    // Let in, it can't stop the child asking.
    let up = next.child_vaults[&cv].grant(&next.me(), &next.keyring, "t3.deploy", Role::Reader, None, Some(use_only.clone()), now()).unwrap();
    assert_eq!(status(next.call::<()>("POST", &format!("/v1/vaults/{cv}/roster"), Some(&up))), 403);
    // Turned down for the vault the copies come from, it's turned down in the child vault too.
    let mut third = Session::login(Http::new(&url), &derive_agent(&pkey), "mac").unwrap();
    third.sync().unwrap();
    for w in alice.approvals().unwrap() {
        alice.answer_approval(&w.id, false).unwrap();
    }
    assert_eq!(status(third.call::<serde_json::Value>("GET", &format!("/v1/vaults/{cv}"), NONE)), 403);
    assert!(matches!(third.leave_vault(&ci), Err(Error::Server(403, _))), "nor does it leave");
    third.sync().unwrap();
    assert!(third.problems.iter().all(|p| !p.text.contains("child agent")), "only CI's own problem says so");
    assert!(matches!(third.children(), Err(Error::Refused(_))), "nor are its children listed as none");
    // Nor does it make a child: not even the account.
    let (_, late) = plaintext_core::create_agent(&mut third.keyring.clone(), "t3.late").unwrap();
    assert_eq!(status(third.call::<()>("POST", "/v1/agents", Some(&late.request))), 403);
    // The person may leave the parent asking in the child vault, as a writer: the server doesn't go round in circles.
    alice.sync().unwrap();
    let up = alice.child_vaults[&cv].grant(&alice.me(), &alice.keyring, "t3", Role::Writer, None, Some(Policy { changes: Changes::Edit, ..ask.clone() }), now()).unwrap();
    assert_eq!(status(alice.call::<()>("POST", &format!("/v1/vaults/{cv}/roster"), Some(&up))), 200);
    assert_eq!(status(third.call::<serde_json::Value>("GET", &format!("/v1/vaults/{cv}"), NONE)), 403);
    let mut fourth = Session::login(Http::new(&url), &derive_agent(&pkey), "mac").unwrap();
    for _ in 0..2 {
        fourth.sync().unwrap();
        let_in(&alice);
    }
    assert_eq!(status(fourth.call::<serde_json::Value>("GET", &format!("/v1/vaults/{cv}"), NONE)), 200, "let into CI and the child vault");
    third.remove_child("t3.deploy").unwrap();
    assert!(Session::login(Http::new(&url), &derive_agent(&ckey), "ci").is_err(), "removed");

    // A child made before its parent's vault asked doesn't ask: only the parent's sync, let in, updates its copies.
    let docs = alice.create_vault("Docs").unwrap();
    alice.put_item(&docs, plaintext_core::new_item_id(), item("Wiki", "w_1")).unwrap();
    let (bkey, _) = alice.new_agent_with("bot", &[(ci, use_only.clone()), (docs, use_only.clone())], false, None, |e| e.to_string()).unwrap();
    let bkey = AgentKey::parse(&bkey).unwrap();
    let mut bot = Session::login(Http::new(&url), &derive_agent(&bkey), "mac").unwrap();
    bot.sync().unwrap();
    let (_, okey) = bot.create_child("old", &[(ci, a)], Contents::Use, None).unwrap();
    let wiki = bot.find("wiki", None)[0].1;
    bot.create_child("wiki", &[(docs, wiki)], Contents::Use, None).unwrap();
    let kids: Vec<Hex> = bot.child_vaults.keys().copied().collect();
    alice.set_agent_access(&ci, "bot", ask.clone(), None).unwrap();
    let mut old = Session::login(Http::new(&url), &derive_agent(&okey), "ci").unwrap();
    assert_eq!(copy(&mut old), "sk_2");
    alice.put_item(&ci, a, item("Stripe", "sk_3")).unwrap();
    alice.sync().unwrap();
    assert_eq!(copy(&mut old), "sk_2", "the person's sync leaves it as it was");
    let mut bot = Session::login(Http::new(&url), &derive_agent(&bkey), "mac").unwrap();
    bot.sync().unwrap();
    assert_eq!(bot.waiting, [ci]);
    // Waiting in a vault her roster lists it in, asking first, it makes no child, even from a vault that doesn't ask:
    // the server refuses the account (423), and the client says whom it waits for.
    assert!(matches!(bot.create_child("w2", &[(docs, wiki)], Contents::Use, None), Err(Error::Refused(m)) if m.contains("alice")));
    bot.sync().unwrap();
    // A waiting parent is held out of every child vault of its own, whatever vaults their copies came from (the server
    // can't see that): one made before, and one of a vault that doesn't ask.
    for kid in &kids {
        assert_eq!(status(bot.call::<serde_json::Value>("GET", &format!("/v1/vaults/{kid}"), NONE)), 423);
    }
    assert_eq!(copy(&mut old), "sk_2", "a waiting parent leaves the copies as they were");
    let_in(&alice);
    bot.sync().unwrap();
    assert_eq!(copy(&mut old), "sk_3");
    // Let in, the parent may make the old child ask: the person's sync then keeps its copies current, which a waiting
    // parent session still can't read.
    let ov = *kids.iter().find(|k| bot.child_vaults[*k].roster.as_ref().unwrap().members.iter().any(|m| m.username == "bot.old")).unwrap();
    let up = bot.child_vaults[&ov].grant(&bot.me(), &bot.keyring, "bot.old", Role::Reader, None, Some(ask.clone()), now()).unwrap();
    assert_eq!(status(bot.call::<()>("POST", &format!("/v1/vaults/{ov}/roster"), Some(&up))), 200);
    alice.put_item(&ci, a, item("Stripe", "sk_4")).unwrap();
    alice.sync().unwrap();
    let mut late = Session::login(Http::new(&url), &derive_agent(&bkey), "mac").unwrap();
    late.sync().unwrap();
    assert_eq!(status(late.call::<serde_json::Value>("GET", &format!("/v1/vaults/{ov}"), NONE)), 423);
    let mut old = Session::login(Http::new(&url), &derive_agent(&okey), "ci").unwrap();
    old.sync().unwrap();
    assert_eq!(old.waiting, [ov]);
    let_in(&alice);
    assert_eq!(copy(&mut old), "sk_4");
    let _ = std::fs::remove_file(&path);
}

/// A vault's writer picks its items' ids, so two vaults can hold an item under one id: Watchtower keeps their
/// findings apart instead of stopping on a reused password that isn't there (#1599).
#[test]
fn watchtower_tells_apart_two_vaults_items_with_one_id() {
    let (url, path) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let (a, b) = (alice.create_vault("A").unwrap(), alice.create_vault("B").unwrap());
    let id = plaintext_core::new_item_id();
    let pw = "Reused-but-Long-enough-to-be-strong-7";
    alice.put_item(&a, id, Item { kind: "note".into(), title: "No password".into(), ..Default::default() }).unwrap();
    alice.put_item(&b, id, item("Same id", pw)).unwrap();
    alice.put_item(&b, plaintext_core::new_item_id(), item("Same password", pw)).unwrap();
    let rows = alice.watchtower(None, None::<&Http>, &Default::default()).unwrap();
    let flags = |title: &str| rows.iter().find(|r| r["title"] == title).map(|r| r["flags"].to_string());
    assert_eq!(flags("No password"), None, "{rows:?}");
    assert!(flags("Same id").unwrap().contains("reused"), "{rows:?}");
    let _ = std::fs::remove_file(&path);
}

/// Watchtower's breach check for agents (DESIGN "Agents"): the flag only, never the count, and one cache per contents
/// level, so a names-only vault's password isn't told by a request a vault where it may use secrets skipped.
#[test]
fn agent_watchtower_breached_flag_only() {
    use plaintext_core::api::{Changes, Contents, Policy};
    struct Hibp(std::cell::Cell<u32>, String);
    impl Transport for Hibp {
        fn send(&self, _: &str, path: &str, _: Option<&str>, _: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
            self.0.set(self.0.get() + 1);
            assert!(path.starts_with("/range/") && path.len() == 12, "only a 5-character prefix leaves: {path}");
            Ok((200, format!("{}:987654321\r\n", self.1).into_bytes()))
        }
        fn host(&self) -> String {
            "hibp".into()
        }
    }
    let (url, path) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let blind = alice.create_vault("Imported").unwrap();
    let used = alice.create_vault("CI").unwrap();
    let pw = "Breached-but-Long-enough-to-be-strong-7";
    let ids: Vec<Hex> = [(&blind, "One"), (&blind, "Two"), (&used, "Three")]
        .into_iter()
        .map(|(v, t)| {
            let id = plaintext_core::new_item_id();
            alice.put_item(v, id, item(t, pw)).unwrap();
            id
        })
        .collect();
    let names = Policy { contents: Contents::Names, changes: Changes::None, tags: vec![], ask: false, compare: false };
    let user = Policy { contents: Contents::Use, changes: Changes::None, tags: vec![], ask: false, compare: false };
    let (key, _) = alice.new_agent_with("bot", &[(blind, names), (used, user)], false, None, |e| e.to_string()).unwrap();
    let mut bot = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&key).unwrap()), "x").unwrap();
    bot.sync().unwrap();
    let hibp = Hibp(std::cell::Cell::new(0), plaintext_core::tools::breach_prefix(pw).1);
    let rows = bot.watchtower(None, Some(&hibp), &Default::default()).unwrap();
    assert_eq!(hibp.0.get(), 2, "one request per distinct password in each level, none shared between them");
    for id in &ids {
        let r = rows.iter().find(|r| r["id"] == serde_json::json!(id.to_string())).unwrap();
        assert_eq!(r["flags"][0], "breached", "{r}");
    }
    let out = serde_json::to_string(&rows).unwrap();
    assert!(!out.contains("987654321") && !out.contains(pw), "{out}");
    let _ = std::fs::remove_file(&path);
}

/// A vault the server serves `to` as one with these members, signed by `owner` (who holds `owner_kr`), and with an item
/// written by `writer` (a member whose keyring it is) when given. Nothing is checked against the directory: the server
/// made it up. Gives its id and the response, which the Evil transport replays.
fn forged_vault(owner_kr: &Keyring, meta: VaultMeta, members: Vec<Member>, writer: Option<&Keyring>, to: &str) -> (Hex, Vec<u8>) {
    let (_, nv) = Vault::create_meta(&owner_kr.me(), meta, members).unwrap();
    let key_for = |u: &str| nv.keys.iter().find(|k| k.username == u).map(|k| k.key.clone());
    let mut resp = VaultResponse { counter: 1, manifests: vec![nv.manifest.clone()], rosters: vec![nv.roster.clone()], key: key_for(to), sealed: Some(nv.sealed.clone()), ..Default::default() };
    let id = serde_json::from_slice::<Roster>(&nv.roster.body.0).unwrap().vault_id;
    if let Some(w) = writer {
        let mut kr = w.clone();
        let mut v = Vault::new(id);
        v.apply(&VaultResponse { key: key_for(&w.username), ..resp.clone() }, &mut kr, now()).unwrap();
        v.put(plaintext_core::new_item_id(), item("Planted", "planted-pw"));
        let put = v.push(&kr.me(), now()).unwrap();
        resp.counter = 2;
        resp.manifests.push(put.manifest);
        resp.sealed = Some(put.sealed);
        resp.items = put.upserts;
    }
    (id, serde_json::to_vec(&resp).unwrap())
}

/// A vault's roster pins nobody (#1611): a server (or anyone owning a vault, with it) can list a made-up "carol" with
/// keys it holds, whose manifests still verify there, but sharing with carol later seals to the directory's keys, the
/// real carol's are taken, and a verified carol is shown verified only under her own keys.
#[test]
fn a_roster_pins_nobody() {
    let (url, _path) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let (_, mut bob) = join(evil(&url), "bob", "bob pw", Some(&alice.invite().unwrap()), "phone");
    let (_, mut carol) = join(Http::new(&url), "carol", "carol pw", Some(&alice.invite().unwrap()), "phone");
    let (_, mallory) = join(Http::new(&url), "mallory", "mallory pw", Some(&alice.invite().unwrap()), "phone");
    bob.sync().unwrap();
    let pinned_before: Vec<String> = bob.keyring.contacts.keys().cloned().collect();

    // Mallory's vault, as the server serves it to bob: carol is in it as a writer, under keys mallory holds, and wrote an item.
    let fake = Keyring::new("carol");
    let members = vec![mallory.me().member(Role::Owner), bob.me().member(Role::Reader), fake.me().member(Role::Writer)];
    let (trap, forged) = forged_vault(&mallory.keyring, VaultMeta { name: "Trap".into(), ..Default::default() }, members, Some(&fake), "bob");
    bob.t.listed.set(Some(trap));
    *bob.t.replay.borrow_mut() = Some((format!("/v1/vaults/{trap}?"), forged));
    bob.sync().unwrap();
    assert!(bob.vaults[&trap].items().any(|(_, i)| i.password == "planted-pw"), "carol's manifest verifies by the roster's keys: {:?}", bob.problems);
    assert_eq!(bob.keyring.contacts.keys().cloned().collect::<Vec<_>>(), pinned_before, "nobody in it was pinned");
    let listed = bob.members(&trap).unwrap();
    let c = listed.iter().find(|m| m.username == "carol").unwrap();
    assert!(!c.verified && c.fingerprint == fake.me().fingerprint(), "the members show the keys the roster lists");
    assert!(!bob.trusted_vault(&trap));

    // Sharing an item and a vault with carol seals to her own keys, from the directory. An older app on another of
    // bob's devices pinned the trap's carol, though: unverified, that pin is checked against the directory first.
    let mine = bob.default_vault().unwrap();
    let iid = plaintext_core::new_item_id();
    bob.put_item(&mine, iid, item("For carol", "carol-only")).unwrap();
    let fm = fake.me();
    bob.keyring.contacts.insert("carol".into(), plaintext_core::identity::Contact { sign_pk: fm.sign_pk(), enc_pk: fm.enc_pk(), kem_pk: fm.kem_pk(), verified: false });
    assert!(matches!(bob.send_item(&mine, &iid, "carol", None), Err(Error::Core(plaintext_core::Error::KeyChanged(_)))));
    let shared = bob.create_vault("For carol").unwrap();
    assert!(matches!(bob.share_vault(&shared, "carol", Role::Reader, None), Err(Error::Core(plaintext_core::Error::KeyChanged(_)))));
    bob.keyring.contacts.remove("carol");
    bob.send_item(&mine, &iid, "carol", None).unwrap();
    assert_eq!(bob.fingerprint("carol"), Some(carol.me().fingerprint()));
    let got = carol.inbox_entries().unwrap();
    assert!(matches!(&got[0].content, Ok(Content::Item(i)) if i.password == "carol-only"), "{:?}", got[0].content);
    bob.put_item(&shared, plaintext_core::new_item_id(), item("Shared", "shared-pw")).unwrap();
    bob.share_vault(&shared, "carol", Role::Reader, None).unwrap();
    carol.sync().unwrap();
    assert!(carol.vaults[&shared].items().any(|(_, i)| i.password == "shared-pw"));

    // Verified by fingerprint, carol is verified only where she's listed under her own keys.
    bob.verify_fingerprint("carol", &carol.me().fingerprint()).unwrap();
    assert!(bob.members(&shared).unwrap().iter().any(|m| m.username == "carol" && m.verified));
    assert!(bob.members(&trap).unwrap().iter().any(|m| m.username == "carol" && !m.verified), "the trap's carol isn't her");
}

/// Pins only grew, and older apps pinned every member of every vault shared with the account: past a budget, a sync
/// saving the keyring drops the unverified pins nothing needs (#1611), so it never reaches the server's cap. Kept:
/// verified people, members of the vaults here and senders of messages waiting, also with another device's pins merged.
#[test]
fn an_oversized_keyring_drops_pins_nothing_needs() {
    let (url, _path) = server();
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    join(Http::new(&url), "bob", "bob pw", Some(&alice.invite().unwrap()), "phone");
    let (_, mut dave) = join(Http::new(&url), "dave", "dave pw", Some(&alice.invite().unwrap()), "phone");
    join(Http::new(&url), "erin", "erin pw", Some(&alice.invite().unwrap()), "phone");
    join(Http::new(&url), "frank", "frank pw", Some(&alice.invite().unwrap()), "phone");
    // Only bob is someone she verified: the others' invites (only an admin may invite here) are as good as unsent.
    alice.sync().unwrap();
    for n in ["dave", "erin", "frank"] {
        alice.keyring.contacts.remove(n);
    }
    alice.keyring_dirty = true;
    alice.save_keyring().unwrap();
    let shared = alice.create_vault("Shared").unwrap();
    alice.share_vault(&shared, "erin", Role::Reader, None).unwrap();
    // Dave, whom alice doesn't know, leaves her a message; bob is verified (her invite).
    let did = plaintext_core::new_item_id();
    dave.sync().unwrap();
    let dv = dave.default_vault().unwrap();
    dave.put_item(&dv, did, item("For alice", "from-dave")).unwrap();
    dave.send_item(&dv, &did, "alice", None).unwrap();
    alice.inbox_entries().unwrap();
    alice.sync().unwrap();
    assert!(alice.keyring.contacts["bob"].verified && !alice.keyring.contacts["dave"].verified && !alice.keyring.contacts["erin"].verified);

    // About 7 MiB of made-up members each, as an older app pinned them: one device saves its share (under the budget,
    // nothing goes), so the other's sync, with its own share, merges them in first and only then is over it.
    let junk = |kr: &mut Keyring, from: usize| {
        for i in from..from + 1600 {
            let c = plaintext_core::identity::Contact { sign_pk: B64(vec![i as u8; 2000]), enc_pk: B64(vec![1; 32]), kem_pk: B64(vec![2; 1184]), verified: false };
            kr.contacts.insert(format!("made-up-{i}"), c);
        }
    };
    let on_server = |s: &Session<Http>| Keyring::open(&s.account, &s.call::<AccountResponse>("GET", "/v1/account", NONE).unwrap().keyring.0).unwrap();
    let mut laptop = login(&url, "alice pw", &ask);
    junk(&mut laptop.keyring, 0);
    laptop.pin_user("frank").unwrap();
    assert!(on_server(&alice).contacts.contains_key("made-up-0") && on_server(&alice).contacts.contains_key("frank"));
    junk(&mut alice.keyring, 1600);
    alice.keyring_dirty = true;
    alice.sync().unwrap();
    let kept = on_server(&alice);
    assert!(!kept.contacts.keys().any(|n| n.starts_with("made-up-")), "the made-up pins went");
    for n in ["bob", "dave", "erin"] {
        assert!(kept.contacts.contains_key(n), "{n} stays: verified, a message waiting, a member of a vault here");
    }
    assert!(!kept.contacts.contains_key("frank"), "the other device's unverified pin of someone in no vault here went too");
    assert_eq!(kept.contacts, alice.keyring.contacts);
    // Once the message is gone and erin leaves, they go too, next time it's over the budget.
    let mid = alice.inbox_entries().unwrap()[0].id.unwrap();
    alice.delete_message(&mid).unwrap();
    alice.revoke(&shared, "erin").unwrap();
    // In a new session: this one pinned them itself, so it keeps them while it runs. Only a sync prunes, once it
    // has seen every vault: other saves, such as one right after signing in, keep everything.
    let mut alice = login(&url, "alice pw", &ask);
    junk(&mut alice.keyring, 0);
    junk(&mut alice.keyring, 1600);
    alice.keyring_dirty = true;
    alice.save_keyring().unwrap();
    assert!(on_server(&alice).contacts.contains_key("made-up-0") && on_server(&alice).contacts.contains_key("erin"));
    alice.sync().unwrap();
    junk(&mut alice.keyring, 0);
    junk(&mut alice.keyring, 1600);
    alice.keyring_dirty = true;
    alice.sync().unwrap();
    let kept = on_server(&alice);
    assert_eq!(kept.contacts.keys().cloned().collect::<Vec<_>>(), vec!["bob".to_string()]);
    // Over the budget again, someone new this session sent to keeps the pin it took through the next sync.
    junk(&mut alice.keyring, 0);
    junk(&mut alice.keyring, 1600);
    let mine = alice.default_vault().unwrap();
    let iid = plaintext_core::new_item_id();
    alice.put_item(&mine, iid, item("For frank", "for-frank")).unwrap();
    alice.send_item(&mine, &iid, "frank", None).unwrap();
    alice.keyring_dirty = true;
    alice.sync().unwrap();
    assert!(alice.keyring.contacts.contains_key("frank") && !alice.keyring.contacts.contains_key("made-up-0"));
}

/// A person takes a vault for a child agent's (kept apart, never listed) only if its maker is someone they verified,
/// such as their own agent (#1611): a stranger can make one shaped like it, with them as the other owner.
#[test]
fn a_strangers_child_shaped_vault_stays_a_vault() {
    let (url, _path) = server();
    let (_, mut alice) = join(evil(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mallory) = join(Http::new(&url), "mallory", "mallory pw", Some(&code), "phone");
    // Not by her invite, for this: a stranger.
    alice.keyring.invites.clear();
    alice.sync().unwrap();
    assert!(!alice.keyring.contacts.contains_key("mallory"));
    let kid = Keyring::new("mallory.kid");
    let mut meta = VaultMeta { name: "Copies".into(), ..Default::default() };
    meta.extra.insert("copies".into(), serde_json::json!([{"vault": Hex(plaintext_core::crypto::random()), "item": plaintext_core::new_item_id(), "copy": plaintext_core::new_item_id()}]));
    let members = vec![mallory.me().member(Role::Owner), alice.me().member(Role::Owner), kid.me().member(Role::Reader)];
    let (id, forged) = forged_vault(&mallory.keyring, meta, members, None, "alice");
    alice.t.listed.set(Some(id));
    *alice.t.replay.borrow_mut() = Some((format!("/v1/vaults/{id}?"), forged));
    alice.sync().unwrap();
    assert!(alice.vaults.contains_key(&id), "{:?}", alice.problems);
    assert!(!alice.is_child(&alice.vaults[&id]), "shaped like a child vault, by a stranger");
    alice.t.as_child.set(Some(id));
    alice.sync().unwrap();
    assert!(!alice.child_vaults.contains_key(&id), "not taken for a child's");
    // Made by someone she verified, it would be.
    alice.verify_fingerprint("mallory", &mallory.me().fingerprint()).unwrap();
    alice.t.as_child.set(None);
    alice.sync().unwrap();
    assert!(alice.is_child(alice.vaults.get(&id).or(alice.hidden.get(&id)).unwrap()));
}

/// An upload's sender is refused before it sends the file: no write access (as a reader or not a member), no room in
/// the account it counts against, or larger than any file. A client that waits to be asked for the body
/// (`Expect: 100-continue`) is answered on the headers alone; one already sending it gets the same answer.
#[test]
fn uploads_are_refused_before_their_body() {
    let (url, _path) = server_with(plaintext_server::Config { setup_code: Some("first-run-code".into()), quota: Some(1 << 20), ..Default::default() });
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.pin_user("bob").unwrap();
    let shared = alice.create_vault("Shared").unwrap();
    let mine = alice.create_vault("Mine").unwrap();
    let up = alice.vaults[&shared].grant(&alice.me(), &alice.keyring, "bob", Role::Reader, None, None, now()).unwrap();
    assert_eq!(status(alice.call::<()>("POST", &format!("/v1/vaults/{shared}/roster"), Some(&up))), 200);
    let host = url.trim_start_matches("http://").to_string();
    let first = |token: &str, method: &str, path: &str, len: usize| -> u16 {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(&host).unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
        s.write_all(format!("{method} {path} HTTP/1.1\r\nhost: {host}\r\nauthorization: Bearer {token}\r\ncontent-length: {len}\r\nexpect: 100-continue\r\n\r\n").as_bytes()).unwrap();
        let mut head = [0u8; 12];
        s.read_exact(&mut head).unwrap();
        std::str::from_utf8(&head[9..12]).unwrap().parse().unwrap()
    };
    let file = |v: &Hex| format!("/v1/vaults/{v}/files/{}", hex::encode(plaintext_core::crypto::random::<16>()));
    assert_eq!(first("nobody", "PUT", &file(&shared), 1000), 401);
    assert_eq!(first(&bob.token, "PUT", &file(&shared), 1000), 403, "a reader");
    assert_eq!(first(&bob.token, "PUT", &file(&mine), 1000), 404, "not a member");
    assert_eq!(first(&alice.token, "PUT", &file(&shared), 2 << 20), 507, "past the quota");
    assert_eq!(first(&alice.token, "PUT", &file(&shared), (64 << 20) + 1), 413, "past the largest file");
    assert_eq!(first(&bob.token, "PUT", &format!("/v1/vaults/{shared}"), 1000), 403, "a reader's push");
    assert_eq!(first(&bob.token, "POST", &format!("/v1/vaults/{shared}/stage"), 1000), 403, "a reader's stage");
    assert_eq!(first(&bob.token, "POST", &format!("/v1/vaults/{shared}/roster"), 1000), 403, "a reader's roster change");
    // A client sending the body at once reads the refusal too, not a broken connection.
    let send = |s: &Session<Http>, path: &str, n: usize| s.t.send("PUT", path, Some(&s.token), Some(vec![0; n])).unwrap().0;
    assert_eq!(send(&alice, &file(&shared), 4 << 20), 507);
    assert_eq!(send(&bob, &file(&shared), 4 << 20), 403);
    // One that fits is read and stored, and nothing replaces it, before its body too.
    let big = file(&shared);
    assert_eq!(send(&alice, &big, 600 << 10), 204);
    assert_eq!(first(&alice.token, "PUT", &file(&shared), 600 << 10), 507);
    assert_eq!(first(&alice.token, "PUT", &big, 600 << 10), 409);
    // Nor does an agent that may only add.
    let adds = Policy { contents: Contents::See, changes: Changes::Add, tags: vec![], ask: false, compare: false };
    let (akey, _) = alice.new_agent_with("alice-adds", &[(shared, adds)], false, None, |e| e.to_string()).unwrap();
    let agent = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&akey).unwrap()), "ci").unwrap();
    assert_eq!(first(&agent.token, "PUT", &big, 1000), 409);
    assert_eq!(first(&agent.token, "PUT", &file(&shared), 600 << 10), 507, "a new one still needs room");
}

/// An agent let into no vault of someone else's that lists it asking first, naming that vault as a child vault's
/// source, is refused until the person lets it in, and the refusal asks her (it isn't rolled back with the refusal).
#[test]
fn a_child_vaults_source_asks_the_person() {
    let (url, path) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let ci = alice.create_vault("CI").unwrap();
    let use_only = Policy { contents: Contents::Use, changes: Changes::None, tags: vec![], ask: false, compare: false };
    let (pkey, _) = alice.new_agent_with("t3", &[(ci, use_only.clone())], false, None, |e| e.to_string()).unwrap();
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    bob.pin_user("t3").unwrap();
    let bv = bob.create_vault("Bob's").unwrap();
    let ask = Policy { ask: true, ..use_only.clone() };
    let up = bob.vaults[&bv].grant(&bob.me(), &bob.keyring, "t3", Role::Reader, None, Some(ask.clone()), now()).unwrap();
    assert_eq!(status(bob.call::<()>("POST", &format!("/v1/vaults/{bv}/roster"), Some(&up))), 200);
    // Never synced, so nothing has asked about Bob's vault yet.
    let mut parent = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&pkey).unwrap()), "mac").unwrap();
    parent.create_agent("t3.kid").unwrap().1.unwrap();
    let pin = |n: &str| parent.keyring.contacts[n].clone();
    let (o, c) = (pin("alice"), pin("t3.kid"));
    let mut mine = parent.me().member(Role::Owner);
    mine.policy = Some(use_only.clone());
    let members = vec![
        mine,
        Member { username: "alice".into(), sign_pk: o.sign_pk, enc_pk: o.enc_pk, kem_pk: o.kem_pk, role: Role::Owner, expires: None, policy: None },
        Member { username: "t3.kid".into(), sign_pk: c.sign_pk, enc_pk: c.enc_pk, kem_pk: c.kem_pk, role: Role::Reader, expires: None, policy: Some(ask) },
    ];
    let (_, mut nv) = Vault::create_with(&parent.me(), "x", members).unwrap();
    nv.sources = vec![bv];
    assert_eq!(status(parent.call::<()>("POST", "/v1/vaults", Some(&nv))), 423);
    let asks = alice.approvals().unwrap();
    assert_eq!(asks.iter().map(|w| (w.agent.as_str(), w.vault)).collect::<Vec<_>>(), [("t3", bv)]);
    alice.answer_approval(&asks[0].id, true).unwrap();
    // A level the server doesn't know (an older server's row) reads as the least.
    exec(&path, "UPDATE members SET contents = NULL WHERE username = 't3'");
    assert_eq!(status(parent.call::<()>("POST", "/v1/vaults", Some(&nv))), 403);
    exec(&path, "UPDATE members SET contents = 'use' WHERE username = 't3'");
    assert_eq!(status(parent.call::<()>("POST", "/v1/vaults", Some(&nv))), 200);
}

/// An agent's activity names what it did (the items its writes and file reads touched, and what Plaintext's tools
/// say they used), pages through across vaults, is never pruned, and only its owner clears it.
#[test]
fn agent_activity_pages_names_items_and_clears() {
    let (url, path) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let invite = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&invite), "phone");
    let ci = alice.create_vault("CI").unwrap();
    let docs = alice.create_vault("Docs").unwrap();
    let tok = plaintext_core::new_item_id();
    let mut it = item("Deploy token", "tok-deploy");
    let f = alice.upload_file(&ci, "deploy.pem", b"-----KEY-----").unwrap();
    it.files.push(f.clone());
    alice.put_item(&ci, tok, it).unwrap();
    alice.put_item(&docs, plaintext_core::new_item_id(), item("Wiki", "tok-wiki")).unwrap();
    let key = alice.create_agent("bot").unwrap().0;
    alice.share_vault(&ci, "bot", Role::Writer, None).unwrap();
    alice.share_vault(&docs, "bot", Role::Reader, None).unwrap();
    // bob owns CI too, but bot isn't his.
    alice.share_vault(&ci, "bob", Role::Owner, None).unwrap();
    bob.sync().unwrap();

    let mut bot = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&key.encode()).unwrap()), "bot").unwrap();
    bot.sync().unwrap();
    // What it used, in its own word: logged once a minute, from a known tool, and never by a person.
    bot.report_use(&ci, "mcp:run_with_secrets", &[tok]).unwrap();
    bot.report_use(&ci, "mcp:run_with_secrets", &[tok]).unwrap();
    assert_eq!(count(&path, "SELECT COUNT(*) FROM audit WHERE action = 'use mcp:run_with_secrets'"), 1);
    assert_eq!(status(bot.report_use(&ci, "anything you like", &[])), 400);
    // A report never stands in for the server's own read: a pull after one is logged as ever.
    exec(&path, "UPDATE audit SET ts = ts - 120 WHERE username = 'bot'");
    bot.report_use(&ci, "mcp:list_tags", &[]).unwrap();
    bot.sync().unwrap();
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM audit WHERE username = 'bot' AND action = 'read' AND vault_id = x'{ci}' AND ts > unixepoch() - 60")), 1);
    exec(&path, "DELETE FROM audit WHERE action = 'use mcp:list_tags'");
    // At most 30 reports a minute in a vault, however they alternate.
    let refused = (0..40).filter(|i| status(bot.report_use(&docs, if i % 2 == 0 { "cli:ls" } else { "cli:get" }, &[])) == 429).count();
    assert!(refused > 0);
    assert_eq!(count(&path, &format!("SELECT COUNT(*) FROM audit WHERE vault_id = x'{docs}' AND action LIKE 'use %'")), 30);
    exec(&path, &format!("DELETE FROM audit WHERE vault_id = x'{docs}' AND action LIKE 'use %'"));
    let raw = AuditUse { tool: "cli:run".into(), items: vec![] };
    assert_eq!(status(alice.call::<()>("POST", &format!("/v1/vaults/{ci}/audit"), Some(&raw))), 400);
    let new = plaintext_core::new_item_id();
    bot.put_item(&ci, new, item("New key", "k")).unwrap();
    bot.download_file(&ci, &f).unwrap();

    alice.sync().unwrap();
    let ag = alice.agents().unwrap().into_iter().find(|a| a.name == "bot").unwrap();
    let said: Vec<&str> = ag.activity.iter().map(|e| e.action.as_str()).collect();
    assert_eq!(said[..2], ["downloaded an attachment of \u{201c}Deploy token\u{201d}", "saved \u{201c}New key\u{201d}"], "{said:?}");
    assert!(said.contains(&"used \u{201c}Deploy token\u{201d} with run_with_secrets (MCP)"), "{said:?}");
    assert!(said.contains(&"opened the vault") && ag.activity.iter().any(|e| e.vault_name == "Docs"), "{said:?}");
    assert_eq!(ag.last_active, Some(ag.activity[0].ts));
    assert!(!ag.more_activity);

    // Never pruned, and paged newest first across vaults without repeats.
    exec(&path, &format!("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1200) INSERT INTO audit(vault_id, ts, username, action) SELECT x'{docs}', 1, 'bot', 'read' FROM n"));
    bot.report_use(&docs, "cli:get", &[]).unwrap();
    let total = count(&path, "SELECT COUNT(*) FROM audit WHERE username = 'bot'");
    assert!(total > 1200);
    let ag = alice.agents().unwrap().into_iter().find(|a| a.name == "bot").unwrap();
    assert!(ag.more_activity && ag.activity.len() == ACTIVITY_PAGE as usize);
    let (mut all, mut before) = (vec![], None);
    loop {
        let (page, more) = alice.agent_activity("bot", before, 200).unwrap();
        before = page.last().map(|e| e.seq);
        all.extend(page);
        if !more {
            break;
        }
    }
    assert_eq!(all.len() as i64, total);
    assert!(all.windows(2).all(|w| w[0].seq > w[1].seq));
    assert_eq!(all[0].action, "looked at items with plaintext get");

    // Only bot's owner clears it, from a person's session, and only in vaults they own; each says it was cleared.
    let mine = bob.default_vault().unwrap();
    exec(&path, &format!("INSERT INTO audit(vault_id, ts, username, action) VALUES (x'{mine}', 1, 'bot', 'read')"));
    assert_eq!(status(bot.call::<()>("DELETE", "/v1/agents/bot/activity", NONE)), 403);
    assert_eq!(status(bob.call::<()>("DELETE", "/v1/agents/bot/activity", NONE)), 403);
    assert!(matches!(bob.clear_agent_activity("bot"), Err(Error::Refused(_))));
    assert_eq!(status(bot.call::<ActivityPage>("GET", "/v1/agents/bot/activity", NONE)), 403);
    alice.clear_agent_activity("bot").unwrap();
    assert_eq!(count(&path, "SELECT COUNT(*) FROM audit WHERE username = 'bot'"), 1, "bob's vault keeps its row");
    assert!(alice.agent_activity("bot", None, 50).unwrap().0.is_empty());
    for v in [ci, docs] {
        assert_eq!(alice.audit(&v).unwrap().iter().map(|e| activity(&e.action)).collect::<Vec<_>>()[0], "cleared bot's activity");
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_move_to_another_account_re_encrypts_it_there() {
    let ((home, p1), (work, p2)) = (server(), server());
    let (_, mut a) = join(Http::new(&home), "alice", "alice pw", Some("first-run-code"), "laptop");
    let (_, mut b) = join(Http::new(&work), "alice", "work pw", Some("first-run-code"), "laptop");
    a.sync().unwrap();
    b.sync().unwrap();
    let (from, to) = (a.default_vault().unwrap(), b.default_vault().unwrap());
    let id = plaintext_core::new_item_id();
    let mut it = item("Bank", "pw-1");
    it.files.push(a.upload_file(&from, "statement.pdf", b"%PDF statement").unwrap());
    a.put_item(&from, id, it).unwrap();
    let nid = a.move_to_account(&from, id, &mut b, &to).unwrap();
    b.sync().unwrap();
    a.sync().unwrap();
    let moved = b.vaults[&to].get(&nid).unwrap().clone();
    assert_eq!((moved.title.as_str(), moved.password.as_str()), ("Bank", "pw-1"));
    assert_eq!(b.download_file(&to, &moved.files[0]).unwrap(), b"%PDF statement", "uploaded again, under the other account's key");
    assert!(a.vaults[&from].get(&id).is_none(), "the original is gone");
    // An item that isn't there moves nowhere, and nothing lands in the other account.
    assert!(a.move_to_account(&from, id, &mut b, &to).is_err());
    assert_eq!(b.items(Some(&to), false).count(), 1);
    for p in [p1, p2] {
        let _ = std::fs::remove_file(p);
    }
}

/// An agent makes a vault that's its owner's too, and the server never lets it widen anyone's access there, its own
/// included, nor take the vault from its owner (DESIGN "Agents"), even from an app that doesn't check.
#[test]
fn agent_vaults_never_widen() {
    let (url, _) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let docs = alice.create_vault("Docs").unwrap();
    let names = Policy { contents: Contents::Names, changes: Changes::Delete, tags: vec![], ask: false, compare: false };
    let (key, _) = alice.new_agent_with("bot", &[(docs, names.clone())], false, None, |e| e.to_string()).unwrap();
    let mut bot = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&key).unwrap()), "agent").unwrap();
    bot.sync().unwrap();
    let crypto = bot.create_agent_vault("Crypto", Some(names.clone())).unwrap();
    alice.sync().unwrap();
    assert_eq!(alice.vaults[&crypto].role("alice", now()), Some(Role::Owner));
    // A roster it signs that changes nothing goes through; one raising its own level, or demoting alice, doesn't.
    let same = bot.vaults[&crypto].grant(&bot.me(), &bot.keyring, "alice", Role::Owner, None, None, now()).unwrap();
    let changed = |f: &dyn Fn(&mut plaintext_core::api::Roster)| {
        let mut u = same.clone();
        let mut r: plaintext_core::api::Roster = serde_json::from_slice(&u.roster.body.0).unwrap();
        f(&mut r);
        u.roster = bot.me().sign_doc("roster", &r);
        block_on(bot.post_roster_async(&crypto, u)).unwrap_err()
    };
    let see = |r: &mut plaintext_core::api::Roster| r.members.iter_mut().find(|m| m.username == "bot").unwrap().policy = None;
    let demote = |r: &mut plaintext_core::api::Roster| r.members.iter_mut().find(|m| m.username == "alice").unwrap().role = Role::Writer;
    for e in [changed(&see), changed(&demote)] {
        assert!(matches!(&e, Error::Server(403, m) if m.contains("only take access away")), "{e}");
    }
    block_on(bot.post_roster_async(&crypto, same)).unwrap();
}

/// A vault an agent made counts against its owner, who sees it as their own: their sync never names it as someone
/// else's, before or after the agent leaves it (DESIGN "Agents").
#[test]
fn agent_vault_is_its_owners() {
    let (url, _) = server_with(plaintext_server::Config { open_signup: true, quota: Some(4 << 20), ..Default::default() });
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", None, "laptop");
    let docs = alice.create_vault("Docs").unwrap();
    let names = Policy { contents: Contents::Names, changes: Changes::Delete, tags: vec![], ask: false, compare: false };
    let (key, _) = alice.new_agent_with("bot", &[(docs, names.clone())], false, None, |e| e.to_string()).unwrap();
    let mut bot = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&key).unwrap()), "agent").unwrap();
    bot.sync().unwrap();
    let crypto = bot.create_agent_vault("Crypto", Some(names)).unwrap();
    for leave in [false, true] {
        if leave {
            bot.leave_vault(&crypto).unwrap();
        }
        alice.sync().unwrap();
        assert!(alice.vaults.contains_key(&crypto));
        assert!(!alice.problems.iter().any(|p| p.vault == Some(crypto) || p.leave == Some(crypto)), "{:?}", alice.problems);
    }
}

/// Related items (DESIGN "Related items and item links") through every way an item leaves its place: shown from either
/// end, hidden while deleted, carried by a merge, left behind by a move, and never in what's sent or shared.
#[test]
fn related_items() {
    let (url, path) = server();
    let (sk, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    alice.sync().unwrap();
    let (home, work) = (alice.default_vault().unwrap(), alice.create_vault("Work").unwrap());
    let add = |s: &mut Session<Http>, v: &Hex, title: &str| {
        let id = plaintext_core::new_item_id();
        s.put_item(v, id, item(title, &format!("{title}-pw"))).unwrap();
        id
    };
    let (host, key, card, dup) = (add(&mut alice, &home, "Host"), add(&mut alice, &home, "Key"), add(&mut alice, &home, "Card"), add(&mut alice, &home, "Host again"));
    let far = add(&mut alice, &work, "Far");
    let names = |s: &Session<Http>, id: &Hex| s.related(&home, id).into_iter().map(|(_, i)| i.title.clone()).collect::<Vec<_>>();

    let (hash, versions) = (alice.vaults[&home].get(&host).unwrap().updated, alice.vaults[&home].get(&host).unwrap().history.len());
    alice.set_related(&home, host, &[key, card, key], true).unwrap();
    // From the other end it's linked already: nothing is saved twice.
    alice.set_related(&home, key, &[host], true).unwrap();
    let h = alice.vaults[&home].get(&host).unwrap().clone();
    assert_eq!((h.related.clone(), h.updated, h.history.len()), (vec![key, card], hash, versions), "no new version");
    assert!(alice.vaults[&home].get(&key).unwrap().related.is_empty());
    for bad in [host, far, plaintext_core::new_item_id()] {
        assert!(alice.set_related(&home, host, &[bad], true).is_err(), "itself, another vault's, or none at all");
    }
    // Another device has them, from both ends.
    let mut phone = login(&url, "alice pw", &sk);
    phone.sync().unwrap();
    assert_eq!((names(&phone, &host), names(&phone, &key), names(&phone, &card)), (vec!["Card".to_string(), "Key".into()], vec!["Host".to_string()], vec!["Host".to_string()]));

    // Older apps keep the field and show nothing: no value of theirs, no field, no search hit.
    let raw = serde_json::to_value(&h).unwrap();
    assert_eq!(raw["related"], serde_json::json!([key.to_string(), card.to_string()]));
    assert!(h.sections.is_empty() && !h.matches(&key.to_string()));
    // An editor's save, and an earlier version put back, leave them as they are now.
    let mut next = h.clone();
    next.edit(h.edited(Item { title: "Host".into(), password: "new".into(), ..Default::default() }), now_ms());
    alice.put_item(&home, host, next).unwrap();
    alice.set_related(&home, host, &[card], false).unwrap();
    alice.restore_version(&home, host, 0).unwrap();
    assert_eq!(names(&alice, &host), ["Key"]);
    let it = alice.vaults[&home].get(&host).unwrap().clone();
    assert!(it.history_lines().iter().flat_map(|(_, l)| l).any(|l| l == "Related item removed"));

    // Sent, shared or received, no id goes along.
    for out in [it.shareable(), it.shareable_parts(&["password".into()]).unwrap()] {
        assert!(!serde_json::to_string(&out).unwrap().contains(&key.to_string()));
    }
    assert!(!it.share_parts().iter().any(|p| p.label.to_lowercase().contains("related")));
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "t");
    alice.send_item(&home, &host, "bob", None).unwrap();
    let Ok(Content::Item(got)) = &bob.inbox_entries().unwrap()[0].content else { panic!() };
    assert!(got.title == "Host" && got.related.is_empty());
    // A child agent that sees names only gets none either.
    assert!(it.child_copy(home, host, Contents::Names).related.is_empty());

    // In Recently Deleted it's nobody's related item, until it's restored; deleted for good, its id names nothing.
    alice.set_trashed(&home, key, true).unwrap();
    assert!(names(&alice, &host).is_empty());
    assert!(alice.set_related(&home, host, &[key], true).is_err(), "nor can it be linked there");
    alice.set_trashed(&home, key, false).unwrap();
    assert_eq!(names(&alice, &host), ["Key"]);

    // A merge: the one that stays has every link, whichever end it was saved on; a merged one restored has its own.
    alice.set_related(&home, dup, &[host], true).unwrap();
    alice.set_related(&home, card, &[dup], true).unwrap();
    let plan = alice.merge_items(&home, host, &[dup], true).unwrap();
    assert!(plan.contains(&format!("related items from {dup}")), "{plan:?}");
    assert_eq!((names(&alice, &host), names(&alice, &card)), (vec!["Card".to_string(), "Key".into()], vec!["Host".to_string()]));
    assert!(!alice.vaults[&home].get(&host).unwrap().related.contains(&host));
    alice.set_trashed(&home, dup, false).unwrap();
    assert_eq!(names(&alice, &card), ["Host", "Host again"]);
    // Taken off from either end, whichever end it was saved on.
    alice.set_related(&home, dup, &[card, host], false).unwrap();
    assert!(names(&alice, &dup).is_empty() && names(&alice, &card) == ["Host"]);

    // Moved, it leaves its links behind, in its earlier versions too.
    let moved = alice.move_item(&home, host, &work).unwrap();
    let there = serde_json::to_string(alice.vaults[&work].get(&moved).unwrap()).unwrap();
    assert!(!there.contains("related") && !there.contains(&key.to_string()) && !there.contains(&card.to_string()), "{there}");
    assert!(names(&alice, &key).is_empty() && alice.related(&work, &moved).is_empty());
    // Items moved together keep the links between them, under their new ids.
    let (mut a, mut b) = (item("A", "a"), item("B", "b"));
    let ids: Vec<Hex> = (0..5).map(|_| plaintext_core::new_item_id()).collect();
    a.related = vec![ids[1], ids[4]];
    b.related = vec![ids[0]];
    organize::carry_related(&mut [(home, ids[0], ids[2], &mut a), (work, ids[1], ids[3], &mut b)]);
    assert!(a.related.is_empty() && b.related.is_empty(), "from two vaults, they weren't linked");
    a.related = vec![ids[1], ids[4]];
    organize::carry_related(&mut [(home, ids[0], ids[2], &mut a), (home, ids[1], ids[3], &mut b)]);
    assert_eq!(a.related, [ids[3]]);
    let _ = std::fs::remove_file(path);
}

/// An agent limited to some tags sees, links and opens only the items it may see; an item link finds one item, in its
/// own vault, and nothing by a prefix or a title.
#[test]
fn related_items_and_links_stay_within_access() {
    let (url, path) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    alice.sync().unwrap();
    let ops = alice.create_vault("Ops").unwrap();
    let ids: Vec<Hex> = (0..3).map(|_| plaintext_core::new_item_id()).collect();
    for (id, title, tag) in [(ids[0], "Server", "deploy"), (ids[1], "Key", "deploy"), (ids[2], "Payroll", "hr")] {
        alice.put_item(&ops, id, Item { tags: vec![tag.into()], ..item(title, "pw") }).unwrap();
    }
    alice.set_related(&ops, ids[0], &[ids[1], ids[2]], true).unwrap();
    let tagged = Policy { contents: Contents::Use, changes: Changes::Edit, tags: vec!["deploy".into()], ask: false, compare: false };
    let (key, _) = alice.new_agent_with("bot", &[(ops, tagged)], false, None, |e| e.to_string()).unwrap();
    let mut bot = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&key).unwrap()), "agent").unwrap();
    bot.sync().unwrap();
    assert_eq!(bot.related(&ops, &ids[0]).into_iter().map(|(i, _)| i).collect::<Vec<_>>(), [ids[1]]);
    let unseen = bot.set_related(&ops, ids[0], &[ids[2]], true).unwrap_err().to_string();
    let none = bot.set_related(&ops, ids[0], &[ids[1], Hex([9; 16])], true).unwrap_err().to_string();
    assert_eq!(unseen.replace(&ids[2].to_string(), ""), none.replace(&Hex([9; 16]).to_string(), ""), "one it may not see is one that isn't there");
    let link = |i: &Hex| plaintext_core::link::item_link(None, &ops, i);
    assert_eq!(bot.one(&link(&ids[1]), None).unwrap().1, ids[1]);
    assert!(bot.one(&link(&ids[2]), None).is_err() && bot.linked(&ops, &ids[2]).is_none());

    let home = alice.default_vault().unwrap();
    assert_eq!(alice.one(&link(&ids[2]), None).unwrap().2.title, "Payroll");
    let web = plaintext_core::link::item_link(Some("https://vault.example.com/app/"), &ops, &ids[2]);
    assert_eq!(alice.find(&web, None).len(), 1);
    assert!(alice.find(&plaintext_core::link::item_link(None, &home, &ids[2]), None).is_empty(), "the vault has to be the item's");
    assert!(alice.find(&link(&ids[2])[..60], None).is_empty(), "a part of one finds nothing");
    let _ = std::fs::remove_file(path);
}

/// Templates (DESIGN "Item templates"): made on one device, there on the others and for everyone in the vault; changes
/// made at once merge; an app from before them keeps them; items outlive them.
#[test]
fn own_templates() {
    use plaintext_core::item::{Field, Section};
    let (url, _path) = server();
    let (ask, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    let fam = alice.create_vault("Family").unwrap();
    alice.share_vault(&fam, "bob", Role::Reader, None).unwrap();
    let field = |label: &str, kind: &str| Field { label: label.into(), kind: kind.into(), ..Default::default() };
    let locker = Template { name: "Gym locker".into(), icon: "key".into(), sections: vec![Section { title: "Lock".into(), fields: vec![field("Combination", "concealed"), field("Row", "text")] }], ..Default::default() };
    let id = plaintext_core::new_item_id();
    alice.set_template_here(&fam, id, Some(locker.clone())).unwrap();
    alice.sync_vault(&fam).unwrap();

    // On her other device and for bob, who may only use it.
    let mut phone = login(&url, "alice pw", &ask);
    for s in [&mut phone, &mut bob] {
        s.sync().unwrap();
        assert_eq!(s.templates(), [(fam, id, locker.clone())]);
    }
    let refused = |r: Result<()>, why: &str| assert!(r.unwrap_err().to_string().contains(why), "{why}");
    refused(bob.set_template_here(&fam, id, None), "only read");
    refused(alice.set_template_here(&fam, plaintext_core::new_item_id(), Some(locker.clone())), "already has a template");

    // An item from it, which stays as it is when the template is renamed, then deleted.
    let it = Item { title: "Downtown".into(), ..locker.item() };
    assert_eq!((it.kind.as_str(), it.icon.as_str()), ("Gym locker", "key"));
    let iid = plaintext_core::new_item_id();
    alice.put_item(&fam, iid, it.clone()).unwrap();

    // Changes made on two devices at once: a rename of the vault, a new template and a rename of the first all stay.
    phone.sync().unwrap();
    let card = plaintext_core::new_item_id();
    phone.set_template_here(&fam, card, Some(Template { name: "Company card".into(), kind: "card".into(), ..Default::default() })).unwrap();
    phone.sync_vault(&fam).unwrap();
    let mut meta = alice.vaults[&fam].meta.clone();
    meta.name = "Home".into();
    alice.rename_vault(&fam, meta).unwrap();
    alice.set_template_here(&fam, id, Some(Template { name: "Lockers".into(), ..locker.clone() })).unwrap();
    phone.set_template_here(&fam, card, Some(Template { name: "Work card".into(), kind: "card".into(), ..Default::default() })).unwrap();
    phone.sync_vault(&fam).unwrap();
    alice.sync_vault(&fam).unwrap();
    phone.sync().unwrap();
    for s in [&alice, &phone] {
        assert_eq!(s.vaults[&fam].meta.name, "Home");
        assert_eq!(s.templates().iter().map(|(_, _, t)| t.name.as_str()).collect::<Vec<_>>(), ["Lockers", "Work card"]);
    }
    // The same one changed on both: the change pushed last wins. Two new ones of one name both stay.
    let twins = [plaintext_core::new_item_id(), plaintext_core::new_item_id()];
    for (s, name, twin) in [(&mut phone, "Work card A", twins[0]), (&mut alice, "Work card B", twins[1])] {
        s.set_template_here(&fam, card, Some(Template { name: name.into(), kind: "card".into(), ..Default::default() })).unwrap();
        s.set_template_here(&fam, twin, Some(Template { name: "Twin".into(), ..Default::default() })).unwrap();
    }
    phone.sync_vault(&fam).unwrap();
    alice.sync_vault(&fam).unwrap();
    phone.sync().unwrap();
    for s in [&mut alice, &mut phone] {
        assert_eq!(s.templates().iter().map(|(_, _, t)| t.name.as_str()).collect::<Vec<_>>(), ["Lockers", "Twin", "Twin", "Work card B"]);
    }
    for i in twins {
        alice.set_template_here(&fam, i, None).unwrap();
    }
    alice.sync_vault(&fam).unwrap();
    phone.sync().unwrap();
    // Deleted here while changed there: it stays. Deleted and untouched: it goes, on every device.
    alice.set_template_here(&fam, card, None).unwrap();
    phone.set_template_here(&fam, card, Some(Template { name: "Corporate card".into(), kind: "card".into(), ..Default::default() })).unwrap();
    phone.sync_vault(&fam).unwrap();
    alice.sync_vault(&fam).unwrap();
    assert_eq!(alice.templates().len(), 2);
    for i in [card, id] {
        alice.set_template_here(&fam, i, None).unwrap();
    }
    alice.sync_vault(&fam).unwrap();
    phone.sync().unwrap();
    assert!(phone.templates().is_empty() && phone.vaults[&fam].meta.extra.is_empty());
    let after = phone.vaults[&fam].get(&iid).unwrap();
    assert_eq!((&after.kind, &after.icon, &after.sections), (&it.kind, &it.icon, &it.sections));

    // An agent that may change everything there may use them, not change them.
    alice.set_template_here(&fam, id, Some(locker.clone())).unwrap();
    alice.sync_vault(&fam).unwrap();
    let key = alice.create_agent("ci-bot").unwrap().0;
    alice.share_vault(&fam, "ci-bot", Role::Writer, None).unwrap();
    let mut agent = Session::login(Http::new(&url), &derive_agent(&key), "ci").unwrap();
    agent.sync().unwrap();
    assert_eq!(agent.templates().len(), 1);
    refused(agent.set_template_here(&fam, id, None), "only people");

    // Kept on the device: a change made offline goes out after a restart, merged.
    let dir = testdir::dir().join("templates-offline");
    alice.set_template_here(&fam, id, Some(Template { name: "Offline".into(), ..locker.clone() })).unwrap();
    alice.save_local(&dir).unwrap();
    phone.sync().unwrap();
    phone.set_template_here(&fam, card, Some(Template { name: "Meanwhile".into(), ..Default::default() })).unwrap();
    phone.sync_vault(&fam).unwrap();
    let mut again = login(&url, "alice pw", &ask);
    again.load_local(&dir).unwrap();
    again.sync().unwrap();
    assert_eq!(again.templates().iter().map(|(_, _, t)| t.name.as_str()).collect::<Vec<_>>(), ["Meanwhile", "Offline"]);
}

/// A transport that asks its `CutOn` about each request (its method and path): `Some(false)` never sends it, `Some(true)`
/// sends it and loses the answer.
struct Cut(Http, std::cell::RefCell<CutOn>);
type CutOn = Box<dyn FnMut(&str, &str) -> Option<bool>>;

impl Transport for Cut {
    fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<(u16, Vec<u8>)> {
        let cut = self.1.borrow_mut()(method, path);
        if cut != Some(false) {
            let r = self.0.send(method, path, token, body)?;
            if cut.is_none() {
                return Ok(r);
            }
        }
        Err(Error::Network("connection reset".into()))
    }
    fn host(&self) -> String {
        self.0.host()
    }
}

/// Items of two vaults merged into one (DESIGN "Merging"): the one kept gets everything, a passkey with its PRF secret
/// and an attachment encrypted again for its vault included, and the other goes to Recently Deleted in its own vault
/// only once that reached the server. Any step failing leaves it live, and merging again adds nothing twice.
#[test]
fn a_merge_across_vaults_loses_nothing() {
    let (url, path) = server();
    let (ask, _) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let mut alice = Session::login(Cut(Http::new(&url), std::cell::RefCell::new(Box::new(|_, _| None))), &derive("alice pw", &ask), "laptop").unwrap();
    alice.sync().unwrap();
    let mut phone = login(&url, "alice pw", &ask);
    let home = alice.default_vault().unwrap();
    let agents = alice.create_vault("AI agents").unwrap();
    let ids: Vec<Hex> = (0..4).map(|_| plaintext_core::new_item_id()).collect();
    let [google, key, linked, card] = ids[..] else { unreachable!() };
    let salt = [7; 32];
    let passkey = plaintext_core::passkey::new("google.com", b"me", "me", 5);
    let prf = passkey.prf(&salt).unwrap();
    let mut it = Item { kind: "login".into(), title: "Google".into(), notes: "made on the laptop".into(), passkeys: vec![passkey.clone()], related: vec![linked], created: 5, updated: 5, ..Default::default() };
    it.files.push(alice.upload_file(&home, "codes.txt", b"recovery codes").unwrap());
    alice.put_item(&home, key, it.clone()).unwrap();
    alice.put_item(&home, linked, item("Linked", "l")).unwrap();
    alice.put_item(&agents, google, item("Google login", "pw-1")).unwrap();
    alice.put_item(&home, card, Item { kind: "card".into(), title: "Visa".into(), ..Default::default() }).unwrap();
    let at = |s: &[(Hex, Hex)]| s.iter().map(|(v, i)| (0, *v, *i)).collect::<Vec<_>>();
    let (into, from) = ((0, agents, google), at(&[(home, key)]));
    let cut = |s: &Session<Cut>, f: CutOn| *s.t.1.borrow_mut() = f;
    let refused = |r: Result<Vec<Result<()>>>, why: &str| assert!(matches!(&r, Err(Error::Refused(m)) if m.contains(why)), "{r:?}");

    // Not of one type, itself, one twice, or one in Recently Deleted.
    refused(organize::merge_across(&mut [&mut alice], into, &at(&[(home, card)])), "same type");
    refused(organize::merge_across(&mut [&mut alice], into, &[]), "at least one other");
    refused(organize::merge_across(&mut [&mut alice], into, &[into]), "each once");
    refused(organize::merge_across(&mut [&mut alice], into, &[from[0], from[0]]), "each once");
    alice.set_trashed(&home, key, true).unwrap();
    assert!(matches!(organize::merge_across(&mut [&mut alice], into, &from), Err(Error::NotFound(_))));
    alice.set_trashed(&home, key, false).unwrap();

    // Offline, with the attachment's upload failing, or with the merged item's push failing: nothing changed, on this
    // device or the server, and nothing waits to be sent.
    let (files, items) = (format!("/v1/vaults/{agents}/files/"), format!("/v1/vaults/{agents}"));
    let was = |alice: &Session<Cut>, phone: &mut Session<Http>, what: &str| {
        phone.sync().unwrap();
        for v in [&alice.vaults, &phone.vaults] {
            assert_eq!((v[&agents].get(&google).unwrap().passkeys.len(), v[&agents].get(&google).unwrap().files.len()), (0, 0), "{what}");
            assert!(!v[&home].get(&key).unwrap().is_trashed(), "{what}");
            assert!(!v[&home].has_changes() && !v[&agents].has_changes(), "{what}");
        }
    };
    let put_items = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
    for (what, at) in [("offline", ""), ("upload", files.as_str()), ("push", items.as_str())] {
        let (at, what2, seen) = (at.to_string(), what, put_items.clone());
        cut(&alice, Box::new(move |m, p| {
            seen.borrow_mut().push(format!("{m} {p}"));
            (what2 == "offline" || m == "PUT" && if what2 == "push" { p == at } else { p.starts_with(&at) }).then_some(false)
        }));
        let r = organize::merge_across(&mut [&mut alice], into, &from);
        assert!(matches!(r, Err(Error::Network(_))), "{what}: {r:?} {:?}", put_items.borrow());
        cut(&alice, Box::new(|_, _| None));
        was(&alice, &mut phone, what);
    }

    // The push lands and its answer is lost: the other stays live.
    let at2 = items.clone();
    cut(&alice, Box::new(move |m, p| (m == "PUT" && p == at2).then_some(true)));
    assert!(matches!(organize::merge_across(&mut [&mut alice], into, &from), Err(Error::Network(_))));
    cut(&alice, Box::new(|_, _| None));
    alice.sync().unwrap();
    assert_eq!(alice.vaults[&agents].get(&google).unwrap().passkeys.len(), 1, "it did land");
    assert!(!alice.vaults[&home].get(&key).unwrap().is_trashed());
    // The merged item lands and the other's vault fails: it stays live, and says why.
    let at3 = format!("/v1/vaults/{home}");
    cut(&alice, Box::new(move |m, p| (m == "PUT" && p == at3).then_some(false)));
    let r = organize::merge_across(&mut [&mut alice], into, &from).unwrap();
    assert!(matches!(r[..], [Err(Error::Network(_))]), "{r:?}");
    assert!(!alice.vaults[&home].get(&key).unwrap().is_trashed() && !alice.vaults[&home].has_changes());
    // The other edited on another device just before it would go: it stays, with that edit.
    phone.sync().unwrap();
    let (at4, edit) = (format!("/v1/vaults/{agents}"), std::rc::Rc::new(std::cell::RefCell::new(phone)));
    let e2 = edit.clone();
    cut(&alice, Box::new(move |m, p| {
        if m == "PUT" && p == at4 {
            let mut phone = e2.borrow_mut();
            let mut it = phone.vaults[&home].get(&key).unwrap().clone();
            it.title = "Google (phone)".into();
            phone.put_item(&home, key, it).unwrap();
        }
        None
    }));
    let r = organize::merge_across(&mut [&mut alice], into, &from).unwrap();
    assert!(matches!(&r[..], [Err(Error::Refused(m))] if m.contains("another device")), "{r:?}");
    cut(&alice, Box::new(|_, _| None));
    let phone = &mut *edit.borrow_mut();
    let mut it = alice.vaults[&home].get(&key).unwrap().clone();
    assert!(!it.is_trashed() && it.title == "Google (phone)");
    it.title = "Google".into();
    alice.put_item(&home, key, it).unwrap();

    // Now all of it, for the fourth time: everything is there once.
    assert!(organize::merge_across(&mut [&mut alice], into, &from).unwrap()[0].is_ok());
    phone.sync().unwrap();
    let (kept, gone) = (phone.vaults[&agents].get(&google).unwrap().clone(), phone.vaults[&home].get(&key).unwrap().clone());
    assert_eq!((kept.password.as_str(), kept.passkeys.len(), kept.files.len()), ("pw-1", 1, 1));
    assert_eq!(kept.notes, "Merged from Google\nmade on the laptop");
    assert_eq!(kept.passkeys[0].private_key, passkey.private_key);
    assert_eq!(kept.passkeys[0].prf(&salt), Some(prf));
    assert!(kept.related.is_empty(), "nobody there can see what it was linked to");
    assert_eq!(phone.download_file(&agents, &kept.files[0]).unwrap(), b"recovery codes");
    // Its history has what it was, and restoring that keeps the passkey and the attachment.
    assert!(kept.history.last().unwrap().get("passkeys").is_none_or(|p| p.as_array().unwrap().is_empty()));
    assert!(kept.history_lines().iter().any(|(_, l)| l.iter().any(|l| l.contains("Notes"))), "{:?}", kept.history_lines());
    phone.restore_version(&agents, google, kept.history.len() - 1).unwrap();
    let was = phone.vaults[&agents].get(&google).unwrap();
    assert!(was.notes.is_empty() && was.passkeys == kept.passkeys && was.files == kept.files, "{was:?}");
    // The other is whole in Recently Deleted, and restores.
    assert!(gone.is_trashed() && gone.passkeys.len() == 1 && gone.files.len() == 1);
    phone.set_trashed(&home, key, false).unwrap();
    assert_eq!(phone.download_file(&home, &phone.vaults[&home].get(&key).unwrap().files[0]).unwrap(), b"recovery codes");
    let _ = std::fs::remove_file(path);
}

/// The kept item edited on another device just before the merged one goes out, and then the connection lost: an error
/// that leaves the other live, while the merge goes out over that edit with the next sync, losing neither.
#[test]
fn a_merge_over_another_devices_edit() {
    let (url, path) = server();
    let (ask, _) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let mut alice = Session::login(Cut(Http::new(&url), std::cell::RefCell::new(Box::new(|_, _| None))), &derive("alice pw", &ask), "laptop").unwrap();
    alice.sync().unwrap();
    let home = alice.default_vault().unwrap();
    let agents = alice.create_vault("AI agents").unwrap();
    let (keep, other) = (plaintext_core::new_item_id(), plaintext_core::new_item_id());
    let passkey = plaintext_core::passkey::new("google.com", b"me", "me", 5);
    let mut it = Item { passkeys: vec![passkey], notes: "made on the laptop".into(), ..item("Google", "") };
    // The same attachment twice comes once.
    it.files = (0..2).map(|_| alice.upload_file(&home, "codes.txt", b"recovery codes").unwrap()).collect();
    alice.put_item(&home, other, it).unwrap();
    alice.put_item(&agents, keep, item("Google login", "pw-1")).unwrap();
    let mut phone = login(&url, "alice pw", &ask);
    phone.sync().unwrap();

    // The other made a card there, which this device hasn't heard of yet.
    let was = phone.vaults[&home].get(&other).unwrap().clone();
    phone.put_item(&home, other, Item { kind: "card".into(), ..was.clone() }).unwrap();
    let r = organize::merge_across(&mut [&mut alice], (0, agents, keep), &[(0, home, other)]);
    assert!(matches!(&r, Err(Error::Refused(m)) if m == organize::ONE_TYPE), "{r:?}");
    phone.put_item(&home, other, was).unwrap();
    alice.sync().unwrap();

    let (at, phone, mut n) = (format!("/v1/vaults/{agents}"), std::rc::Rc::new(std::cell::RefCell::new(phone)), 0);
    let p2 = phone.clone();
    *alice.t.1.borrow_mut() = Box::new(move |m, p| {
        if m != "PUT" || p != at {
            return None;
        }
        n += 1;
        if n > 1 {
            return Some(false);
        }
        let mut phone = p2.borrow_mut();
        let it = Item { username: "me@phone".into(), ..phone.vaults[&agents].get(&keep).unwrap().clone() };
        phone.put_item(&agents, keep, it).unwrap();
        None
    });
    let r = organize::merge_across(&mut [&mut alice], (0, agents, keep), &[(0, home, other)]);
    assert!(matches!(r, Err(Error::Network(_))), "{r:?}");
    *alice.t.1.borrow_mut() = Box::new(|_, _| None);
    alice.sync().unwrap();
    let mut phone = phone.borrow_mut();
    phone.sync().unwrap();
    let kept = phone.vaults[&agents].get(&keep).unwrap();
    assert_eq!((kept.password.as_str(), kept.passkeys.len(), kept.files.len()), ("pw-1", 1, 1));
    assert!(phone.vaults[&agents].items().any(|(_, i)| i.username == "me@phone"), "the phone's edit is there");
    assert!(!phone.vaults[&home].get(&other).unwrap().is_trashed());
    // Merged again, it goes.
    assert!(organize::merge_across(&mut [&mut alice], (0, agents, keep), &[(0, home, other)]).unwrap()[0].is_ok());
    let _ = std::fs::remove_file(path);
}

/// Across accounts, and with a vault that may only be read on either side (DESIGN "Merging").
#[test]
fn a_merge_across_accounts() {
    let (url, path) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    let code = alice.invite().unwrap();
    let (_, mut bob) = join(Http::new(&url), "bob", "bob pw", Some(&code), "phone");
    alice.sync().unwrap();
    bob.sync().unwrap();
    let (hers, his) = (alice.default_vault().unwrap(), bob.default_vault().unwrap());
    let fam = alice.create_vault("Family").unwrap();
    let ids: Vec<Hex> = (0..4).map(|_| plaintext_core::new_item_id()).collect();
    alice.put_item(&hers, ids[0], item("Router", "one")).unwrap();
    let mut it = item("Router", "two");
    it.files.push(bob.upload_file(&his, "wifi.png", b"png").unwrap());
    bob.put_item(&his, ids[1], it).unwrap();
    alice.put_item(&fam, ids[2], item("Router", "three")).unwrap();
    alice.share_vault(&fam, "bob", Role::Reader, None).unwrap();
    bob.sync().unwrap();
    // Read-only, as the one kept or as one of the others: refused, and nothing changed.
    for (keep, other) in [((1, fam, ids[2]), (1, his, ids[1])), ((1, his, ids[1]), (1, fam, ids[2]))] {
        let r = organize::merge_across(&mut [&mut alice, &mut bob], keep, &[other]);
        assert!(matches!(r, Err(Error::Core(plaintext_core::Error::ReadOnly))), "{r:?}");
    }
    assert!(bob.vaults[&his].get(&ids[1]).unwrap().password == "two" && !bob.vaults[&his].has_changes() && !bob.vaults[&fam].has_changes());
    // Two accounts' items, and one in the kept one's own vault, which it's in through either account.
    alice.share_vault(&fam, "bob", Role::Writer, None).unwrap();
    alice.put_item(&fam, ids[3], item("Router", "four")).unwrap();
    bob.sync().unwrap();
    let r = organize::merge_across(&mut [&mut alice, &mut bob], (0, fam, ids[2]), &[(0, hers, ids[0]), (1, his, ids[1]), (1, fam, ids[3])]).unwrap();
    assert!(r.len() == 3 && r.iter().all(Result::is_ok), "{r:?}");
    let kept = alice.vaults[&fam].get(&ids[2]).unwrap().clone();
    let mut olds: Vec<&str> = kept.password_history.iter().map(|p| p.password.as_str()).collect();
    olds.sort();
    assert_eq!((kept.password.as_str(), olds), ("three", vec!["four", "one", "two"]));
    assert_eq!(alice.download_file(&fam, &kept.files[0]).unwrap(), b"png");
    assert!(alice.vaults[&hers].get(&ids[0]).unwrap().is_trashed() && alice.vaults[&fam].get(&ids[3]).unwrap().is_trashed() && bob.vaults[&his].get(&ids[1]).unwrap().is_trashed());

    // An agent merges within one vault only.
    let work = alice.create_vault("Work").unwrap();
    let (x, y) = (plaintext_core::new_item_id(), plaintext_core::new_item_id());
    alice.put_item(&work, x, item("Router", "five")).unwrap();
    alice.put_item(&fam, y, item("Router", "six")).unwrap();
    let all = Policy { contents: Contents::Names, changes: Changes::Edit, tags: vec![], ask: false, compare: false };
    let (key, _) = alice.new_agent_with("tidy", &[(work, all.clone()), (fam, all)], false, None, |e| e.to_string()).unwrap();
    let mut tidy = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&key).unwrap()), "agent").unwrap();
    tidy.sync().unwrap();
    assert!(matches!(organize::merge_across(&mut [&mut tidy], (0, work, x), &[(0, fam, y)]), Err(Error::Refused(m)) if m.contains("one vault")));
    organize::merge_across(&mut [&mut tidy], (0, fam, y), &[(0, fam, ids[2])]).unwrap();
    let left = tidy.vaults[&fam].get(&ids[2]).unwrap();
    assert!(left.archived && !left.is_trashed(), "one that may not delete archives it");
    let _ = std::fs::remove_file(path);
}

/// Who a merge would show something new (`merge_readers`): the people of the kept one's vault, agents by their level and
/// tags there, and the child agents given it.
#[test]
fn who_sees_a_merged_item() {
    let (url, path) = server();
    let (_, mut alice) = join(Http::new(&url), "alice", "alice pw", Some("first-run-code"), "laptop");
    for (who, pw) in [("bob", "bob pw"), ("carol", "carol pw")] {
        let code = alice.invite().unwrap();
        join(Http::new(&url), who, pw, Some(&code), "phone");
    }
    alice.sync().unwrap();
    let (home, fam) = (alice.default_vault().unwrap(), alice.create_vault("Family").unwrap());
    let ids: Vec<Hex> = (0..3).map(|_| plaintext_core::new_item_id()).collect();
    let [mine, plain, tagged] = ids[..] else { unreachable!() };
    alice.put_item(&home, mine, item("Google", "one")).unwrap();
    alice.put_item(&fam, plain, item("Google", "two")).unwrap();
    alice.put_item(&fam, tagged, Item { tags: vec!["deploy".into()], ..item("Google", "three") }).unwrap();
    alice.share_vault(&fam, "bob", Role::Reader, None).unwrap();
    alice.share_vault(&fam, "carol", Role::Reader, Some(now() + 1)).unwrap();
    let level = |contents, tags: &[&str]| Policy { contents, changes: Changes::None, tags: tags.iter().map(|t| t.to_string()).collect(), ask: false, compare: false };
    let (key, _) = alice.new_agent_with("tidy", &[(home, level(Contents::Names, &[])), (fam, level(Contents::See, &[]))], false, None, |e| e.to_string()).unwrap();
    alice.new_agent_with("ci", &[(fam, level(Contents::Use, &["deploy"]))], false, None, |e| e.to_string()).unwrap();
    let mut tidy = Session::login(Http::new(&url), &derive_agent(&AgentKey::parse(&key).unwrap()), "agent").unwrap();
    tidy.sync().unwrap();
    tidy.create_child("kid", &[(fam, plain)], Contents::Use, None).unwrap();
    alice.sync().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(2)); // carol's access has ended
    let readers = |items: &[(Hex, Hex)]| {
        let items: Vec<_> = items.iter().map(|(v, i)| (0, *v, *i, alice.vaults[v].get(i).unwrap())).collect();
        organize::merge_readers(&[&organize::Access::of(&alice)], &items)
    };
    let name = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    // From the vault only alice and an agent that sees names there have, into the family's.
    assert_eq!(readers(&[(fam, plain), (home, mine)]), [name(&["bob", "tidy", "tidy.kid"]), vec![]]);
    // Within one vault: the agent limited to a tag sees the merged item, which has it, whichever is kept.
    assert_eq!(readers(&[(fam, plain), (fam, tagged)]), [name(&["ci", "tidy.kid"]), name(&["ci"])]);
    assert_eq!(readers(&[(fam, tagged), (fam, tagged)]), [name(&[]), vec![]]);

    // A login that fills only on its own subdomain keeps to it once merged into one that didn't say.
    let exact = Item { urls: vec!["https://admin.example.com".into()], exact_host: true, ..item("Admin", "a") };
    assert!(organize::merged(&item("Example", ""), &[(mine, &exact)], 1).0.exact_host);
    // One passkey in both: the higher sign count stays, since a site refuses one it has seen.
    let key = plaintext_core::passkey::new("example.com", b"me", "me", 5);
    let with = |counter| Item { passkeys: vec![plaintext_core::item::Passkey { counter, ..key.clone() }], ..item("Example", "") };
    assert_eq!(organize::merged(&with(3), &[(mine, &with(7))], 1).0.passkeys, with(7).passkeys);
    assert_eq!(organize::merged(&with(7), &[(mine, &with(3))], 1).0.passkeys, with(7).passkeys);
    let _ = std::fs::remove_file(path);
}

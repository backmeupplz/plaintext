//! Item commands end to end through the real CLI, as an agent that may see and delete in two vaults: kinds and
//! sections, favorites, archive, filters, history and restoring a version, attachments and passkeys taken off,
//! Watchtower's dismissed two-factor suggestions, moving, an import's dry run and the server's version.

#[path = "../../server/src/testdir.rs"]
mod testdir;

use std::process::{Command, Stdio};

use plaintext_client::plaintext_core::api::{B64, Changes, Contents, Policy};
use plaintext_client::plaintext_core::item::{Field, Item, Passkey, Section};
use plaintext_client::plaintext_core::template::Template;
use plaintext_client::{Http, Session};

fn server() -> String {
    let path = testdir::dir().join(format!("plaintext-items-{}.db", hex::encode(plaintext_client::plaintext_core::crypto::random::<8>())));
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

/// The CLI as the agent with `key`: (exit success, stdout and stderr).
fn cli(url: &str, key: &str, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_plaintext")).args(args).env("PLAINTEXT_SERVER", url).env("PLAINTEXT_AGENT_KEY", key).stdin(Stdio::null()).output().unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn ok(url: &str, key: &str, args: &[&str]) -> String {
    let (ok, out) = cli(url, key, args);
    assert!(ok, "{args:?}: {out}");
    out
}

/// The item titled `title` in vault `v`, as the owner sees it after a sync.
fn find(s: &mut Session<Http>, v: &plaintext_client::plaintext_core::api::Hex, title: &str) -> Option<Item> {
    s.sync().unwrap();
    s.items(Some(v), false).find(|(_, _, i)| i.title == title).map(|(_, _, i)| i.clone())
}

#[test]
fn item_commands_end_to_end() {
    let url = server();
    let (_, alice) = Session::signup(Http::new(&url), "alice", "correct horse", None, "test").unwrap();
    let mut alice = alice.unwrap();
    alice.sync().unwrap();
    let (work, home) = (alice.create_vault("Work").unwrap(), alice.create_vault("Home").unwrap());
    let all = Policy { contents: Contents::See, changes: Changes::Delete, tags: vec![], ask: false, compare: false };
    let (key, _) = alice.new_agent_with("helper", &[(work, all.clone()), (home, all)], false, None, |e| e.to_string()).unwrap();

    // whoami names the server and its version.
    let who = ok(&url, &key, &["whoami"]);
    assert!(who.contains(&format!("server {url}, version ")), "{who}");

    // A Wi-Fi item's code, in the terminal; one that takes a sign-in has none, nor has any other item.
    ok(&url, &key, &["add", "Guest", "--kind", "wifi", "--vault", "Home", "--field", "Network name=a;b", "--field", "Wireless password=p;w", "--field", "Security=WPA2"]);
    let out = ok(&url, &key, &["get", "Guest", "--qr"]);
    assert!(out.contains('█') && out.contains("join the network") && !out.contains("p;w"), "{out}");
    ok(&url, &key, &["edit", "Guest", "--field", "Security=WPA2 Enterprise"]);
    let (done, out) = cli(&url, &key, &["get", "Guest", "--qr"]);
    assert!(!done && out.contains("can't be joined with a QR code"), "{out}");
    ok(&url, &key, &["add", "Login", "--vault", "Home"]);
    assert!(!cli(&url, &key, &["get", "Login", "--qr"]).0);
    for t in ["Guest", "Login"] {
        ok(&url, &key, &["rm", t]);
    }

    // SSH keys: made without being shown, their public half printed; saved as a file, once; and imported.
    let dir = testdir::dir().join(format!("plaintext-keys-{}", hex::encode(plaintext_client::plaintext_core::crypto::random::<8>())));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("id_ed25519");
    let at = file.to_str().unwrap();
    let out = ok(&url, &key, &["add", "Deploy", "--kind", "ssh_key", "--vault", "Home", "--generate"]);
    assert!(out.contains("ssh-ed25519 ") && out.contains("SHA256:") && !out.contains("PRIVATE"), "{out}");
    let public = ok(&url, &key, &["ssh-key", "Deploy"]);
    assert!(out.contains(public.trim()) && ok(&url, &key, &["get", "Deploy"]).contains(public.trim()), "{public}");
    assert!(ok(&url, &key, &["ssh-key", "Deploy", "--save", at]).contains("no passphrase"));
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions()) & 0o777, 0o600);
    assert!(!cli(&url, &key, &["ssh-key", "Deploy", "--save", at]).0, "never over a file");
    let out = ok(&url, &key, &["add", "Copy", "--vault", "Home", "--import-key", at]);
    assert!(out.contains(public.trim()), "{out}");
    let copy = find(&mut alice, &home, "Copy").unwrap();
    assert_eq!((copy.kind.as_str(), copy.field("Public key")), ("ssh_key", Some(public.trim())));
    // Another key takes its place, with the earlier one in the item's history.
    assert!(ok(&url, &key, &["edit", "Copy", "--generate", "--key-type", "rsa-3072"]).contains("ssh-rsa "));
    assert_eq!(find(&mut alice, &home, "Copy").unwrap().history.len(), 1);
    // A new password in an item that also has a key says nothing of the key.
    assert!(ok(&url, &key, &["add", "Box", "--vault", "Home", "--kind", "server", "--import-key", at]).contains(public.trim()));
    assert!(!ok(&url, &key, &["edit", "Box", "--generate"]).contains("ssh-"));
    std::fs::write(&file, "ssh-ed25519 AAAA").unwrap();
    let (done, out) = cli(&url, &key, &["edit", "Copy", "--import-key", at]);
    assert!(!done && out.contains("public key"), "{out}");
    assert!(!cli(&url, &key, &["add", "Login", "--vault", "Home", "--kind", "login", "--generate", "--key-type", "ed25519"]).0);
    std::fs::remove_dir_all(&dir).unwrap();
    for t in ["Deploy", "Copy", "Box"] {
        ok(&url, &key, &["rm", t]);
    }

    // A kind's fields fill in by label, keeping their kind; Section/label makes a section.
    ok(&url, &key, &["add", "Visa", "--vault", "Work", "--kind", "card", "--field", "Number=4111111111111111", "--field", "Bank/Phone=555", "--tag", "money"]);
    let visa = find(&mut alice, &work, "Visa").unwrap();
    let number = visa.sections.iter().flat_map(|s| &s.fields).find(|f| f.label == "Number").unwrap();
    assert_eq!((visa.kind.as_str(), number.kind.as_str(), number.value.as_str()), ("card", "card_number", "4111111111111111"));
    assert!(visa.sections.iter().any(|s| s.title == "Bank" && s.fields[0].label == "Phone" && s.fields[0].value == "555"), "{:?}", visa.sections);
    let (_, unknown) = cli(&url, &key, &["add", "Thing", "--vault", "Work", "--kind", "gizmo"]);
    assert!(unknown.contains("isn't a kind or a template here"), "{unknown}");

    // A login fills only on its own subdomain unless told otherwise.
    ok(&url, &key, &["add", "GitHub", "--vault", "Work", "--username", "me", "--url", "https://github.com", "--generate"]);
    assert!(find(&mut alice, &work, "GitHub").unwrap().exact_host);
    ok(&url, &key, &["edit", "GitHub", "--any-subdomain"]);
    let gh = find(&mut alice, &work, "GitHub").unwrap();
    assert!(!gh.exact_host && gh.history.len() == 1);

    // Favorites change without a new version; ls filters.
    ok(&url, &key, &["edit", "GitHub", "--favorite"]);
    let gh = find(&mut alice, &work, "GitHub").unwrap();
    assert!(gh.favorite && gh.history.len() == 1, "no version for a favorite");
    let favs = ok(&url, &key, &["ls", "--favorites"]);
    assert!(favs.contains("GitHub") && !favs.contains("Visa"), "{favs}");
    let cards = ok(&url, &key, &["ls", "--kind", "card"]);
    assert!(cards.contains("Visa") && !cards.contains("GitHub"), "{cards}");
    ok(&url, &key, &["edit", "Visa", "--notes", "the blue one"]);
    let first = |args: &[&str]| ok(&url, &key, args).lines().next().unwrap_or_default().to_string();
    assert!(first(&["ls", "--sort", "changed"]).contains("Visa"), "the last changed first");
    assert!(first(&["ls"]).contains("GitHub"), "by title");
    let tagged = ok(&url, &key, &["ls", "--tag", "money"]);
    assert!(tagged.contains("Visa") && !tagged.contains("GitHub"), "{tagged}");

    // Archive: out of ls, in ls --archived, back again, no new version.
    ok(&url, &key, &["archive", "Visa"]);
    assert!(!ok(&url, &key, &["ls"]).contains("Visa"));
    assert!(ok(&url, &key, &["ls", "--archived"]).contains("Visa"));
    assert!(find(&mut alice, &work, "Visa").unwrap().archived);
    ok(&url, &key, &["unarchive", "Visa"]);
    let visa = find(&mut alice, &work, "Visa").unwrap();
    assert!(!visa.archived && visa.history.len() == 1, "only the notes edit made a version");
    // An archived exact match doesn't hide a live loose one, nor a no-op edit make a version.
    ok(&url, &key, &["add", "Visa old", "--vault", "Work", "--kind", "card"]);
    ok(&url, &key, &["archive", "Visa old"]);
    let found = ok(&url, &key, &["ls", "visa old"]);
    assert!(found.is_empty(), "{found}");
    ok(&url, &key, &["archive", "Visa"]);
    ok(&url, &key, &["unarchive", "Visa old"]);
    let found = ok(&url, &key, &["ls", "visa"]);
    assert!(found.contains("Visa old"), "{found}");
    ok(&url, &key, &["unarchive", "Visa"]);
    ok(&url, &key, &["rm", "Visa old"]);
    assert!(ok(&url, &key, &["edit", "Visa", "--tag", "money"]).contains("Nothing to change"));

    // History and restoring a version; get shows the old password.
    let first = gh.password.clone();
    ok(&url, &key, &["edit", "GitHub", "--generate", "--title", "GitHub (work)"]);
    let hist = ok(&url, &key, &["history", "GitHub (work)"]);
    assert!(hist.contains("now") && hist.contains("Password changed") && hist.contains("Renamed from") && hist.contains("--version N"), "{hist}");
    assert!(!hist.contains(&first), "no secret in history");
    assert!(ok(&url, &key, &["get", "GitHub (work)"]).contains(&format!("old password {first}")));
    let (bad, out) = cli(&url, &key, &["restore", "GitHub (work)", "--version", "9"]);
    assert!(!bad && out.contains("no version 9"), "{out}");
    ok(&url, &key, &["restore", "GitHub (work)", "--version", "1"]);
    let back = find(&mut alice, &work, "GitHub").unwrap();
    assert_eq!(back.password, first);

    // Taking an attachment or a passkey off is for good, which only people do (the passkey part is the client's
    // `remove_passkey`, tested with the apps; `passkey_id` has unit tests).
    let id = alice.items(Some(&work), false).find(|(_, _, i)| i.title == "GitHub").unwrap().1;
    let mut it = back.clone();
    it.files.push(alice.upload_file(&work, "codes.txt", b"recovery codes").unwrap());
    let pk = |user: &str, cid: u8| Passkey { rp_id: "github.com".into(), credential_id: B64(vec![cid; 16]), user_handle: B64(vec![1]), user_name: user.into(), private_key: B64(vec![cid; 32]), counter: 0, created: 0, extra: Default::default() };
    it.passkeys = vec![pk("me", 7), pk("other", 8)];
    alice.put_item(&work, id, it).unwrap();
    for what in [["--attachment", "codes.txt"], ["--passkey", "other@github.com"]] {
        let (bad, out) = cli(&url, &key, &["rm", "GitHub", what[0], what[1]]);
        assert!(!bad && out.contains("only people take attachments and passkeys off"), "{out}");
    }
    let gh = find(&mut alice, &work, "GitHub").unwrap();
    assert!(gh.files.len() == 1 && gh.passkeys.len() == 2);

    // Watchtower: dismissing the two-factor suggestion is the people's, as is the list of what's dismissed (an agent's
    // try is refused); a dismissed one leaves the list.
    let flags = |out: &str| out.lines().any(|l| l.starts_with("GitHub") && l.contains("no 2FA code saved"));
    assert!(flags(&ok(&url, &key, &["watchtower"])));
    for what in ["--dismiss", "--show-again"] {
        let (bad, out) = cli(&url, &key, &["watchtower", what, "GitHub"]);
        assert!(!bad && out.contains("only people dismiss"), "{out}");
    }
    let (bad, out) = cli(&url, &key, &["watchtower", "--dismissed"]);
    assert!(!bad && out.contains("only people dismiss"), "{out}");
    let none = plaintext_client::plaintext_core::findings::SiteBreaches::default();
    let now = plaintext_client::plaintext_core::tools::Now { ms: plaintext_client::now_ms(), breaches: &none };
    let mut it = gh.clone();
    it.exclude(&plaintext_client::plaintext_core::tools::Finding::NoTwoFactor, true, now);
    alice.put_item(&work, id, it).unwrap();
    assert!(!flags(&ok(&url, &key, &["watchtower"])));
    // An expired card, a second copy of it, and a site that takes passkeys are said, dismissed ones aside.
    let visa = |exp: &str| {
        let mut it = plaintext_client::plaintext_core::item::template("card");
        it.title = "Amex".into();
        for (l, v) in [("Number", "378282246310005"), ("Expiry date", exp)] {
            it.sections[0].fields.iter_mut().find(|f| f.label == l).unwrap().value = v.into();
        }
        it
    };
    let (keep, copy) = (plaintext_client::plaintext_core::new_item_id(), plaintext_client::plaintext_core::new_item_id());
    alice.put_item(&work, keep, visa("2020-01")).unwrap();
    alice.put_item(&work, copy, visa("2020-01")).unwrap();
    let mut pay = plaintext_client::plaintext_core::item::template("login");
    (pay.title, pay.username, pay.password, pay.totp, pay.urls) = ("PayPal".into(), "me".into(), "correct-horse-battery-staple-7".into(), "JBSWY3DPEHPK3PXP".into(), vec!["https://www.paypal.com".into()]);
    alice.put_item(&work, plaintext_client::plaintext_core::new_item_id(), pay).unwrap();
    let out = ok(&url, &key, &["watchtower"]);
    assert!(out.lines().any(|l| l.starts_with("Amex") && l.contains("expired 2020-01-31") && l.contains("looks like a copy of another item")), "{out}");
    assert!(out.lines().any(|l| l.starts_with("PayPal") && l.contains("the site takes passkeys")), "{out}");
    let out = ok(&url, &key, &["merge", &keep.to_string(), &copy.to_string(), "--yes"]);
    assert!(out.contains("Merged 1 item into Amex."), "{out}");
    assert!(!ok(&url, &key, &["watchtower"]).contains("looks like a copy"));
    // Of one type, and an agent's only of one vault.
    let (bad, out) = cli(&url, &key, &["merge", &keep.to_string(), "PayPal", "--yes"]);
    assert!(!bad && out.contains("same type"), "{out}");
    let far = plaintext_client::plaintext_core::new_item_id();
    alice.put_item(&home, far, visa("2021-01")).unwrap();
    let (bad, out) = cli(&url, &key, &["merge", &keep.to_string(), &far.to_string(), "--yes"]);
    assert!(!bad && out.contains("only items of one vault"), "{out}");
    // Two of that name elsewhere, none beside it: it says there are two.
    let twin = plaintext_client::plaintext_core::new_item_id();
    for id in [far, twin] {
        alice.put_item(&home, id, Item { title: "Two of these".into(), ..visa("2021-01") }).unwrap();
    }
    let (bad, out) = cli(&url, &key, &["merge", &keep.to_string(), "Two of these", "--yes"]);
    assert!(!bad && out.contains("2 match"), "{out}");
    alice.delete_item(&home, twin).unwrap();
    alice.delete_item(&home, far).unwrap();
    alice.sync().unwrap();
    let mut it = alice.vaults[&work].get(&keep).unwrap().clone();
    it.exclude(&plaintext_client::plaintext_core::tools::Finding::Expiring, true, now);
    alice.put_item(&work, keep, it).unwrap();
    assert!(!ok(&url, &key, &["watchtower"]).contains("Amex"));

    // Moving to another vault, by name. An agent has one account.
    let (bad, out) = cli(&url, &key, &["mv", "Visa", "Home", "--to-account", "bob"]);
    assert!(!bad && out.contains("an agent has one account"), "{out}");
    let moved = ok(&url, &key, &["mv", "Visa", "Home"]);
    assert!(moved.contains("Moved Visa to Home"), "{moved}");
    assert!(find(&mut alice, &work, "Visa").is_none() && find(&mut alice, &home, "Visa").is_some());

    // An import's dry run says what the file holds and imports nothing.
    let file = testdir::dir().join(format!("plaintext-items-{}.json", hex::encode(plaintext_client::plaintext_core::crypto::random::<4>())));
    std::fs::write(&file, r#"{"encrypted":false,"folders":[],"items":[{"type":1,"name":"Old mail","login":{"username":"me","password":"pw"}},{"type":2,"name":"Note","notes":"n","secureNote":{"type":0}}]}"#).unwrap();
    let plan = ok(&url, &key, &["import", "bitwarden", file.to_str().unwrap(), "--vault", "Home", "--dry-run"]);
    let _ = std::fs::remove_file(&file);
    assert!(plan.contains("holds 2 items and 0 attachments") && plan.contains("2 items, 0 attachments → Home") && plan.contains("Nothing is imported"), "{plan}");
    assert!(find(&mut alice, &home, "Old mail").is_none());
}

/// `link ls` and `link rm`, beside `link ITEM`.
#[test]
fn links_listed_and_deleted() {
    let url = server();
    let (_, alice) = Session::signup(Http::new(&url), "alice", "correct horse", None, "test").unwrap();
    let mut alice = alice.unwrap();
    alice.sync().unwrap();
    let work = alice.create_vault("Work").unwrap();
    let all = Policy { contents: Contents::See, changes: Changes::Delete, tags: vec![], ask: false, compare: false };
    let (key, _) = alice.new_agent_with("helper", &[(work, all)], false, None, |e| e.to_string()).unwrap();
    assert!(ok(&url, &key, &["link", "ls"]).contains("no active share links"));
    ok(&url, &key, &["add", "Door", "--vault", "Work", "--username", "ann", "--generate"]);
    let link = ok(&url, &key, &["link", "Door", "--only", "username", "--views", "2"]).trim().to_string();
    let list = ok(&url, &key, &["link", "ls"]);
    assert!(list.contains("Door: Username") && list.contains("2 views left") && !list.contains(&link), "{list}");
    assert!(ok(&url, &key, &["link", "ls", "--urls"]).contains(&link));
    ok(&url, &key, &["open", &link]);
    assert!(ok(&url, &key, &["link", "ls"]).contains("1 view left"));

    let id = list.split_whitespace().next().unwrap();
    assert!(!cli(&url, &key, &["link", "rm", "zz"]).0);
    assert!(ok(&url, &key, &["link", "rm", &id[..12]]).contains("Deleted the link to Door"));
    assert!(!cli(&url, &key, &["open", &link]).0, "it doesn't open any more");
    assert!(ok(&url, &key, &["link", "rm", id]).contains("If "), "a whole id goes to the server, which never says whose it was");
    // An option before `ls` or `rm` never shares an item that loosely matches it.
    ok(&url, &key, &["add", "Tools", "--vault", "Work", "--generate"]);
    ok(&url, &key, &["add", "Farm", "--vault", "Work", "--generate"]);
    for word in ["ls", "rm"] {
        let (fine, out) = cli(&url, &key, &["link", "--views", "1", word]);
        assert!(!fine && out.contains(&format!("put {word} right after link")), "{out}");
    }
    assert!(ok(&url, &key, &["link", "ls"]).contains("no active share links"));
    // No item, no guess; no views, no link.
    assert!(!cli(&url, &key, &["link"]).0 && !cli(&url, &key, &["link", "Door", "--views", "0"]).0);
}

/// `relate`, and item links wherever an item is named (DESIGN "Related items and item links").
#[test]
fn related_items_and_item_links() {
    let url = server();
    let (_, alice) = Session::signup(Http::new(&url), "alice", "correct horse", None, "test").unwrap();
    let mut alice = alice.unwrap();
    alice.sync().unwrap();
    let (work, home) = (alice.create_vault("Work").unwrap(), alice.create_vault("Home").unwrap());
    let all = Policy { contents: Contents::See, changes: Changes::Delete, tags: vec![], ask: false, compare: false };
    let (key, _) = alice.new_agent_with("helper", &[(work, all.clone()), (home, all.clone())], false, None, |e| e.to_string()).unwrap();
    for (title, vault) in [("Host", "Work"), ("Deploy key", "Work"), ("Elsewhere", "Home"), ("Payroll", "Work")] {
        ok(&url, &key, &["add", title, "--vault", vault, "--kind", "server", "--username", "ann", "--tag", if title == "Payroll" { "hr" } else { "ops" }]);
    }
    assert!(ok(&url, &key, &["relate", "Host", "Deploy key", "Payroll"]).contains("Linked Host and Deploy key, Payroll."));
    let shown = ok(&url, &key, &["get", "Deploy key"]);
    assert!(shown.contains("related      Host ("), "from the other end too: {shown}");
    let json: serde_json::Value = serde_json::from_str(&ok(&url, &key, &["get", "Host", "--json"])).unwrap();
    assert_eq!(json["related"].as_array().unwrap().iter().map(|r| r["title"].as_str().unwrap()).collect::<Vec<_>>(), ["Deploy key", "Payroll"]);
    let (fine, out) = cli(&url, &key, &["relate", "Host", "Elsewhere"]);
    assert!(!fine && out.contains("only items of one vault"), "{out}");
    assert!(!cli(&url, &key, &["relate", "Host", "Host"]).0);

    // An agent that sees only some tags is never told of the rest.
    let ops = Policy { contents: Contents::Use, tags: vec!["ops".into()], ..all };
    let (some, _) = alice.new_agent_with("some", &[(work, ops)], false, None, |e| e.to_string()).unwrap();
    let json = ok(&url, &some, &["get", "Host", "--json"]);
    assert!(json.contains("Deploy key") && !json.contains("Payroll"), "{json}");

    let link = ok(&url, &key, &["get", "Deploy key", "--link"]).trim().to_string();
    assert!(link.starts_with(&format!("plaintext://item/{work}/")), "{link}");
    for args in [["get", &link], ["open", &link]] {
        assert!(ok(&url, &key, &args).starts_with("Deploy key  (server, in Work)"));
    }
    assert_eq!(ok(&url, &key, &["get", &link, "--field", "username"]).trim(), "ann");
    let nothing = format!("plaintext://item/{home}/{}", &link[link.len() - 32..]);
    for (bad, why) in [(nothing.as_str(), "isn't in this account's vaults"), ("plaintext://item/x/y", "isn't a link to an item"), (&format!("{link}?reveal=1"), "isn't a link to an item")] {
        let (fine, out) = cli(&url, &key, &["get", bad]);
        assert!(!fine && out.contains(why), "{bad}: {out}");
    }
    ok(&url, &key, &["rm", &link]);
    let (fine, out) = cli(&url, &key, &["get", &link]);
    assert!(!fine && out.contains("in Recently Deleted"), "{out}");
    assert!(!ok(&url, &key, &["get", "Host"]).contains("Deploy key"));
    ok(&url, &key, &["restore", &link]);
    ok(&url, &key, &["relate", "Deploy key", "Host", "--remove"]);
    assert!(!ok(&url, &key, &["get", "Host"]).contains("Deploy key"));
}

/// `kinds`, and `add --kind` with a template a person made (DESIGN "Item templates"), which agents use and don't change.
#[test]
fn own_kinds() {
    let url = server();
    let (sk, alice) = Session::signup(Http::new(&url), "alice", "correct horse", None, "test").unwrap();
    let mut alice = alice.unwrap();
    alice.sync().unwrap();
    let (work, home) = (alice.create_vault("Work").unwrap(), alice.create_vault("Home").unwrap());
    let all = Policy { contents: Contents::See, changes: Changes::Delete, tags: vec![], ask: false, compare: false };
    let (key, _) = alice.new_agent_with("helper", &[(work, all.clone()), (home, all)], false, None, |e| e.to_string()).unwrap();
    let field = |label: &str, kind: &str| Field { label: label.into(), kind: kind.into(), ..Default::default() };
    let locker = |label: &str| Template { name: "Gym locker".into(), icon: "key".into(), sections: vec![Section { title: "Lock".into(), fields: vec![field(label, "concealed"), field("Row", "text")] }], ..Default::default() };
    let id = plaintext_client::plaintext_core::new_item_id();
    alice.set_template_here(&home, id, Some(locker("Combination"))).unwrap();
    alice.sync_vault(&home).unwrap();

    let out = ok(&url, &key, &["kinds"]);
    assert!(out.lines().any(|l| l.starts_with("wifi ") && l.contains("Network name")) && out.lines().any(|l| l.starts_with("Gym locker ") && l.contains("Combination, Row (template in Home)")), "{out}");
    let json: serde_json::Value = serde_json::from_str(&ok(&url, &key, &["kinds", "--json"])).unwrap();
    assert_eq!(json.as_array().unwrap().last().unwrap(), &serde_json::json!({"kind": "Gym locker", "name": "Gym locker", "vault": "Home", "template": id, "fields": [{"section": "Lock", "label": "Combination", "type": "concealed"}, {"section": "Lock", "label": "Row", "type": "text"}]}));

    // From another vault's template too; its fields keep their type, and its kind is the template's name, as it's written.
    ok(&url, &key, &["add", "Downtown", "--kind", "gym locker", "--vault", "Work", "--field", "Combination=1-2-3"]);
    let it = find(&mut alice, &work, "Downtown").unwrap();
    assert_eq!((it.kind.as_str(), it.icon.as_str(), it.sections[0].fields[0].kind.as_str(), it.sections[0].fields[0].value.as_str()), ("Gym locker", "key", "concealed", "1-2-3"));
    assert!(ok(&url, &key, &["ls", "--kind", "Gym locker"]).contains("Downtown"));
    // A built-in kind by its name.
    ok(&url, &key, &["add", "Visa", "--kind", "Credit Card", "--vault", "Work"]);
    assert_eq!(find(&mut alice, &work, "Visa").unwrap().kind, "card");
    assert!(ok(&url, &key, &["kinds"]).contains("Payment Card") && !ok(&url, &key, &["kinds"]).contains("Credit Card"));

    // A payment card says its network, from its number (DESIGN "Payment cards").
    ok(&url, &key, &["add", "Daily", "--kind", "Payment Card", "--vault", "Work", "--field", "Number=5555 5555 5555 4444"]);
    assert_eq!(find(&mut alice, &work, "Daily").unwrap().field("type"), Some("Mastercard"));
    assert!(ok(&url, &key, &["ls", "--kind", "card"]).lines().any(|l| l.contains("Daily") && l.contains("Mastercard •••• 4444") && !l.contains("5555")));
    ok(&url, &key, &["edit", "Daily", "--field", "Number=378282246310005"]);
    assert_eq!(find(&mut alice, &work, "Daily").unwrap().field("type"), Some("American Express"));
    // Not a digit or a network for an agent that sees names only.
    let names = Policy { contents: Contents::Names, changes: Changes::None, tags: vec![], ask: false, compare: false };
    let (blind, _) = alice.new_agent_with("blind", &[(work, names)], false, None, |e| e.to_string()).unwrap();
    let out = ok(&url, &blind, &["ls", "--kind", "card"]) + &ok(&url, &blind, &["get", "Daily", "--json"]);
    assert!(out.contains("Daily") && !out.contains("0005") && !out.contains("American"), "{out}");
    // Set by hand, it stays, the very name the number gave too.
    ok(&url, &key, &["edit", "Daily", "--field", "Type=American Express"]);
    ok(&url, &key, &["edit", "Daily", "--field", "Number=4242424242424242"]);
    assert_eq!(find(&mut alice, &work, "Daily").unwrap().field("type"), Some("American Express"));
    // Shown for one saved without, and not saved.
    let mut old = plaintext_client::plaintext_core::item::template("card");
    old.title = "Old".into();
    old.sections[0].fields[2].value = "6011111111111117".into();
    let old_id = plaintext_client::plaintext_core::new_item_id();
    alice.put_item(&work, old_id, old).unwrap();
    assert!(ok(&url, &key, &["get", "Old"]).lines().any(|l| l.contains("Type") && l.contains("Discover")));
    assert_eq!(ok(&url, &key, &["get", "Old", "--field", "Type"]).trim(), "Discover");
    ok(&url, &key, &["edit", "Old", "--field", "Cardholder name=Alice"]);
    assert_eq!(find(&mut alice, &work, "Old").unwrap().field("type"), Some(""));

    // One in each vault: the item's own vault's counts, and a third vault's item can't tell.
    alice.set_template_here(&work, plaintext_client::plaintext_core::new_item_id(), Some(locker("Work code"))).unwrap();
    alice.sync_vault(&work).unwrap();
    ok(&url, &key, &["add", "Office", "--kind", "Gym locker", "--vault", "Work"]);
    assert_eq!(find(&mut alice, &work, "Office").unwrap().sections[0].fields[0].label, "Work code");
    ok(&url, &key, &["vault", "create", "Mine"]);
    let (fine, out) = cli(&url, &key, &["add", "x", "--kind", "Gym locker", "--vault", "Mine"]);
    assert!(!fine && out.contains("all have a template called"), "{out}");
    // Two of one name in a vault, made on two devices at once: told apart by id.
    let mut phone = Session::login(Http::new(&url), &plaintext_client::plaintext_core::crypto::derive("correct horse", &sk), "test").unwrap();
    phone.sync().unwrap();
    let ids = [(&mut phone, "Bike"), (&mut alice, "bike")].map(|(s, name)| {
        let id = plaintext_client::plaintext_core::new_item_id();
        s.set_template_here(&work, id, Some(Template { name: name.into(), ..Default::default() })).unwrap();
        s.sync_vault(&work).unwrap();
        id.to_string()
    });
    for args in [["add", "x", "--kind", "Bike", "--vault", "Work"].as_slice(), &["add", "x", "--kind", "Bike", "--vault", "Mine"], &["template", "rm", "Bike", "--vault", "Work"]] {
        let (fine, out) = cli(&url, &key, args);
        assert!(!fine && out.contains("Work has more than one template called Bike") && ids.iter().all(|i| out.contains(i)), "{args:?}: {out}");
    }
    let out = ok(&url, &key, &["add", "Odd", "--kind", "Parrot", "--vault", "Mine"]);
    assert!(out.contains("isn't a kind or a template here"), "{out}");

    for args in [vec!["template", "new", "Mine", "--field", "A"], vec!["template", "edit", "Gym locker", "--vault", "Home", "--rename", "B"], vec!["template", "rm", "Gym locker", "--vault", "Home"]] {
        let args: Vec<&str> = if args[1] == "new" { [args, vec!["--vault", "Home"]].concat() } else { args };
        let (fine, out) = cli(&url, &key, &args);
        assert!(!fine && out.contains("only people make, change and delete templates"), "{args:?}: {out}");
    }
}

/// `--location` and `ls --near` (DESIGN "Locations and Nearby").
#[test]
fn locations() {
    let url = server();
    let (_, alice) = Session::signup(Http::new(&url), "alice", "correct horse", None, "test").unwrap();
    let mut alice = alice.unwrap();
    alice.sync().unwrap();
    let work = alice.create_vault("Work").unwrap();
    let level = |contents, changes| Policy { contents, changes, tags: vec![], ask: false, compare: false };
    let (key, _) = alice.new_agent_with("helper", &[(work, level(Contents::See, Changes::Delete))], false, None, |e| e.to_string()).unwrap();
    let (blind, _) = alice.new_agent_with("blind", &[(work, level(Contents::Names, Changes::Edit))], false, None, |e| e.to_string()).unwrap();
    let place = |s: &mut Session<Http>, title: &str| find(s, &work, title).unwrap().field("location").map(String::from);

    // A map's address as coordinates; an address and coordinates as they are.
    ok(&url, &key, &["add", "Locker", "--kind", "password", "--vault", "Work", "--location", "https://www.openstreetmap.org/?mlat=52.5219&mlon=13.4132#map=17/52.5/13.4"]);
    ok(&url, &key, &["add", "Office", "--kind", "note", "--vault", "Work", "--location", "Main St 5 (52.52650, 13.41320)"]);
    ok(&url, &key, &["add", "Cabin", "--kind", "note", "--vault", "Work", "--location", "-33.8568, 151.2153"]);
    ok(&url, &key, &["add", "Shop", "--kind", "note", "--vault", "Work", "--location", "Main St 7"]);
    assert_eq!((place(&mut alice, "Locker").as_deref(), place(&mut alice, "Office").as_deref()), (Some("52.52190, 13.41320"), Some("Main St 5 (52.52650, 13.41320)")));

    // There, the closest first; elsewhere, not. An address alone is nowhere.
    let near = |p: &str| ok(&url, &key, &["ls", "--near", p]).lines().map(|l| l.split_whitespace().skip(1).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>();
    assert_eq!(near("52.5219, 13.4132"), ["0 m Locker Work", "511 m Office Work"]);
    assert_eq!(near("geo:-33.8568,151.2153"), ["0 m Cabin Work"]);
    assert!(near("48.1, 11.5").is_empty());
    let json: serde_json::Value = serde_json::from_str(&ok(&url, &key, &["ls", "office", "--near", "52.5219,13.4132", "--json"])).unwrap();
    assert_eq!((json.as_array().unwrap().len(), &json[0]["meters"]), (1, &serde_json::json!(511)));
    let (fine, out) = cli(&url, &key, &["ls", "--near", "Main St 5"]);
    assert!(!fine && out.contains("has no coordinates"), "{out}");

    // It replaces the item's one, wherever that is, and clears it.
    ok(&url, &key, &["edit", "Office", "--location", "48.1, 11.5"]);
    assert_eq!(place(&mut alice, "Office").as_deref(), Some("48.10000, 11.50000"));
    ok(&url, &key, &["edit", "Office", "--location", ""]);
    assert_eq!(place(&mut alice, "Office").as_deref(), Some(""));

    // A value like any other: with names only, neither shown, nor found by, nor set.
    let out = ok(&url, &blind, &["ls", "--json"]) + &ok(&url, &blind, &["get", "Locker", "--json"]);
    assert!(out.contains("Location") && !out.contains("52.5"), "{out}");
    assert_eq!(ok(&url, &blind, &["ls", "--near", "52.5219, 13.4132"]).trim(), "");
    assert!(!cli(&url, &blind, &["edit", "Locker", "--location", "1.5, 2.5"]).0);
    // Nor its sections, nor two fields at once: the history would say whether two values are equal.
    for no in [vec!["--rename-section", "/=A"], vec!["--remove-section", "/"], vec!["--rename-field", "Location=A", "--rename-field", "A=B"]] {
        let (fine, out) = cli(&url, &blind, &[vec!["edit", "Locker"], no].concat());
        assert!(!fine && out.contains("one field at a time"), "{out}");
    }
    ok(&url, &blind, &["edit", "Locker", "--rename-field", "Location=Where"]);
    ok(&url, &key, &["edit", "Locker", "--rename-section", "/=Place"]);
    let it = find(&mut alice, &work, "Locker").unwrap();
    assert_eq!((it.sections[0].title.as_str(), it.field("where"), it.history_lines()[0].1.join(", ").as_str()), ("Place", Some("52.52190, 13.41320"), "Edited"));
    ok(&url, &key, &["edit", "Locker", "--remove-section", "place"]);
    assert!(find(&mut alice, &work, "Locker").unwrap().sections.is_empty());
}

/// `--sign-in-with` (DESIGN "Sign in with").
#[test]
fn sign_in_with() {
    let url = server();
    let (_, alice) = Session::signup(Http::new(&url), "alice", "correct horse", None, "test").unwrap();
    let mut alice = alice.unwrap();
    alice.sync().unwrap();
    let work = alice.create_vault("Work").unwrap();
    let level = |contents, changes| Policy { contents, changes, tags: vec![], ask: false, compare: false };
    let (key, _) = alice.new_agent_with("helper", &[(work, level(Contents::See, Changes::Delete))], false, None, |e| e.to_string()).unwrap();
    let (blind, _) = alice.new_agent_with("blind", &[(work, level(Contents::Names, Changes::Edit))], false, None, |e| e.to_string()).unwrap();
    let mut says = |title: &str| {
        let it = find(&mut alice, &work, title).unwrap();
        it.sections.iter().flat_map(|s| &s.fields).map(|f| format!("{}/{}={}", f.label, f.kind, f.value)).collect::<Vec<_>>()
    };
    ok(&url, &key, &["add", "Notion", "--vault", "Work", "--username", "al@gmail.com", "--sign-in-with", "google"]);
    assert_eq!(says("Notion"), ["Sign in with/sign_in=Google"]);
    assert!(ok(&url, &key, &["get", "Notion"]).contains("Google"));
    // Any other name, over what's there; then none.
    ok(&url, &key, &["edit", "Notion", "--sign-in-with", "Acme SSO"]);
    assert_eq!(says("Notion"), ["Sign in with/sign_in=Acme SSO"]);
    ok(&url, &key, &["edit", "Notion", "--sign-in-with", ""]);
    assert_eq!(says("Notion"), ["Sign in with/sign_in="]);
    assert!(!cli(&url, &blind, &["edit", "Notion", "--sign-in-with", "Apple"]).0);
    // A text field named so says it too: that one changes, instead of a second beside it.
    ok(&url, &key, &["add", "Jira", "--vault", "Work", "--field", "Sign in with=Google"]);
    ok(&url, &key, &["edit", "Jira", "--sign-in-with", "github"]);
    assert_eq!(says("Jira"), ["Sign in with/sign_in=GitHub"]);
    ok(&url, &key, &["edit", "Jira", "--field", "Other/Sign in with=Apple"]);
    ok(&url, &key, &["edit", "Jira", "--sign-in-with", ""]);
    assert_eq!(says("Jira"), ["Sign in with/sign_in=", "Sign in with/text="]);
}

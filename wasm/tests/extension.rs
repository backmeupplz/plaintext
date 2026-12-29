//! The built extension WebAssembly (extension/pkg, from `wasm/build.sh
//! extension`) under Node, through the extension's own fetch glue, against a
//! real server. Skipped when pkg/ isn't built, unless PLAINTEXT_REQUIRE_PKG is
//! set (CI sets it after building).

#![cfg(feature = "extension")]

#[path = "../../server/src/testdir.rs"]
mod testdir;

use plaintext_client::plaintext_core::item::{Field, Item, Section};
use plaintext_client::{Http, Session};

#[test]
fn wasm_bridge_under_node() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../extension");
    if !root.join("pkg/plaintext_wasm_bg.wasm").exists() {
        assert!(std::env::var_os("PLAINTEXT_REQUIRE_PKG").is_none(), "extension/pkg isn't built");
        eprintln!("skipped: run wasm/build.sh extension first");
        return;
    }
    let path = testdir::dir().join(format!("plaintext-node-{}.db", std::process::id()));
    // A reused pid on a shared runner can leave an old database here; start empty.
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
    }
    let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new().unwrap().block_on(async move {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(l.local_addr().unwrap()).unwrap();
            plaintext_server::serve(l, db, Default::default()).await.unwrap();
        });
    });
    let url = format!("http://{}", rx.recv().unwrap());
    let (sk, s) = Session::signup(Http::new(&url), "alice", "pw", None, "cli").unwrap();
    let mut s = s.unwrap();
    s.sync().unwrap();
    let vault = s.default_vault().unwrap();
    let gh = Item { kind: "login".into(), title: "GitHub".into(), username: "alice".into(), password: "hunter2".into(), urls: vec!["https://github.com".into()], tags: vec!["work".into(), "dev".into()], ..Default::default() };
    s.put_item(&vault, plaintext_client::plaintext_core::new_item_id(), gh).unwrap();

    let out = std::process::Command::new("node").arg(root.join("test/bridge.mjs")).args([&url, "pw", &sk.encode()]).output().expect("node");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let r: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(r["username"], "alice");
    assert_eq!(r["problems"], serde_json::json!([]));
    assert_eq!((r["first"]["title"].as_str(), r["first"]["here"].as_bool()), (Some("GitHub"), Some(true)));
    assert!(r["first"].get("password").is_none());
    assert_eq!(r["fill"]["password"], "hunter2");
    assert_eq!(r["crossSite"], "refused");
    assert_eq!(r["offer"], "new");
    assert_eq!(r["overlap"], "busy");
    assert_eq!(r["pairingCode"], "9560 4847");
    assert_eq!(r["afterResume"], 1);
    assert_eq!(r["wrongPassword"], "tampered");
    assert_eq!(r["unlocked"], "alice");
    assert_eq!(r["generated"], 24);
    assert_eq!(r["strong"], true);
    assert_eq!(r["restored"], "GitHub");
    assert_eq!(r["retag"], serde_json::json!([1]));
    assert_eq!(r["retagged"], serde_json::json!(["job", "dev"]));
    assert_eq!(r["untagged"], serde_json::json!(["dev"]));
    assert_eq!(r["noTag"], "refused");
    assert_eq!(r["logout"], 204);

    // What the extension saved is a normal item to every other client.
    s.sync().unwrap();
    let (_, _, it) = s.one("new@example.com", None).unwrap();
    assert_eq!((it.title.as_str(), it.password.as_str(), it.urls[0].as_str()), ("example.com", "pw1", "https://example.com"));
}

/// A demo account for trying the extension against a local server:
///   PLAINTEXT_SEED=http://localhost:8080 cargo test -p plaintext-wasm --test extension seed -- --ignored --nocapture
/// Prints the Secret Key. `PLAINTEXT_SEED_SITE` (default http://localhost:8090)
/// is where the demo login is saved; `PLAINTEXT_SEED_LOGINS` leaves out the card
/// and identities (the store screenshots, extension/store/shots.mjs). `PLAINTEXT_SEED_MANY=1404` adds that many logins
/// over three vaults as #1730 measured them (Personal 881, BWL 298, AI agents 224), for timing the apps' lists.
#[test]
#[ignore]
fn seed() {
    let url = std::env::var("PLAINTEXT_SEED").expect("PLAINTEXT_SEED=<server address>");
    let site = std::env::var("PLAINTEXT_SEED_SITE").unwrap_or_else(|_| "http://localhost:8090".into());
    let pw = std::env::var("PLAINTEXT_SEED_PASSWORD").unwrap_or_else(|_| "correct horse battery staple".into());
    let (sk, s) = Session::signup(Http::new(&url), "alice", &pw, std::env::var("PLAINTEXT_SEED_SETUP").ok().as_deref(), "seed").unwrap();
    let mut s = s.unwrap();
    s.sync().unwrap();
    let vault = s.default_vault().unwrap();
    let section = |fields: &[(&str, &str, &str)]| Section { fields: fields.iter().map(|(label, kind, value)| Field { label: (*label).into(), kind: (*kind).into(), value: (*value).into(), ..Default::default() }).collect(), ..Default::default() };
    let login = |title: &str, user: &str, pass: &str, url: &str| Item { kind: "login".into(), title: title.into(), username: user.into(), password: pass.into(), urls: vec![url.into()], ..Default::default() };
    for it in [
        Item { totp: "JBSWY3DPEHPK3PXP".into(), ..login("Demo shop", "alice@example.com", "hunter2-demo", &site) },
        login("GitHub", "alice", "gh-demo-password", "https://github.com"),
        Item { totp: "JBSWY3DPEHPK3PXP".into(), notes: "Recovery codes are in the safe.".into(), ..login("Google", "alice@gmail.com", "g-demo-password", "https://accounts.google.com") },
        // A card and an identity, for the extension's checkout page.
        Item { kind: "card".into(), title: "Demo Visa".into(), sections: vec![section(&[("Cardholder name", "text", "Alice Example"), ("Number", "card_number", "4111 1111 1111 1111"), ("Verification number", "concealed", "123"), ("Expiry date", "month_year", "2029-07"), ("PIN", "concealed", "9876")]), section(&[("Street address", "text", "1 Main St"), ("Apartment", "text", "Apt 4"), ("City", "text", "Springfield"), ("State", "text", "IL"), ("Postal code", "text", "62701"), ("Country", "text", "Germany")])], ..Default::default() },
        Item { kind: "identity".into(), title: "Alice at home".into(), sections: vec![section(&[("First name", "text", "Alice"), ("Last name", "text", "Example"), ("Email", "email", "alice@example.com"), ("Phone", "phone", "+1 555 0100"), ("Address", "address", "1 Main St"), ("City", "text", "Springfield"), ("Postal code", "text", "62701"), ("Country", "text", "Germany")])], ..Default::default() },
        // The same as the Identity template keeps it: one Address field, on several lines.
        Item { kind: "identity".into(), title: "Alice at work".into(), sections: vec![section(&[("First name", "text", "Alice"), ("Last name", "text", "Example")]), section(&[("Address", "address", "2 Work Rd\n62702 Springfield\nGermany")]), section(&[("Email", "email", "alice@work.example")])], ..Default::default() },
    ] {
        if it.kind != "login" && std::env::var_os("PLAINTEXT_SEED_LOGINS").is_some() {
            continue;
        }
        s.put_item(&vault, plaintext_client::plaintext_core::new_item_id(), it).unwrap();
    }
    if let Some(n) = std::env::var("PLAINTEXT_SEED_MANY").ok().and_then(|n| n.parse::<usize>().ok()) {
        let (bwl, agents) = (s.create_vault("BWL").unwrap(), s.create_vault("AI agents").unwrap());
        let words = ["Router", "Bank", "Mail", "Cloud", "Shop", "Forum", "Wiki", "Chat", "News", "Video", "Games", "Travel"];
        let mut at = 0;
        for (v, share) in [(vault, 881), (bwl, 298), (agents, 224)] {
            let k = (n * share).div_ceil(1404).min(n - at);
            let items = (at..at + k).map(|i| (plaintext_client::plaintext_core::new_item_id(), login(&format!("{} {i}", words[i % words.len()]), &format!("user{i}@example.com"), &format!("pw-{i}"), &format!("https://site{i}.example.com")))).collect();
            s.put_new_many(&v, items).0.unwrap();
            at += k;
        }
    }
    // A second account, with a password of its own.
    let code = s.invite().unwrap();
    let (bob_sk, bob) = Session::signup(Http::new(&url), "bob", "bob's own password", Some(&code), "seed").unwrap();
    let mut bob = bob.unwrap();
    bob.trust_inviter(&code).unwrap();
    bob.sync().unwrap();
    let bv = bob.default_vault().unwrap();
    bob.put_item(&bv, plaintext_client::plaintext_core::new_item_id(), login("Bob's shop", "bob@example.com", "bob-demo", &site)).unwrap();
    // A login in a vault alice shares with him, for passkeys.mjs.
    if std::env::var_os("PLAINTEXT_SEED_SHARED").is_some() {
        let family = s.create_vault("Family").unwrap();
        s.put_item(&family, plaintext_client::plaintext_core::new_item_id(), login("Family forum", "family@example.com", "family-demo", "https://localhost")).unwrap();
        s.share_vault(&family, "bob", plaintext_client::plaintext_core::api::Role::Writer, None).unwrap();
    }
    println!("server {url}\nusername alice\npassword {pw}\nsecret key {}\nbob secret key {}", sk.encode(), bob_sk.encode());
}

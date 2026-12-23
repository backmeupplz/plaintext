//! Crypto wallets end to end through the real CLI and `plaintext mcp` (DESIGN "Crypto wallets"): an agent makes
//! wallets in a vault, its owner reads the phrase and keys back with See access, and no spelling of any of them is in
//! anything the CLI or the MCP server said.

#[path = "../../server/src/testdir.rs"]
mod testdir;

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use plaintext_client::plaintext_core::api::{Changes, Contents, Policy};
use plaintext_client::plaintext_core::item::Item;
use plaintext_client::{Http, Session};
use serde_json::{Value, json};

fn server() -> String {
    let path = testdir::dir().join(format!("plaintext-wallets-{}.db", hex::encode(plaintext_client::plaintext_core::crypto::random::<8>())));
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

struct Mcp {
    child: std::process::Child,
    out: BufReader<std::process::ChildStdout>,
    next: u64,
    said: String,
}

impl Mcp {
    fn start(url: &str, key: &str) -> Mcp {
        let mut c = Command::new(env!("CARGO_BIN_EXE_plaintext"));
        c.arg("mcp").env("PLAINTEXT_SERVER", url).env("PLAINTEXT_AGENT_KEY", key).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let mut m = Mcp { child, out, next: 0, said: String::new() };
        m.ask("initialize", json!({}));
        m
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        writeln!(self.child.stdin.as_mut().unwrap(), "{}", json!({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params})).unwrap();
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        self.said.push_str(&line);
        serde_json::from_str::<Value>(&line).unwrap()["result"].clone()
    }

    fn tool(&mut self, name: &str, args: Value) -> (String, bool) {
        let r = self.ask("tools/call", json!({"name": name, "arguments": args}));
        (r["content"][0]["text"].as_str().unwrap().to_string(), r["isError"] == true)
    }

    /// Everything it said, stderr too.
    fn all(mut self) -> String {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
        let mut err = String::new();
        std::io::Read::read_to_string(self.child.stderr.as_mut().unwrap(), &mut err).unwrap();
        self.said + &err
    }
}

/// The wallets in `vault` as its owner sees them.
fn wallets(s: &mut Session<Http>, vault: &str) -> Vec<Item> {
    s.sync().unwrap();
    let v = s.vault(vault).unwrap();
    s.items(Some(&v), false).map(|(_, _, i)| i.clone()).filter(|i| i.kind == "crypto_wallet").collect()
}

/// Every way a wallet's secrets could be written: the phrase, any three of its words in a row, and each key with and
/// without its prefix, and as the hex inside a base58 WIF.
fn secrets(it: &Item) -> Vec<String> {
    let mut out = vec![];
    for f in it.sections.iter().flat_map(|s| &s.fields).filter(|f| f.kind == "concealed") {
        out.push(f.value.clone());
        if f.label == "Recovery phrase" {
            let w: Vec<&str> = f.value.split(' ').collect();
            out.extend(w.windows(3).map(|w| w.join(" ")));
        } else {
            out.push(f.value.trim_start_matches("0x").to_string());
            if let Ok(raw) = bs58::decode(&f.value).with_check(None).into_vec() {
                out.push(hex::encode(&raw[1..33]));
            }
        }
    }
    assert!(out.len() > 2, "{} has its secrets", it.title);
    out
}

fn field<'a>(it: &'a Item, label: &str) -> &'a str {
    it.field(label).unwrap_or_else(|| panic!("{} has no {label}", it.title))
}

#[test]
fn wallets_end_to_end() {
    let url = server();
    let (_, alice) = Session::signup(Http::new(&url), "alice", "correct horse", None, "test").unwrap();
    let mut alice = alice.unwrap();
    alice.sync().unwrap();
    let w = alice.create_vault("Wallets").unwrap();
    let use_add = Policy { contents: Contents::Use, changes: Changes::Add, tags: vec![], ask: false, compare: false };
    let (agent, _) = alice.new_agent_with("deployer", &[(w, use_add)], false, None, |e| e.to_string()).unwrap();
    let names = Policy { contents: Contents::Names, changes: Changes::Add, tags: vec![], ask: false, compare: false };
    let (blind, _) = alice.new_agent_with("blind", &[(w, names)], false, None, |e| e.to_string()).unwrap();
    let see = Policy { contents: Contents::See, changes: Changes::None, tags: vec![], ask: false, compare: false };
    let (reader, _) = alice.new_agent_with("reader", &[(w, see)], false, None, |e| e.to_string()).unwrap();

    // The CLI: an EVM wallet with two accounts and a BTC one.
    let (ok, evm_out) = cli(&url, &agent, &["wallet", "new", "--chain", "evm", "--vault", "Wallets", "--purpose", "Base deployer", "--count", "2"]);
    assert!(ok, "{evm_out}");
    let (ok, btc_out) = cli(&url, &agent, &["wallet", "new", "--chain", "btc", "--vault", "Wallets"]);
    assert!(ok, "{btc_out}");
    let (ok, again) = cli(&url, &agent, &["wallet", "new", "--chain", "btc", "--vault", "Wallets"]);
    assert!(ok, "{again}");
    let (ok, refused) = cli(&url, &agent, &["wallet", "new", "--chain", "ton", "--vault", "Wallets", "--count", "2"]);
    assert!(!ok && refused.contains("one account per recovery phrase"), "{refused}");

    let all = wallets(&mut alice, "Wallets");
    assert_eq!(all.len(), 3);
    let evm = all.iter().find(|i| field(i, "Chain") == "evm").unwrap();
    let btcs: Vec<&Item> = all.iter().filter(|i| field(i, "Chain") == "btc").collect();
    let date = plaintext_client::import::days_to_date((plaintext_client::now() / 86400) as i64);
    assert_eq!(evm.title, format!("EVM wallet ({date})"));
    let mut titles: Vec<&str> = btcs.iter().map(|i| i.title.as_str()).collect();
    titles.sort();
    assert_eq!(titles, [format!("Bitcoin (native SegWit) wallet ({date})"), format!("Bitcoin (native SegWit) wallet ({date}) 2")], "a title of its own");
    assert_eq!(field(evm, "Purpose"), "Base deployer");
    assert_eq!((field(evm, "Derivation path"), field(evm, "Derivation path 2")), ("m/44'/60'/0'/0/0", "m/44'/60'/0'/0/1"));
    assert_eq!(field(evm, "Recovery phrase").split(' ').count(), 24);
    assert!(evm.password.is_empty() && !evm.sections.iter().flat_map(|s| &s.fields).any(|f| f.label == "Password"), "nothing in the password Watchtower checks");
    // It printed the addresses and where they are, and none of the secrets.
    assert!(evm_out.contains(field(evm, "Wallet address")) && evm_out.contains(field(evm, "Wallet address 2")), "{evm_out}");
    assert!(evm_out.contains(&format!("pt://Wallets/EVM wallet ({date})/Recovery phrase")) && evm_out.contains("/Private key"), "{evm_out}");
    assert!(btc_out.contains(field(btcs[0], "Wallet address")) || btc_out.contains(field(btcs[1], "Wallet address")), "{btc_out}");
    let printed = format!("{evm_out}{btc_out}{again}");
    for it in &all {
        for s in secrets(it) {
            assert!(!printed.contains(&s), "the CLI printed a secret of {}", it.title);
        }
    }

    // The same phrase on other chains, without showing it; the agent may use it (`run` gets it).
    let (ok, sol) = cli(&url, &agent, &["wallet", "address", &evm.title, "--chain", "sol"]);
    assert!(ok && sol.contains("m/44'/501'/0'/0'"), "{sol}");
    let (ok, own) = cli(&url, &agent, &["wallet", "address", &evm.title, "--count", "2"]);
    assert!(ok && own.contains(field(evm, "Wallet address")) && own.contains(field(evm, "Wallet address 2")), "{own}");
    let (ok, wrong) = cli(&url, &agent, &["wallet", "address", &evm.title, "--chain", "ton"]);
    assert!(!ok && wrong.contains("isn't a TON phrase"), "{wrong}");
    let (ok, blind_addr) = cli(&url, &blind, &["wallet", "address", &evm.title]);
    assert!(!ok && blind_addr.contains("use secrets"), "names only can't work it out: {blind_addr}");
    let (ok, bad) = cli(&url, &agent, &["wallet", "new", "--chain", "atom", "--vault", "Wallets", "--prefix", "Not A Prefix"]);
    assert!(!ok && bad.contains("prefix"), "{bad}");
    let (ok, bad) = cli(&url, &reader, &["wallet", "new", "--chain", "evm", "--vault", "Wallets"]);
    assert!(!ok && bad.contains("add items"), "a reader can't: {bad}");
    for s in secrets(evm) {
        assert!(!sol.contains(&s) && !own.contains(&s) && !wrong.contains(&s) && !blind_addr.contains(&s));
    }

    // MCP: a TON wallet, then everything the model can see of it.
    let mut m = Mcp::start(&url, &agent);
    let tools = m.ask("tools/list", json!({}));
    assert!(tools["tools"].as_array().unwrap().iter().any(|t| t["name"] == "create_wallet"));
    let (text, err) = m.tool("create_wallet", json!({"chain": "ton", "vault": "Wallets", "purpose": "Sendclap payouts"}));
    assert!(!err, "{text}");
    let made: Value = serde_json::from_str(&text).unwrap();
    assert!(made["addresses"][0]["address"].as_str().unwrap().starts_with("UQ") && made["Wallet address (v4R2)"].is_string(), "{made}");
    let (text, err) = m.tool("get_item", json!({"item": made["saved"].as_str().unwrap().rsplit('/').next().unwrap(), "vault": "Wallets"}));
    assert!(!err && text.contains("pt://Wallets/"), "{text}");
    let (_, err) = m.tool("list_items", json!({"vault": "Wallets"}));
    assert!(!err);
    let (_, err) = m.tool("create_wallet", json!({"chain": "algo", "vault": "Wallets", "count": 3}));
    assert!(err);
    let (text, err) = m.tool("create_wallet", json!({"chain": "sol", "vault": "Wallets", "count": "3"}));
    assert!(err && text.contains("count"), "{text}");
    assert_eq!(made["recovery_phrase"], format!("{}/Recovery phrase", made["saved"].as_str().unwrap()));
    let (text, err) = m.tool("create_wallet", json!({"chain": "sol", "vault": "Wallets", "count": 2}));
    assert!(!err, "{text}");
    // An SSH key: its public half and a reference, never the private one.
    let (text, err) = m.tool("create_ssh_key", json!({"title": "Deploy", "vault": "Wallets"}));
    assert!(!err, "{text}");
    let made: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(made["private_key"], "pt://Wallets/Deploy/Private key");
    let (shown, err) = m.tool("get_item", json!({"item": "Deploy", "vault": "Wallets"}));
    assert!(!err && shown.contains(made["public_key"].as_str().unwrap()) && shown.contains(made["fingerprint"].as_str().unwrap()), "{shown}");
    assert!(m.tool("create_ssh_key", json!({"title": "Old", "vault": "Wallets", "type": "dsa"})).1);

    let said = m.all();
    assert!(!said.contains("PRIVATE KEY"), "MCP said a private key");
    let all = wallets(&mut alice, "Wallets");
    assert_eq!(all.len(), 5);
    for it in &all {
        for s in secrets(it) {
            assert!(!said.contains(&s), "MCP said a secret of {}", it.title);
        }
    }

    // Names only: it may make one (it chose nothing), but not with a purpose it wrote.
    let mut b = Mcp::start(&url, &blind);
    let (text, err) = b.tool("create_wallet", json!({"chain": "evm", "vault": "Wallets", "purpose": "x"}));
    assert!(err && text.contains("names only"), "{text}");
    let (text, err) = b.tool("create_wallet", json!({"chain": "evm", "vault": "Wallets", "title": "Blind EVM"}));
    assert!(!err, "{text}");
    let (text, err) = b.tool("create_ssh_key", json!({"title": "Blind key", "vault": "Wallets", "type": "rsa-3072"}));
    assert!(!err && text.contains("ssh-rsa "), "{text}");
    let said = b.all();
    assert!(!said.contains("PRIVATE KEY"));
    let blind_one = wallets(&mut alice, "Wallets").into_iter().find(|i| i.title == "Blind EVM").unwrap();
    for s in secrets(&blind_one) {
        assert!(!said.contains(&s));
    }
}

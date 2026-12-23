//! `plaintext ssh-agent` with OpenSSH's own programs (DESIGN "The SSH agent"): an agent that may use a vault's secrets
//! serves its SSH keys to `ssh-add` and `ssh-keygen`, whose signatures verify, and one that sees names only doesn't.
#![cfg(unix)]

#[path = "../../server/src/testdir.rs"]
mod testdir;

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use plaintext_client::plaintext_core::api::{Changes, Contents, Policy};
use plaintext_client::plaintext_core::item::{Field, Item, Section, template};
use plaintext_client::plaintext_core::new_item_id;
use plaintext_client::{Http, Session, ssh};

fn server() -> String {
    let path = testdir::dir().join(format!("plaintext-ssh-{}.db", hex::encode(plaintext_client::plaintext_core::crypto::random::<8>())));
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

/// Ended with the test, passed or not.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// OpenSSH's program with this agent: (success, stdout and stderr).
fn openssh(sock: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(args[0]).args(&args[1..]).env("SSH_AUTH_SOCK", sock).stdin(Stdio::null()).output().unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn serves_openssh() {
    if Command::new("ssh-keygen").arg("-?").output().is_err() {
        eprintln!("no OpenSSH here: not tested");
        return;
    }
    let url = server();
    let (_, alice) = Session::signup(Http::new(&url), "alice", "correct horse", None, "test").unwrap();
    let mut alice = alice.unwrap();
    alice.sync().unwrap();
    // Short: a socket's path has room for about 100 bytes.
    let dir = std::env::temp_dir().join(format!("pt-{}", hex::encode(plaintext_client::plaintext_core::crypto::random::<4>())));
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let at = |name: &str| dir.join(name).to_str().unwrap().to_string();

    let (open, names) = (alice.create_vault("Deploy").unwrap(), alice.create_vault("Private").unwrap());
    let key = |name: &str, args: &[&str]| {
        assert!(Command::new("ssh-keygen").args(["-q", "-N", "", "-C", "x", "-f", &at(name)]).args(args).status().unwrap().success());
        let value = std::fs::read_to_string(at(name)).unwrap();
        // Only the public half stays: what signs is the agent.
        std::fs::remove_file(at(name)).unwrap();
        Item { kind: "ssh_key".into(), title: name.into(), sections: vec![Section { title: String::new(), fields: vec![Field { label: "Private key".into(), kind: "ssh_key".into(), value, ..Default::default() }] }], ..Default::default() }
    };
    // As OpenSSH writes them, and as `-m PEM` (PKCS#1 and SEC1) and `-m PKCS8` do.
    let kinds: [(&str, &[&str]); 7] = [("ed", &["-t", "ed25519"]), ("ec", &["-t", "ecdsa", "-b", "384"]), ("ecpem", &["-t", "ecdsa", "-b", "521", "-m", "PEM"]), ("ec8", &["-t", "ecdsa", "-b", "256", "-m", "PKCS8"]), ("rsa8", &["-t", "rsa", "-b", "2048", "-m", "PKCS8"]), ("rsa", &["-t", "rsa", "-b", "2048"]), ("rsapem", &["-t", "rsa", "-b", "3072", "-m", "PEM"])];
    for (name, args) in kinds {
        alice.put_item(&open, new_item_id(), key(name, args)).unwrap();
    }
    // And the ones Plaintext makes.
    for (name, kind) in [("made", ssh::Kind::Ed25519), ("made-rsa", ssh::Kind::Rsa3072)] {
        let (mut it, key) = (template("ssh_key"), ssh::generate(kind));
        it.title = name.into();
        ssh::fill(&mut it, None, &key);
        alice.put_item(&open, new_item_id(), it).unwrap();
        std::fs::write(at(&format!("{name}.pub")), key.public_line()).unwrap();
    }
    alice.put_item(&names, new_item_id(), key("hidden", &["-t", "ed25519"])).unwrap();
    let policy = |contents| Policy { contents, changes: Changes::None, tags: vec![], ask: false, compare: false };
    let (bot, _) = alice.new_agent_with("bot", &[(open, policy(Contents::Use)), (names, policy(Contents::Names))], false, None, |e| e.to_string()).unwrap();

    let agent = |args: &[&str]| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_plaintext"));
        c.arg("ssh-agent").args(args).env("PLAINTEXT_SERVER", &url).env("PLAINTEXT_AGENT_KEY", &bot).env("PLAINTEXT_HOME", &dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        c
    };
    assert!(!agent(&[]).status().unwrap().success(), "nobody to ask, and not told never to");
    let mut a = Running(agent(&["--approve", "never"]).spawn().unwrap());
    let mut line = String::new();
    BufReader::new(a.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let sock = dir.join("ssh-agent.sock");
    assert_eq!(line.trim(), format!("export SSH_AUTH_SOCK='{}'", sock.display()));

    let (ok, list) = openssh(&sock, &["ssh-add", "-l"]);
    assert!(ok && list.lines().count() == kinds.len() + 2 && !list.contains("hidden"), "{list}");
    std::fs::write(at("file"), "a release").unwrap();
    for name in kinds.map(|k| k.0).into_iter().chain(["made", "made-rsa"]) {
        let public = at(&format!("{name}.pub"));
        let (_, print) = openssh(&sock, &["ssh-keygen", "-l", "-f", &public]);
        assert!(list.contains(print.split(' ').nth(1).unwrap()), "{name}: {print} not in {list}");
        let _ = std::fs::remove_file(at("file.sig"));
        let (ok, out) = openssh(&sock, &["ssh-keygen", "-Y", "sign", "-f", &public, "-n", "git", &at("file")]);
        assert!(ok, "{name}: {out}");
        let sig = std::fs::File::open(at("file")).unwrap();
        let ok = Command::new("ssh-keygen").args(["-Y", "check-novalidate", "-n", "git", "-s", &at("file.sig")]).stdin(sig).stdout(Stdio::null()).status().unwrap().success();
        assert!(ok, "{name}: its signature doesn't verify");
    }
    // Nothing a client sends changes the vault's keys.
    assert!(!openssh(&sock, &["ssh-add", "-D"]).0);

    // The owner reads which keys it used.
    let (events, _) = alice.agent_activity("bot", None, 50).unwrap();
    assert!(events.iter().any(|e| e.line.say("en").contains("plaintext ssh-agent")), "{:?}", events.iter().map(|e| e.line.say("en")).collect::<Vec<_>>());
    drop(a);
    std::fs::remove_dir_all(&dir).unwrap();
}

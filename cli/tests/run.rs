//! `plaintext run` through the real CLI (DESIGN "Agents"): secrets are hidden in what the command prints, as it
//! prints it, and everything else (its input, bytes, exit code and signals) is as without us.
#![cfg(unix)]

#[path = "../../server/src/testdir.rs"]
mod testdir;

use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use plaintext_client::plaintext_core::api::{Changes, Contents, Policy};
use plaintext_client::plaintext_core::item::Item;
use plaintext_client::{Http, Session};

const SECRET: &str = "> hunter2:is long";

fn server() -> String {
    let path = testdir::dir().join(format!("plaintext-run-{}.db", hex::encode(plaintext_client::plaintext_core::crypto::random::<8>())));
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

struct Agent {
    url: String,
    key: String,
}

impl Agent {
    /// An agent that may see one login, whose password (`X` in its commands) is `SECRET`.
    fn new() -> Self {
        let url = server();
        let (_, alice) = Session::signup(Http::new(&url), "alice", "correct horse", None, "test").unwrap();
        let mut alice = alice.unwrap();
        alice.sync().unwrap();
        let ci = alice.create_vault("CI").unwrap();
        let login = Item { kind: "login".into(), title: "Deploy".into(), username: "bob".into(), password: SECRET.into(), ..Default::default() };
        alice.put_item(&ci, plaintext_client::plaintext_core::new_item_id(), login).unwrap();
        let see = Policy { contents: Contents::See, changes: Changes::None, tags: vec![], ask: false, compare: false };
        let (key, _) = alice.new_agent_with("bot", &[(ci, see)], false, None, |e| e.to_string()).unwrap();
        Self { url, key }
    }

    fn cli(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_plaintext"));
        c.args(args).env("PLAINTEXT_SERVER", &self.url).env("PLAINTEXT_AGENT_KEY", &self.key).env("X", "pt://CI/Deploy/password");
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        c
    }

    fn sh(&self, script: &str) -> Output {
        self.cli(&["run", "--", "sh", "-c", script]).output().unwrap()
    }
}

/// A new terminal: our side and the command's.
fn terminal() -> (OwnedFd, OwnedFd) {
    let (mut ours, mut theirs) = (0, 0);
    assert_eq!(unsafe { libc::openpty(&mut ours, &mut theirs, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) }, 0);
    unsafe { (OwnedFd::from_raw_fd(ours), OwnedFd::from_raw_fd(theirs)) }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into()
}

#[test]
fn hides_secrets_in_both_streams() {
    let a = Agent::new();
    // Split across writes, with a pause longer than a prompt's end is kept back.
    let out = a.sh("printf 'a > hun'; printf 'b > hun' >&2; sleep 0.8; printf 'ter2:is long c'; printf 'ter2:is long d' >&2");
    assert_eq!((text(&out.stdout), text(&out.stderr)), ("a [secret] c".into(), "b [secret] d".into()));
    // Encoded: base64 alone and as Basic sends it, and percent-encoded.
    let out = a.sh("printf %s \"$X\" | base64; printf 'bob:%s' \"$X\" | base64 >&2; echo q=%3E%20hunter2%3Ais%20long.");
    assert_eq!((text(&out.stdout), text(&out.stderr)), ("[secret]\nq=[secret].\n".into(), "[secret]\n".into()));
    // What a script that wants the secret gets, and the ways to it.
    let printenv = |args: &[&str]| text(&a.cli(args).output().unwrap().stdout);
    assert_eq!(printenv(&["run", "--", "printenv", "X"]), "[secret]\n");
    assert_eq!(printenv(&["run", "--no-masking", "--", "printenv", "X"]), format!("{SECRET}\n"));
    assert_eq!(printenv(&["read", "pt://CI/Deploy/password"]).trim_end(), SECRET);
}

#[test]
fn input_bytes_codes_and_signals_stay() {
    let a = Agent::new();
    // Every byte, in both directions, and quickly: 48 MB, more than any buffer on the way.
    let bytes: Vec<u8> = (0..48_000_000u32).map(|i| (i ^ (i >> 8)) as u8).collect();
    let start = Instant::now();
    let mut c = a.cli(&["run", "--", "cat"]).stdin(Stdio::piped()).spawn().unwrap();
    let mut stdin = c.stdin.take().unwrap();
    let out = std::thread::scope(|t| {
        t.spawn(|| {
            stdin.write_all(&bytes).unwrap();
            drop(stdin);
        });
        c.wait_with_output().unwrap()
    });
    assert!(out.stdout == bytes && out.status.success(), "{}", text(&out.stderr));
    // A few seconds; the CI Mac took 43 with its load at 270.
    assert!(start.elapsed() < Duration::from_secs(120), "{:?}", start.elapsed());

    for masking in [&["run", "--"][..], &["run", "--no-masking", "--"]] {
        let sh = |script: &str| a.cli(&[masking, &["sh", "-c", script]].concat()).output().unwrap();
        assert_eq!(sh("exit 7").status.code(), Some(7));
        assert_eq!(sh("kill -TERM $$").status.signal(), Some(libc::SIGTERM));
        let missing = a.cli(&[masking, &["/no/such/program"]].concat()).output().unwrap();
        assert!(!missing.status.success() && text(&missing.stderr).contains("plaintext: "), "{missing:?}");
        // A signal sent to us alone reaches the command, whose last words still arrive.
        let mut c = a.cli(&[masking, &["sh", "-c", "trap 'echo bye; exit 3' TERM; echo ready; while :; do sleep 0.1; done"]].concat()).spawn().unwrap();
        let mut stdout = c.stdout.take().unwrap();
        let mut ready = [0; 6];
        stdout.read_exact(&mut ready).unwrap();
        unsafe { libc::kill(c.id() as i32, libc::SIGTERM) };
        let mut rest = String::new();
        stdout.read_to_string(&mut rest).unwrap();
        assert_eq!((rest.as_str(), c.wait().unwrap().code()), ("bye\n", Some(3)));
    }

    // Nobody reads on: the command ends, as in any pipe.
    let mut c = a.cli(&["run", "--", "yes"]).spawn().unwrap();
    c.stdout.take().unwrap().read_exact(&mut [0; 2]).unwrap();
    assert_eq!(c.wait().unwrap().signal(), Some(libc::SIGPIPE));
}

#[test]
fn prompts_order_and_terminals() {
    let a = Agent::new();
    // A prompt that ends as the secret starts still shows before its answer.
    let mut c = a.cli(&["run", "--", "sh", "-c", "printf 'name> '; read n; echo \"hi $n\""]).stdin(Stdio::piped()).spawn().unwrap();
    let mut stdout = c.stdout.take().unwrap();
    let mut prompt = [0; 6];
    stdout.read_exact(&mut prompt).unwrap();
    assert_eq!(&prompt, b"name> ");
    c.stdin.take().unwrap().write_all(b"bob\n").unwrap();
    let mut rest = String::new();
    stdout.read_to_string(&mut rest).unwrap();
    assert_eq!((rest.as_str(), c.wait().unwrap().success()), ("hi bob\n", true));

    // Both outputs in one pipe keep their order.
    let (mut r, w) = std::io::pipe().unwrap();
    let mut cmd = a.cli(&["run", "--", "sh", "-c", "for i in 1 2 3 4 5 6 7 8 9; do echo o$i; echo e$i $X >&2; done"]);
    let mut c = cmd.stdout(w.try_clone().unwrap()).stderr(w).spawn().unwrap();
    drop(cmd);
    let mut both = String::new();
    r.read_to_string(&mut both).unwrap();
    assert!(c.wait().unwrap().success());
    assert_eq!(both, (1..10).map(|i| format!("o{i}\ne{i} [secret]\n")).collect::<String>());

    // The terminal is the command's own; the other output, a pipe, is still masked.
    let (ours, theirs) = terminal();
    let mut cmd = a.cli(&["run", "--", "sh", "-c", "test -t 1 && echo \"tty $X\"; echo \"$X\" >&2"]);
    let out = cmd.stdout(theirs.try_clone().unwrap()).output().unwrap();
    assert_eq!(text(&out.stderr), "[secret]\n");
    let mut b = [0; 200];
    let n = unsafe { libc::read(ours.as_raw_fd(), b.as_mut_ptr().cast(), b.len()) };
    assert_eq!(text(&b[..n as usize]).trim_end(), format!("tty {SECRET}"));
}

/// Ctrl+C in a terminal, with the output in a pipe (`plaintext run -- server | tee log`): the command gets it once,
/// from the terminal, and what it says while it stops still arrives.
#[test]
fn ctrl_c_is_the_commands_own() {
    let a = Agent::new();
    let (ours, theirs) = terminal();
    let mut cmd = a.cli(&["run", "--", "sh", "-c", "trap 'echo int' INT; trap 'echo bye; exit 4' TERM; echo ready; while :; do sleep 0.1; done"]);
    unsafe {
        cmd.pre_exec(|| {
            // Ignored when the tests run in a script's background, which `sh` can't undo with its trap.
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut c = cmd.stdin(theirs).spawn().unwrap();
    drop(cmd);
    let mut stdout = c.stdout.take().unwrap();
    stdout.read_exact(&mut [0; 6]).unwrap();
    let mut keys = std::fs::File::from(ours);
    keys.write_all(b"\x03").unwrap();
    stdout.read_exact(&mut [0; 4]).unwrap();
    // The echoed ^C: macOS keeps a session's first process from ending while its terminal has output nobody read.
    assert!(keys.read(&mut [0; 20]).unwrap() > 0);
    std::thread::sleep(Duration::from_millis(500));
    unsafe { libc::kill(c.id() as i32, libc::SIGTERM) };
    let mut rest = String::new();
    stdout.read_to_string(&mut rest).unwrap();
    assert_eq!((rest.as_str(), c.wait().unwrap().code()), ("bye\n", Some(4)));
}

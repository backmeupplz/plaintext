//! Hiding secrets in a command's output: `plaintext run` as it streams, MCP's `run_with_secrets` once it ended
//! (DESIGN "Agents"). It prevents accidents and isn't a wall: a command can transform a secret before printing it.

use std::io::{IsTerminal, Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::Duration;

use plaintext_client::plaintext_core::api::Contents;

use crate::state::S;

/// Shorter spellings aren't hidden: they're in too much ordinary output.
const SHORTEST: usize = 4;
/// Lines of a longer secret that are hidden on their own too: shorter ones are in too much ordinary output.
const LINE: usize = 16;
/// How long the last characters of the output, when a secret might start with them, wait for the next ones.
const WAIT: Duration = Duration::from_millis(500);

/// How `value`, which `reference` gave, may appear in the output (`spellings`).
pub fn hidden(s: &S, reference: &str, value: &str) -> Vec<String> {
    let item = reference.rsplit_once('/').map_or(reference, |(item, _)| item);
    spellings(value, &crate::resolve(s, &format!("{item}/username"), Contents::Use).unwrap_or_default())
}

/// A secret as it may appear in a command's output: as is, base64-encoded (as in an HTTP Basic header, alone or as
/// `username:secret`; whole, or in lines of 64 or 76 as `openssl` and `base64` print it) or percent-encoded (as
/// JavaScript, Python, PHP and Java do it, in paths and forms). Also without the line end it may be saved with, which
/// `$(…)` drops, with either kind of line end, as JSON has it, and each long line alone, as `env | sort` or a log's
/// prefix shows a key (but not PEM's `-----BEGIN …-----` or a divider, which are no secrets).
fn spellings(secret: &str, username: &str) -> Vec<String> {
    use base64::Engine;
    let e = base64::engine::general_purpose::STANDARD;
    let u = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let mut out = vec![];
    for secret in [secret, secret.trim_end_matches(['\r', '\n'])] {
        out.push(secret.to_string());
        for raw in [secret.to_string(), format!("{username}:{secret}")] {
            let whole = e.encode(&raw);
            // Each without its padding too, which a line end after the secret (`echo`) changes.
            for width in [64, 76, usize::MAX] {
                let lines = whole.as_bytes().chunks(width).map(String::from_utf8_lossy).collect::<Vec<_>>().join("\n");
                out.push(lines.trim_end_matches(['=', '\n']).to_string());
                out.push(lines);
            }
            out.push(u.encode(&raw));
        }
        for kept in ["-._~", "-._~/", "-._~!*'()", "-._", "*-._"] {
            let pct = |hex: fn(u8) -> String| secret.bytes().map(|b| if b.is_ascii_alphanumeric() || kept.as_bytes().contains(&b) { (b as char).to_string() } else { hex(b) }).collect::<String>();
            for p in [pct(|b| format!("%{b:02X}")), pct(|b| format!("%{b:02x}"))] {
                out.push(p.replace("%20", "+"));
                out.push(p);
            }
        }
    }
    for i in 0..out.len() {
        if out[i].contains('\n') {
            let unix = out[i].replace("\r\n", "\n");
            out.push(unix.replace('\n', "\r\n"));
            out.push(unix);
        }
    }
    let lines = secret.lines().map(str::trim).filter(|l| l.chars().count() >= LINE && !l.starts_with("-----") && l.contains(char::is_alphanumeric));
    for plain in [secret, secret.trim_end_matches(['\r', '\n'])].into_iter().chain(lines) {
        out.push(plain.to_string());
        let quoted = serde_json::Value::from(plain).to_string();
        let json = &quoted[1..quoted.len() - 1];
        // Python and PHP escape everything outside ASCII, Go these three, and PHP slashes too.
        let ascii = json.chars().map(|c| if c.is_ascii() { c.to_string() } else { c.encode_utf16(&mut [0; 2]).iter().map(|u| format!("\\u{u:04x}")).collect() }).collect::<String>();
        let go = json.replace('&', "\\u0026").replace('<', "\\u003c").replace('>', "\\u003e");
        for j in [json.to_string(), ascii, go] {
            out.push(j.replace('/', "\\/"));
            out.push(j);
        }
    }
    out
}

/// `text` with every one of `secrets` in it replaced.
pub fn mask(text: &[u8], secrets: &[String]) -> Vec<u8> {
    let mut m = Mask::new(secrets);
    let mut out = m.push(text);
    out.extend(m.finish());
    out
}

/// Replaces secrets with `[secret]` in output that comes in pieces, keeping back only an end that a secret may start
/// with. Secrets that overlap or touch inside each other become one `[secret]`, so no end of either shows.
struct Mask {
    /// By their first byte, sorted.
    secrets: Vec<Vec<Vec<u8>>>,
    /// What isn't decided yet: the start of some secret.
    held: Vec<u8>,
    /// How much of `held` is the end of a secret already replaced.
    covered: usize,
    /// How much of `held` was shown when nothing followed it (`idle`).
    shown: usize,
}

impl Mask {
    fn new(secrets: &[String]) -> Self {
        let mut by = vec![Vec::<Vec<u8>>::new(); 256];
        for s in secrets.iter().map(|s| s.as_bytes()).filter(|s| s.len() >= SHORTEST) {
            by[s[0] as usize].push(s.to_vec());
        }
        for same in &mut by {
            same.sort_unstable();
            same.dedup();
        }
        Self { secrets: by, held: vec![], covered: 0, shown: 0 }
    }

    /// What may be shown now that `more` came.
    fn push(&mut self, more: &[u8]) -> Vec<u8> {
        self.held.extend_from_slice(more);
        self.scan(false)
    }

    /// The rest, once the output ended.
    fn finish(&mut self) -> Vec<u8> {
        self.scan(true)
    }

    fn scan(&mut self, ended: bool) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.held.len());
        let mut at = 0;
        'bytes: while at < self.held.len() {
            let rest = &self.held[at..];
            let mut hit = 0;
            // Those that start with the first `n` bytes of `rest`: many when a long value's lines start alike. The
            // limit is for one that repeats itself, where the whole comparison below is quicker.
            let (mut same, mut n) = (&self.secrets[rest[0] as usize][..], 1);
            while same.len() > 8 && n < 256 {
                if same[0].len() == n {
                    hit = n;
                    same = &same[1..];
                }
                let Some(b) = rest.get(n) else { break };
                same = &same[same.partition_point(|s| s[n] < *b)..same.partition_point(|s| s[n] <= *b)];
                n += 1;
            }
            for s in same {
                if rest.starts_with(s) {
                    hit = hit.max(s.len());
                } else if !ended && s.starts_with(rest) {
                    break 'bytes;
                }
            }
            if hit > 0 {
                if at >= self.covered {
                    out.extend_from_slice(b"[secret]");
                }
                self.covered = self.covered.max(at + hit);
            } else if at >= self.covered && at >= self.shown {
                out.push(rest[0]);
            }
            at += 1;
        }
        self.held.drain(..at);
        self.covered = self.covered.saturating_sub(at);
        self.shown = self.shown.saturating_sub(at);
        out
    }

    /// Whether something short is held that `idle` would show.
    fn waiting(&self) -> bool {
        self.held.len() < SHORTEST && self.held.len() > self.shown.max(self.covered)
    }

    /// Nothing came for a while: a prompt may end like a secret starts, so show an end of up to 3 characters. It stays
    /// held as well, so a secret it does start is still replaced from there on. A longer one keeps waiting.
    fn idle(&mut self) -> Vec<u8> {
        if !self.waiting() {
            return vec![];
        }
        let out = self.held[self.shown.max(self.covered)..].to_vec();
        self.shown = self.held.len();
        out
    }
}

/// Write and flush all of `b`, waiting for room where the output doesn't by itself (a pipe that node made non-blocking).
fn write(to: &mut impl Write, mut b: &[u8]) -> std::io::Result<()> {
    use std::io::ErrorKind;
    loop {
        match if b.is_empty() { to.flush().map(|_| 0) } else { to.write(b) } {
            Ok(_) if b.is_empty() => return Ok(()),
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(n) => b = &b[n..],
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => return Err(e),
        }
    }
}

/// Pass a command's output on until it ends, with the secrets replaced. A reader gone (`| head -1`) ends it too, and
/// closes the command's side, as it would be without us. Any other error (a full disk) loses that piece but not the
/// command, and is given at the end.
fn pass(mut from: impl Read + Send + 'static, mut to: impl Write, mut mask: Mask) -> std::io::Result<()> {
    let (tx, rx) = sync_channel::<Vec<u8>>(4);
    std::thread::spawn(move || {
        let mut b = vec![0; 64 << 10];
        loop {
            match from.read(&mut b) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Ok(n) if n > 0 && tx.send(b[..n].to_vec()).is_ok() => {}
                _ => break,
            }
        }
    });
    let mut failed = Ok(());
    loop {
        let next = if mask.waiting() { rx.recv_timeout(WAIT) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
        let ended = matches!(next, Err(RecvTimeoutError::Disconnected));
        let out = match next {
            Ok(more) => mask.push(&more),
            Err(RecvTimeoutError::Timeout) => mask.idle(),
            Err(RecvTimeoutError::Disconnected) => mask.finish(),
        };
        if !out.is_empty() {
            match write(&mut to, &out) {
                Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => return Ok(()),
                r => failed = failed.and(r),
            }
        }
        if ended {
            return failed;
        }
    }
}

/// Run a command with `secrets` hidden in its output wherever that isn't a terminal, and give its exit code. With
/// nothing to hide the command gets our own output, and on Unix our place.
pub fn run(mut c: Command, secrets: &[String]) -> std::io::Result<i32> {
    let (out, err) = (!secrets.is_empty() && !std::io::stdout().is_terminal(), !secrets.is_empty() && !std::io::stderr().is_terminal());
    #[cfg(unix)]
    if !out && !err {
        return Err(std::os::unix::process::CommandExt::exec(&mut c));
    }
    let mut both = None;
    if out && err && one_file() {
        let (r, w) = std::io::pipe()?;
        c.stdout(w.try_clone()?).stderr(w);
        both = Some(r);
    } else {
        if out {
            c.stdout(Stdio::piped());
        }
        if err {
            c.stderr(Stdio::piped());
        }
    }
    let mut child = c.spawn()?;
    // It holds our copies of the pipe's writing end.
    drop(c);
    let signals = signals::Passed::to(&child);
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (status, passed) = std::thread::scope(|t| {
        let o = t.spawn(|| match (both, stdout) {
            (Some(r), _) => pass(r, std::io::stdout(), Mask::new(secrets)),
            (_, Some(r)) => pass(r, std::io::stdout(), Mask::new(secrets)),
            _ => Ok(()),
        });
        let e = t.spawn(|| stderr.map_or(Ok(()), |r| pass(r, std::io::stderr(), Mask::new(secrets))));
        let status = child.wait();
        drop(signals);
        (status, [o.join().expect("no panic"), e.join().expect("no panic")])
    });
    for p in passed {
        p.map_err(|e| std::io::Error::other(format!("writing the command's output: {e}")))?;
    }
    let status = status?;
    #[cfg(unix)]
    if let Some(s) = std::os::unix::process::ExitStatusExt::signal(&status) {
        // End as the command did: a shell script stops at Ctrl+C only when what it ran died of it. Not with the signals
        // that dump core, since we hold secrets: those as a shell says them.
        if matches!(s, libc::SIGINT | libc::SIGTERM | libc::SIGHUP | libc::SIGPIPE) {
            unsafe {
                libc::signal(s, libc::SIG_DFL);
                libc::raise(s);
            }
        }
        return Ok(128 + s);
    }
    Ok(status.code().unwrap_or(1))
}

/// Whether both our outputs are one file or pipe (`2>&1`): the command gets one pipe too, so their order stays.
#[cfg(unix)]
fn one_file() -> bool {
    use std::os::fd::{AsFd, BorrowedFd};
    use std::os::unix::fs::MetadataExt;
    let id = |fd: BorrowedFd| fd.try_clone_to_owned().and_then(|f| std::fs::File::from(f).metadata()).ok().map(|m| (m.dev(), m.ino())).filter(|(_, ino)| *ino != 0);
    let out = id(std::io::stdout().as_fd());
    out.is_some() && out == id(std::io::stderr().as_fd())
}

#[cfg(not(unix))]
fn one_file() -> bool {
    false
}

/// While the command runs we outlive the signals that ask it to stop, or its last output would have nowhere to go.
#[cfg(unix)]
mod signals {
    use std::sync::atomic::{AtomicI32, Ordering};

    static CHILD: AtomicI32 = AtomicI32::new(0);

    /// Pass a signal sent to us on to the command. Ctrl+C and Ctrl+\ in its terminal reach it by themselves, and macOS
    /// doesn't tell them from another process's SIGINT and SIGQUIT, so in front of a terminal those count as its keys.
    extern "C" fn forward(signal: libc::c_int) {
        let child = CHILD.load(Ordering::SeqCst);
        if child > 0 && !(matches!(signal, libc::SIGINT | libc::SIGQUIT) && in_front()) {
            unsafe { libc::kill(child, signal) };
        }
    }

    /// Whether we (and the command, in our process group) are what the terminal's keys go to.
    fn in_front() -> bool {
        unsafe {
            let tty = libc::open(c"/dev/tty".as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOCTTY);
            if tty < 0 {
                return false;
            }
            let front = libc::tcgetpgrp(tty) == libc::getpgrp();
            libc::close(tty);
            front
        }
    }

    /// The signals passed on, and what they did before.
    pub struct Passed(Vec<(libc::c_int, libc::sigaction)>);

    impl Passed {
        pub fn to(child: &std::process::Child) -> Self {
            CHILD.store(child.id() as i32, Ordering::SeqCst);
            let mut old = vec![];
            for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT, libc::SIGUSR1, libc::SIGUSR2] {
                unsafe {
                    let mut was: libc::sigaction = std::mem::zeroed();
                    libc::sigaction(signal, std::ptr::null(), &mut was);
                    // Ignored (nohup): the command ignores it as well.
                    if was.sa_sigaction == libc::SIG_IGN {
                        continue;
                    }
                    let mut ours: libc::sigaction = std::mem::zeroed();
                    ours.sa_sigaction = forward as *const () as libc::sighandler_t;
                    ours.sa_flags = libc::SA_RESTART;
                    libc::sigaction(signal, &ours, std::ptr::null_mut());
                    old.push((signal, was));
                }
            }
            Self(old)
        }
    }

    impl Drop for Passed {
        fn drop(&mut self) {
            CHILD.store(0, Ordering::SeqCst);
            for (signal, was) in &self.0 {
                unsafe { libc::sigaction(*signal, was, std::ptr::null_mut()) };
            }
        }
    }
}

/// While the command runs, Ctrl+C is its own: the console sends it to both.
#[cfg(not(unix))]
mod signals {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

    pub struct Passed;

    impl Passed {
        pub fn to(_: &std::process::Child) -> Self {
            unsafe { SetConsoleCtrlHandler(None, 1) };
            Self
        }
    }

    impl Drop for Passed {
        fn drop(&mut self) {
            unsafe { SetConsoleCtrlHandler(None, 0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(secrets: &[(&str, &str)]) -> Vec<String> {
        secrets.iter().flat_map(|(s, u)| spellings(s, u)).collect()
    }

    #[test]
    fn hides_every_spelling() {
        let s = all(&[("hunter2-is-long", "alice"), ("s3cr:t", "")]);
        let text = "> Authorization: Basic YWxpY2U6aHVudGVyMi1pcy1sb25n\n> GET /?token=s3cr%3At HTTP/1.1\nhunter2-is-long s3cr:t aHVudGVyMi1pcy1sb25n.";
        assert_eq!(String::from_utf8(mask(text.as_bytes(), &s)).unwrap(), "> Authorization: Basic [secret]\n> GET /?token=[secret] HTTP/1.1\n[secret] [secret] [secret].");
    }

    /// Whatever the pieces, the output is the same, and ordinary bytes come through as they are.
    #[test]
    fn hides_across_pieces() {
        let s = all(&[("hunter2-is-long", "alice"), ("hunter2", "")]);
        let mut text = vec![0xff, 0, b'h', 0xfe, 0x80];
        text.extend(b"hunterhunter2-is-longhunter2-is-loYWxpY2U6aHVudGVyMi1pcy1sb25n hunt");
        let mut want = vec![0xff, 0, b'h', 0xfe, 0x80];
        want.extend(b"hunter[secret][secret]-is-lo[secret] hunt");
        for n in 1..=text.len() {
            let mut m = Mask::new(&s);
            let mut out: Vec<u8> = text.chunks(n).flat_map(|c| m.push(c)).collect();
            out.extend(m.finish());
            assert_eq!(out, want, "in pieces of {n}");
        }
    }

    #[test]
    fn overlapping_secrets_show_no_end() {
        let s: Vec<String> = ["abcdef", "defghi", "cdef"].map(String::from).into();
        assert_eq!(mask(b"xabcdefghiy abcdefabcdef", &s), b"x[secret]y [secret][secret]");
    }

    #[test]
    fn hides_what_tools_make_of_it() {
        let pem = format!("-----BEGIN KEY-----\n{}!/\n", "abc/".repeat(30));
        let s = all(&[(&pem, "bob")]);
        // As `echo` and `printf %s` pipe a secret into `base64` and `openssl base64`, whatever padding its length gives.
        let encoded = |secret: &str, width: usize| {
            use base64::Engine;
            let whole = base64::engine::general_purpose::STANDARD.encode(secret);
            whole.as_bytes().chunks(width).map(|l| format!("{}\n", std::str::from_utf8(l).unwrap())).collect::<String>()
        };
        for (n, width) in (4..200).flat_map(|n| [(n, 64), (n, 76)]) {
            let secret: String = "0123456789abcdef".chars().cycle().take(n).collect();
            for piped in [secret.clone(), format!("{secret}\n")] {
                let shown = String::from_utf8(mask(encoded(&piped, width).as_bytes(), &all(&[(&secret, "bob")]))).unwrap();
                assert!(shown.starts_with("[secret]") && shown.len() <= "[secret]\nCg==\n".len(), "{n} characters in lines of {width}: {shown}");
            }
        }
        assert_eq!(mask(pem.trim_end().as_bytes(), &s), b"[secret]");
        let s = all(&[("a/b!c?d", "")]);
        assert_eq!(mask(b"a%2Fb%21c%3Fd a%2fb%21c%3fd a%2Fb!c%3Fd a%2fb!c%3fd a/b%21c%3Fd", &s), b"[secret] [secret] [secret] [secret] [secret]");
        // As forms have it: Python, URLSearchParams.
        assert_eq!(mask(b"ab+c~d%21 ab+c%7Ed%21", &all(&[("ab c~d!", "")])), b"[secret] [secret]");
    }

    /// Windows' line ends, and a key shown line by line.
    #[test]
    fn hides_lines() {
        let line = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC".repeat(2);
        let pem = format!("-----BEGIN KEY-----\n{line}\n{line}\nshort==\n-----END KEY-----\n");
        let s = all(&[(&pem, "")]);
        assert_eq!(mask(pem.replace('\n', "\r\n").as_bytes(), &s), b"[secret]");
        assert_eq!(mask(pem.as_bytes(), &all(&[(&pem.replace('\n', "\r\n"), "")])), b"[secret]");
        let base64 = |end: &str| {
            use base64::Engine;
            let whole = base64::engine::general_purpose::STANDARD.encode(&pem);
            whole.as_bytes().chunks(76).map(|l| std::str::from_utf8(l).unwrap()).collect::<Vec<_>>().join(end)
        };
        assert_eq!(mask(base64("\r\n").as_bytes(), &s), b"[secret]");
        assert_eq!(mask(format!("app | -----BEGIN KEY-----\napp | {line}\napp | x").as_bytes(), &s), b"app | -----BEGIN KEY-----\napp | [secret]\napp | x");
        assert_eq!(mask(pem.replace('\n', "\\n").as_bytes(), &s), b"[secret]");
        assert_eq!(mask(br#"{"k":"a\/b\"c"} {"k":"a/b\"c"}"#, &all(&[("a/b\"c", "")])), br#"{"k":"[secret]"} {"k":"[secret]"}"#);
        // Go's and Python's.
        assert_eq!(mask(br#"a7\u0026b\u003cc a7&b<c"#, &all(&[("a7&b<c", "")])), b"[secret] [secret]");
        assert_eq!(mask(br#"p\u00e4ss\ud83d\ude00"#, &all(&[("päss😀", "")])), b"[secret]");
        let rule = "#".repeat(LINE);
        assert_eq!(mask(rule.as_bytes(), &all(&[(&format!("{rule}\nkey: value"), "")])), rule.as_bytes());
    }

    /// Many secrets that start alike, one inside another too, are found as one by one, and as quickly as few.
    #[test]
    fn many_that_start_alike() {
        let s: Vec<String> = (0..3000).map(|i| format!("\"key {i}")).collect();
        for (n, text) in ["\"key 12", "\"key 2999", "\"key 29990", "\"key x", "\"key 1\"key 2", "\"key "].into_iter().enumerate() {
            let want = ["[secret]", "[secret]", "[secret]0", "\"key x", "[secret][secret]", "\"key "][n];
            for pieces in 1..=text.len() {
                let mut m = Mask::new(&s);
                let mut out: Vec<u8> = text.as_bytes().chunks(pieces).flat_map(|c| m.push(c)).collect();
                out.extend(m.finish());
                assert_eq!(String::from_utf8(out).unwrap(), want, "in pieces of {pieces}");
            }
        }
        // Against the same work with three secrets: a busy machine slows both down.
        let took = |s: &[String]| {
            let start = std::time::Instant::now();
            mask(&b"\"key x ".repeat(200_000), s);
            start.elapsed()
        };
        let (many, few) = (0..3).map(|_| (took(&s), took(&s[..3]))).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1))).unwrap();
        assert!(many < few * 100, "{many:?}, and {few:?} with three secrets");
    }

    /// An output that is full for a moment loses no more than it must, and one that doesn't wait loses nothing.
    #[test]
    fn output_errors_dont_end_it() {
        struct Out(std::sync::Arc<std::sync::Mutex<Vec<u8>>>, Vec<std::io::ErrorKind>);
        impl Write for Out {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                match self.1.pop() {
                    Some(e) => Err(e.into()),
                    None => {
                        self.0.lock().unwrap().push(b[0]);
                        Ok(1)
                    }
                }
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        use std::io::ErrorKind::*;
        let got = |errors: &[std::io::ErrorKind]| {
            let shown = std::sync::Arc::default();
            // Two reads: "one " and "two".
            let r = pass((&b"one "[..]).chain(&b"two"[..]), Out(std::sync::Arc::clone(&shown), errors.to_vec()), Mask::new(&[]));
            (r.map_err(|e| e.kind()), String::from_utf8(shown.lock().unwrap().clone()).unwrap())
        };
        assert_eq!(got(&[WouldBlock, Interrupted, WouldBlock]), (Ok(()), "one two".into()));
        assert_eq!(got(&[StorageFull]), (Err(StorageFull), "two".into()));
        assert_eq!(got(&[BrokenPipe]), (Ok(()), "".into()));
    }

    #[test]
    fn short_ones_stay() {
        assert_eq!(mask(b"pin 123 abc", &["123".into(), "".into()]), b"pin 123 abc");
    }

    /// A prompt that ends as a secret starts shows after a moment; the secret is still caught from there.
    #[test]
    fn a_short_end_waits_only_a_moment() {
        let s = vec!["> secret".to_string()];
        let mut m = Mask::new(&s);
        assert_eq!(m.push(b"name> "), b"name");
        assert!(m.waiting());
        assert_eq!(m.idle(), b"> ");
        assert!(!m.waiting() && m.idle().is_empty());
        assert_eq!(m.push(b"sec"), b"");
        assert!(!m.waiting() && m.idle().is_empty(), "4 characters or more of a secret keep waiting");
        assert_eq!(m.push(b"ret> x"), b"[secret]> x");
        let mut m = Mask::new(&s);
        assert_eq!([m.push(b"> "), m.idle(), m.push(b"no")].concat(), b"> no");
    }
}

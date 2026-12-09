//! The local channel to the Plaintext desktop app (DESIGN "Unlocking through the desktop app"): questions and answers
//! in native messaging's framing (a native-endian u32 length, then JSON). The browser's host (src/main.rs) relays the
//! extension's messages over it, and the CLI asks the app directly.
//!
//! On Windows the app listens on a named pipe only this Windows user may open, named after the user's SID, and a
//! client talks only to a pipe whose server runs as this user: another user who created the name first gets nothing.
//! Elsewhere it's a socket in this user's private runtime folder.

use std::io::{self, Read, Write};

/// What every side calls the host: its manifests' file name and `name`, and the pipe's name.
pub const HOST: &str = "com.borodutch.plaintext";
/// Browsers take at most 1 MB from a host in one message.
pub const MAX_REPLY: usize = 1024 * 1024;
/// The app's limit for a question.
pub const MAX_ASK: usize = 64 * 1024;

pub fn read_frame(r: &mut impl Read, max: usize) -> Option<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).ok()?;
    let len = u32::from_ne_bytes(len) as usize;
    if len > max {
        return None;
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).ok()?;
    Some(body)
}

pub fn write_frame(w: &mut impl Write, body: &[u8]) -> io::Result<()> {
    let mut out = (body.len() as u32).to_ne_bytes().to_vec();
    out.extend_from_slice(body);
    // One write: a pipe message isn't split.
    w.write_all(&out)?;
    w.flush()
}

/// An open connection to the running app.
pub struct App(Conn);

#[cfg(windows)]
type Conn = std::fs::File;
#[cfg(unix)]
type Conn = std::os::unix::net::UnixStream;

impl App {
    /// Connect to the app running for this user. An error when it isn't running (or, on Windows, when the pipe's
    /// server isn't this user's).
    pub fn connect() -> io::Result<App> {
        conn().map(App)
    }

    /// Send a question. False when it couldn't be sent (the app quit since), so it's safe to send again elsewhere.
    pub fn send(&mut self, msg: &[u8]) -> bool {
        write_frame(&mut self.0, msg).is_ok()
    }

    /// The answer to the question just sent, or None if the app didn't give one.
    pub fn answer(&mut self) -> Option<Vec<u8>> {
        read_frame(&mut self.0, MAX_REPLY)
    }

    /// Send a question and read its answer.
    pub fn ask(&mut self, msg: &[u8]) -> Option<Vec<u8>> {
        if !self.send(msg) {
            return None;
        }
        self.answer()
    }
}

/// `{"error": {"name", "message"}}`, the shape every error takes on the channel.
pub fn error(name: &str, text: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({ "error": { "name": name, "message": text } })).unwrap_or_default()
}

/// Where the app listens: on Linux `$XDG_RUNTIME_DIR/plaintext-desktop/native.sock`, as the Linux app's
/// `store::runtime_dir` makes it; on the Mac, in the container of the Team-ID-prefixed app group (no provisioning
/// profile needed, so a bare host binary may claim it too), the one folder the sandboxed Mac app, this host and the CLI
/// all reach (DESIGN "Unlocking through the desktop app").
/// `PLAINTEXT_APP_SOCKET` names another one (tests' stand-in apps), which must pass the same check.
#[cfg(unix)]
fn socket_path() -> std::path::PathBuf {
    use std::path::PathBuf;
    let var = |v: &str| std::env::var_os(v).map(PathBuf::from).filter(|p| p.is_absolute());
    if let Some(p) = var("PLAINTEXT_APP_SOCKET") {
        return p;
    }
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    if cfg!(target_os = "macos") {
        // The account's home, not `$HOME`: a sandboxed copy of this host has its container there.
        return mac_home().unwrap_or_else(home).join("Library/Group Containers/ACWP4F58HZ.com.borodutch.plaintext/native.sock");
    }
    var("XDG_RUNTIME_DIR").or_else(|| var("XDG_CACHE_HOME")).unwrap_or_else(|| home().join(".cache")).join("plaintext-desktop/native.sock")
}

/// This user's home folder from the user database.
#[cfg(unix)]
fn mac_home() -> Option<std::path::PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: getpwuid_r writes only into `pw` and `buf`, which outlive the read of `pw_dir` (a pointer into `buf`).
    unsafe {
        let mut pw: libc::passwd = std::mem::zeroed();
        let mut buf = vec![0 as libc::c_char; 4096];
        let mut out = std::ptr::null_mut();
        if libc::getpwuid_r(libc::getuid(), &mut pw, buf.as_mut_ptr(), buf.len(), &mut out) != 0 || out.is_null() || pw.pw_dir.is_null() {
            return None;
        }
        Some(std::ffi::OsStr::from_bytes(std::ffi::CStr::from_ptr(pw.pw_dir).to_bytes()).into())
    }
}

/// The socket and its folder are this user's, and nobody else can write in the folder: otherwise another local user
/// who made the folder first (a runtime folder that isn't `/run/user/UID`, say a cache in `/tmp`) could listen in the
/// app's place, read every question's pairing secret and answer pairing, fills and passkeys itself.
#[cfg(unix)]
fn ours(path: &std::path::Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: getuid can't fail and touches no memory.
    let me = unsafe { libc::getuid() };
    let dir = path.parent().unwrap_or(path);
    let (sock, folder) = (std::fs::symlink_metadata(path)?, std::fs::symlink_metadata(dir)?);
    if sock.uid() != me || folder.uid() != me || !folder.is_dir() || folder.mode() & 0o022 != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("{} isn't this user's own", path.display())));
    }
    Ok(())
}

/// The uid of the process at the other end of a connected Unix socket.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn peer_uid(s: &std::os::unix::net::UnixStream) -> io::Result<libc::uid_t> {
    use std::os::fd::AsRawFd;
    // SAFETY: getsockopt writes at most `len` bytes into `cred`, a ucred on the stack.
    unsafe {
        let mut cred: libc::ucred = std::mem::zeroed();
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        if libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&mut cred as *mut libc::ucred).cast(), &mut len) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(cred.uid)
    }
}

/// The uid of the process at the other end of a connected Unix socket.
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn peer_uid(s: &std::os::unix::net::UnixStream) -> io::Result<libc::uid_t> {
    use std::os::fd::AsRawFd;
    // SAFETY: getpeereid writes only into the two ids on the stack.
    unsafe {
        let (mut uid, mut gid) = (0, 0);
        if libc::getpeereid(s.as_raw_fd(), &mut uid, &mut gid) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(uid)
    }
}

#[cfg(unix)]
fn conn() -> io::Result<Conn> {
    let path = socket_path();
    ours(&path)?;
    let s = std::os::unix::net::UnixStream::connect(path)?;
    // The folders above the socket's aren't checked, so a swap between the check and the connect stays possible:
    // what answered must run as this user too, as the Windows pipe's server must have this user's SID.
    // SAFETY: getuid can't fail and touches no memory.
    if peer_uid(&s)? != unsafe { libc::getuid() } {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the Plaintext app's socket is served by another user"));
    }
    // An app that stopped answering doesn't hold a host or the CLI forever. Longer than the most a question waits
    // there: its turn, an unlock and a prompt or two, 2 minutes each.
    s.set_read_timeout(Some(std::time::Duration::from_secs(15 * 60)))?;
    Ok(s)
}

#[cfg(windows)]
fn conn() -> io::Result<Conn> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    let me = win::User::current()?;
    let path = format!(r"\\.\pipe\{HOST}-{}", me.sid_string()?);
    // Busy: every instance is talking to another client this moment; the app makes the next one right away.
    let mut tries = 0;
    let file = loop {
        // Identification only: the server may check who's asking but can't act as this user.
        match std::fs::OpenOptions::new().read(true).write(true).security_qos_flags(windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION).open(&path) {
            Err(e) if e.raw_os_error() == Some(windows_sys::Win32::Foundation::ERROR_PIPE_BUSY as i32) && tries < 50 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            r => break r?,
        }
    };
    if !win::server_is(file.as_raw_handle(), &me) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the Plaintext app's pipe belongs to another Windows user"));
    }
    Ok(file)
}

#[cfg(windows)]
mod win {
    use std::io;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};

    /// A process's user: its token's TOKEN_USER, kept in a u64 buffer for the SID's alignment.
    pub struct User(Vec<u64>);

    impl User {
        pub fn current() -> io::Result<User> {
            // SAFETY: the current process's pseudo-handle needs no closing.
            of(unsafe { GetCurrentProcess() })
        }

        fn sid(&self) -> *mut core::ffi::c_void {
            // SAFETY: the buffer holds a TOKEN_USER that GetTokenInformation filled.
            unsafe { (*(self.0.as_ptr() as *const TOKEN_USER)).User.Sid }
        }

        /// `S-1-5-21-…`
        pub fn sid_string(&self) -> io::Result<String> {
            let mut s: *mut u16 = std::ptr::null_mut();
            // SAFETY: a valid SID in; LocalFree frees what it allocated.
            unsafe {
                if ConvertSidToStringSidW(self.sid(), &mut s) == 0 {
                    return Err(io::Error::last_os_error());
                }
                let len = (0..).take_while(|&i| *s.add(i) != 0).count();
                let out = String::from_utf16_lossy(std::slice::from_raw_parts(s, len));
                LocalFree(s as _);
                Ok(out)
            }
        }
    }

    fn of(process: HANDLE) -> io::Result<User> {
        // SAFETY: plain Win32 calls on handles opened here, each closed once; the buffer is sized by the first call.
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut len = 0u32;
            GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut len);
            let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
            let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr() as _, len, &mut len);
            CloseHandle(token);
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(User(buf))
        }
    }

    /// The pipe's server process runs as `me`.
    pub fn server_is(pipe: std::os::windows::io::RawHandle, me: &User) -> bool {
        // SAFETY: the pipe handle is open for the call; the process handle is closed once.
        unsafe {
            let mut pid = 0u32;
            if GetNamedPipeServerProcessId(pipe as HANDLE, &mut pid) == 0 {
                return false;
            }
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() {
                return false;
            }
            let them = of(p);
            CloseHandle(p);
            them.is_ok_and(|u| EqualSid(u.sid(), me.sid()) != 0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn only_our_own_socket() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("plaintext-host-ours-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("native.sock");
        let _ = std::fs::remove_file(&sock);
        let _listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(ours(&sock).is_ok());
        // What answers there runs as this user.
        let s = std::os::unix::net::UnixStream::connect(&sock).unwrap();
        assert_eq!(peer_uid(&s).unwrap(), unsafe { libc::getuid() });
        // A folder others can write in: someone could put their own socket there.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(ours(&sock).is_err());
        // Not a socket of ours at all.
        assert!(ours(std::path::Path::new("/")).is_err() || unsafe { libc::getuid() } == 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn frames_round_trip() {
        let mut buf = vec![];
        write_frame(&mut buf, br#"{"action":"status"}"#).unwrap();
        write_frame(&mut buf, b"{}").unwrap();
        let mut r = &buf[..];
        assert_eq!(read_frame(&mut r, 100).unwrap(), br#"{"action":"status"}"#);
        assert_eq!(read_frame(&mut r, 100).unwrap(), b"{}");
        assert!(read_frame(&mut r, 100).is_none());
        // Over the limit: not read.
        let mut buf = vec![];
        write_frame(&mut buf, &[b' '; 10]).unwrap();
        assert!(read_frame(&mut &buf[..], 9).is_none());
    }
}

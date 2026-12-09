//! Unlocking with a security key (FIDO2 hmac-secret) instead of typing the
//! password, on a computer that's already signed in. See DESIGN.md, "Security
//! keys": the key never stands in for the Secret Key or for the password on a
//! new device, and the server learns nothing secret from it.

use plaintext_client::plaintext_core::Account;
use plaintext_client::plaintext_core::api::{Assertion, B64, SigninKeyAction};
use plaintext_client::plaintext_core::crypto::{
    Derived, Id, client_data, derive, open_for_security_key, random, rp_id, seal_for_security_key, server_host, signin_key_add_challenge,
};
use plaintext_client::{Error, Session, SignIn, Transport, now, now_ms};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::state::{self, Config, Res, S};

/// A prompt at the terminal (the key's PIN, the password).
pub type Ask<'a> = &'a mut dyn FnMut(&str) -> Res<Zeroizing<String>>;

/// One account's security keys on this computer, kept in the keychain.
#[derive(Serialize, Deserialize, Default)]
pub struct Keys {
    /// The hmac-secret salt: random, one per computer and account.
    salt: String,
    account_id: String,
    pub keys: Vec<Enrolled>,
}

#[derive(Serialize, Deserialize)]
pub struct Enrolled {
    pub name: String,
    cred: String,
    /// The server session sealed in this copy, so removing the key can end it.
    pub session: String,
    sealed: String,
    pub added: u64,
}

impl Keys {
    fn creds(&self) -> Res<Vec<Vec<u8>>> {
        Ok(self.keys.iter().map(|k| hex::decode(&k.cred)).collect::<Result<_, _>>()?)
    }
    fn salt(&self) -> Res<[u8; 32]> {
        Ok(hex::decode(&self.salt)?.try_into().map_err(|_| "damaged security key list")?)
    }
    fn account_id(&self) -> Res<Id> {
        Ok(hex::decode(&self.account_id)?.try_into().map_err(|_| "damaged security key list")?)
    }
}

/// What unlocking needs from a security key. `Hid` talks to a real one over
/// USB; the tests use a software one.
///
/// The PIN is always required. A touch alone would let any process that can
/// fake a terminal, or talk to the key itself, unlock on a stray touch. CTAP 2.1
/// keys give a different output with user verification (the PIN, or an
/// enrolled finger on a key with a fingerprint reader) than without, so a touch
/// alone gets nothing useful from them; `add` refuses keys that give the same
/// one (CTAP 2.0). On Windows the system asks for the PIN itself (`pin_dialog`),
/// the output is taken only when the key reports user verification, and the
/// credential is made so the key never answers for it without the PIN.
pub trait Authenticator {
    /// The system asks for the PIN in a window of its own (Windows): the `pin`s
    /// passed are empty and nobody is asked at the terminal. The key can't be
    /// asked anything without a touch there, so `which` isn't used either:
    /// `secret` takes every credential and says which one answered. Nor is
    /// `secret_without_pin`: `create` makes credentials the key answers for
    /// only with the PIN (credProtect), and refuses a key that can't.
    fn pin_dialog(&self) -> bool {
        false
    }
    /// Whether the plugged-in key has a PIN. `unlock`: it must also do
    /// hmac-secret, which only unlocking needs (signing in doesn't).
    fn has_pin(&mut self, unlock: bool) -> Res<bool>;
    /// A new credential with hmac-secret, not stored on the key (a touch).
    fn create(&mut self, exclude: &[Vec<u8>], pin: &str) -> Res<Vec<u8>>;
    /// Which of `creds` the plugged-in key holds, without a touch.
    fn which(&mut self, creds: &[Vec<u8>]) -> Res<Vec<u8>>;
    /// The hmac-secret output for `salt` with the PIN (a touch), from whichever
    /// of `creds` the key holds: that credential and its output.
    fn secret(&mut self, creds: &[Vec<u8>], salt: &[u8; 32], pin: &str) -> Res<(Vec<u8>, Zeroizing<[u8; 32]>)>;
    /// The output without the PIN (a touch), or None if the key refuses to
    /// give one without it (alwaysUv).
    fn secret_without_pin(&mut self, cred: &[u8], salt: &[u8; 32]) -> Res<Option<Zeroizing<[u8; 32]>>>;

    /// For signing in (DESIGN "Signing in with a security key"): a new credential
    /// for `rp`, answering `client_data` (a touch, and the PIN if the key has one,
    /// which making a credential needs). Its authenticatorData.
    fn register(&mut self, rp: &str, client_data: &[u8], pin: Option<&str>) -> Res<Vec<u8>>;
    /// An answer to `client_data` by whichever of `creds` the key holds (a touch,
    /// and `pin` if given): the credential id, authenticatorData and signature.
    /// Signing in asks without the PIN; a key that wants it for every use
    /// (alwaysUv) fails with [NEEDS_PIN] and is asked again with it.
    fn assert(&mut self, rp: &str, creds: &[Vec<u8>], client_data: &[u8], pin: Option<&str>) -> Res<(Vec<u8>, Vec<u8>, Vec<u8>)>;
}

/// What `assert` fails with when the key wants its PIN even for a touch (alwaysUv).
pub const NEEDS_PIN: &str = "this security key wants its PIN for every use";

pub fn load(cfg: &Config) -> Res<Keys> {
    // Only "nothing stored" means no keys: a failed read mustn't let `add` overwrite the list.
    match state::entry(cfg, "security-keys")?.find()? {
        Some(raw) => Ok(serde_json::from_str(&raw).map_err(|_| "this computer's list of security keys is damaged; `plaintext key remove --all` clears it")?),
        None => Ok(Keys::default()),
    }
}

fn save(cfg: &Config, k: &Keys) -> Res<()> {
    let e = state::entry(cfg, "security-keys")?;
    if k.keys.is_empty() {
        return e.delete();
    }
    e.set(&serde_json::to_string(k)?)
}

/// Forget every security key of this account here (signing out).
pub fn clear(cfg: &Config) -> Res<()> {
    state::entry(cfg, "security-keys")?.delete()
}

fn password(cfg: &Config, ask: Ask) -> Res<Derived> {
    let sk = state::secret_key(cfg)?;
    Ok(derive(&ask(&format!("Password for {}: ", cfg.username))?, &sk))
}

/// A session of its own for a key's sealed copy, named after the key in
/// `plaintext sessions`. If the account needs a key to sign in, `auth` answers
/// (the same one: macOS opens a security key for one user at a time).
fn login(cfg: &Config, auth: &mut dyn Authenticator, ask: Ask, d: &Derived, name: &str) -> Res<(S, String)> {
    let s = sign_in(cfg, d, &format!("{} (security key: {name})", state::device()), auth, ask)?;
    match s.sessions().map(|l| l.into_iter().find(|x| x.current).map(|x| x.id)) {
        Ok(Some(id)) => Ok((s, id)),
        r => {
            let _ = state::http(&cfg.server).map(|h| h.send("POST", "/v1/logout", Some(&s.token), None));
            Err(r.err().map_or("the server didn't list the new session".into(), Into::into))
        }
    }
}

/// Seal `s` for a key and save it, ending `s` on the server if that fails.
fn keep(cfg: &Config, keys: &mut Keys, i: usize, s: &S, session: String, cred: &[u8], out: &[u8; 32]) -> Res<()> {
    keys.keys[i].session = session;
    keys.keys[i].sealed = hex::encode(seal_for_security_key(out, &s.account.id, cred, &s.account.account_key, &s.token));
    // ponytail: load, change, save with no lock, so an `add` and a renewal at the same
    // moment can drop one's change to the list (a person is behind both). Merge before saving if that bites.
    save(cfg, keys).inspect_err(|_| {
        let _ = s.end_own_session(&keys.keys[i].session);
    })
}

/// Add the plugged-in key: the password once (so an unlocked terminal alone
/// can't add someone else's key), the key's PIN, then three touches (two on Windows). Leaves this
/// terminal unlocked.
pub fn add(cfg: &Config, auth: &mut dyn Authenticator, name: &str, ask: Ask) -> Res<S> {
    let mut keys = load(cfg)?;
    if keys.keys.iter().any(|k| k.name == name) {
        return Err(format!("there's already a security key named {name} here; pick another name").into());
    }
    if keys.salt.is_empty() {
        keys.salt = hex::encode(random::<32>());
    }
    if !auth.has_pin(true)? {
        return Err("this security key has no PIN. Set one first (for a YubiKey: ykman fido access change-pin; or fido2-token -S), so that a touch alone can't unlock".into());
    }
    // Signed in before the PIN and touches, so a wrong password shows before the key
    // makes a credential; Ctrl-C in between leaves an unused session for its 30 days.
    let d = password(cfg, ask)?;
    let (s, session) = login(cfg, auth, ask, &d, name)?;
    let made = (|| -> Res<_> {
        let pin = match auth.pin_dialog() {
            true => {
                eprintln!("Windows asks for the security key's PIN in a window of its own.");
                Zeroizing::new(String::new())
            }
            false => ask("Security key PIN: ")?,
        };
        eprintln!("Touch your security key to add it.");
        let cred = auth.create(&keys.creds()?, &pin)?;
        eprintln!("Touch it once more.");
        let (_, out) = auth.secret(std::slice::from_ref(&cred), &keys.salt()?, &pin)?;
        if !auth.pin_dialog() {
            eprintln!("And once more, to check it needs the PIN.");
        }
        if !auth.pin_dialog() && auth.secret_without_pin(&cred, &keys.salt()?)?.is_some_and(|o| o == out) {
            return Err("this security key (an older FIDO2 one) gives the same secret without its PIN, so a touch alone would unlock; it can't be used here".into());
        }
        // Unlocking starts by asking, silently, which credential the key holds (not on
        // Windows, which can't). Last, so the no-PIN check above explains credProtect keys first.
        if !auth.pin_dialog()
            && auth.which(std::slice::from_ref(&cred)).map_err(|e| format!("checking that unlocking can find it: {e}"))? != cred {
            return Err("this security key won't say which credential it holds without a touch, which unlocking starts with; it can't be used here".into());
        }
        Ok((cred, out))
    })();
    let (cred, out) = match made {
        Ok(x) => x,
        Err(e) => {
            let _ = s.end_own_session(&session);
            return Err(e);
        }
    };
    keys.account_id = hex::encode(s.account.id);
    keys.keys.push(Enrolled { name: name.into(), cred: hex::encode(&cred), session: String::new(), sealed: String::new(), added: now() });
    let i = keys.keys.len() - 1;
    keep(cfg, &mut keys, i, &s, session, &cred, &out)?;
    // It's added either way; failing here mustn't make `add` look worth repeating.
    if let Err(e) = state::remember(cfg, &s, true) {
        eprintln!("plaintext: warning: added {name}, but couldn't unlock this terminal with it ({e}); `plaintext unlock` does");
    }
    Ok(s)
}

/// Unlock with whichever added key is plugged in: its PIN and a touch. If the
/// key's session has ended (30 days, or a password change), the password
/// renews it once, sealed with the same touch.
pub fn unlock(cfg: &Config, auth: &mut dyn Authenticator, ask: Ask) -> Res<S> {
    let mut keys = load(cfg)?;
    let find = |keys: &Keys, cred: &[u8]| keys.keys.iter().position(|k| k.cred == hex::encode(cred)).ok_or("the security key plugged in isn't set up to unlock this account here");
    let (cred, out) = if auth.pin_dialog() {
        auth.has_pin(true)?; // whether it can unlock here at all (a console, the Windows version)
        eprintln!("Type your security key's PIN in the window Windows opens and touch the key to unlock {}.", cfg.name());
        auth.secret(&keys.creds()?, &keys.salt()?, "")?
    } else {
        let cred = auth.which(&keys.creds()?)?;
        let pin = ask(&format!("PIN for security key {}: ", keys.keys[find(&keys, &cred)?].name))?;
        eprintln!("Touch your security key to unlock {}.", cfg.name());
        auth.secret(&[cred], &keys.salt()?, &pin)?
    };
    let i = find(&keys, &cred)?;
    let id = keys.account_id()?;
    let (account_key, token) = open_for_security_key(&out, &id, &cred, &hex::decode(&keys.keys[i].sealed)?)
        .map_err(|_| "this security key doesn't open its copy here; remove it (plaintext key remove) and add it again")?;
    let s = match Session::resume(state::http(&cfg.server)?, token.to_string(), Account { id, account_key }) {
        Err(Error::Server(401, _)) => {
            eprintln!("This key's session has ended (they last 30 days, and a password change ends them). Your password renews it.");
            let d = password(cfg, ask)?;
            let (s, session) = login(cfg, auth, ask, &d, &keys.keys[i].name)?;
            if s.account.id != id {
                let _ = s.end_own_session(&session);
                return Err("that password signs in to a different account".into());
            }
            keep(cfg, &mut keys, i, &s, session, &cred, &out)?;
            s
        }
        r => r?,
    };
    state::remember(cfg, &s, true)?;
    Ok(s)
}

/// Delete this computer's copy for a key. Returns it, so the caller can end
/// its server session.
pub fn remove(cfg: &Config, name: &str) -> Res<Enrolled> {
    let mut keys = load(cfg)?;
    let i = keys.keys.iter().position(|k| k.name == name).ok_or_else(|| format!("no security key named {name}; plaintext key ls lists them"))?;
    let e = keys.keys.remove(i);
    save(cfg, &keys)?;
    Ok(e)
}

// ---------- Signing in (DESIGN "Signing in with a security key") ----------

/// The origin a browser on this server's address would report, for clientDataJSON.
fn origin(cfg: &Config) -> String {
    let scheme = cfg.server.split_once("://").map_or("https".into(), |(s, _)| s.to_ascii_lowercase());
    format!("{scheme}://{}", server_host(&cfg.server))
}

/// Sign in with the password. If the account needs a security key and this
/// computer isn't trusted yet, the key plugged in answers (a touch); failing
/// that (or if the server refuses its answer), the approval page in a browser
/// or a recovery code. An account that refuses the page takes Enter to try the
/// key again, or a recovery code. The computer is then trusted, so it isn't
/// asked again, unless the page approved it (which can be phished).
pub fn sign_in(cfg: &Config, d: &Derived, device: &str, auth: &mut dyn Authenticator, ask: Ask) -> Res<S> {
    let trust = state::entry(cfg, "trust")?.find().unwrap_or_default();
    let mut p = match Session::sign_in(state::http(&cfg.server)?, d, device, trust.as_deref())? {
        SignIn::Done(s) => return Ok(s),
        SignIn::Key(p) => p,
    };
    let rp = p.rp_id();
    let creds: Vec<Vec<u8>> = p.needed.keys.iter().filter(|k| k.rp_id == rp).map(|k| k.id.0.clone()).collect();
    eprintln!("{} needs a security key to sign in on this computer. Touch it.", cfg.name());
    let cd = client_data("webauthn.get", &p.needed.challenge.0, &origin(cfg));
    let touch = |auth: &mut dyn Authenticator, ask: Ask| match creds.is_empty() {
        true => Err(format!("none of this account's security keys was added for {rp}").into()),
        false => match auth.assert(&rp, &creds, &cd, None) {
            Err(e) if e.to_string() == NEEDS_PIN => match ask("Security key PIN: ")? {
                pin if pin.is_empty() => Err(format!("{NEEDS_PIN}, and none was typed").into()),
                pin => auth.assert(&rp, &creds, &cd, Some(&pin)),
            },
            r => r,
        },
    };
    // The server finished but the account didn't load (the network): once more, without spending anything again.
    let again = |p: &mut plaintext_client::Pending<plaintext_client::Http>, r: Result<(S, String), Error>| match r {
        Err(Error::Network(_)) if p.signed_in() => p.finish(None, None),
        r => r,
    };
    // An account that refuses the approval page takes the key or a recovery code
    // here: Enter tries the key again (it may just have been unplugged), so a
    // one-time code isn't spent on that. Each has its own five tries. With no key
    // added for this server, trying again can't help.
    let retry = !creds.is_empty();
    let prompt = match (p.needed.direct_only, retry) {
        (true, true) => "This account doesn't take approvals on the page. Press Enter to try your security key again, or type a recovery code: ".to_string(),
        (true, false) => "This account doesn't take approvals on the page. Type a recovery code: ".to_string(),
        (false, _) => format!("Approve the sign-in at {}{} with your security key and press Enter, or type a recovery code: ", cfg.server, p.page()),
    };
    let (mut retries, mut tries) = (0, 0);
    let done = 'key: loop {
        let e = match touch(auth, ask) {
            // The server refusing the key's answer (its counter went back, say) leaves the same ways in as the key failing.
            Ok((id, auth_data, signature)) => {
                let r = p.finish(Some(Assertion { id: B64(id), client_data: B64(cd.clone()), auth_data: B64(auth_data), signature: B64(signature) }), None);
                match again(&mut p, r) {
                    Err(Error::Server(401, m)) if !m.contains("too long") && !p.signed_in() => m,
                    r => break r?,
                }
            }
            Err(e) => e.to_string(),
        };
        eprintln!("plaintext: {}", crate::clean(&e));
        loop {
            let a = ask(&prompt)?;
            let code = Some(a.trim()).filter(|c| !c.is_empty());
            if code.is_none() && p.needed.direct_only {
                if retries == 4 {
                    return Err("no recovery code was given and the security key didn't sign in".into());
                }
                retries += 1;
                if !retry {
                    eprintln!("plaintext: type one of your recovery codes");
                    continue;
                }
                eprintln!("Touch your security key.");
                continue 'key;
            }
            let r = p.finish(None, code);
            match again(&mut p, r) {
                Err(Error::Server(409 | 401 | 403, m)) if tries < 4 && !m.contains("too long") => {
                    tries += 1;
                    eprintln!("plaintext: {}", crate::clean(&m));
                }
                r => break 'key r?,
            }
        }
    };
    let (s, trust) = done;
    if trust.is_empty() {
        eprintln!("plaintext: approved on the page, so this computer will be asked for the key again next time");
    } else if let Err(e) = state::entry(cfg, "trust").and_then(|e| e.set(&trust)) {
        eprintln!("plaintext: couldn't remember that this computer signed in with a security key ({e}); it'll be asked for one again next time");
    }
    Ok(s)
}

/// Make the plugged-in key one that signing in to this account needs (on top of
/// the password): its PIN if it has one, and two touches. Returns new recovery
/// codes when it's the first.
pub fn add_for_sign_in(cfg: &Config, s: &S, auth: &mut dyn Authenticator, name: &str, ask: Ask) -> Res<Vec<String>> {
    let d = password(cfg, ask)?;
    let rp = rp_id(&server_host(&cfg.server));
    let pin = if !auth.pin_dialog() && auth.has_pin(false)? { Some(ask("Security key PIN: ")?) } else { None };
    eprintln!("Touch your security key to add it.");
    let registration = auth.register(&rp, &client_data("webauthn.create", &random::<32>(), &origin(cfg)), pin.as_deref().map(|p| p.as_str()))?;
    let ts = now_ms();
    let cd = client_data("webauthn.get", &signin_key_add_challenge(&d.account_id, ts), &origin(cfg));
    eprintln!("Touch it once more, to check it.");
    // Only the new credential: the key answers with it, which proves it holds it.
    let cred = cred_id(&registration).ok_or("the security key's answer is malformed")?;
    let (id, auth_data, signature) = auth.assert(&rp, &[cred], &cd, pin.as_deref().map(|p| p.as_str()))?;
    let proof = Assertion { id: B64(id), client_data: B64(cd), auth_data: B64(auth_data), signature: B64(signature) };
    let trust = state::entry(cfg, "trust")?.find().unwrap_or_default();
    let r = s.change_signin_keys(&d, ts, &SigninKeyAction::Add { name: name.into(), rp_id: rp, registration: B64(registration), proof, trust })?;
    // This computer just proved the key, so signing in here won't ask for it.
    if let Some(t) = r.trust
        && let Err(e) = state::entry(cfg, "trust").and_then(|e| e.set(&t))
    {
        eprintln!("plaintext: couldn't remember that this computer added a security key ({e}); it'll be asked for one at the next sign-in");
    }
    Ok(r.codes)
}

/// The credential id in a new credential's authenticatorData.
fn cred_id(a: &[u8]) -> Option<Vec<u8>> {
    let n = u16::from_be_bytes([*a.get(53)?, *a.get(54)?]) as usize;
    a.get(55..55 + n).map(<[u8]>::to_vec)
}

/// Stop a key being needed to sign in (the last one: none is needed any more),
/// or replace the recovery codes. Both need the password.
pub fn change_sign_in(cfg: &Config, s: &S, action: SigninKeyAction, ask: Ask) -> Res<Vec<String>> {
    Ok(s.change_signin_keys(&password(cfg, ask)?, now_ms(), &action)?.codes)
}

/// A USB security key, through `ctap-hid-fido2`, or on Windows through
/// webauthn.dll (`win`). Builds with neither say so instead.
#[derive(Default)]
pub struct Hid(#[cfg(fido)] Option<ctap_hid_fido2::FidoKeyHid>);

#[cfg(windows)]
mod win;

#[cfg(not(any(fido, windows)))]
impl Authenticator for Hid {
    fn has_pin(&mut self, _: bool) -> Res<bool> {
        Err(UNSUPPORTED.into())
    }
    fn create(&mut self, _: &[Vec<u8>], _: &str) -> Res<Vec<u8>> {
        Err(UNSUPPORTED.into())
    }
    fn which(&mut self, _: &[Vec<u8>]) -> Res<Vec<u8>> {
        Err(UNSUPPORTED.into())
    }
    fn secret(&mut self, _: &[Vec<u8>], _: &[u8; 32], _: &str) -> Res<(Vec<u8>, Zeroizing<[u8; 32]>)> {
        Err(UNSUPPORTED.into())
    }
    fn secret_without_pin(&mut self, _: &[u8], _: &[u8; 32]) -> Res<Option<Zeroizing<[u8; 32]>>> {
        Err(UNSUPPORTED.into())
    }
    fn register(&mut self, _: &str, _: &[u8], _: Option<&str>) -> Res<Vec<u8>> {
        Err(UNSUPPORTED.into())
    }
    fn assert(&mut self, _: &str, _: &[Vec<u8>], _: &[u8], _: Option<&str>) -> Res<(Vec<u8>, Vec<u8>, Vec<u8>)> {
        Err(UNSUPPORTED.into())
    }
}

#[cfg(not(any(fido, windows)))]
const UNSUPPORTED: &str = "plaintext can't use security keys on this system yet";

#[cfg(fido)]
mod hid {
    use super::*;
    use ctap_hid_fido2::fidokey::get_info::InfoOption;
    use ctap_hid_fido2::fidokey::{AssertionExtension as Gext, CredentialExtension as Mext, GetAssertionArgsBuilder, MakeCredentialArgsBuilder};
    use ctap_hid_fido2::{Cfg, FidoKeyHid, FidoKeyHidFactory, get_fidokey_devices};

    /// The relying party these credentials are made for: a name no web origin
    /// can claim, so no page can ask the key for this secret.
    const RP: &str = "plaintext:unlock";
    const NO_KEY: &str = "no security key is plugged in";
    #[cfg(target_os = "linux")]
    const ACCESS: &str = " On Linux your user needs access to /dev/hidraw*: systemd grants it to whoever is logged in at the computer, and on Arch the libfido2 package adds rules for other cases.";
    #[cfg(not(target_os = "linux"))]
    const ACCESS: &str = "";

    /// Every FIDO device plugged in that can be opened.
    fn devices() -> Res<Vec<FidoKeyHid>> {
        let cfg = Cfg { enable_keep_alive_msg: false, ..Cfg::init() };
        let found = get_fidokey_devices();
        if found.is_empty() {
            return Err(NO_KEY.into());
        }
        let (mut open, mut failed) = (Vec::new(), None);
        for d in found {
            match FidoKeyHidFactory::create_by_params(&[d.param], &cfg) {
                Ok(k) => open.push(k),
                Err(e) => failed = Some(e),
            }
        }
        match failed {
            Some(e) if open.is_empty() => Err(format!("can't open the security key ({e}).{ACCESS}").into()),
            _ => Ok(open),
        }
    }

    /// Turn the CTAP status codes people can cause into plain words.
    fn ctap(e: anyhow::Error) -> Box<dyn std::error::Error> {
        let s = e.to_string();
        let say = |m: &str| m.to_string().into();
        if s.contains("PIN_INVALID") {
            say("wrong security key PIN")
        } else if s.contains("PIN_REQUIRED") {
            say(NEEDS_PIN)
        } else if s.contains("PIN_NOT_SET") {
            say("this security key has no PIN; set one first (for a YubiKey: ykman fido access change-pin)")
        } else if s.contains("PIN_AUTH_INVALID") {
            say("the security key refused the PIN check; try again")
        } else if s.contains("PIN_AUTH_BLOCKED") {
            say("too many wrong PINs in a row; unplug the security key and plug it in again")
        } else if s.contains("PIN_BLOCKED") {
            say("the security key's PIN is blocked for good; only a reset, which erases the key, unblocks it")
        } else if s.contains("CREDENTIAL_EXCLUDED") {
            say("that security key is already set up here")
        } else if s.contains("TIMEOUT") {
            say("the security key wasn't touched in time")
        } else if s.contains("UV_BLOCKED") {
            say("the security key's fingerprint reader is blocked after too many tries; its PIN still works")
        } else if s.contains("UV_INVALID") {
            say("the security key didn't recognise the fingerprint; try again")
        } else if s.contains("OPERATION_DENIED") {
            say("the security key declined")
        } else if s.contains("KEEPALIVE_CANCEL") {
            say("cancelled at the security key")
        } else if s.contains("NO_CREDENTIALS") {
            say("the security key plugged in isn't set up to unlock this account here")
        } else {
            format!("security key: {s}").into()
        }
    }

    impl Hid {
        /// The one key plugged in (adding a key needs exactly one).
        fn one(&mut self) -> Res<&FidoKeyHid> {
            if self.0.is_none() {
                let mut d = devices()?;
                if d.len() > 1 {
                    return Err("more than one security key is plugged in; leave only the one to use".into());
                }
                self.0 = d.pop();
            }
            Ok(self.0.as_ref().expect("set above"))
        }
    }

    impl Hid {
        /// The one key plugged in, for making a credential: one held from an earlier step (a sign-in's
        /// PIN retry) only if it's still the only one. Not for `secret` after `which`, which may pick one of several.
        fn sole(&mut self) -> Res<&FidoKeyHid> {
            if self.0.is_some() && get_fidokey_devices().len() > 1 {
                self.0 = None;
            }
            self.one()
        }
    }

    impl Authenticator for Hid {
        fn has_pin(&mut self, unlock: bool) -> Res<bool> {
            let d = self.one()?;
            if unlock && !d.get_info().map_err(ctap)?.extensions.iter().any(|e| e == "hmac-secret") {
                return Err("this security key can't do hmac-secret, which unlocking needs (any FIDO2 key, such as a YubiKey 5, can)".into());
            }
            Ok(d.enable_info_option(&InfoOption::ClientPin).map_err(ctap)? == Some(true))
        }

        fn create(&mut self, exclude: &[Vec<u8>], pin: &str) -> Res<Vec<u8>> {
            let mut b = MakeCredentialArgsBuilder::new(RP, &random::<32>()).extensions(&[Mext::HmacSecret(Some(true))]).pin(pin);
            for c in exclude {
                b = b.exclude_authenticator(c);
            }
            Ok(self.sole()?.make_credential_with_args(&b.build()).map_err(ctap)?.credential_descriptor.id)
        }

        fn which(&mut self, creds: &[Vec<u8>]) -> Res<Vec<u8>> {
            // Ask every key plugged in, silently (no touch, no PIN), which credential it holds.
            // Let go of a key held from `add` first: macOS opens HID devices exclusively,
            // so enumerating while holding one can't open it again. (No test runs `Hid`.)
            self.0 = None;
            let mut other = None;
            for d in devices()? {
                let mut b = GetAssertionArgsBuilder::new(RP, &random::<32>()).without_pin_and_uv().without_up();
                for c in creds {
                    b = b.add_credential_id(c);
                }
                match d.get_assertion_with_args(&b.build()) {
                    Ok(a) => {
                        // A key may leave the credential out when there was only one to choose from.
                        let id = a.first().map(|a| a.credential_id.clone()).filter(|c| !c.is_empty()).or_else(|| (creds.len() == 1).then(|| creds[0].clone()));
                        if let Some(id) = id {
                            self.0 = Some(d);
                            return Ok(id);
                        }
                    }
                    Err(e) if e.to_string().contains("NO_CREDENTIALS") => {}
                    Err(e) => other = Some(e),
                }
            }
            Err(other.map_or_else(|| "the security key plugged in isn't set up to unlock this account here".into(), ctap))
        }

        fn secret(&mut self, creds: &[Vec<u8>], salt: &[u8; 32], pin: &str) -> Res<(Vec<u8>, Zeroizing<[u8; 32]>)> {
            // Asked after `which` (or `create`), so for the one it found.
            let [cred] = creds else { return Err("asked a security key about several credentials at once".into()) };
            let out = self.hmac(cred, salt, Some(pin))?.ok_or("the security key gave no hmac-secret output")?;
            Ok((cred.clone(), out))
        }

        fn secret_without_pin(&mut self, cred: &[u8], salt: &[u8; 32]) -> Res<Option<Zeroizing<[u8; 32]>>> {
            match self.hmac(cred, salt, None) {
                // alwaysUv: nothing at all without the PIN. (Not OPERATION_DENIED, which
                // a CTAP 2.0 key also gives when the touch is declined.)
                Err(e) if e.to_string().contains("PIN_REQUIRED") => Ok(None),
                Err(e) if e.to_string().contains("NO_CREDENTIALS") => {
                    Err("this security key hides the credential without its PIN (credProtect), so unlocking couldn't find it; it can't be used here".into())
                }
                Ok(None) => Err("the security key gave no hmac-secret output".into()),
                r => r.map_err(|e| ctap(anyhow::anyhow!(e.to_string()))),
            }
        }

        // The crate hashes what it's given as the challenge into clientDataHash, so
        // passing clientDataJSON itself gives what a browser would sign.
        fn register(&mut self, rp: &str, client_data: &[u8], pin: Option<&str>) -> Res<Vec<u8>> {
            let b = MakeCredentialArgsBuilder::new(rp, client_data);
            let b = match pin {
                Some(p) => b.pin(p),
                None => b.without_pin_and_uv(),
            };
            Ok(self.sole()?.make_credential_with_args(&b.build()).map_err(ctap)?.auth_data)
        }

        fn assert(&mut self, rp: &str, creds: &[Vec<u8>], client_data: &[u8], pin: Option<&str>) -> Res<(Vec<u8>, Vec<u8>, Vec<u8>)> {
            let b = GetAssertionArgsBuilder::new(rp, client_data);
            let mut b = match pin {
                Some(p) => b.pin(p),
                None => b.without_pin_and_uv(),
            };
            for c in creds {
                b = b.add_credential_id(c);
            }
            let args = b.build();
            // Whichever key is plugged in: with several, the first that holds one of them. With a PIN, only
            // the key held from `register` or the one that asked for it: another would spend a PIN try.
            let held = pin.and(self.0.take());
            self.0 = None;
            let keys = match held {
                Some(d) => vec![d],
                None if pin.is_some() => return Err("lost track of the security key that wants this PIN; try again".into()),
                None => devices()?,
            };
            let (mut err, mut wants_pin) = (None, vec![]);
            for d in keys {
                match d.get_assertion_with_args(&args) {
                    Ok(a) => {
                        let a = a.into_iter().next().ok_or("the security key gave no answer")?;
                        let id = Some(a.credential_id).filter(|c| !c.is_empty()).or_else(|| (creds.len() == 1).then(|| creds[0].clone())).ok_or("the security key didn't say which credential answered")?;
                        return Ok((id, a.auth_data, a.signature));
                    }
                    Err(e) if pin.is_none() && e.to_string().contains("PIN_REQUIRED") => wants_pin.push(d),
                    Err(e) => err = Some(e),
                }
            }
            // A key may say so before looking for the credential: with two, the PIN could go to the wrong one.
            if wants_pin.len() > 1 {
                return Err("more than one security key plugged in wants its PIN; leave only the one to use".into());
            }
            if let Some(d) = wants_pin.pop() {
                self.0 = Some(d);
                return Err(NEEDS_PIN.into());
            }
            Err(err.map_or_else(|| NO_KEY.into(), |e| {
                if e.to_string().contains("NO_CREDENTIALS") { "the security key plugged in isn't one this account signs in with".into() } else { ctap(e) }
            }))
        }
    }

    /// What people see for the CTAP errors they can cause, as the crate words them.
    #[test]
    fn ctap_errors_in_plain_words() {
        for (status, says) in [
            ("0x31 CTAP2_ERR_PIN_INVALID   PIN Invalid.", "wrong security key PIN"),
            ("0x34 CTAP2_ERR_PIN_AUTH_BLOCKED PIN authentication, pinAuth, blocked.Requires power recycle to reset.", "unplug"),
            ("0x32 CTAP2_ERR_PIN_BLOCKED PIN Blocked.", "blocked for good"),
            ("0x33 CTAP2_ERR_PIN_AUTH_INVALID PIN authentication, pinAuth, verification failed.", "refused the PIN check"),
            ("0x35 CTAP2_ERR_PIN_NOT_SET No PIN has been set.", "has no PIN"),
            ("0x36 CTAP2_ERR_PIN_REQUIRED  PIN is required for the selected operation.", NEEDS_PIN),
            ("0x19 CTAP2_ERR_CREDENTIAL_EXCLUDED   Valid credential found in the exclude list.", "already set up"),
            ("0x2F CTAP2_ERR_USER_ACTION_TIMEOUT   Timeout waiting for user interaction.", "touched in time"),
            ("0x27 CTAP2_ERR_OPERATION_DENIED  Not authorized for requested operation.", "declined"),
            ("0x2D CTAP2_ERR_KEEPALIVE_CANCEL  Pending keep alive was cancelled.", "cancelled"),
            ("0x2E CTAP2_ERR_NO_CREDENTIALS    No valid credentials provided.", "isn't set up"),
            ("0x3C CTAP2_ERR_UV_BLOCKED built-in user verification is disabled.", "fingerprint reader is blocked"),
            ("0x3F CTAP2_ERR_UV_INVALID built-in user verification unsuccessful. The platform should retry.", "didn't recognise"),
        ] {
            let got = ctap(anyhow::anyhow!(status)).to_string();
            assert!(got.contains(says), "{status}: {got}");
            assert!(!got.contains("CTAP2_ERR"), "{status}: {got}");
        }
        // Anything else is passed on as the key said it.
        assert!(ctap(anyhow::anyhow!("0x28 CTAP2_ERR_KEY_STORE_FULL")).to_string().starts_with("security key: "));
    }

    impl Hid {
        /// Unmapped CTAP errors, so `secret_without_pin` can tell a refusal apart.
        fn hmac(&mut self, cred: &[u8], salt: &[u8; 32], pin: Option<&str>) -> Res<Option<Zeroizing<[u8; 32]>>> {
            let b = GetAssertionArgsBuilder::new(RP, &random::<32>()).credential_id(cred).extensions(&[Gext::HmacSecret(Some(*salt))]);
            let b = match pin {
                Some(p) => b.pin(p),
                None => b.without_pin_and_uv(),
            };
            let a = match self.one()?.get_assertion_with_args(&b.build()) {
                Ok(a) => a,
                Err(e) if pin.is_none() => return Err(e.to_string().into()),
                Err(e) => return Err(ctap(e)),
            };
            Ok(a.iter()
                .flat_map(|a| &a.extensions)
                .find_map(|e| match e {
                    Gext::HmacSecret(Some(o)) => Some(Zeroizing::new(*o)),
                    _ => None,
                }))
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use plaintext_client::plaintext_core::crypto::hmac;

    /// A software authenticator: hmac-secret is HMAC(per-credential secret,
    /// salt), with another secret without the PIN, as CTAP 2.1 has it (one
    /// for both with `ctap20`).
    #[derive(Default)]
    pub struct Soft {
        pub pin: Option<String>,
        pub held: Vec<(Vec<u8>, [u8; 32])>,
        pub touches: usize,
        pub ctap20: bool,
        /// Gives nothing without the PIN (alwaysUv).
        pub always_uv: bool,
        /// Refuses the silent probe (`which`).
        pub no_probe: bool,
        /// Asks for its own PIN, as Windows does (`pin_dialog`): the PIN typed there is right.
        pub dialog: bool,
        /// Credentials for signing in, with the relying party each was made for.
        pub signin: Vec<(String, plaintext_server::SoftKey)>,
        /// How many sign-in touches fail before it answers, as if unplugged.
        pub unplugged: usize,
        /// The next sign-in answer carries a counter that went back (the server
        /// refuses it); the one after is right again.
        pub rewound: bool,
    }

    impl Authenticator for Soft {
        fn pin_dialog(&self) -> bool {
            self.dialog
        }
        fn has_pin(&mut self, _: bool) -> Res<bool> {
            Ok(self.pin.is_some())
        }
        fn create(&mut self, exclude: &[Vec<u8>], pin: &str) -> Res<Vec<u8>> {
            self.touches += 1;
            if !self.pin_ok(pin) {
                return Err("wrong security key PIN".into());
            }
            if self.dialog && self.ctap20 {
                return Err("this security key can't be made to need its PIN for every answer (credProtect)".into());
            }
            if self.held.iter().any(|(c, _)| exclude.contains(c)) {
                return Err("that security key is already set up here".into());
            }
            let cred = random::<16>().to_vec();
            self.held.push((cred.clone(), random()));
            Ok(cred)
        }
        fn which(&mut self, creds: &[Vec<u8>]) -> Res<Vec<u8>> {
            if self.no_probe || self.dialog {
                return Err("operation denied".into());
            }
            self.held.iter().map(|(c, _)| c).find(|c| creds.contains(c)).cloned().ok_or_else(|| "not set up here".into())
        }
        fn secret(&mut self, creds: &[Vec<u8>], salt: &[u8; 32], pin: &str) -> Res<(Vec<u8>, Zeroizing<[u8; 32]>)> {
            self.touches += 1;
            if !self.pin_ok(pin) {
                return Err("wrong security key PIN".into());
            }
            let cred = self.held.iter().map(|(c, _)| c).find(|c| creds.contains(c)).ok_or("not set up here")?.clone();
            let out = self.output(&cred, salt, !self.ctap20)?;
            Ok((cred, out))
        }
        fn secret_without_pin(&mut self, cred: &[u8], salt: &[u8; 32]) -> Res<Option<Zeroizing<[u8; 32]>>> {
            self.touches += 1;
            if self.always_uv {
                return Ok(None);
            }
            self.output(cred, salt, false).map(Some)
        }
        fn register(&mut self, rp: &str, cd: &[u8], pin: Option<&str>) -> Res<Vec<u8>> {
            Soft::register(self, rp, cd, pin)
        }
        fn assert(&mut self, rp: &str, creds: &[Vec<u8>], cd: &[u8], pin: Option<&str>) -> Res<(Vec<u8>, Vec<u8>, Vec<u8>)> {
            Soft::assert(self, rp, creds, cd, pin)
        }
    }

    impl Soft {
        fn pin_ok(&self, pin: &str) -> bool {
            self.pin.is_some() && (self.dialog || self.pin.as_deref() == Some(pin))
        }
        fn register(&mut self, rp: &str, _: &[u8], pin: Option<&str>) -> Res<Vec<u8>> {
            self.touches += 1;
            if !self.dialog && self.pin.as_deref() != pin {
                return Err("wrong security key PIN".into());
            }
            let k = plaintext_server::SoftKey::new();
            let a = k.register(rp);
            self.signin.push((rp.into(), k));
            Ok(a)
        }
        fn assert(&mut self, rp: &str, creds: &[Vec<u8>], client_data: &[u8], pin: Option<&str>) -> Res<(Vec<u8>, Vec<u8>, Vec<u8>)> {
            self.touches += 1;
            if self.unplugged > 0 {
                self.unplugged -= 1;
                return Err("no security key found".into());
            }
            if pin.is_some_and(|p| !self.pin_ok(p)) {
                return Err("wrong security key PIN".into());
            }
            if self.always_uv && pin.is_none() {
                return Err(NEEDS_PIN.into());
            }
            let (_, k) = self.signin.iter_mut().find(|(r, k)| r == rp && creds.contains(&k.id)).ok_or("the security key plugged in isn't one this account signs in with")?;
            let count = k.count;
            if std::mem::take(&mut self.rewound) {
                k.count = 0;
            }
            let a = k.sign(rp, client_data.to_vec());
            k.count = k.count.max(count);
            Ok((a.id.0, a.auth_data.0, a.signature.0))
        }
        fn output(&self, cred: &[u8], salt: &[u8; 32], uv: bool) -> Res<Zeroizing<[u8; 32]>> {
            let (_, r) = self.held.iter().find(|(c, _)| c == cred).ok_or("not set up here")?;
            Ok(Zeroizing::new(hmac(&[&r[..], &[uv as u8]].concat(), salt)))
        }
    }

    /// A server on a fresh database, as in the client's end-to-end tests.
    pub(crate) fn server() -> (String, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!("plaintext-cli-{}.db", hex::encode(random::<8>())));
        let db = plaintext_server::open_db(path.to_str().unwrap()).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            tokio::runtime::Runtime::new().unwrap().block_on(async move {
                let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(l.local_addr().unwrap()).unwrap();
                plaintext_server::serve(l, db, Default::default()).await.unwrap();
            });
        });
        (format!("http://{}", rx.recv().unwrap()), path)
    }

    /// The PLAINTEXT_HOME (with a file keychain) the tests share: the environment is
    /// set once, before a test reads it, so tests running at the same time agree on it.
    pub fn home() -> &'static std::path::Path {
        static HOME: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        HOME.get_or_init(|| {
            let home = std::env::temp_dir().join(format!("plaintext-cli-home-{}", hex::encode(random::<8>())));
            unsafe {
                std::env::set_var("PLAINTEXT_KEYCHAIN", "file");
                std::env::set_var("PLAINTEXT_HOME", &home);
            }
            home
        })
    }

    /// A key that wants its PIN for every use (alwaysUv) signs in too: the PIN is asked
    /// only when the key says so, once per touch, and a wrong one isn't taken.
    #[test]
    fn a_key_that_always_wants_its_pin_signs_in() {
        let _ = home();
        let (url, db) = server();
        let (sk, s) = Session::signup(state::http(&url).unwrap(), "carol", "carol pw", None, "test").unwrap();
        let first = s.unwrap();
        let cfg = Config { server: url, username: "carol".into() };
        state::save_secret_key(&cfg, &sk).unwrap();
        let asked = std::cell::RefCell::new(Vec::<String>::new());
        let mut ask = |m: &str| -> Res<Zeroizing<String>> {
            asked.borrow_mut().push(m.into());
            Ok(Zeroizing::new(if m.contains("PIN") { "1234" } else { "carol pw" }.into()))
        };
        let mut key = Soft { pin: Some("1234".into()), always_uv: true, ..Default::default() };
        add_for_sign_in(&cfg, &first, &mut key, "strict", &mut ask).unwrap();
        assert_eq!((key.touches, asked.take()), (2, vec!["Password for carol: ".to_string(), "Security key PIN: ".into()]));
        let d = derive("carol pw", &sk);
        state::entry(&cfg, "trust").unwrap().delete().unwrap();
        key.touches = 0;
        sign_in(&cfg, &d, "test", &mut key, &mut ask).unwrap();
        assert_eq!((key.touches, asked.take()), (2, vec!["Security key PIN: ".to_string()]));
        // A wrong PIN, or none, falls back to the page or a recovery code, as any failed touch does.
        for typed in ["0000", ""] {
            state::entry(&cfg, "trust").unwrap().delete().unwrap();
            key.touches = 0;
            let mut code = |m: &str| -> Res<Zeroizing<String>> {
                asked.borrow_mut().push(m.into());
                if m.contains("PIN") { Ok(Zeroizing::new(typed.into())) } else { Err("no code".into()) }
            };
            assert!(sign_in(&cfg, &d, "test", &mut key, &mut code).is_err());
            let prompts = asked.take();
            assert_eq!(prompts[0], "Security key PIN: ");
            assert!(prompts[1].contains("/v1/login/key#"), "{prompts:?}");
            assert_eq!(key.touches, if typed.is_empty() { 1 } else { 2 }, "no PIN typed: the key isn't asked again");
        }
        let _ = std::fs::remove_file(db);
    }

    #[test]
    fn a_touch_unlocks_instead_of_the_password() {
        let home = home();
        let (url, db) = server();
        let (sk, s) = Session::signup(state::http(&url).unwrap(), "alice", "correct horse", None, "test").unwrap();
        let first = s.unwrap();
        let cfg = Config { server: url, username: "alice".into() };
        state::save_secret_key(&cfg, &sk).unwrap();

        // Every prompt is recorded; the PIN and the password are answered.
        let asked = std::cell::RefCell::new(Vec::<String>::new());
        let mut ask = |m: &str| -> Res<Zeroizing<String>> {
            asked.borrow_mut().push(m.into());
            Ok(Zeroizing::new(if m.contains("PIN") { "1234" } else { "correct horse" }.into()))
        };
        // A key without a PIN would unlock on a touch alone; it's refused before anything else.
        assert!(add(&cfg, &mut Soft::default(), "nopin", &mut ask).err().unwrap().to_string().contains("no PIN"));
        assert!(asked.take().is_empty());
        let before = first.sessions().unwrap().len();
        // Neither is one whose output doesn't depend on the PIN.
        let mut old = Soft { pin: Some("1234".into()), ctap20: true, ..Default::default() };
        assert!(add(&cfg, &mut old, "old", &mut ask).err().unwrap().to_string().contains("same secret without its PIN"));
        assert_eq!(first.sessions().unwrap().len(), before, "and its session is ended");
        asked.take();
        let mut key = Soft { pin: Some("1234".into()), ..Default::default() };

        let s = add(&cfg, &mut key, "blue", &mut ask).unwrap();
        assert_eq!((key.touches, asked.take()), (3, vec!["Password for alice: ".to_string(), "Security key PIN: ".into()]));
        let listed = first.sessions().unwrap();
        assert!(listed.iter().any(|x| x.device.ends_with("(security key: blue)")), "its own session, named after the key");
        assert!(add(&cfg, &mut key, "blue", &mut ask).is_err(), "names are unique");
        assert!(add(&cfg, &mut key, "again", &mut ask).err().unwrap().to_string().contains("already set up"));
        assert_eq!(first.sessions().unwrap().len(), listed.len(), "a failed add ends the session it made");
        asked.take();

        // What the key gives without its PIN doesn't open the copy: everything rests on that.
        let stored = load(&cfg).unwrap();
        let (cred, sealed) = (hex::decode(&stored.keys[0].cred).unwrap(), hex::decode(&stored.keys[0].sealed).unwrap());
        let bare = key.secret_without_pin(&cred, &stored.salt().unwrap()).unwrap().unwrap();
        assert!(matches!(open_for_security_key(&bare, &s.account.id, &cred, &sealed), Err(plaintext_client::plaintext_core::Error::Tampered)));

        // A touch and the PIN unlock; no password.
        let u = unlock(&cfg, &mut key, &mut ask).unwrap();
        assert_eq!((u.username(), u.account.account_key[..] == s.account.account_key[..]), ("alice", true));
        assert_eq!(asked.take(), ["PIN for security key blue: "]);

        // Locking forgets the session here but leaves the key's copy working.
        state::forget(&cfg, false).unwrap();
        unlock(&cfg, &mut key, &mut ask).unwrap();
        assert_eq!(asked.take().len(), 1, "still just the PIN");

        // Another key, or the right key with the wrong PIN, opens nothing.
        assert!(unlock(&cfg, &mut Soft::default(), &mut ask).is_err());
        let mut wrong = |m: &str| -> Res<Zeroizing<String>> { Ok(Zeroizing::new(if m.contains("PIN") { "0000" } else { "correct horse" }.into())) };
        assert!(unlock(&cfg, &mut key, &mut wrong).is_err());
        // A copy sealed for another account doesn't open under this one's id.
        let mut moved = load(&cfg).unwrap();
        moved.account_id = hex::encode([9u8; 16]);
        save(&cfg, &moved).unwrap();
        assert!(unlock(&cfg, &mut key, &mut ask).err().unwrap().to_string().contains("doesn't open"));
        moved.account_id = hex::encode(s.account.id);
        save(&cfg, &moved).unwrap();
        asked.take();

        // This terminal's session id is worked out here as the server lists it. One
        // that can't be ended (already gone, offline) stays for `unkey` and `lock`.
        let blue = load(&cfg).unwrap().keys[0].session.clone();
        assert_eq!(state::stored_session(&cfg).as_ref(), Some(&blue));
        // Once the key's session has ended, the password renews it, once.
        first.end_session(&blue).unwrap();
        assert!(!state::end_sessions(&cfg, vec![blue.clone()]).unwrap());
        assert_eq!(state::stored_session(&cfg), Some(blue));
        unlock(&cfg, &mut key, &mut ask).unwrap();
        assert_eq!(asked.take(), ["PIN for security key blue: ", "Password for alice: "]);
        unlock(&cfg, &mut key, &mut ask).unwrap();
        assert_eq!(asked.take(), ["PIN for security key blue: "]);

        // A key that gives nothing without its PIN is fine too. Ending both keys'
        // sessions with this terminal's (red's, ended last) drops it here too.
        let mut shy = Soft { pin: Some("1234".into()), no_probe: true, ..Default::default() };
        let before = first.sessions().unwrap().len();
        assert!(add(&cfg, &mut shy, "shy", &mut ask).err().unwrap().to_string().contains("can find it"), "a key unlock couldn't find is refused");
        assert_eq!(first.sessions().unwrap().len(), before, "and its session is ended");
        let mut red = Soft { pin: Some("1234".into()), always_uv: true, ..Default::default() };
        add(&cfg, &mut red, "red", &mut ask).unwrap();
        asked.take();
        state::forget(&cfg, false).unwrap();
        unlock(&cfg, &mut red, &mut ask).unwrap();
        assert_eq!(asked.take(), ["PIN for security key red: "]);
        let mut ids: Vec<String> = load(&cfg).unwrap().keys.into_iter().map(|k| k.session).collect();
        ids.reverse(); // red's first: it's still ended last
        assert!(state::end_sessions(&cfg, ids.clone()).unwrap());
        assert!(first.sessions().unwrap().iter().all(|x| !ids.contains(&x.id)));
        assert!(state::entry(&cfg, "session").unwrap().get().is_err(), "this terminal's session was red's");

        // Removing deletes the copy.
        remove(&cfg, "blue").unwrap();
        remove(&cfg, "red").unwrap();
        assert!(load(&cfg).unwrap().keys.is_empty());
        assert!(unlock(&cfg, &mut key, &mut ask).is_err());
        clear(&cfg).unwrap();

        // A list that can't be read is an error, not "no keys" for `add` to
        // overwrite, and one that can't be deleted isn't reported as removed.
        let state::Store::File(p) = state::entry(&cfg, "security-keys").unwrap() else { unreachable!() };
        std::fs::create_dir_all(p.join("x")).unwrap();
        assert!(load(&cfg).is_err());
        assert!(add(&cfg, &mut key, "green", &mut ask).is_err());
        assert!(clear(&cfg).is_err());
        std::fs::remove_dir_all(&p).unwrap();

        // Where the system asks for the PIN itself (Windows): no PIN at the terminal and
        // no silent probe, so unlocking is one touch. A key that can't refuse answers
        // without its PIN (credProtect; CTAP 2.0) is refused.
        let mut win = Soft { pin: Some("1234".into()), dialog: true, ctap20: true, ..Default::default() };
        assert!(add(&cfg, &mut win, "win", &mut ask).err().unwrap().to_string().contains("credProtect"));
        (win.ctap20, win.touches) = (false, 0);
        asked.take();
        add(&cfg, &mut win, "win", &mut ask).unwrap();
        assert_eq!((win.touches, asked.take()), (2, vec!["Password for alice: ".to_string()]));
        state::forget(&cfg, false).unwrap();
        unlock(&cfg, &mut win, &mut ask).unwrap();
        assert_eq!((win.touches, asked.take().len()), (3, 0));
        assert!(unlock(&cfg, &mut Soft { pin: Some("1234".into()), dialog: true, ..Default::default() }, &mut ask).is_err(), "another key opens nothing");
        remove(&cfg, "win").unwrap();

        // Signing in with a key on top of the password (DESIGN "Signing in with a security key").
        let mut yubi = Soft { pin: Some("1234".into()), ..Default::default() };
        let codes = add_for_sign_in(&cfg, &first, &mut yubi, "yubi", &mut ask).unwrap();
        assert_eq!((codes.len(), yubi.touches), (10, 2));
        assert_eq!(asked.take(), ["Password for alice: ", "Security key PIN: "]);
        let d = derive("correct horse", &sk);
        // The computer that added it isn't asked for it.
        sign_in(&cfg, &d, "test", &mut Soft::default(), &mut ask).unwrap();
        // Another one: a touch, no PIN. Then it's remembered.
        state::entry(&cfg, "trust").unwrap().delete().unwrap();
        sign_in(&cfg, &d, "test", &mut yubi, &mut ask).unwrap();
        assert_eq!((yubi.touches, asked.take().len()), (3, 0));
        sign_in(&cfg, &d, "test", &mut Soft::default(), &mut ask).unwrap();
        // Adding an unlock key signs in too: on a trusted computer without the key,
        // on another with the same key that's being added.
        add(&cfg, &mut key, "blue", &mut ask).unwrap();
        state::entry(&cfg, "trust").unwrap().delete().unwrap();
        add(&cfg, &mut yubi, "yubi", &mut ask).unwrap();
        assert_eq!(yubi.touches, 3 + 1 + 3, "one touch to sign in, three to add");
        asked.take();
        // Without the key, a recovery code (the prompt also offers the approval page).
        state::entry(&cfg, "trust").unwrap().delete().unwrap();
        let left = std::cell::RefCell::new(codes.clone());
        let mut code = |m: &str| -> Res<Zeroizing<String>> {
            asked.borrow_mut().push(m.into());
            Ok(Zeroizing::new(left.borrow_mut().pop().unwrap()))
        };
        sign_in(&cfg, &d, "test", &mut Soft::default(), &mut code).unwrap();
        assert!(asked.take()[0].contains("/v1/login/key#"));
        // So does a key whose answer the server refuses: its counter went back.
        state::entry(&cfg, "trust").unwrap().delete().unwrap();
        let count = std::mem::take(&mut yubi.signin[0].1.count);
        sign_in(&cfg, &d, "test", &mut yubi, &mut code).unwrap();
        assert!(asked.take()[0].contains("/v1/login/key#"));
        yubi.signin[0].1.count = count;
        // With the page refused, only the key or a recovery code: Enter tries the key again.
        change_sign_in(&cfg, &first, SigninKeyAction::DirectOnly { on: true }, &mut ask).unwrap();
        state::entry(&cfg, "trust").unwrap().delete().unwrap();
        asked.take();
        let mut later = |m: &str| -> Res<Zeroizing<String>> {
            asked.borrow_mut().push(m.into());
            Ok(Zeroizing::new(if asked.borrow().len() == 1 { String::new() } else { codes[1].clone() }))
        };
        let mut other = Soft::default();
        sign_in(&cfg, &d, "test", &mut other, &mut later).unwrap();
        let prompts = asked.take();
        assert_eq!((prompts.len(), other.touches), (2, 2), "{prompts:?}");
        assert!(prompts.iter().all(|p| p.contains("recovery code") && p.contains("Enter") && !p.contains("/v1/login/key#")), "{prompts:?}");
        // Plugged back in, the key signs in on Enter and no code is spent.
        state::entry(&cfg, "trust").unwrap().delete().unwrap();
        let mut enter = |m: &str| -> Res<Zeroizing<String>> {
            asked.borrow_mut().push(m.into());
            Ok(Zeroizing::new(String::new()))
        };
        (yubi.touches, yubi.unplugged) = (0, 1);
        sign_in(&cfg, &d, "test", &mut yubi, &mut enter).unwrap();
        assert_eq!((asked.take().len(), yubi.touches), (1, 2));
        assert!(state::entry(&cfg, "trust").unwrap().find().unwrap_or_default().is_some(), "a touch earns trust");
        // So does a key whose answer the server refused (its counter went back) once it answers right; Enter never spends a code.
        state::entry(&cfg, "trust").unwrap().delete().unwrap();
        (yubi.touches, yubi.rewound) = (0, true);
        sign_in(&cfg, &d, "test", &mut yubi, &mut enter).unwrap();
        let prompts = asked.take();
        assert_eq!((prompts.len(), yubi.touches, yubi.rewound), (1, 2, false));
        assert!(prompts[0].contains("Enter") && !prompts[0].contains("/v1/login/key#"), "{prompts:?}");
        assert!(state::entry(&cfg, "trust").unwrap().find().unwrap_or_default().is_some(), "a touch earns trust");
        // Enter alone gives up after five tries in all, without a code.
        state::entry(&cfg, "trust").unwrap().delete().unwrap();
        let mut gone = Soft::default();
        assert!(sign_in(&cfg, &d, "test", &mut gone, &mut enter).err().unwrap().to_string().contains("no recovery code"));
        assert_eq!((asked.take().len(), gone.touches), (5, 5));
        // A spent code is refused, and Enter still tries the key after it.
        state::entry(&cfg, "trust").unwrap().delete().unwrap();
        let mut spent = |m: &str| -> Res<Zeroizing<String>> {
            asked.borrow_mut().push(m.into());
            Ok(Zeroizing::new(if asked.borrow().len() == 1 { codes[1].clone() } else { String::new() }))
        };
        (yubi.touches, yubi.unplugged) = (0, 1);
        sign_in(&cfg, &d, "test", &mut yubi, &mut spent).unwrap();
        assert_eq!((asked.take().len(), yubi.touches), (2, 2));
        // At an address none of the keys was added for, trying the key again can't help: only a code.
        let there = Config { server: cfg.server.replace("127.0.0.1", "localhost"), ..cfg.clone() };
        (yubi.touches, yubi.unplugged) = (0, 0);
        let mut fresh = |m: &str| -> Res<Zeroizing<String>> {
            asked.borrow_mut().push(m.into());
            Ok(Zeroizing::new(if asked.borrow().len() == 1 { String::new() } else { codes[2].clone() }))
        };
        sign_in(&there, &d, "test", &mut yubi, &mut fresh).unwrap();
        let prompts = asked.take();
        assert_eq!((prompts.len(), yubi.touches), (2, 0), "{prompts:?}");
        assert!(prompts.iter().all(|p| p.contains("recovery code") && !p.contains("Enter")), "{prompts:?}");
        // Removing the last key turns it off.
        let id = first.signin_keys().unwrap().keys[0].id.clone();
        change_sign_in(&cfg, &first, SigninKeyAction::Remove { id }, &mut ask).unwrap();
        state::entry(&cfg, "trust").unwrap().delete().unwrap();
        sign_in(&cfg, &d, "test", &mut Soft::default(), &mut ask).unwrap();

        // Neither is a session or Secret Key that can't be deleted, nor its account.
        state::save_config(&cfg).unwrap();
        for what in ["session", "secret-key"] {
            let state::Store::File(p) = state::entry(&cfg, what).unwrap() else { unreachable!() };
            let _ = std::fs::remove_file(&p);
            std::fs::create_dir_all(p.join("x")).unwrap();
            assert!(state::remove_account(&cfg).is_err(), "{what}");
            assert_eq!(state::load_accounts().unwrap().accounts.len(), 1, "{what}");
            if what == "session" {
                assert!(state::forget(&cfg, false).is_err());
            }
            std::fs::remove_dir_all(&p).unwrap();
        }
        // Removing the account revokes this computer's trust, so the key is asked again here
        // (DESIGN "Trusted devices"), even when the stored session doesn't carry it: one
        // from before the account had a sign-in key (an unlock key's, say).
        state::save_secret_key(&cfg, &sk).unwrap();
        let older = Session::login(state::http(&cfg.server).unwrap(), &d, "test").unwrap();
        add_for_sign_in(&cfg, &first, &mut yubi, "yubi", &mut ask).unwrap();
        let trust = state::entry(&cfg, "trust").unwrap().get().unwrap();
        state::remember(&cfg, &older, false).unwrap();
        state::remove_account(&cfg).unwrap();
        assert!(state::load_accounts().unwrap().accounts.is_empty());
        assert!(matches!(Session::sign_in(state::http(&cfg.server).unwrap(), &d, "test", Some(&trust)).unwrap(), SignIn::Key(_)));
        // Only what this test made: others save in `home` too.
        let _ = (std::fs::remove_dir_all(home.join("secrets")), std::fs::remove_file(home.join("config.json")));
        let _ = std::fs::remove_file(db);
    }
}

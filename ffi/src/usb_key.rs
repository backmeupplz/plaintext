//! Asking a USB security key for a new sign-in credential, and for its answer when signing in (DESIGN "Signing in
//! with a security key"), through `ctap-hid-fido2` as the CLI does (cli/src/seckey.rs): the Linux app calls these
//! itself, and the Mac app through `usb_key_*` (the sandbox lets it open the key with `com.apple.security.device.usb`).
//! Each call blocks until the key is touched or times out, so they run off the window's thread.

use ctap_hid_fido2::fidokey::get_info::InfoOption;
use ctap_hid_fido2::fidokey::{GetAssertionArgsBuilder, MakeCredentialArgsBuilder};
use ctap_hid_fido2::{Cfg, FidoKeyHid, FidoKeyHidFactory, get_fidokey_devices};

const NO_KEY: &str = "No security key is plugged in. Plug it in and try again.";
/// `sign_in` without a PIN, from a key that wants it for every use: ask for it, then once more with it.
pub const NEEDS_PIN: &str = "This security key wants its PIN. Type it, then use the key again.";

/// The one key plugged in: adding a key needs exactly one, so the touch and the PIN go to the key meant.
pub fn the_key() -> Result<FidoKeyHid, String> {
    let found = get_fidokey_devices();
    match found.len() {
        0 => return Err(NO_KEY.into()),
        1 => {}
        _ => return Err("More than one security key is plugged in. Leave only the one to add.".into()),
    }
    let cfg = Cfg { enable_keep_alive_msg: false, ..Cfg::init() };
    FidoKeyHidFactory::create_by_params(&[found[0].param.clone()], &cfg).map_err(|e| {
        format!("Couldn't open the security key ({e}). {ACCESS}")
    })
}

/// Whether the key has a PIN set (then every touch below needs it).
pub fn has_pin(key: &FidoKeyHid) -> Result<bool, String> {
    Ok(key.enable_info_option(&InfoOption::ClientPin).map_err(words)? == Some(true))
}

/// A new credential for `rp` (not stored on the key): its authenticatorData. `exclude`: the account's keys already, so
/// the same key isn't added twice. The server never sees this step's clientData, so its hash is random.
pub fn register(key: &FidoKeyHid, rp: &str, exclude: &[Vec<u8>], pin: Option<&str>) -> Result<Vec<u8>, String> {
    let challenge = crate::new_item_id();
    let mut b = MakeCredentialArgsBuilder::new(rp, challenge.as_bytes());
    b = match pin {
        Some(p) => b.pin(p),
        None => b.without_pin_and_uv(),
    };
    for c in exclude {
        b = b.exclude_authenticator(c);
    }
    Ok(key.make_credential_with_args(&b.build()).map_err(words)?.auth_data)
}

/// The new credential's signature over `client_data` (the JSON itself: the crate hashes what it's given into
/// clientDataHash, as a browser would): its authenticatorData and signature.
pub fn prove(key: &FidoKeyHid, rp: &str, cred: &[u8], client_data: &[u8], pin: Option<&str>) -> Result<(Vec<u8>, Vec<u8>), String> {
    let b = GetAssertionArgsBuilder::new(rp, client_data).add_credential_id(cred);
    let b = match pin {
        Some(p) => b.pin(p),
        None => b.without_pin_and_uv(),
    };
    let a = key.get_assertion_with_args(&b.build()).map_err(words)?.into_iter().next().ok_or("The security key gave no answer.")?;
    Ok((a.auth_data, a.signature))
}

/// `register` on the one key plugged in, with `pin` only if the key has one.
pub fn add(rp: &str, exclude: &[Vec<u8>], pin: Option<&str>) -> Result<Vec<u8>, String> {
    let key = the_key()?;
    register(&key, rp, exclude, pin.filter(|_| has_pin(&key).unwrap_or(true)))
}

/// A security key is plugged in.
pub fn present() -> bool {
    !get_fidokey_devices().is_empty()
}

/// An error above that asks for the key's PIN.
pub fn wants_pin(message: &str) -> bool {
    message == NEEDS_PIN || message == say("PIN_REQUIRED")
}

/// `prove` on the one key plugged in, with `pin` only if the key has one.
pub fn answer(rp: &str, cred: &[u8], client_data: &[u8], pin: Option<&str>) -> Result<(Vec<u8>, Vec<u8>), String> {
    let key = the_key()?;
    prove(&key, rp, cred, client_data, pin.filter(|_| has_pin(&key).unwrap_or(true)))
}

/// An answer to a sign-in (`PendingKeyRequest`) from whichever key plugged in holds one of `creds`: the credential,
/// authenticatorData and signature. A touch; the PIN only when the key wants it for every use (`NEEDS_PIN`), as the CLI
/// asks it. `client_data` is the JSON itself, hashed by the crate as in `prove`.
pub fn sign_in(rp: &str, creds: &[Vec<u8>], client_data: &[u8], pin: Option<&str>) -> Result<crate::UsbKeyAnswer, String> {
    let found = get_fidokey_devices();
    if found.is_empty() {
        return Err(NO_KEY.into());
    }
    // ponytail: a PIN goes only where there's a single key, so it can't spend another key's tries. With several, the
    // one that asked would need holding between the two asks, as the CLI does.
    if pin.is_some() && found.len() > 1 {
        return Err("More than one security key is plugged in. Leave only the one that wants its PIN.".into());
    }
    let b = GetAssertionArgsBuilder::new(rp, client_data);
    let mut b = match pin {
        Some(p) => b.pin(p),
        None => b.without_pin_and_uv(),
    };
    for c in creds {
        b = b.add_credential_id(c);
    }
    let args = b.build();
    let cfg = Cfg { enable_keep_alive_msg: false, ..Cfg::init() };
    let (mut err, mut wants_pin) = (None, 0);
    for d in found {
        let key = match FidoKeyHidFactory::create_by_params(&[d.param], &cfg) {
            Ok(k) => k,
            Err(e) => {
                err = Some(format!("Couldn't open the security key ({e}). {ACCESS}"));
                continue;
            }
        };
        match key.get_assertion_with_args(&args) {
            Ok(a) => {
                let a = a.into_iter().next().ok_or("The security key gave no answer.")?;
                // A key may leave the credential out when there was only one to choose from.
                let id = Some(a.credential_id).filter(|c| !c.is_empty()).or_else(|| (creds.len() == 1).then(|| creds[0].clone())).ok_or("The security key didn't say which login answered.")?;
                return Ok(crate::UsbKeyAnswer { credential_id: id, auth_data: a.auth_data, signature: a.signature });
            }
            Err(e) if pin.is_none() && e.to_string().contains("PIN_REQUIRED") => wants_pin += 1,
            // Another key may still hold one: say so only if none does.
            Err(e) if e.to_string().contains("NO_CREDENTIALS") => err = err.or_else(|| Some(words(e))),
            Err(e) => err = Some(words(e)),
        }
    }
    match wants_pin {
        0 => Err(err.unwrap_or_else(|| NO_KEY.into())),
        1 => Err(NEEDS_PIN.into()),
        _ => Err("More than one security key plugged in wants its PIN. Leave only the one to use.".into()),
    }
}

#[cfg(target_os = "linux")]
const ACCESS: &str = "Your user needs access to /dev/hidraw*: systemd grants it to whoever is logged in at the computer, and the libfido2 package adds rules for other cases.";
#[cfg(not(target_os = "linux"))]
const ACCESS: &str = "Unplug it, plug it in again, and try again.";

/// The CTAP status codes people can cause, in plain words.
fn words(e: impl std::fmt::Display) -> String {
    say(&e.to_string())
}

fn say(s: &str) -> String {
    let table = [
        ("PIN_INVALID", "Wrong security key PIN."),
        ("PIN_REQUIRED", "This security key wants its PIN: type it above."),
        ("PIN_NOT_SET", "This security key has no PIN. Set one first (for a YubiKey: ykman fido access change-pin)."),
        ("PIN_AUTH_INVALID", "The security key refused the PIN check. Try again."),
        ("PIN_AUTH_BLOCKED", "Too many wrong PINs in a row. Unplug the security key and plug it in again."),
        ("PIN_BLOCKED", "The security key's PIN is blocked for good. Only a reset, which erases the key, unblocks it."),
        ("CREDENTIAL_EXCLUDED", "That security key is already one this account signs in with."),
        ("TIMEOUT", "The security key wasn't touched in time."),
        ("UV_BLOCKED", "The security key's fingerprint reader is blocked after too many tries. Its PIN still works."),
        ("UV_INVALID", "The security key didn't recognise the fingerprint. Try again."),
        ("OPERATION_DENIED", "The security key declined."),
        ("KEEPALIVE_CANCEL", "Cancelled at the security key."),
        ("NO_CREDENTIALS", "The security key plugged in isn't one this account signs in with."),
    ];
    table.iter().find(|(k, _)| s.contains(k)).map_or_else(|| format!("Security key: {s}"), |(_, w)| (*w).into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn ctap_errors_in_plain_words() {
        assert_eq!(super::say("CTAP2_ERR_PIN_INVALID"), "Wrong security key PIN.");
        assert!(super::say("CTAP2_ERR_PIN_AUTH_BLOCKED").starts_with("Too many wrong PINs"));
        assert!(super::say("CTAP2_ERR_PIN_BLOCKED").contains("blocked for good"));
        assert!(super::say("CTAP2_ERR_CREDENTIAL_EXCLUDED").contains("already"));
        assert!(super::say("0x2E CTAP2_ERR_NO_CREDENTIALS").contains("isn't one this account signs in with"));
        assert!(super::say("0x34 CTAP2_ERR_PIN_AUTH_BLOCKED").contains("Unplug"), "not taken for PIN_BLOCKED");
        assert_eq!(super::say("something else"), "Security key: something else");
        assert!(super::wants_pin(super::NEEDS_PIN) && super::wants_pin(&super::say("CTAP2_ERR_PIN_REQUIRED")) && !super::wants_pin("Wrong security key PIN."));
    }
}

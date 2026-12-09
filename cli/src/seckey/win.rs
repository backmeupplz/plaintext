//! Security keys on Windows, through webauthn.dll: only administrators may open
//! FIDO devices directly. Windows asks for the PIN in a window of its own and
//! can't ask a key anything without a touch (`Authenticator::pin_dialog`), so
//! unlocking takes the output only when the key reports user verification, and
//! the credential is made so that the key itself never answers for it without
//! the PIN (credProtect). webauthn.dll is loaded when first needed, so the exe
//! starts without it.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Networking::WindowsWebServices::*;
use windows_sys::Win32::System::Console::{GetConsoleMode, GetConsoleWindow, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows_sys::core::{BOOL, HRESULT, PCWSTR, w};
use zeroize::Zeroizing;

use super::{Authenticator, Hid, Res, random};

/// See `hid::RP`.
const RP: &str = "plaintext:unlock";
/// Long enough to find the key, type its PIN and touch it.
const TIMEOUT_MS: u32 = 120_000;
/// The authenticatorData flag for user verification (the PIN, or a finger).
const UV: u8 = 0x04;
const NO_CONSOLE: &str = "this isn't a Windows console, so Windows can't ask for the security key's PIN here";
const NO_HMAC: &str = "Windows got no hmac-secret output from the security key, which unlocking needs (a FIDO2 key such as a YubiKey 5 gives one)";

type Proc = unsafe extern "system" fn() -> isize;
type MakeCredential = unsafe extern "system" fn(
    HWND,
    *const WEBAUTHN_RP_ENTITY_INFORMATION,
    *const WEBAUTHN_USER_ENTITY_INFORMATION,
    *const WEBAUTHN_COSE_CREDENTIAL_PARAMETERS,
    *const WEBAUTHN_CLIENT_DATA,
    *const WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS,
    *mut *mut WEBAUTHN_CREDENTIAL_ATTESTATION,
) -> HRESULT;
type GetAssertion =
    unsafe extern "system" fn(HWND, PCWSTR, *const WEBAUTHN_CLIENT_DATA, *const WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS, *mut *mut WEBAUTHN_ASSERTION) -> HRESULT;
type FreeAttestation = unsafe extern "system" fn(*const WEBAUTHN_CREDENTIAL_ATTESTATION);
type FreeAssertion = unsafe extern "system" fn(*const WEBAUTHN_ASSERTION);
type ErrorName = unsafe extern "system" fn(HRESULT) -> PCWSTR;

struct Api {
    version: u32,
    make: MakeCredential,
    get: GetAssertion,
    free_attestation: FreeAttestation,
    free_assertion: FreeAssertion,
    error_name: ErrorName,
}

/// webauthn.dll, loaded once. `hmac`: what unlocking needs, hmac-secret for a
/// credential that isn't stored on the key, which came with PRF in version 6.
fn api(hmac: bool) -> Res<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    // SAFETY: the pointers are webauthn.dll's own exports, with the signatures webauthn.h gives them.
    let api = API.get_or_init(|| unsafe { load() }).as_ref().ok_or("this version of Windows can't use security keys (it has no webauthn.dll); update Windows")?;
    if hmac && api.version < WEBAUTHN_API_VERSION_6 {
        return Err(format!("this version of Windows can't unlock with a security key (its webauthn.dll is version {}, and 6 is needed); update Windows", api.version).into());
    }
    Ok(api)
}

unsafe fn load() -> Option<Api> {
    unsafe {
        let lib = LoadLibraryExW(w!("webauthn.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if lib.is_null() {
            return None;
        }
        let f = |name: &[u8]| GetProcAddress(lib, name.as_ptr());
        // The very first webauthn.dll may lack it (libfido2's winhello.c): version 1.
        let version = f(b"WebAuthNGetApiVersionNumber\0").map_or(1, |v| std::mem::transmute::<Proc, unsafe extern "system" fn() -> u32>(v)());
        Some(Api {
            version,
            make: std::mem::transmute::<Proc, MakeCredential>(f(b"WebAuthNAuthenticatorMakeCredential\0")?),
            get: std::mem::transmute::<Proc, GetAssertion>(f(b"WebAuthNAuthenticatorGetAssertion\0")?),
            free_attestation: std::mem::transmute::<Proc, FreeAttestation>(f(b"WebAuthNFreeCredentialAttestation\0")?),
            free_assertion: std::mem::transmute::<Proc, FreeAssertion>(f(b"WebAuthNFreeAssertion\0")?),
            error_name: std::mem::transmute::<Proc, ErrorName>(f(b"WebAuthNGetErrorName\0")?),
        })
    }
}

/// The window Windows' prompt belongs to: the terminal in front (under Windows
/// Terminal, GetConsoleWindow gives a hidden one), else the console's.
fn window() -> HWND {
    // SAFETY: neither takes anything; both may return null, which webauthn.dll takes.
    unsafe {
        let w = GetForegroundWindow();
        if w.is_null() { GetConsoleWindow() } else { w }
    }
}

/// Whether this process has a console to type in, as a terminal elsewhere: a
/// command run with pipes (a script, an AI tool) mustn't raise Windows' PIN window.
fn console() -> bool {
    // SAFETY: a mode read into a local; an invalid or non-console handle just fails.
    [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].into_iter().any(|h| unsafe {
        let mut mode = 0;
        GetConsoleMode(GetStdHandle(h), &mut mode) != 0
    })
}

/// SAFETY: `p` is null or a NUL-terminated UTF-16 string.
unsafe fn wide_eq(p: PCWSTR, s: &str) -> bool {
    !p.is_null() && unsafe { std::slice::from_raw_parts(p, (0..).take_while(|&i| *p.add(i) != 0).count()) }.iter().copied().eq(s.encode_utf16())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// SAFETY: `p` is null or points at `n` bytes.
unsafe fn bytes(p: *const u8, n: u32) -> Vec<u8> {
    if p.is_null() { Vec::new() } else { unsafe { std::slice::from_raw_parts(p, n as usize) }.to_vec() }
}

/// The WebAuthn error name Windows gives a failed call.
fn name(api: &Api, hr: HRESULT) -> String {
    // SAFETY: a static string of webauthn.dll's, NUL-terminated.
    unsafe {
        let p = (api.error_name)(hr);
        if p.is_null() { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(p, (0..).take_while(|&i| *p.add(i) != 0).count())) }
    }
}

fn failed(api: &Api, hr: HRESULT) -> Box<dyn std::error::Error> {
    if hr == 0 {
        return "Windows gave no answer from the security key".into();
    }
    match name(api, hr).as_str() {
        // Cancelled, timed out, or the key plugged in can't do it (holds none of the credentials asked for, say).
        "NotAllowedError" => "Windows got no answer from the security key (cancelled, timed out, or the key plugged in can't give this one)".into(),
        "InvalidStateError" => "that security key is already set up here".into(),
        n => format!("security key: Windows says {n} ({hr:#010x})").into(),
    }
}

fn list(creds: &[Vec<u8>]) -> Vec<WEBAUTHN_CREDENTIAL> {
    creds
        .iter()
        .map(|c| WEBAUTHN_CREDENTIAL {
            dwVersion: WEBAUTHN_CREDENTIAL_CURRENT_VERSION,
            cbId: c.len() as u32,
            pbId: c.as_ptr().cast_mut(),
            pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
        })
        .collect()
}

/// Windows hashes this itself into clientDataHash, as the crate does on the other systems.
fn client(data: &[u8]) -> WEBAUTHN_CLIENT_DATA {
    WEBAUTHN_CLIENT_DATA {
        dwVersion: WEBAUTHN_CLIENT_DATA_CURRENT_VERSION,
        cbClientDataJSON: data.len() as u32,
        pbClientDataJSON: data.as_ptr().cast_mut(),
        pwszHashAlgId: WEBAUTHN_HASH_ALGORITHM_SHA_256,
    }
}

/// A new credential for `rp`, not stored on the key, on a security key (never
/// Windows Hello): its id and authenticatorData.
fn make(rp: &str, exclude: &[Vec<u8>], client_data: &[u8], uv: u32, hmac: bool) -> Res<(Vec<u8>, Vec<u8>)> {
    let api = api(hmac)?;
    let rp_id = wide(rp);
    let rp_info = WEBAUTHN_RP_ENTITY_INFORMATION { dwVersion: WEBAUTHN_RP_ENTITY_INFORMATION_CURRENT_VERSION, pwszId: rp_id.as_ptr(), pwszName: w!("plaintext"), pwszIcon: null() };
    let user_id = *b"plaintext";
    let user = WEBAUTHN_USER_ENTITY_INFORMATION {
        dwVersion: WEBAUTHN_USER_ENTITY_INFORMATION_CURRENT_VERSION,
        cbId: user_id.len() as u32,
        pbId: user_id.as_ptr().cast_mut(),
        pwszName: w!("plaintext"),
        pwszIcon: null(),
        pwszDisplayName: w!("plaintext"),
    };
    // ES256 and EdDSA, what the server takes for signing in.
    let mut algs = [-7, -8].map(|alg| WEBAUTHN_COSE_CREDENTIAL_PARAMETER {
        dwVersion: WEBAUTHN_COSE_CREDENTIAL_PARAMETER_CURRENT_VERSION,
        pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
        lAlg: alg,
    });
    let params = WEBAUTHN_COSE_CREDENTIAL_PARAMETERS { cCredentialParameters: algs.len() as u32, pCredentialParameters: algs.as_mut_ptr() };
    let cd = client(client_data);
    let mut excluded = list(exclude);
    let mut on: BOOL = 1;
    // The key answers for it only with the PIN, to whoever asks (a key that can't is refused).
    let mut protect = WEBAUTHN_CRED_PROTECT_EXTENSION_IN { dwCredProtect: WEBAUTHN_USER_VERIFICATION_REQUIRED, bRequireCredProtect: 1 };
    let mut ext = [
        WEBAUTHN_EXTENSION {
            pwszExtensionIdentifier: WEBAUTHN_EXTENSIONS_IDENTIFIER_HMAC_SECRET,
            cbExtension: size_of::<BOOL>() as u32,
            pvExtension: (&raw mut on).cast::<c_void>(),
        },
        WEBAUTHN_EXTENSION {
            pwszExtensionIdentifier: WEBAUTHN_EXTENSIONS_IDENTIFIER_CRED_PROTECT,
            cbExtension: size_of::<WEBAUTHN_CRED_PROTECT_EXTENSION_IN>() as u32,
            pvExtension: (&raw mut protect).cast::<c_void>(),
        },
    ];
    let mut o = WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS {
        dwVersion: WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS_VERSION_1,
        dwTimeoutMilliseconds: TIMEOUT_MS,
        CredentialList: WEBAUTHN_CREDENTIALS { cCredentials: excluded.len() as u32, pCredentials: excluded.as_mut_ptr() },
        dwAuthenticatorAttachment: WEBAUTHN_AUTHENTICATOR_ATTACHMENT_CROSS_PLATFORM,
        dwUserVerificationRequirement: uv,
        dwAttestationConveyancePreference: WEBAUTHN_ATTESTATION_CONVEYANCE_PREFERENCE_NONE,
        ..Default::default()
    };
    if hmac {
        o.Extensions = WEBAUTHN_EXTENSIONS { cExtensions: ext.len() as u32, pExtensions: ext.as_mut_ptr() };
        // webauthn.dll drops the hmac-secret extension for a credential that isn't stored
        // on the key (libfido2's winhello.c), but turns it on for PRF (`api` asks for version 6).
        o.dwVersion = WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS_VERSION_6;
        o.bEnablePrf = 1;
    }
    let mut out = null_mut();
    // SAFETY: everything passed lives until the call returns. `out` is read field by
    // field (an older webauthn.dll allocates a shorter struct), and freed once copied.
    unsafe {
        let hr = (api.make)(window(), &rp_info, &user, &params, &cd, &o, &mut out);
        if hr != 0 || out.is_null() {
            return Err(match name(api, hr).as_str() {
                "NotSupportedError" if hmac => "this security key can't do what unlocking on Windows needs: hmac-secret, for a credential it answers for only with its PIN (credProtect); a YubiKey 5 from firmware 5.2 can".into(),
                _ => failed(api, hr),
            });
        }
        let prf = (*out).dwVersion < WEBAUTHN_CREDENTIAL_ATTESTATION_VERSION_5 || (*out).bPrfEnabled != 0;
        // What the key says it applied: nothing unless the credential has credProtect 3.
        let protected = hmac && (*out).dwVersion >= WEBAUTHN_CREDENTIAL_ATTESTATION_VERSION_2 && {
            let e = (*out).Extensions;
            !e.pExtensions.is_null()
                && std::slice::from_raw_parts(e.pExtensions, e.cExtensions as usize).iter().any(|x| {
                    wide_eq(x.pwszExtensionIdentifier, "credProtect")
                        && x.cbExtension as usize == size_of::<u32>()
                        && !x.pvExtension.is_null()
                        && x.pvExtension.cast::<u32>().read_unaligned() == WEBAUTHN_USER_VERIFICATION_REQUIRED
                })
        };
        let r = (bytes((*out).pbCredentialId, (*out).cbCredentialId), bytes((*out).pbAuthenticatorData, (*out).cbAuthenticatorData));
        (api.free_attestation)(out);
        if hmac && !prf {
            return Err(NO_HMAC.into());
        }
        // The key must refuse to answer without the PIN (see `secret_without_pin`); fail closed.
        if hmac && !protected {
            return Err("Windows didn't make this security key need its PIN for every answer (credProtect), which unlocking on Windows needs; a YubiKey 5 from firmware 5.2 can".into());
        }
        Ok(r)
    }
}

struct Got {
    cred: Vec<u8>,
    auth_data: Vec<u8>,
    signature: Vec<u8>,
    hmac: Option<Zeroizing<[u8; 32]>>,
}

impl Got {
    fn uv(&self) -> bool {
        self.auth_data.get(32).is_some_and(|f| f & UV != 0)
    }
}

/// An answer by whichever of `creds` the security key holds, with its
/// hmac-secret output for `salt` if asked.
fn get(rp: &str, creds: &[Vec<u8>], client_data: &[u8], uv: u32, salt: Option<&[u8; 32]>) -> Res<Got> {
    let api = api(salt.is_some())?;
    let rp_id = wide(rp);
    let cd = client(client_data);
    let mut allowed = list(creds);
    let mut first = salt.copied().unwrap_or_default();
    let mut s = WEBAUTHN_HMAC_SECRET_SALT { cbFirst: first.len() as u32, pbFirst: first.as_mut_ptr(), cbSecond: 0, pbSecond: null_mut() };
    let mut values = WEBAUTHN_HMAC_SECRET_SALT_VALUES { pGlobalHmacSalt: &raw mut s, ..Default::default() };
    let mut o = WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS {
        dwVersion: WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS_VERSION_1,
        dwTimeoutMilliseconds: TIMEOUT_MS,
        CredentialList: WEBAUTHN_CREDENTIALS { cCredentials: allowed.len() as u32, pCredentials: allowed.as_mut_ptr() },
        dwAuthenticatorAttachment: WEBAUTHN_AUTHENTICATOR_ATTACHMENT_CROSS_PLATFORM,
        dwUserVerificationRequirement: uv,
        ..Default::default()
    };
    if salt.is_some() {
        // The raw hmac-secret salt, as on the other systems, not a PRF input Windows would hash first.
        o.dwVersion = WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS_VERSION_6;
        o.dwFlags = WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG;
        o.pHmacSecretSaltValues = &raw mut values;
    }
    let mut out = null_mut();
    // SAFETY: as in `make`.
    unsafe {
        let hr = (api.get)(window(), rp_id.as_ptr(), &cd, &o, &mut out);
        if hr != 0 || out.is_null() {
            return Err(failed(api, hr));
        }
        let h = if (*out).dwVersion >= WEBAUTHN_ASSERTION_VERSION_3 { (*out).pHmacSecret } else { null_mut() };
        let hmac = match !h.is_null() && (*h).cbFirst == 32 && !(*h).pbFirst.is_null() {
            true => Some(Zeroizing::new(*(*h).pbFirst.cast::<[u8; 32]>())),
            false => None,
        };
        // A key may leave the credential out when there was only one to choose from.
        let cred = Some(bytes((*out).Credential.pbId, (*out).Credential.cbId)).filter(|c| !c.is_empty()).or_else(|| (creds.len() == 1).then(|| creds[0].clone()));
        let got = Got {
            cred: cred.unwrap_or_default(),
            auth_data: bytes((*out).pbAuthenticatorData, (*out).cbAuthenticatorData),
            signature: bytes((*out).pbSignature, (*out).cbSignature),
            hmac,
        };
        (api.free_assertion)(out);
        Ok(got)
    }
}

impl Authenticator for Hid {
    fn pin_dialog(&self) -> bool {
        true
    }

    // Windows can't say. Requiring user verification below makes it ask the
    // user to set a PIN on a key that has none, and unlocking checks the flag.
    // `unlock`: whether this Windows can unlock here at all, before anything is asked.
    fn has_pin(&mut self, unlock: bool) -> Res<bool> {
        if unlock && !console() {
            return Err(NO_CONSOLE.into());
        }
        api(unlock).map(|_| true)
    }

    fn create(&mut self, exclude: &[Vec<u8>], _: &str) -> Res<Vec<u8>> {
        Ok(make(RP, exclude, &random::<32>(), WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED, true)?.0)
    }

    fn which(&mut self, _: &[Vec<u8>]) -> Res<Vec<u8>> {
        Err("Windows can't ask a security key which credential it holds without a touch".into())
    }

    fn secret(&mut self, creds: &[Vec<u8>], salt: &[u8; 32], _: &str) -> Res<(Vec<u8>, Zeroizing<[u8; 32]>)> {
        if !console() {
            return Err(NO_CONSOLE.into());
        }
        let a = get(RP, creds, &random::<32>(), WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED, Some(salt))?;
        if !a.uv() {
            return Err("the security key answered without checking its PIN, which unlocking needs".into());
        }
        Ok((a.cred, a.hmac.ok_or(NO_HMAC)?))
    }

    // credProtect at `create` makes the key refuse any answer without the PIN.
    fn secret_without_pin(&mut self, _: &[u8], _: &[u8; 32]) -> Res<Option<Zeroizing<[u8; 32]>>> {
        Ok(None)
    }

    // Windows asks for the PIN if the key has one, which making a credential needs.
    fn register(&mut self, rp: &str, client_data: &[u8], _: Option<&str>) -> Res<Vec<u8>> {
        Ok(make(rp, &[], client_data, WEBAUTHN_USER_VERIFICATION_REQUIREMENT_PREFERRED, false)?.1)
    }

    // Windows asks for the PIN itself when the key wants it (alwaysUv).
    fn assert(&mut self, rp: &str, creds: &[Vec<u8>], client_data: &[u8], _: Option<&str>) -> Res<(Vec<u8>, Vec<u8>, Vec<u8>)> {
        let a = get(rp, creds, client_data, WEBAUTHN_USER_VERIFICATION_REQUIREMENT_DISCOURAGED, None)?;
        Ok((a.cred, a.auth_data, a.signature))
    }
}

#[cfg(test)]
mod tests {
    /// webauthn.dll loads at run time and finds every function (no key needed).
    #[test]
    fn webauthn_dll_loads() {
        eprintln!("webauthn.dll version {}", super::api(false).unwrap().version);
    }
}

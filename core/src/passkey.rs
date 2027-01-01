//! Passkeys kept in items (`Item::passkeys`): making one and signing in with
//! it, as a WebAuthn authenticator does. ES256 (P-256 ECDSA) only, which is what
//! every relying party accepts and what Bitwarden exports. The private key stays
//! PKCS#8, as importers store it.
//!
//! - **Flags:** user present and verified (apps ask for Face ID / Touch ID before
//!   either call), backup eligible and backed up (the item syncs).
//! - **Sign count:** 0, like other synced passkeys, so a sign-in changes nothing.
//!   An imported passkey that kept a count goes on counting (`assert` bumps it,
//!   and the caller saves the item), so a site that checks it keeps accepting it.
//! - **Attestation:** `none`, with an all-zero AAGUID.
//! - **PRF:** a passkey made here has a secret for WebAuthn's `prf` extension (CTAP's hmac-secret), kept as Credential
//!   Exchange writes it, so an imported passkey's own secret works the same (`Passkey::prf`). One without never gets one later:
//!   two devices could each make their own, and what a site encrypted with the one that loses is gone.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::pkcs8::{DecodePrivateKey, EncodePrivateKey};
use serde_json::{Value, json};

use crate::api::B64;
use crate::crypto::{random, sha256};
use crate::item::{EXTENSIONS, HMAC, Passkey};
use crate::site;

const UP: u8 = 0x01;
const UV: u8 = 0x04;
const BE: u8 = 0x08;
const BS: u8 = 0x10;
const AT: u8 = 0x40;
const FLAGS: u8 = UP | UV | BE | BS;

#[derive(Debug, PartialEq, Eq)]
pub struct BadKey;

/// A new passkey for `rp_id`, with a random P-256 key and PRF secrets, and a 16-byte credential id.
pub fn new(rp_id: &str, user_handle: &[u8], user_name: &str, now_ms: u64) -> Passkey {
    // A random 32-byte string is a valid scalar except with probability ~2^-128.
    let key = std::iter::repeat_with(|| p256::SecretKey::from_slice(&random::<32>())).find_map(Result::ok).expect("a valid key");
    Passkey {
        rp_id: rp_id.to_string(),
        credential_id: B64(random::<16>().to_vec()),
        user_handle: B64(user_handle.to_vec()),
        user_name: user_name.to_string(),
        private_key: B64(key.to_pkcs8_der().expect("encodable").as_bytes().to_vec()),
        counter: 0,
        created: now_ms,
        // Credential Exchange has one secret for sign-ins that verified the person and one for those that didn't.
        // Every sign-in here says it did, so only the first is ever used.
        extra: [(EXTENSIONS.to_string(), json!({ HMAC: { "algorithm": "hmac-sha256", "credWithUV": URL_SAFE_NO_PAD.encode(random::<32>()), "credWithoutUV": URL_SAFE_NO_PAD.encode(random::<32>()) } }))].into_iter().collect(),
    }
}

/// The salt a site's PRF input stands for (WebAuthn's `prf` extension), for `Passkey::prf`.
pub fn prf_salt(input: &[u8]) -> [u8; 32] {
    sha256(&[&b"WebAuthn PRF\0"[..], input].concat())
}

/// A WebAuthn request's bytes: base64url, padded or not.
pub fn bytes(v: &Value) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(v.as_str()?.trim_end_matches('=')).ok()
}

/// The salts of one of the `prf` extension's evaluations, `{first, second?}` in base64url: none when it's malformed.
fn salts(eval: &Value) -> Vec<Vec<u8>> {
    let one = |k: &str| bytes(&eval[k]).map(|b| prf_salt(&b).to_vec());
    match (one("first"), eval.get("second").filter(|s| !s.is_null())) {
        (Some(first), None) => vec![first],
        (Some(first), Some(_)) => one("second").map_or_else(Vec::new, |second| vec![first, second]),
        _ => vec![],
    }
}

/// What a request's `prf` extension (its JSON: `eval`, `evalByCredential`) wants the passkey `credential_id` to
/// evaluate, as salts: its own entry, else the one for any passkey. Empty: nothing, or it's malformed.
pub fn prf_salts(prf: &Value, credential_id: &[u8]) -> Vec<Vec<u8>> {
    let own = prf["evalByCredential"].as_object().and_then(|m| m.iter().find(|(k, _)| URL_SAFE_NO_PAD.decode(k.trim_end_matches('=')).is_ok_and(|k| k == credential_id)));
    salts(own.map_or(&prf["eval"], |(_, eval)| eval))
}

/// The `prf` extension's results for outputs of `passkey_assert` or `passkey_register`, as JSON (`{first, second?}`).
pub fn prf_results(outputs: &[Vec<u8>]) -> Option<Value> {
    let mut r = json!({ "first": URL_SAFE_NO_PAD.encode(outputs.first()?) });
    if let Some(second) = outputs.get(1) {
        r["second"] = json!(URL_SAFE_NO_PAD.encode(second));
    }
    Some(r)
}

/// The relying party id and origin for a WebAuthn call from `page` (the URL the browser reports for the frame,
/// never what the page says) naming `rp_id` (empty: the page's host), as a browser checks them: an https page, or
/// http on localhost, whose host is the rp id or a subdomain of it on the same site, so neither a public suffix
/// (`github.io`) nor another site can be named. None when the browser would refuse it.
pub fn relying_party(rp_id: &str, page: &str) -> Option<(String, String)> {
    let (scheme, rest) = page.trim().split_once("://")?;
    let (_, host, port) = site::parts(page)?;
    let scheme = scheme.to_ascii_lowercase();
    // `parts` lets `user@` through and drops a trailing dot; a browser's frame URL never has the first, and a page
    // at `example.com.` is another origin than `example.com`.
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.contains('@') || authority.rsplit_once(':').filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit())).map_or(authority, |(h, _)| h).ends_with('.') {
        return None;
    }
    let local = host == "localhost" || host.ends_with(".localhost");
    if scheme != "https" && !(scheme == "http" && local) {
        return None;
    }
    // Browsers give a page on an IP address no WebAuthn.
    if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') {
        return None;
    }
    let rp = if rp_id.is_empty() { host.clone() } else { rp_id.to_ascii_lowercase() };
    let within = host.ends_with(&format!(".{rp}")) && site::site(&rp) == site::site(&host);
    if rp != host && !within {
        return None;
    }
    let origin = match port {
        Some(443) if scheme == "https" => format!("https://{host}"),
        Some(80) if scheme == "http" => format!("http://{host}"),
        Some(p) => format!("{scheme}://{host}:{p}"),
        None => return None,
    };
    Some((rp, origin))
}

/// A frame of another origin than the page around it that makes a WebAuthn call: `page` is its address and `top` that
/// page's, both as the browser reports them. The prompt names both hosts, and the site's `client_data` says `origin`.
#[derive(Debug, PartialEq, Eq)]
pub struct Framed {
    pub site: String,
    pub top: String,
    pub origin: String,
}

/// None when the page around it could make no such call itself (http, an IP address), as the browser would have it.
pub fn framed(page: &str, top: &str) -> Option<Framed> {
    let (site, _) = relying_party("", page)?;
    let (top, origin) = relying_party("", top)?;
    Some(Framed { site, top, origin })
}

fn key(p: &Passkey) -> Result<SigningKey, BadKey> {
    SigningKey::from_pkcs8_der(&p.private_key.0).map_err(|_| BadKey)
}

fn auth_data(p: &Passkey, extra: u8) -> Vec<u8> {
    [&sha256(p.rp_id.as_bytes())[..], &[FLAGS | extra], &p.counter.to_be_bytes()].concat()
}

/// The CBOR attestation object (`none`) for a new passkey: `none` signs
/// nothing, so it doesn't need the request's clientDataJSON hash.
pub fn attestation(p: &Passkey) -> Result<Vec<u8>, BadKey> {
    let point = key(p)?.verifying_key().to_sec1_point(false);
    let (x, y) = (point.x().ok_or(BadKey)?, point.y().ok_or(BadKey)?);
    // COSE_Key {1: 2 (EC2), 3: -7 (ES256), -1: 1 (P-256), -2: x, -3: y}, in CTAP2 canonical order.
    let cose = [&[0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20][..], x, &[0x22, 0x58, 0x20], y].concat();
    let id = &p.credential_id.0;
    let id_len = u16::try_from(id.len()).map_err(|_| BadKey)?;
    let ad = [&auth_data(p, AT)[..], &[0u8; 16], &id_len.to_be_bytes(), id, &cose].concat();
    // {"fmt": "none", "attStmt": {}, "authData": ad}
    let mut out = [&[0xa3, 0x63][..], b"fmt", &[0x64], b"none", &[0x67], b"attStmt", &[0xa0, 0x68], b"authData"].concat();
    out.extend(cbor_bytes_header(ad.len()));
    out.extend(ad);
    Ok(out)
}

/// The authenticatorData and the public key (SubjectPublicKeyInfo DER, ES256) inside an attestation object
/// `attestation` made, for the browser extension: what sites read through
/// `getAuthenticatorData()` and `getPublicKey()`.
pub fn registration_parts(attestation_object: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let head = [&[0xa3, 0x63][..], b"fmt", &[0x64], b"none", &[0x67], b"attStmt", &[0xa0, 0x68], b"authData"].concat();
    let rest = attestation_object.strip_prefix(&head[..])?;
    let (len, ad) = match *rest.first()? {
        n @ 0x40..=0x57 => (usize::from(n - 0x40), &rest[1..]),
        0x58 => (usize::from(*rest.get(1)?), rest.get(2..)?),
        0x59 => (usize::from(u16::from_be_bytes([*rest.get(1)?, *rest.get(2)?])), rest.get(3..)?),
        _ => return None,
    };
    if ad.len() != len {
        return None;
    }
    // rpIdHash 32, flags 1, count 4, AAGUID 16, then the credential id's length and the id.
    let id_len = usize::from(u16::from_be_bytes([*ad.get(53)?, *ad.get(54)?]));
    let cose = ad.get(55 + id_len..)?;
    // {1: 2, 3: -7, -1: 1, -2: x, -3: y}
    if cose.len() != 77 || cose[..10] != [0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20] || cose[42..45] != [0x22, 0x58, 0x20] {
        return None;
    }
    // SEQUENCE { SEQUENCE { id-ecPublicKey, prime256v1 }, BIT STRING 04 || x || y }
    let spki_head = [0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00, 0x04];
    let spki = [&spki_head[..], &cose[10..42], &cose[45..77]].concat();
    Some((ad.to_vec(), spki))
}

fn cbor_bytes_header(n: usize) -> Vec<u8> {
    match n {
        0..=23 => vec![0x40 | n as u8],
        24..=0xff => vec![0x58, n as u8],
        0x100..=0xffff => [&[0x59][..], &(n as u16).to_be_bytes()].concat(),
        _ => [&[0x5a][..], &(n as u32).to_be_bytes()].concat(),
    }
}

/// Sign in: authenticatorData and the DER signature over it and
/// `client_data_hash`. A passkey that keeps a count has it bumped first; save
/// the item when `p.counter` changed.
pub fn assert(p: &mut Passkey, client_data_hash: &[u8]) -> Result<(Vec<u8>, Vec<u8>), BadKey> {
    let k = key(p)?;
    if p.counter != 0 {
        p.counter = p.counter.saturating_add(1);
    }
    let ad = auth_data(p, 0);
    let sig: Signature = k.sign(&[&ad[..], client_data_hash].concat());
    Ok((ad, sig.to_der().as_bytes().to_vec()))
}

/// A sign-in's answer as extension/passkeys.js builds the page's credential from it, for `client_data` and the `prf`
/// inputs the page gave. As `assert`, the item needs saving when `p.counter` changed.
pub fn assertion(p: &mut Passkey, client_data: &[u8], prf: &Value) -> Result<Value, BadKey> {
    let b64 = |b: &[u8]| URL_SAFE_NO_PAD.encode(b);
    let (ad, sig) = assert(p, &sha256(client_data))?;
    let id = &p.credential_id.0;
    let mut out = json!({ "credentialId": b64(id), "clientDataJSON": b64(client_data), "authenticatorData": b64(&ad), "signature": b64(&sig) });
    if !p.user_handle.0.is_empty() {
        out["userHandle"] = json!(b64(&p.user_handle.0));
    }
    if let Some(r) = prf_results(&prf_outputs(p, &prf_salts(prf, id))) {
        out["prf"] = json!({ "results": r });
    }
    Ok(out)
}

/// The passkey's PRF output for each salt: all of them, or none.
pub fn prf_outputs(p: &Passkey, salts: &[Vec<u8>]) -> Vec<Vec<u8>> {
    salts.iter().map(|s| Some(p.prf(s.as_slice().try_into().ok()?)?.to_vec())).collect::<Option<_>>().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::VerifyingKey;
    use p256::ecdsa::signature::Verifier;

    /// RFC 6979 A.2.5's P-256 key, as PKCS#8.
    fn fixed(counter: u32) -> Passkey {
        let d = hex::decode("c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721").unwrap();
        let k = p256::SecretKey::from_slice(&d).unwrap();
        Passkey {
            rp_id: "webauthn.io".into(),
            credential_id: B64(vec![7; 16]),
            user_handle: B64(b"alice".to_vec()),
            user_name: "alice".into(),
            private_key: B64(k.to_pkcs8_der().unwrap().as_bytes().to_vec()),
            counter,
            created: 0,
            extra: Default::default(),
        }
    }

    #[test]
    fn registration_parts_for_the_extension() {
        use p256::pkcs8::DecodePublicKey;
        let mut p = new("a.com", b"u", "alice", 0);
        let att = attestation(&p).unwrap();
        let (ad, spki) = registration_parts(&att).unwrap();
        assert_eq!(&ad[..32], &sha256(b"a.com")[..]);
        assert_eq!(&ad[55..71], &p.credential_id.0[..]);
        // The key a site gets from getPublicKey() checks the passkey's sign-ins.
        let key = VerifyingKey::from_public_key_der(&spki).unwrap();
        let (sad, sig) = assert(&mut p, &[1; 32]).unwrap();
        key.verify(&[&sad[..], &[1; 32]].concat(), &Signature::from_der(&sig).unwrap()).unwrap();
        assert_eq!(registration_parts(&att[..att.len() - 1]), None);
        assert_eq!(registration_parts(b"\xa3"), None);
    }

    #[test]
    fn known_answers() {
        let mut p = fixed(0);
        let cdh = sha256(b"{\"type\":\"webauthn.get\"}");
        let (ad, sig) = assert(&mut p, &cdh).unwrap();
        assert_eq!(hex::encode(&ad), "74a6ea9213c99c2f74b22492b320cf40262a94c1a950a0397f29250b60841ef01d00000000");
        // RFC 6979 makes the signature deterministic, so this is a fixed vector too.
        assert_eq!(hex::encode(&sig), include_str!("../tests/passkey-assertion.hex").trim());
        let att = attestation(&p).unwrap();
        assert_eq!(hex::encode(&att), include_str!("../tests/passkey-attestation.hex").trim());
    }

    /// Stored passkeys are PKCS#8 bytes, so the encoding must not drift with the p256 crate: this is the RFC 6979
    /// key exactly as OpenSSL writes it (`openssl pkcs8 -topk8`), and as p256 0.13 did.
    #[test]
    fn stored_keys_keep_their_encoding() {
        let der = hex::decode(concat!(
            "308187020100301306072a8648ce3d020106082a8648ce3d030107046d306b0201010420",
            "c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721",
            "a1440342000460fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb6",
            "7903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299",
        ))
        .unwrap();
        let p = Passkey { private_key: B64(der.clone()), ..fixed(0) };
        assert_eq!(hex::encode(attestation(&p).unwrap()), include_str!("../tests/passkey-attestation.hex").trim(), "stored keys still read");
        assert_eq!(fixed(0).private_key.0, der, "new keys are written as before");
    }

    #[test]
    fn prf_outputs() {
        // Worked out with Python's hashlib and hmac: hmac(b"\x42" * 32, sha256(b"WebAuthn PRF\0" + b"first")).
        let with = |h: Value| Passkey { extra: [(EXTENSIONS.to_string(), json!({ HMAC: h }))].into_iter().collect(), ..fixed(0) };
        let secret = "QkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkI";
        let p = with(json!({ "algorithm": "hmac-sha256", "credWithUV": secret, "credWithoutUV": "AA" }));
        assert_eq!(hex::encode(p.prf(&prf_salt(b"first")).unwrap()), "992ca3e351686429f4bfc7ea99d9e846ae945f65a82fe9c96319899728584824");
        assert_eq!(with(json!({ "credWithUV": format!("{secret}=") })).prf(&[1; 32]), p.prf(&[1; 32]), "padded, no algorithm named");
        // None, not a wrong output: no secret, another algorithm, only the one without verification, or not a secret at all.
        for h in [Value::Null, json!({ "algorithm": "hmac-sha512", "credWithUV": secret }), json!({ "credWithoutUV": secret }), json!({ "credWithUV": "" }), json!({ "credWithUV": "!" }), json!({ "credWithUV": 7 })] {
            assert_eq!(with(h.clone()).prf(&[1; 32]), None, "{h}");
        }
        assert_eq!(fixed(0).prf(&[1; 32]), None);

        // A new passkey has its own, which survives being stored.
        let (a, b) = (new("a.com", b"u", "alice", 0), new("a.com", b"u", "alice", 0));
        let out = a.prf(&[1; 32]).unwrap();
        assert_ne!(Some(out), b.prf(&[1; 32]));
        assert_ne!(Some(out), a.prf(&[2; 32]));
        let back: Passkey = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(back.prf(&[1; 32]), Some(out));

        // A copy without a secret takes it, keeping what else it had; one with a secret, or another passkey, doesn't.
        let mut bare = Passkey { extra: [(EXTENSIONS.to_string(), json!({ "payments": true }))].into_iter().collect(), ..a.clone() };
        bare.adopt_prf(&a);
        assert_eq!((bare.prf(&[1; 32]), &bare.extra[EXTENSIONS]["payments"]), (Some(out), &json!(true)));
        let mut other = Passkey { extra: Default::default(), ..b.clone() };
        other.adopt_prf(&a);
        assert_eq!(other.prf(&[1; 32]), None);
        let mut bare = Passkey { extra: Default::default(), ..a.clone() };
        bare.adopt_prf(&a);
        assert_eq!(bare.prf(&[1; 32]), Some(out));
        let mut same = Passkey { extra: b.extra.clone(), ..a.clone() };
        same.adopt_prf(&a);
        assert_eq!(same.prf(&[1; 32]), b.prf(&[1; 32]));
    }

    #[test]
    fn signatures_verify_and_counts_stay_put() {
        let mut p = new("example.com", b"user", "user", 1);
        assert_eq!((p.credential_id.0.len(), p.counter), (16, 0));
        let cdh = sha256(b"client data");
        let (ad, sig) = assert(&mut p, &cdh).unwrap();
        assert_eq!((&ad[..32], ad[32], &ad[33..]), (&sha256(b"example.com")[..], FLAGS, &[0u8; 4][..]));
        let vk = VerifyingKey::from(&key(&p).unwrap());
        vk.verify(&[&ad[..], &cdh].concat(), &Signature::from_der(&sig).unwrap()).unwrap();
        assert_eq!(p.counter, 0, "a count of 0 stays 0, so a sign-in changes nothing");

        // An imported passkey with a count keeps counting.
        let mut q = fixed(7);
        let (ad, _) = assert(&mut q, &cdh).unwrap();
        assert_eq!((q.counter, &ad[33..]), (8, &8u32.to_be_bytes()[..]));

        let att = attestation(&p).unwrap();
        // authData sits at the end, after its byte-string header (148 bytes: 0x58 0x94).
        let ad = &att[att.len() - 148..];
        assert_eq!((&att[att.len() - 150..att.len() - 148], ad[32]), (&[0x58, 148][..], FLAGS | AT));
        assert_eq!(&ad[55..71], &p.credential_id.0[..]);

        let mut broken = p.clone();
        broken.private_key.0.truncate(10);
        assert_eq!(assert(&mut broken, &cdh), Err(BadKey));
    }
}

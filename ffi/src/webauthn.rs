//! What an app needs to answer WebAuthn calls itself, around `PlaintextApp::passkey_assert` and `passkey_register`:
//! the desktop apps the browser extension's (DESIGN "Passkeys in the browser"), and Android's Credential Manager
//! provider, whose system hands over the request's JSON and wants the answer's (DESIGN "Passkeys on Android"):
//! which relying party a page may name, the clientDataJSON the browser would have made, and the parts of a new
//! passkey's attestation that sites read through `getPublicKey()` and `getAuthenticatorData()`.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};

pub use plaintext_client::plaintext_core::crypto::client_data;
pub use plaintext_client::plaintext_core::passkey::registration_parts;
use plaintext_client::plaintext_core::site;

use crate::{PasskeyAssertion, PasskeyRegistration};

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

/// A relying party a caller may name, and the origin its clientDataJSON carries.
#[derive(uniffi::Record, Debug, PartialEq)]
pub struct RelyingParty {
    pub rp_id: String,
    pub origin: String,
}

/// [relying_party] for the apps: `page` is the origin a browser vouched for (Android's `CallingAppInfo`).
#[uniffi::export]
pub fn webauthn_relying_party(rp_id: String, page: String) -> Option<RelyingParty> {
    relying_party(&rp_id, &page).map(|(rp_id, origin)| RelyingParty { rp_id, origin })
}

/// A WebAuthn request's options, as `PublicKeyCredentialRequestOptionsJSON` or `…CreationOptionsJSON` give them.
#[derive(uniffi::Record, Debug, PartialEq)]
pub struct WebauthnRequest {
    /// Lowercase; never empty.
    pub rp_id: String,
    pub challenge: Vec<u8>,
    /// Sign-in: the passkeys the site takes (none: any of yours for it). New passkey: the ones it has already
    /// (`excludeCredentials`).
    pub credentials: Vec<Vec<u8>>,
    /// New passkey only: the user's handle (1 to 64 bytes) and name, the site's name, and whether Plaintext can
    /// make what it asks for (ES256, and not only a security key).
    pub user_handle: Vec<u8>,
    pub user_name: String,
    pub rp_name: String,
    pub supported: bool,
}

fn bytes(v: &Value) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(v.as_str()?.trim_end_matches('=')).ok()
}

fn b64(b: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(b)
}

/// The options of a sign-in (`rpId`) or a new passkey (`rp.id`, `user`): None when malformed, or a new passkey
/// without a usable user handle.
#[uniffi::export]
pub fn webauthn_request(json: String) -> Option<WebauthnRequest> {
    let v: Value = serde_json::from_str(&json).ok()?;
    let create = v.get("rp").is_some();
    let rp_id = if create { &v["rp"]["id"] } else { &v["rpId"] }.as_str()?.to_ascii_lowercase();
    let challenge = bytes(&v["challenge"]).filter(|c| !c.is_empty() && c.len() <= 1024)?;
    let list = if create { &v["excludeCredentials"] } else { &v["allowCredentials"] };
    // One that doesn't read fails it all: an allow list without it would allow any.
    let credentials = list.as_array().map_or(Some(vec![]), |a| a.iter().map(|c| bytes(&c["id"])).collect())?;
    let text = |v: &Value| v.as_str().unwrap_or_default().chars().take(256).collect::<String>();
    let (mut user_handle, mut user_name, mut supported) = (vec![], String::new(), false);
    if create {
        user_handle = bytes(&v["user"]["id"]).filter(|u| !u.is_empty() && u.len() <= 64)?;
        user_name = Some(text(&v["user"]["name"])).filter(|n| !n.is_empty()).unwrap_or_else(|| text(&v["user"]["displayName"]));
        let es256 = v["pubKeyCredParams"].as_array().is_some_and(|a| a.iter().any(|p| p["alg"].as_i64() == Some(-7)));
        supported = es256 && v["authenticatorSelection"]["authenticatorAttachment"] != "cross-platform";
    }
    (!rp_id.is_empty()).then(|| WebauthnRequest { rp_id, challenge, credentials, user_handle, user_name, rp_name: text(&v["rp"]["name"]), supported })
}

/// clientDataJSON for a caller that didn't hash its own (an app: `origin` is `android:apk-key-hash:…`).
#[uniffi::export]
pub fn webauthn_client_data(kind: String, challenge: Vec<u8>, origin: String) -> Vec<u8> {
    client_data(&kind, &challenge, &origin)
}

/// A sign-in's `PublicKeyCredential` as JSON. `client_data`: what [webauthn_client_data] made, or None when the
/// browser hashed its own (it puts its own in).
#[uniffi::export]
pub fn webauthn_assertion_json(credential_id: Vec<u8>, assertion: PasskeyAssertion, client_data: Option<Vec<u8>>) -> String {
    let mut r = json!({ "authenticatorData": b64(&assertion.authenticator_data), "signature": b64(&assertion.signature) });
    if !assertion.user_handle.is_empty() {
        r["userHandle"] = json!(b64(&assertion.user_handle));
    }
    credential(&credential_id, r, client_data, json!({}))
}

/// A new passkey's `PublicKeyCredential` as JSON; None when the attestation isn't one core makes.
#[uniffi::export]
pub fn webauthn_registration_json(registration: PasskeyRegistration, client_data: Option<Vec<u8>>) -> Option<String> {
    let (ad, spki) = registration_parts(&registration.attestation_object)?;
    let r = json!({
        "attestationObject": b64(&registration.attestation_object), "authenticatorData": b64(&ad), "publicKey": b64(&spki),
        "publicKeyAlgorithm": -7, "transports": ["internal"],
    });
    Some(credential(&registration.credential_id, r, client_data, json!({ "credProps": { "rk": true } })))
}

fn credential(id: &[u8], mut response: Value, client_data: Option<Vec<u8>>, extensions: Value) -> String {
    // The browser replaces it with its own when it hashed that.
    response["clientDataJSON"] = json!(client_data.map(|c| b64(&c)).unwrap_or_default());
    json!({
        "id": b64(id), "rawId": b64(id), "type": "public-key", "authenticatorAttachment": "platform",
        "response": response, "clientExtensionResults": extensions,
    })
    .to_string()
}

/// Whether the site's Digital Asset Links file (`https://<rp>/.well-known/assetlinks.json`) lets the Android app
/// `package`, signed with the certificate whose SHA-256 is `cert`, use its logins and passkeys.
#[uniffi::export]
pub fn asset_links_allow(json: String, package: String, cert: Vec<u8>) -> bool {
    let Ok(Value::Array(statements)) = serde_json::from_str::<Value>(&json) else { return false };
    let fingerprint = cert.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
    statements.iter().any(|s| {
        let t = &s["target"];
        let relation = s["relation"].as_array().is_some_and(|r| r.iter().any(|x| x == "delegate_permission/common.get_login_creds"));
        relation
            && t["namespace"] == "android_app"
            && t["package_name"] == package.as_str()
            && t["sha256_cert_fingerprints"].as_array().is_some_and(|f| f.iter().any(|x| x.as_str().is_some_and(|x| x.eq_ignore_ascii_case(&fingerprint))))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relying_parties() {
        let rp = |id: &str, page: &str| relying_party(id, page);
        assert_eq!(rp("", "https://github.com/login"), Some(("github.com".into(), "https://github.com".into())));
        assert_eq!(rp("example.com", "https://login.Example.com:443/x"), Some(("example.com".into(), "https://login.example.com".into())));
        assert_eq!(rp("Login.example.com", "https://login.example.com:8443/"), Some(("login.example.com".into(), "https://login.example.com:8443".into())));
        assert_eq!(rp("localhost", "http://localhost:8090/"), Some(("localhost".into(), "http://localhost:8090".into())));
        // Another site, a sibling, a parent's public suffix, or a look-alike.
        assert_eq!(rp("example.org", "https://example.com/"), None);
        assert_eq!(rp("login.example.com", "https://evil.example.com/"), None);
        assert_eq!(rp("github.io", "https://a.github.io/"), None);
        assert_eq!(rp("co.uk", "https://a.co.uk/"), None);
        assert_eq!(rp("ample.com", "https://example.com/"), None);
        // Plain http off this machine, IP addresses, and user info.
        assert_eq!(rp("", "http://example.com/"), None);
        assert_eq!(rp("0.1", "https://10.0.0.1/"), None);
        assert_eq!(rp("", "https://10.0.0.1/"), None);
        assert_eq!(rp("", "https://[::1]/"), None);
        assert_eq!(rp("", "https://a@example.com/"), None);
        assert_eq!(rp("", "https://example.com./"), None);
        assert_eq!(rp("", "https://example.com.:8443/"), None);
        assert_eq!(rp("", "example.com"), None);
        assert_eq!(rp("", "file:///etc/passwd"), None);
    }

    #[test]
    fn client_data_as_browsers_make_it() {
        assert_eq!(
            String::from_utf8(client_data("webauthn.get", b"hi", "https://a.com")).unwrap(),
            r#"{"type":"webauthn.get","challenge":"aGk","origin":"https://a.com","crossOrigin":false}"#
        );
    }

    #[test]
    fn android_requests() {
        let get = webauthn_request(r#"{"rpId":"WebAuthn.io","challenge":"aGk","allowCredentials":[{"id":"AQI","type":"public-key"}],"userVerification":"preferred"}"#.into()).unwrap();
        assert_eq!((get.rp_id.as_str(), get.challenge.as_slice(), get.credentials), ("webauthn.io", &b"hi"[..], vec![vec![1, 2]]));
        let create = |extra: &str| webauthn_request(format!(r#"{{"rp":{{"id":"a.com","name":"A"}},"user":{{"id":"dQ","name":"","displayName":"Al"}},"challenge":"aGk=","excludeCredentials":[{{"id":"Aw"}}]{extra}}}"#));
        let c = create(r#","pubKeyCredParams":[{"type":"public-key","alg":-8},{"type":"public-key","alg":-7}]"#).unwrap();
        assert_eq!((c.rp_id.as_str(), c.rp_name.as_str(), c.user_handle, c.user_name.as_str(), c.credentials, c.supported), ("a.com", "A", b"u".to_vec(), "Al", vec![vec![3]], true));
        assert!(!create(r#","pubKeyCredParams":[{"alg":-257}]"#).unwrap().supported);
        assert!(!create(r#","pubKeyCredParams":[{"alg":-7}],"authenticatorSelection":{"authenticatorAttachment":"cross-platform"}"#).unwrap().supported);
        // No user handle, an empty rp id, or no challenge.
        assert_eq!(webauthn_request(r#"{"rp":{"id":"a.com"},"user":{"id":""},"challenge":"aGk"}"#.into()), None);
        assert_eq!(webauthn_request(r#"{"rpId":"","challenge":"aGk"}"#.into()), None);
        assert_eq!(webauthn_request(r#"{"rpId":"a.com"}"#.into()), None);
        assert_eq!(webauthn_request(r#"{"rpId":"a.com","challenge":"aGk","allowCredentials":[{"id":"AQI"},{"id":"!"}]}"#.into()), None);
    }

    #[test]
    fn android_responses() {
        let a = PasskeyAssertion { authenticator_data: vec![1], signature: vec![2], user_handle: vec![] };
        let v: Value = serde_json::from_str(&webauthn_assertion_json(vec![9], a, Some(b"cd".to_vec()))).unwrap();
        assert_eq!(v["id"], "CQ");
        assert_eq!(v["response"], json!({ "authenticatorData": "AQ", "signature": "Ag", "clientDataJSON": "Y2Q" }));
        let p = plaintext_client::plaintext_core::passkey::new("a.com", b"u", "al", 0);
        let reg = PasskeyRegistration { credential_id: p.credential_id.0.clone(), attestation_object: plaintext_client::plaintext_core::passkey::attestation(&p).unwrap() };
        let v: Value = serde_json::from_str(&webauthn_registration_json(reg, None).unwrap()).unwrap();
        assert_eq!((v["rawId"].as_str().unwrap(), v["response"]["clientDataJSON"].as_str(), v["response"]["publicKeyAlgorithm"].as_i64()), (b64(&p.credential_id.0).as_str(), Some(""), Some(-7)));
        assert!(webauthn_registration_json(PasskeyRegistration { credential_id: vec![], attestation_object: vec![0xa3] }, None).is_none());
    }

    #[test]
    fn asset_links() {
        let file = r#"[{"relation":["delegate_permission/common.handle_all_urls","delegate_permission/common.get_login_creds"],
            "target":{"namespace":"android_app","package_name":"com.a","sha256_cert_fingerprints":["0a:FF"]}}]"#;
        assert!(asset_links_allow(file.into(), "com.a".into(), vec![0x0a, 0xff]));
        assert!(!asset_links_allow(file.into(), "com.b".into(), vec![0x0a, 0xff]));
        assert!(!asset_links_allow(file.into(), "com.a".into(), vec![0x0a, 0xfe]));
        assert!(!asset_links_allow(file.replace(r#","delegate_permission/common.get_login_creds""#, ""), "com.a".into(), vec![0x0a, 0xff]));
        assert!(!asset_links_allow("{}".into(), "com.a".into(), vec![0x0a, 0xff]));
    }
}

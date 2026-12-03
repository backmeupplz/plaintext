//! What a desktop app needs to answer the browser extension's WebAuthn calls itself (DESIGN "Passkeys in the
//! browser"), around `Plaintext::passkey_assert` and `passkey_register`: which relying party a page may name, the
//! clientDataJSON the browser would have made, and the parts of a new passkey's attestation that sites read through
//! `getPublicKey()` and `getAuthenticatorData()`. Plain Rust, not exported to the Swift, Kotlin and C# bindings,
//! whose systems do this themselves.

pub use plaintext_client::plaintext_core::crypto::client_data;
pub use plaintext_client::plaintext_core::passkey::registration_parts;
use plaintext_client::plaintext_core::site;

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
}

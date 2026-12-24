//! *Send feedback…*: the email every app opens, worded the same everywhere (UI.md "Feedback"). The body carries only
//! what helps answer it: the app, the system, the device model, the language and whether the person uses Plaintext
//! Cloud or a server of their own, never a server's address, a username or anything from a vault. The web app and the
//! extension write the same email in extension/lib/ui.js (`feedbackMail`); their tests pin the same text as these.

/// Where feedback goes.
pub const SUPPORT: &str = "support@borodutch.com";
/// Plaintext Cloud's address, the hosted server.
pub const CLOUD: &str = "https://vault.getplaintext.org";

/// What the app knows about itself. Empty fields are left out of the details.
#[derive(Debug, Clone, Default)]
pub struct About {
    /// Where it runs, as the subject names it: iPhone, iPad, Mac, Android, Windows, Linux, Web, Extension or CLI.
    pub platform: String,
    pub version: String,
    pub build: String,
    /// The system and its version, e.g. `iOS 26.1`.
    pub os: String,
    /// The hardware model (`iPhone17,1`, `Pixel 9`), never the name the person gave the device.
    pub device: String,
    /// The app's language, e.g. `en-US`.
    pub language: String,
    /// The accounts' server addresses; only whether each is Plaintext Cloud is written.
    pub servers: Vec<String>,
}

/// The email, ready to open or copy.
#[derive(Debug, Clone, PartialEq)]
pub struct Feedback {
    pub subject: String,
    /// Two empty lines to write in, then `--` and the details.
    pub body: String,
    /// `mailto:` with the subject and body, percent-encoded.
    pub url: String,
    /// For when there's no mail app: the address, the subject and the details, to paste into any email.
    pub text: String,
}

pub fn feedback(a: &About) -> Feedback {
    let v = if a.version.is_empty() { String::new() } else { format!(" {}", a.version) };
    let subject = format!("Plaintext feedback ({}{v})", a.platform);
    let app = match a.build.as_str() {
        "" => format!("Plaintext {}{v}", a.platform),
        b => format!("Plaintext {}{v} ({b})", a.platform),
    };
    let cloud = a.servers.iter().filter(|s| is_cloud(s)).count();
    let server = match (cloud, a.servers.len() - cloud) {
        (0, 0) => "",
        (_, 0) => "Plaintext Cloud",
        (0, _) => "self-hosted",
        _ => "Plaintext Cloud and self-hosted",
    };
    let details: String = [("App", app.as_str()), ("System", &a.os), ("Device", &a.device), ("Language", &a.language), ("Server", server)]
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{k}: {v}\n"))
        .collect();
    let body = format!("\n\n--\n{details}");
    let url = format!("mailto:{SUPPORT}?subject={}&body={}", encode(&subject), encode(&body.replace('\n', "\r\n")));
    let text = format!("To: {SUPPORT}\nSubject: {subject}\n\n{details}");
    Feedback { subject, body, url, text }
}

fn is_cloud(server: &str) -> bool {
    server.trim().trim_end_matches('/').eq_ignore_ascii_case(CLOUD)
}

/// Percent-encodes all but RFC 3986's unreserved characters, as `encodeURIComponent` does and `mailto:` needs.
pub(crate) fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_email_everywhere() {
        let a = About {
            platform: "iPhone".into(),
            version: "0.1.9".into(),
            build: "286".into(),
            os: "iOS 26.1".into(),
            device: "iPhone17,1".into(),
            language: "en-US".into(),
            servers: vec!["https://vault.getplaintext.org".into()],
        };
        let f = feedback(&a);
        assert_eq!(f.subject, "Plaintext feedback (iPhone 0.1.9)");
        assert_eq!(f.body, "\n\n--\nApp: Plaintext iPhone 0.1.9 (286)\nSystem: iOS 26.1\nDevice: iPhone17,1\nLanguage: en-US\nServer: Plaintext Cloud\n");
        assert_eq!(
            f.url,
            "mailto:support@borodutch.com?subject=Plaintext%20feedback%20%28iPhone%200.1.9%29&body=%0D%0A%0D%0A--%0D%0AApp%3A%20Plaintext%20iPhone%200.1.9%20%28286%29%0D%0ASystem%3A%20iOS%2026.1%0D%0ADevice%3A%20iPhone17%2C1%0D%0ALanguage%3A%20en-US%0D%0AServer%3A%20Plaintext%20Cloud%0D%0A"
        );
        assert_eq!(f.text, "To: support@borodutch.com\nSubject: Plaintext feedback (iPhone 0.1.9)\n\nApp: Plaintext iPhone 0.1.9 (286)\nSystem: iOS 26.1\nDevice: iPhone17,1\nLanguage: en-US\nServer: Plaintext Cloud\n");

        // Before sign-in there's no server line; a server of one's own is never named.
        let own = About { platform: "Linux".into(), version: "0.1.9".into(), os: "Arch Linux".into(), servers: vec!["https://vault.family.example:8443".into()], ..Default::default() };
        let f = feedback(&own);
        assert_eq!(f.body, "\n\n--\nApp: Plaintext Linux 0.1.9\nSystem: Arch Linux\nServer: self-hosted\n");
        assert!(!f.url.contains("family") && !f.text.contains("family"));
        let mixed = About { servers: vec!["https://VAULT.getplaintext.org/".into(), "http://10.0.0.2:8080".into()], ..own.clone() };
        assert!(feedback(&mixed).body.ends_with("Server: Plaintext Cloud and self-hosted\n"));
        assert!(!feedback(&About { servers: vec![], ..own }).body.contains("Server"));
        // The web app knows no version of its own.
        let web = About { platform: "Web".into(), os: "Firefox 133 on Linux".into(), language: "fr".into(), ..Default::default() };
        let f = feedback(&web);
        assert_eq!(f.subject, "Plaintext feedback (Web)");
        assert_eq!(f.url, "mailto:support@borodutch.com?subject=Plaintext%20feedback%20%28Web%29&body=%0D%0A%0D%0A--%0D%0AApp%3A%20Plaintext%20Web%0D%0ASystem%3A%20Firefox%20133%20on%20Linux%0D%0ALanguage%3A%20fr%0D%0A");
    }
}

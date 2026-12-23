//! The SSH agent (DESIGN "The SSH agent"): the private keys in items, as `ssh`, `git` and other clients of the ssh-agent
//! protocol (draft-ietf-sshm-ssh-agent) may use them. A client lists public keys and asks for signatures; nothing here
//! ever hands out a private key, and nothing a client sends adds, removes or changes one. Which keys there are and
//! whether the person allows a signature is the caller's (`Host`): the desktop apps through the ffi, and
//! `plaintext ssh-agent`. Making keys, importing them and what an item shows of one are in keys.rs.

use std::io::{Read, Write};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use plaintext_core::api::safe_text;
use plaintext_core::item::Item;
use ssh_key::private::{EcdsaKeypair, Ed25519Keypair, KeypairData, PrivateKey, RsaKeypair};
use ssh_key::public::{KeyData, PublicKey};
use ed25519_dalek::Signer;
use ssh_key::{EcdsaCurve, HashAlg, Signature};
use zeroize::Zeroizing;

mod keys;
pub use keys::{Kind, Shown, fill, generate, shown};

/// The most OpenSSH's own agent takes in one message.
const MAX_MESSAGE: usize = 256 * 1024;

// Why a key can't be used, in the app's Settings (they translate these by lookup).
const NO_KEY: &str = /* i18n */ "This item has no private key.";
const PASSPHRASE: &str = /* i18n */ "This key has a passphrase. Edit the item and use Import key to open it.";
const OTHER_KIND: &str = /* i18n */ "This isn't an Ed25519, RSA or ECDSA key.";
const PUTTY: &str = /* i18n */ "This is a PuTTY key. Export it from PuTTYgen as an OpenSSH key.";
const SHORT: &str = /* i18n */ "This RSA key is shorter than 2,048 bits, which is too weak to use.";
const UNREADABLE: &str = /* i18n */ "Plaintext can't read this private key.";
const PUBLIC: &str = /* i18n */ "This is a public key. Import the private one: its file has the same name without .pub.";
const CIPHER: &str = /* i18n */ "Plaintext can't open this kind of passphrase protection. Save a copy without a passphrase, then import that.";

/// A private key the agent can sign with, and the comment its file had.
#[derive(Clone)]
pub struct Key(KeypairData, String);

/// Why a private key isn't read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// It needs its passphrase.
    Passphrase,
    /// The passphrase given isn't it.
    WrongPassphrase,
    /// In English; the apps translate it by lookup.
    Why(&'static str),
}

impl From<&'static str> for Refused {
    fn from(why: &'static str) -> Self {
        Refused::Why(why)
    }
}

impl Key {
    /// The private key an item holds, if it's an SSH key or has a field of that type: read, or why it can't be.
    pub fn of(it: &Item) -> Option<Result<Key, &'static str>> {
        let text = it.sections.iter().flat_map(|s| &s.fields).find(|f| f.kind == "ssh_key" && !f.value.trim().is_empty());
        match text {
            Some(f) => Some(Key::parse(&f.value)),
            None => (it.kind == "ssh_key").then_some(Err(NO_KEY)),
        }
    }

    /// A private key as OpenSSH, PKCS#8, PKCS#1 or SEC1 write it, in PEM. Line breaks don't matter: a paste into a
    /// one-line field turns them into spaces.
    pub fn parse(text: &str) -> Result<Key, &'static str> {
        Key::import(text, "").map_err(|r| match r {
            Refused::Passphrase | Refused::WrongPassphrase => PASSPHRASE,
            Refused::Why(why) => why,
        })
    }

    /// `parse`, for a key that may be behind a passphrase, which is empty until the person was asked for it.
    pub fn import(text: &str, passphrase: &str) -> Result<Key, Refused> {
        let text = text.trim();
        // An item can hold a megabyte, and the `rsa` crate's parser overflows the stack on a number that long before it
        // looks at its size. The longest key it takes (RSA 16384) is a 12 KB file.
        if text.len() > 32 << 10 {
            return Err(UNREADABLE.into());
        }
        if text.starts_with("PuTTY-User-Key-File") {
            return Err(PUTTY.into());
        }
        // `openssl ecparam -genkey` puts the curve's own block first.
        let blocks = text.match_indices("-----BEGIN ").filter_map(|(i, b)| text[i + b.len()..].split_once("-----"));
        let Some((label, rest)) = blocks.into_iter().find(|(label, _)| label.ends_with("PRIVATE KEY")) else {
            let public = ["ssh-", "ecdsa-sha2-", "sk-", "---- BEGIN SSH2 PUBLIC KEY", "-----BEGIN PUBLIC KEY", "-----BEGIN RSA PUBLIC KEY"];
            return Err(if public.iter().any(|p| text.starts_with(p)) { PUBLIC } else { UNREADABLE }.into());
        };
        let body = rest.split_once("-----END ").ok_or(UNREADABLE)?.0;
        let decode = |b: &str| {
            let b64 = Zeroizing::new(b.chars().filter(|c| !c.is_whitespace()).collect::<String>());
            base64::engine::general_purpose::STANDARD.decode(&*b64).map(Zeroizing::new).map_err(|_| Refused::Why(UNREADABLE))
        };
        // PKCS#1's and SEC1's own encryption (`Proc-Type: 4,ENCRYPTED`) is headers before the base64.
        let locked = body.contains("Proc-Type:") || body.contains("DEK-Info:");
        let der = if locked { keys::open_pem(body, passphrase, decode)? } else { decode(body)? };
        let mut comment = String::new();
        let pair = match label {
            "OPENSSH PRIVATE KEY" => {
                let k = keys::open_openssh(PrivateKey::from_bytes(&der).map_err(|_| UNREADABLE)?, passphrase)?;
                comment = safe_text(k.comment().as_str_lossy(), 100, false);
                k.key_data().clone()
            }
            "RSA PRIVATE KEY" => rsa_pair(rsa::pkcs1::DecodeRsaPrivateKey::from_pkcs1_der(&der).ok())?,
            "EC PRIVATE KEY" => p256_pair(p256::SecretKey::from_sec1_der(&der).ok())
                .or_else(|| p384_pair(p384::SecretKey::from_sec1_der(&der).ok()))
                .or_else(|| p521_pair(p521::SecretKey::from_sec1_der(&der).ok()))
                .or_else(|| spelled_out(&der))
                .ok_or(UNREADABLE)?,
            "PRIVATE KEY" => pkcs8(&der)?,
            "ENCRYPTED PRIVATE KEY" => pkcs8(&keys::open_pkcs8(&der, passphrase)?)?,
            "DSA PRIVATE KEY" => return Err(OTHER_KIND.into()),
            _ => return Err(UNREADABLE.into()),
        };
        // OpenSSH's files hold the public half next to the private one: a pair that doesn't match is refused (signing
        // with one can give the private key away), and so is what this can't sign with (DSA, a security key's handle).
        let public = match &pair {
            KeypairData::Ed25519(k) => (Ed25519Keypair::from_seed(&k.private.to_bytes()).public == k.public).then_some(()).ok_or(UNREADABLE),
            KeypairData::Ecdsa(k) => match k {
                EcdsaKeypair::NistP256 { private, .. } => p256_pair(p256::SecretKey::from_slice(private.as_slice()).ok()),
                EcdsaKeypair::NistP384 { private, .. } => p384_pair(p384::SecretKey::from_slice(private.as_slice()).ok()),
                EcdsaKeypair::NistP521 { private, .. } => p521_pair(p521::SecretKey::from_slice(private.as_slice()).ok()),
            }
            .is_some_and(|made| made == pair)
            .then_some(())
            .ok_or(UNREADABLE),
            KeypairData::Rsa(k) => rsa_pair(rsa::PrivateKey::try_from(k).ok()).map(|_| ()),
            _ => Err(OTHER_KIND),
        };
        Ok(public.map(|_| Key(pair, comment))?)
    }

    fn data(&self) -> KeyData {
        KeyData::try_from(&self.0).expect("a pair that isn't encrypted")
    }

    /// The public key as the protocol names a key.
    pub fn blob(&self) -> Vec<u8> {
        PublicKey::from(self.data()).to_bytes().expect("a public key")
    }

    /// `ssh-ed25519 AAAA… comment`, as servers and GitHub take it.
    pub fn public(&self, comment: &str) -> String {
        PublicKey::new(self.data(), safe_text(comment, 100, false)).to_openssh().expect("a public key")
    }

    /// `SHA256:…`, as `ssh-add -l` shows it.
    pub fn fingerprint(&self) -> String {
        self.data().fingerprint(HashAlg::Sha256).to_string()
    }

    /// "Ed25519", "RSA 4096", "ECDSA P-256".
    pub fn algorithm(&self) -> String {
        match &self.0 {
            KeypairData::Ed25519(_) => "Ed25519".into(),
            KeypairData::Rsa(k) => format!("RSA {}", rsa_bits(k)),
            KeypairData::Ecdsa(k) => match k.curve() {
                EcdsaCurve::NistP256 => "ECDSA P-256",
                EcdsaCurve::NistP384 => "ECDSA P-384",
                EcdsaCurve::NistP521 => "ECDSA P-521",
            }
            .into(),
            _ => String::new(),
        }
    }

    /// RSA signs with SHA-2 only: a client that asks for neither wants SHA-1's `ssh-rsa`, which OpenSSH turned off in
    /// 8.8, and gets nothing.
    fn signs(&self, flags: u32) -> bool {
        !matches!(self.0, KeypairData::Rsa(_)) || flags & (RSA_SHA2_256 | RSA_SHA2_512) != 0
    }

    /// The signature blob for `data`.
    fn sign(&self, data: &[u8], flags: u32) -> Option<Vec<u8>> {
        let sig: Signature = match &self.0 {
            KeypairData::Rsa(k) if flags & RSA_SHA2_512 != 0 => (k, Some(HashAlg::Sha512)).try_sign(data).ok()?,
            KeypairData::Rsa(k) if flags & RSA_SHA2_256 != 0 => (k, Some(HashAlg::Sha256)).try_sign(data).ok()?,
            KeypairData::Rsa(_) => return None,
            k => k.try_sign(data).ok()?,
        };
        sig.try_into().ok()
    }
}

/// A PKCS#8 key: whichever of the kinds it says it is.
fn pkcs8(der: &[u8]) -> Result<KeypairData, &'static str> {
    use rsa::pkcs8::{DecodePrivateKey, PrivateKeyInfoRef};
    let info = PrivateKeyInfoRef::try_from(der).map_err(|_| UNREADABLE)?;
    match info.algorithm.oid.to_string().as_str() {
        "1.3.101.112" => ed25519_dalek::SigningKey::from_pkcs8_der(der).map(|k| KeypairData::Ed25519(k.into())).map_err(|_| UNREADABLE),
        "1.2.840.113549.1.1.1" => rsa_pair(rsa::PrivateKey::from_pkcs8_der(der).ok()),
        "1.2.840.10045.2.1" => p256_pair(p256::SecretKey::from_pkcs8_der(der).ok())
            .or_else(|| p384_pair(p384::SecretKey::from_pkcs8_der(der).ok()))
            .or_else(|| p521_pair(p521::SecretKey::from_pkcs8_der(der).ok()))
            .or_else(|| spelled_out(info.private_key.as_bytes()))
            .ok_or(UNREADABLE),
        _ => Err(OTHER_KIND),
    }
}

/// A SEC1 key whose curve is written out in numbers rather than named, as the Mac's `ssh-keygen -m PEM` does and the
/// crates don't read, or whose number lost its leading zeros: the public key next to it says which curve, by its length,
/// and has to be the one it makes.
fn spelled_out(der: &[u8]) -> Option<KeypairData> {
    fn tlv<'a>(r: &mut &'a [u8], tag: u8) -> Option<&'a [u8]> {
        let (&[t, first], mut rest) = r.split_first_chunk::<2>()?;
        let mut len = first as usize;
        if first > 0x80 {
            let (n, after) = rest.split_at_checked(first as usize - 0x80).filter(|(n, _)| n.len() <= 3)?;
            (len, rest) = (n.iter().fold(0, |l, b| l << 8 | *b as usize), after);
        }
        let (v, rest) = rest.split_at_checked(len)?;
        *r = rest;
        (t == tag).then_some(v)
    }
    let mut der = der;
    let r = &mut tlv(&mut der, 0x30)?;
    tlv(r, 0x02)?;
    let d = tlv(r, 0x04)?;
    if r.first() == Some(&0xa0) {
        tlv(r, 0xa0)?;
    }
    let mut point = tlv(r, 0xa1)?;
    let point = tlv(&mut point, 0x03)?.strip_prefix(&[0])?;
    let size = point.len() / 2;
    let d = Zeroizing::new([vec![0; size.checked_sub(d.len())?], d.to_vec()].concat());
    let pair = match size {
        32 => p256_pair(p256::SecretKey::from_slice(&d).ok()),
        48 => p384_pair(p384::SecretKey::from_slice(&d).ok()),
        66 => p521_pair(p521::SecretKey::from_slice(&d).ok()),
        _ => None,
    }?;
    matches!(&pair, KeypairData::Ecdsa(k) if k.public_key_bytes() == point).then_some(pair)
}

fn rsa_pair(k: Option<rsa::PrivateKey>) -> Result<KeypairData, &'static str> {
    let k = RsaKeypair::try_from(k.ok_or(UNREADABLE)?).map_err(|_| UNREADABLE)?;
    if rsa_bits(&k) < 2048 { Err(SHORT) } else { Ok(KeypairData::Rsa(k)) }
}

fn rsa_bits(k: &RsaKeypair) -> usize {
    let n = k.public().n().as_bytes();
    let zeros = n.iter().take_while(|b| **b == 0).count();
    (n.len() - zeros) * 8 - n.get(zeros).map_or(0, |b| b.leading_zeros() as usize)
}

macro_rules! ecdsa_pair {
    ($f:ident, $krate:ident, $curve:ident) => {
        fn $f(k: Option<$krate::SecretKey>) -> Option<KeypairData> {
            let k = k?;
            Some(KeypairData::Ecdsa(EcdsaKeypair::$curve { public: $krate::elliptic_curve::sec1::ToSec1Point::to_sec1_point(&k.public_key(), false), private: k.into() }))
        }
    };
}
ecdsa_pair!(p256_pair, p256, NistP256);
ecdsa_pair!(p384_pair, p384, NistP384);
ecdsa_pair!(p521_pair, p521, NistP521);

// ---------- The protocol ----------

const FAILURE: u8 = 5;
const SUCCESS: u8 = 6;
const REQUEST_IDENTITIES: u8 = 11;
const IDENTITIES_ANSWER: u8 = 12;
const SIGN_REQUEST: u8 = 13;
const SIGN_RESPONSE: u8 = 14;
const EXTENSION: u8 = 27;
const RSA_SHA2_256: u32 = 2;
const RSA_SHA2_512: u32 = 4;

/// A key offered to clients, with the item's title for its comment.
pub struct Offer {
    pub title: String,
    pub key: Key,
}

/// What a client wants signed, as the person is asked about it. Every text is safe to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    /// The program that asked, or empty when the system doesn't say.
    pub program: String,
    /// The key's title.
    pub key: String,
    /// Signing in over SSH: the username there.
    pub user: Option<String>,
    /// Signing a file or a commit (`ssh-keygen -Y sign`): for what, `git` for commits and tags.
    pub namespace: Option<String>,
    /// A server the person is connected to asks, through agent forwarding (OpenSSH 8.9 and later say so).
    pub forwarded: bool,
}

/// Whose keys these are. Both calls may wait for the person.
pub trait Host: Send + Sync {
    /// The keys to offer, in the order clients should try them; none while it's locked and stays so. `forwarded` as
    /// `Ask`'s.
    fn keys(&self, forwarded: bool) -> Vec<Offer>;
    /// Whether to sign, checked right before: also false when it locked while the person was asked. `here`: whether the
    /// client is still there, for one that waited for its turn to be asked about.
    fn allow(&self, ask: &Ask, key: &Key, here: &dyn Fn() -> bool) -> bool;
}

/// When the person last turned down what a server asks through agent forwarding: for a while after it, forwarded requests
/// are refused unasked, so a server can't bring up one prompt after another until one is allowed.
#[derive(Default)]
pub struct Refusal(Mutex<Option<Instant>>);

impl Refusal {
    pub fn note(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }

    pub fn recent(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed() < Duration::from_secs(10))
    }
}

/// One client's connection.
pub struct Client {
    program: String,
    forwarded: bool,
}

impl Client {
    pub fn new(program: &str) -> Client {
        Client { program: safe_text(program, 60, false), forwarded: false }
    }

    /// The answer to one message (without its length, as `talk` frames it).
    pub fn answer(&mut self, host: &dyn Host, msg: &[u8], here: &dyn Fn() -> bool) -> Vec<u8> {
        self.reply(host, msg, here).unwrap_or_else(|| vec![FAILURE])
    }

    fn reply(&mut self, host: &dyn Host, msg: &[u8], here: &dyn Fn() -> bool) -> Option<Vec<u8>> {
        let (kind, mut r) = msg.split_first()?;
        match *kind {
            REQUEST_IDENTITIES => {
                let mut keys: Vec<(Vec<u8>, String)> = vec![];
                for o in host.keys(self.forwarded) {
                    let blob = o.key.blob();
                    // The same key in two items is one key.
                    if !keys.iter().any(|(b, _)| *b == blob) {
                        // A server at the other end of a forwarded connection doesn't read the vault's titles.
                        keys.push((blob, if self.forwarded { String::new() } else { safe_text(&o.title, 100, false) }));
                    }
                }
                let mut out = vec![IDENTITIES_ANSWER];
                out.extend((keys.len() as u32).to_be_bytes());
                for (blob, comment) in &keys {
                    put(&mut out, blob);
                    put(&mut out, comment.as_bytes());
                }
                Some(out)
            }
            SIGN_REQUEST => {
                let (blob, data, flags) = (take(&mut r)?, take(&mut r)?, u32::from_be_bytes(r.try_into().ok()?));
                let o = host.keys(self.forwarded).into_iter().find(|o| o.key.blob() == blob && o.key.signs(flags))?;
                let (user, namespace) = purpose(data);
                let ask = Ask { program: self.program.clone(), key: safe_text(&o.title, 100, false), user, namespace, forwarded: self.forwarded };
                if !host.allow(&ask, &o.key, here) {
                    return None;
                }
                let mut out = vec![SIGN_RESPONSE];
                put(&mut out, &o.key.sign(data, flags)?);
                Some(out)
            }
            EXTENSION => {
                // OpenSSH says first thing which connection this is for, and whether it's a forwarded one. The flag only
                // ever makes this ask more, so its signature needn't be checked; once set it stays, since everything
                // after it comes from the server.
                if take(&mut r)? != b"session-bind@openssh.com" {
                    return None;
                }
                let (_host_key, _session, _signature) = (take(&mut r)?, take(&mut r)?, take(&mut r)?);
                self.forwarded |= *r.first()? != 0;
                Some(vec![SUCCESS])
            }
            // Adding, removing and locking keys: the vault's are changed in Plaintext.
            _ => None,
        }
    }
}

/// Answer one client until it leaves (`here` says whether it has).
pub fn talk(conn: &mut (impl Read + Write), host: &dyn Host, program: &str, here: &dyn Fn() -> bool) {
    let mut client = Client::new(program);
    let mut len = [0u8; 4];
    while conn.read_exact(&mut len).is_ok() {
        let n = u32::from_be_bytes(len) as usize;
        if n > MAX_MESSAGE {
            return;
        }
        let mut msg = vec![0u8; n];
        if conn.read_exact(&mut msg).is_err() {
            return;
        }
        let mut out = vec![];
        put(&mut out, &client.answer(host, &msg, here));
        if conn.write_all(&out).and_then(|()| conn.flush()).is_err() {
            return;
        }
    }
}

/// What `data` is a signature for: a username (`publickey` in RFC 4252 7, and OpenSSH's host-bound version of it), or
/// `ssh-keygen -Y sign`'s namespace. Neither for anything else.
fn purpose(data: &[u8]) -> (Option<String>, Option<String>) {
    let text = |b: &[u8]| safe_text(&String::from_utf8_lossy(b), 60, false);
    if let Some(mut r) = data.strip_prefix(b"SSHSIG") {
        return (None, take(&mut r).map(text));
    }
    let mut r = data;
    let user = (|| {
        take(&mut r)?;
        r = r.strip_prefix(&[50])?; // SSH_MSG_USERAUTH_REQUEST
        let (user, service, method) = (take(&mut r)?, take(&mut r)?, take(&mut r)?);
        (service == b"ssh-connection" && method.starts_with(b"publickey")).then(|| text(user))
    })();
    (user, None)
}

/// The protocol's `string`: a big-endian u32 length, then that many bytes.
fn take<'a>(r: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (len, rest) = r.split_first_chunk::<4>()?;
    let (s, rest) = rest.split_at_checked(u32::from_be_bytes(*len) as usize)?;
    *r = rest;
    Some(s)
}

fn put(out: &mut Vec<u8>, s: &[u8]) {
    out.extend((s.len() as u32).to_be_bytes());
    out.extend(s);
}

// Last in the file: tools/i18n.py reads the texts only up to here.
#[cfg(test)]
mod tests {
    use super::*;
    use plaintext_core::item::{Field, Section};
    use rsa::pkcs1::EncodeRsaPrivateKey;
    use rsa::pkcs8::EncodePrivateKey;
    use ssh_key::{LineEnding, SshSig};

    fn pem(label: &str, der: &[u8]) -> String {
        let b64 = base64::engine::general_purpose::STANDARD.encode(der);
        let lines: Vec<&str> = b64.as_bytes().chunks(64).map(|l| std::str::from_utf8(l).unwrap()).collect();
        format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
    }

    fn openssh(k: KeypairData) -> String {
        PrivateKey::new(k, "me@laptop").unwrap().to_openssh(LineEnding::LF).unwrap().to_string()
    }

    fn rsa_key(bits: usize) -> rsa::PrivateKey {
        // The generator `ed25519-dalek` and `rsa` take: seeded, so a failure repeats.
        struct Rng(u64);
        impl rsa::rand_core::TryRng for Rng {
            type Error = std::convert::Infallible;
            fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
                self.try_next_u64().map(|n| (n >> 32) as u32)
            }
            fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
                self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                Ok(z ^ (z >> 31))
            }
            fn try_fill_bytes(&mut self, b: &mut [u8]) -> Result<(), Self::Error> {
                for c in b.chunks_mut(8) {
                    let n = self.try_next_u64()?.to_le_bytes();
                    c.copy_from_slice(&n[..c.len()]);
                }
                Ok(())
            }
        }
        impl rsa::rand_core::TryCryptoRng for Rng {}
        rsa::PrivateKey::new(&mut Rng(7), bits).unwrap()
    }

    struct Keys(Vec<Offer>, Mutex<Vec<Ask>>, bool);

    impl Host for Keys {
        fn keys(&self, _: bool) -> Vec<Offer> {
            self.0.iter().map(|o| Offer { title: o.title.clone(), key: o.key.clone() }).collect()
        }
        fn allow(&self, ask: &Ask, _: &Key, _: &dyn Fn() -> bool) -> bool {
            self.1.lock().unwrap().push(ask.clone());
            self.2
        }
    }

    fn message(kind: u8, parts: &[&[u8]], tail: &[u8]) -> Vec<u8> {
        let mut m = vec![kind];
        parts.iter().for_each(|p| put(&mut m, p));
        m.extend(tail);
        m
    }

    /// RFC 4252's data to sign for a public-key sign-in as `user`.
    fn userauth(user: &str, blob: &[u8]) -> Vec<u8> {
        let mut d = vec![];
        put(&mut d, &[9; 32]);
        d.push(50);
        [user.as_bytes(), b"ssh-connection", b"publickey"].iter().for_each(|s| put(&mut d, s));
        d.push(1);
        put(&mut d, b"ssh-ed25519");
        put(&mut d, blob);
        d
    }

    #[test]
    fn every_format_reads_as_the_same_key() {
        let ed = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let (p2, p3, p5) = (p256::SecretKey::from_slice(&[7; 32]).unwrap(), p384::SecretKey::from_slice(&[7; 48]).unwrap(), p521::SecretKey::from_slice(&[[0u8; 2].as_slice(), &[7; 64]].concat()).unwrap());
        let rsa = rsa_key(2048);
        let cases = [
            ("Ed25519", openssh(KeypairData::Ed25519(ed.clone().into())), vec![pem("PRIVATE KEY", &[&hex::decode("302e020100300506032b657004220420").unwrap()[..], &[7; 32]].concat())]),
            ("ECDSA P-256", openssh(p256_pair(Some(p2.clone())).unwrap()), vec![
                pem("PRIVATE KEY", p2.to_pkcs8_der().unwrap().as_bytes()),
                pem("EC PRIVATE KEY", &p2.to_sec1_der().unwrap()),
                // As `openssl ecparam -genkey` writes it.
                format!("{}{}", pem("EC PARAMETERS", &hex::decode("06082a8648ce3d030107").unwrap()), pem("EC PRIVATE KEY", &p2.to_sec1_der().unwrap())),
            ]),
            ("ECDSA P-384", openssh(p384_pair(Some(p3.clone())).unwrap()), vec![pem("PRIVATE KEY", p3.to_pkcs8_der().unwrap().as_bytes()), pem("EC PRIVATE KEY", &p3.to_sec1_der().unwrap())]),
            ("ECDSA P-521", openssh(p521_pair(Some(p5.clone())).unwrap()), vec![pem("PRIVATE KEY", p5.to_pkcs8_der().unwrap().as_bytes()), pem("EC PRIVATE KEY", &p5.to_sec1_der().unwrap())]),
            ("RSA 2048", openssh(rsa_pair(Some(rsa.clone())).unwrap()), vec![pem("PRIVATE KEY", rsa.to_pkcs8_der().unwrap().as_bytes()), pem("RSA PRIVATE KEY", rsa.to_pkcs1_der().unwrap().as_bytes())]),
        ];
        for (name, first, others) in cases {
            let k = Key::parse(&first).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(k.algorithm(), name);
            assert!(k.fingerprint().starts_with("SHA256:") && k.public("me").ends_with(" me"), "{name}");
            for o in others {
                assert_eq!(Key::parse(&o).unwrap_or_else(|e| panic!("{name}: {e}: {}", &o[..30])).blob(), k.blob(), "{name}");
            }
            // Pasted into a one-line field, or saved on Windows.
            for paste in [first.replace('\n', " "), first.replace('\n', "\r"), first.replace('\n', "\r\n"), format!("\n  {first}\n\n")] {
                assert_eq!(Key::parse(&paste).map_err(|e| format!("{name}: {e}")).unwrap().blob(), k.blob());
            }
            // Each signs what its public key verifies.
            let public = PublicKey::from_openssh(&k.public("me")).unwrap();
            for flags in [RSA_SHA2_256, RSA_SHA2_512] {
                let sig = Signature::try_from(k.sign(b"hello", flags).unwrap().as_slice()).unwrap();
                ed25519_dalek::Verifier::verify(public.key_data(), b"hello", &sig).unwrap_or_else(|e| panic!("{name}: {e}"));
            }
            // SHA-1's ssh-rsa isn't made.
            assert_eq!(k.sign(b"hello", 0).is_none(), name.starts_with("RSA"), "{name}");
        }
    }

    /// The Mac's `ssh-keygen -m PEM`: the curve in numbers, and a private number without its leading zeros.
    #[test]
    fn a_curve_spelled_out() {
        fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
            let len = if body.len() < 128 { vec![body.len() as u8] } else { vec![0x82, (body.len() >> 8) as u8, body.len() as u8] };
            [&[tag][..], &len, body].concat()
        }
        let d = [[0u8; 2].as_slice(), &[7; 64]].concat();
        let Some(KeypairData::Ecdsa(k)) = p521_pair(p521::SecretKey::from_slice(&d).ok()) else { panic!() };
        let sec1 = |point: &[u8]| {
            let point = tlv(0xa1, &tlv(3, &[&[0], point].concat()));
            tlv(0x30, &[tlv(2, &[1]), tlv(4, &d[2..]), tlv(0xa0, &tlv(0x30, &tlv(2, &[1]))), point].concat())
        };
        assert_eq!(Key::parse(&pem("EC PRIVATE KEY", &sec1(k.public_key_bytes()))).unwrap().algorithm(), "ECDSA P-521");
        assert!(Key::parse(&pem("EC PRIVATE KEY", &sec1(&[&[4][..], &[7; 132]].concat()))).is_err(), "another key's public half");
    }

    #[test]
    fn a_key_it_cant_use_says_why() {
        let why = |t: &str| Key::parse(t).err().unwrap();
        assert_eq!(why("hunter2"), UNREADABLE);
        assert_eq!(why("-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----"), UNREADABLE);
        assert_eq!(why("-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n-----END ENCRYPTED PRIVATE KEY-----"), CIPHER);
        assert_eq!(why("-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,000102030405060708090A0B0C0D0E0F\n\nAAAA\n-----END RSA PRIVATE KEY-----"), PASSPHRASE);
        assert_eq!(why("PuTTY-User-Key-File-3: ssh-ed25519\n"), PUTTY);
        assert_eq!(why("-----BEGIN DSA PRIVATE KEY-----\nAAAA\n-----END DSA PRIVATE KEY-----"), OTHER_KIND);
        assert_eq!(why(&pem("PRIVATE KEY", rsa_key(1024).to_pkcs8_der().unwrap().as_bytes())), SHORT);
        // The public half of another key next to this private one.
        let (a, b) = (ed25519_dalek::SigningKey::from_bytes(&[1; 32]), ed25519_dalek::SigningKey::from_bytes(&[2; 32]));
        let text = openssh(KeypairData::Ed25519(a.clone().into()));
        let mut raw = base64::engine::general_purpose::STANDARD.decode(text.lines().filter(|l| !l.starts_with('-')).collect::<String>()).unwrap();
        let (theirs, ours) = (b.verifying_key().to_bytes(), a.verifying_key().to_bytes());
        while let Some(i) = raw.windows(32).position(|w| w == ours) {
            raw[i..i + 32].copy_from_slice(&theirs);
        }
        assert_eq!(why(&pem("OPENSSH PRIVATE KEY", &raw)), UNREADABLE);
        // From an item: its first field of the type, whatever its kind; a login without one isn't a key at all.
        let field = |kind: &str, value: &str| Field { label: "private key".into(), kind: kind.into(), value: value.into(), ..Default::default() };
        let item = |kind: &str, f: Field| Item { kind: kind.into(), sections: vec![Section { title: String::new(), fields: vec![f] }], ..Default::default() };
        assert!(Key::of(&item("server", field("ssh_key", &text))).unwrap().is_ok());
        assert_eq!(Key::of(&item("ssh_key", field("ssh_key", " "))).unwrap().err(), Some(NO_KEY));
        assert!(Key::of(&item("login", field("concealed", &text))).is_none());
    }

    #[test]
    fn lists_and_signs() {
        let key = |n: u8| Key::parse(&openssh(KeypairData::Ed25519(ed25519_dalek::SigningKey::from_bytes(&[n; 32]).into()))).unwrap();
        let offers = || vec![Offer { title: "GitHub\u{202e}".into(), key: key(1) }, Offer { title: "Copy".into(), key: key(1) }, Offer { title: "Server".into(), key: key(2) }];
        let host = Keys(offers(), Mutex::default(), true);
        let mut c = Client::new("ssh");
        let blob = key(1).blob();

        // Each key once, with a safe comment.
        let list = c.answer(&host, &[REQUEST_IDENTITIES], &|| true);
        let mut r = &list[1..];
        assert_eq!((list[0], r[..4].to_vec()), (IDENTITIES_ANSWER, vec![0, 0, 0, 2]));
        r = &r[4..];
        assert_eq!((take(&mut r).unwrap(), take(&mut r).unwrap()), (blob.as_slice(), b"GitHub".as_slice()));

        // A sign-in, a commit and anything else, each asked about as what it is.
        let sshsig = SshSig::signed_data("git", HashAlg::Sha512, b"tree 1").unwrap();
        for (data, user, namespace) in [(userauth("git", &blob), Some("git"), None), (sshsig, None, Some("git")), (b"anything".to_vec(), None, None)] {
            let out = c.answer(&host, &message(SIGN_REQUEST, &[&blob, &data], &0u32.to_be_bytes()), &|| true);
            assert_eq!(out[0], SIGN_RESPONSE);
            let sig = Signature::try_from(take(&mut &out[1..]).unwrap()).unwrap();
            ed25519_dalek::Verifier::verify(&key(1).data(), &data, &sig).unwrap();
            let ask = host.1.lock().unwrap().pop().unwrap();
            assert_eq!(ask, Ask { program: "ssh".into(), key: "GitHub".into(), user: user.map(Into::into), namespace: namespace.map(Into::into), forwarded: false });
        }

        // A forwarded connection stays one, whatever the server says next.
        let sign = message(SIGN_REQUEST, &[&blob, b"x"], &0u32.to_be_bytes());
        for flag in [1u8, 0] {
            assert_eq!(c.answer(&host, &message(EXTENSION, &[b"session-bind@openssh.com", b"k", b"s", b"g"], &[flag]), &|| true), [SUCCESS]);
            c.answer(&host, &sign, &|| true);
            assert!(host.1.lock().unwrap().pop().unwrap().forwarded);
        }
        assert!(!c.answer(&host, &[REQUEST_IDENTITIES], &|| true).windows(6).any(|w| w == b"GitHub"), "the server doesn't read titles");

        // Turned down, a key not offered, a request to add or remove keys, and nonsense.
        let no = Keys(offers(), Mutex::default(), false);
        assert_eq!(c.answer(&no, &sign, &|| true), [FAILURE]);
        // RSA without SHA-2 isn't even asked about.
        let rsa = Key(rsa_pair(Some(rsa_key(2048))).unwrap(), String::new());
        let (old, no) = (message(SIGN_REQUEST, &[&rsa.blob(), b"x"], &0u32.to_be_bytes()), Keys(vec![Offer { title: "Old".into(), key: rsa }], Mutex::default(), true));
        assert_eq!((c.answer(&no, &old, &|| true), no.1.lock().unwrap().len()), (vec![FAILURE], 0));
        assert_eq!(c.answer(&host, &message(SIGN_REQUEST, &[&key(3).blob(), b"x"], &0u32.to_be_bytes()), &|| true), [FAILURE]);
        for m in [&[17u8][..], &[19], &[25], &[EXTENSION], &[SIGN_REQUEST, 0, 0, 0, 9, 1], &[]] {
            assert_eq!(c.answer(&host, m, &|| true), [FAILURE]);
        }
        assert!(host.1.lock().unwrap().is_empty());
    }
}

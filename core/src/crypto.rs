//! Key derivation, the Secret Key, and sealed blobs. Everything here is pinned by
//! protocol version: the server supplies no parameters, salts or ids that feed a key.

use crate::Error;
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use ed25519_dalek::Signer;
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

pub type Key = Zeroizing<[u8; 32]>;
pub type Id = [u8; 16];

/// Blob format version, the first byte of every sealed blob.
const V1: u8 = 1;
/// Argon2id cost. Pinned: a server can't downgrade it because it never sends it.
/// The Secret Key carries the real entropy; this only slows down someone who
/// already stole a device's Secret Key.
const ARGON_M_KIB: u32 = 64 * 1024;
const ARGON_T: u32 = 3;
const ARGON_P: u32 = 1;

pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("OS RNG unavailable");
    b
}

pub fn random_key() -> Key {
    Zeroizing::new(random())
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

// ---------- Secret Key ----------

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// 128 random bits generated on the first device. Never sent to the server.
/// Shown as `A1-XXXXXXX-XXXXXXX-XXXXXXX-XXXXXXX` (26 data chars + 2 check chars).
#[derive(Clone)]
pub struct SecretKey(pub Zeroizing<[u8; 16]>);

impl SecretKey {
    pub fn generate() -> Self {
        Self(Zeroizing::new(random()))
    }

    pub fn encode(&self) -> String {
        let mut chars = base32(&self.0[..]);
        let check = sha256(&self.0[..]);
        chars.push(CROCKFORD[(check[0] >> 3) as usize] as char);
        chars.push(CROCKFORD[(check[1] >> 3) as usize] as char);
        let groups: Vec<&str> = (0..4).map(|i| &chars[i * 7..i * 7 + 7]).collect();
        format!("A1-{}", groups.join("-"))
    }

    /// Accepts any case, spaces or dashes, and Crockford's O/I/L look-alikes.
    pub fn parse(s: &str) -> Result<Self, Error> {
        let clean: String = s
            .chars()
            .filter(|c| !matches!(c, '-' | ' '))
            .map(|c| match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            })
            .collect();
        let body = clean.strip_prefix("A1").ok_or(Error::BadSecretKey)?;
        // ASCII first: `body[..26]` below would panic inside a multi-byte character (a scanned code can hold anything).
        if body.len() != 28 || !body.is_ascii() {
            return Err(Error::BadSecretKey);
        }
        let mut bytes = Zeroizing::new([0u8; 16]);
        let (mut acc, mut n, mut i) = (0u32, 0, 0);
        for c in body[..26].bytes() {
            let v = CROCKFORD.iter().position(|&x| x == c).ok_or(Error::BadSecretKey)? as u32;
            acc = (acc << 5) | v;
            n += 5;
            if n >= 8 {
                n -= 8;
                bytes[i] = (acc >> n) as u8;
                i += 1;
            }
        }
        let sk = SecretKey(bytes);
        // Re-encoding catches non-zero padding bits and a wrong check pair (a typo).
        if sk.encode().replace('-', "") != format!("A1{body}") {
            return Err(Error::BadSecretKey);
        }
        Ok(sk)
    }
}

fn base32(data: &[u8]) -> String {
    let mut out = String::new();
    let (mut acc, mut n) = (0u32, 0);
    for &b in data {
        acc = (acc << 8) | b as u32;
        n += 8;
        while n >= 5 {
            n -= 5;
            out.push(CROCKFORD[((acc >> n) & 31) as usize] as char);
        }
    }
    if n > 0 {
        out.push(CROCKFORD[((acc << (5 - n)) & 31) as usize] as char);
    }
    out
}

// ---------- Key derivation ----------

/// Everything derived from (password, Secret Key).
pub struct Derived {
    pub account_id: Id,
    /// Account Unlock Key: wraps the Account Key.
    pub unlock_key: Key,
    /// Signs logins. The server only ever sees its public half.
    pub auth: SignKey,
}

/// The account id depends only on the Secret Key, so a device can find its
/// account without the server choosing anything that feeds key derivation.
pub fn account_id(sk: &SecretKey) -> Id {
    let mut id = [0u8; 16];
    Hkdf::<Sha256>::new(None, &sk.0[..])
        .expand(b"plaintext/v1/account-id", &mut id)
        .expect("valid length");
    id
}

pub fn derive(password: &str, sk: &SecretKey) -> Derived {
    let stretched = stretch(password, &sha256(&[b"plaintext/v1/argon-salt".as_slice(), &sk.0[..]].concat()));
    // The Secret Key is the HKDF salt: without it, the password alone yields nothing.
    expand_keys(&Hkdf::<Sha256>::new(Some(&sk.0[..]), &stretched[..]), account_id(sk))
}

pub(crate) fn stretch(password: &str, salt: &[u8]) -> Key {
    // NFKD so the same password typed on macOS, Windows and Android matches.
    let password = Zeroizing::new(password.nfkd().collect::<String>());
    let params = Params::new(ARGON_M_KIB, ARGON_T, ARGON_P, Some(32)).expect("valid params");
    let mut stretched = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, &mut stretched[..])
        .expect("argon2");
    stretched
}

/// The Secret Key as a browser extension keeps it between unlocks, which have
/// only the password: sealed under the password, stretched with a random salt.
/// Apps keep it in the OS keychain instead; a browser profile has nothing like
/// that, so someone who copies the profile can guess the password offline at
/// Argon2 speed, as they could with the server's database and the Secret Key.
pub fn seal_secret_key(password: &str, sk: &SecretKey) -> Vec<u8> {
    let salt: [u8; 16] = random();
    [&salt[..], &seal(&stretch(password, &salt), &ad("local-secret-key", &[]), &sk.0[..])].concat()
}

/// `Tampered` means the wrong password (or a damaged blob).
pub fn open_secret_key(password: &str, blob: &[u8]) -> Result<SecretKey, Error> {
    let (salt, sealed) = blob.split_at_checked(16).ok_or(Error::Tampered)?;
    let raw = open(&stretch(password, salt), &ad("local-secret-key", &[]), sealed)?;
    Ok(SecretKey(Zeroizing::new(raw[..].try_into().map_err(|_| Error::Tampered)?)))
}

/// What a security key unlocks on one device: the Account Key and a session
/// token, sealed with a key from the authenticator's hmac-secret output for the
/// device's salt. The AD names the account and the credential, so a sealed copy
/// can't be moved to another account or key.
pub fn seal_for_security_key(output: &[u8; 32], account_id: &Id, cred: &[u8], account_key: &Key, token: &str) -> Vec<u8> {
    seal(&security_key_key(output), &[&ad("security-key", &[account_id])[..], cred].concat(), &Zeroizing::new([&account_key[..], token.as_bytes()].concat()))
}

/// `Tampered` means another key, another credential, or a damaged blob.
pub fn open_for_security_key(output: &[u8; 32], account_id: &Id, cred: &[u8], blob: &[u8]) -> Result<(Key, Zeroizing<String>), Error> {
    let raw = open(&security_key_key(output), &[&ad("security-key", &[account_id])[..], cred].concat(), blob)?;
    let (key, token) = raw.split_at_checked(32).ok_or(Error::Tampered)?;
    let token = Zeroizing::new(String::from_utf8(token.to_vec()).map_err(|_| Error::Tampered)?);
    Ok((Zeroizing::new(key.try_into().expect("32 bytes")), token))
}

fn security_key_key(output: &[u8; 32]) -> Key {
    let mut k = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(None, output).expand(b"plaintext/v1/security-key", &mut k[..]).expect("valid length");
    k
}

fn expand_keys(hk: &Hkdf<Sha256>, account_id: Id) -> Derived {
    let mut unlock_key = Zeroizing::new([0u8; 32]);
    let mut auth_seed = Zeroizing::new([0u8; 32]);
    let mut auth_dsa_seed = Zeroizing::new([0u8; 32]);
    hk.expand(b"plaintext/v1/unlock", &mut unlock_key[..]).expect("valid length");
    hk.expand(b"plaintext/v1/auth", &mut auth_seed[..]).expect("valid length");
    hk.expand(b"plaintext/v1/auth-ml-dsa", &mut auth_dsa_seed[..]).expect("valid length");
    Derived { account_id, unlock_key, auth: SignKey::new(&auth_seed, &auth_dsa_seed) }
}

// ---------- Agent keys ----------

/// An agent's whole credential: 256 random bits, shown once as `ptk_…`. It has
/// full entropy, so it needs no password stretching.
#[derive(Clone)]
pub struct AgentKey(pub Zeroizing<[u8; 32]>);

impl AgentKey {
    pub fn generate() -> Self {
        Self(Zeroizing::new(random()))
    }

    pub fn encode(&self) -> String {
        format!("ptk_{}", base32(&self.0[..]).to_lowercase())
    }

    pub fn parse(s: &str) -> Result<Self, Error> {
        let body = s.trim().strip_prefix("ptk_").ok_or(Error::BadSecretKey)?.to_ascii_uppercase();
        if body.len() != 52 {
            return Err(Error::BadSecretKey);
        }
        let mut out = Zeroizing::new([0u8; 32]);
        let (mut acc, mut n, mut i) = (0u32, 0, 0);
        for c in body.bytes() {
            let v = CROCKFORD.iter().position(|&x| x == c).ok_or(Error::BadSecretKey)? as u32;
            acc = (acc << 5) | v;
            n += 5;
            if n >= 8 {
                n -= 8;
                out[i] = (acc >> n) as u8;
                i += 1;
            }
        }
        let k = AgentKey(out);
        if k.encode()[4..] != body.to_lowercase() {
            return Err(Error::BadSecretKey);
        }
        Ok(k)
    }
}

pub fn derive_agent(k: &AgentKey) -> Derived {
    let hk = Hkdf::<Sha256>::new(Some(b"plaintext/v1/agent"), &k.0[..]);
    let mut id = [0u8; 16];
    hk.expand(b"plaintext/v1/account-id", &mut id).expect("valid length");
    expand_keys(&hk, id)
}

// ---------- Public-key crypto ----------

pub fn hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
    use hmac::Mac;
    let mut m = <hmac::Hmac<Sha256> as hmac::KeyInit>::new_from_slice(key).expect("any key length");
    m.update(data);
    m.finalize().into_bytes().into()
}

/// Whether `tag` is `hmac(key, data)`, compared in constant time.
pub fn hmac_ok(key: &[u8], data: &[u8], tag: &[u8]) -> bool {
    use hmac::Mac;
    let mut m = <hmac::Hmac<Sha256> as hmac::KeyInit>::new_from_slice(key).expect("any key length");
    m.update(data);
    m.verify_slice(tag).is_ok()
}

/// A signing key, hybrid post-quantum: Ed25519 and ML-DSA-65 (FIPS 204) from two
/// independent 32-byte seeds. Never derive one seed from the other: a quantum
/// attacker who recovers the Ed25519 secret from its public key would then get both.
/// Public key `ed25519 pk (32) ‖ ML-DSA-65 pk (1952)`, signature
/// `ed25519 sig (64) ‖ ML-DSA-65 sig (3309)`, and a signature counts only if both
/// halves verify, so it stands unless both are broken.
pub struct SignKey {
    ed: ed25519_dalek::SigningKey,
    dsa: ml_dsa::SigningKey<ml_dsa::MlDsa65>,
}

pub const SIGN_PK_LEN: usize = 32 + 1952;
pub const SIG_LEN: usize = 64 + 3309;

impl SignKey {
    pub fn new(ed_seed: &[u8; 32], dsa_seed: &[u8; 32]) -> Self {
        Self { ed: ed25519_dalek::SigningKey::from_bytes(ed_seed), dsa: ml_dsa::SigningKey::from_seed(&(*dsa_seed).into()) }
    }

    pub fn public(&self) -> Vec<u8> {
        use ml_dsa::signature::Keypair;
        [&self.ed.verifying_key().to_bytes()[..], &self.dsa.verifying_key().encode()[..]].concat()
    }

    /// Signs `msg` as it is. ML-DSA is the hedged, randomized variant with an empty
    /// context (FIPS 204 ML-DSA.Sign: M' = 0 ‖ 0 ‖ msg), fed from getrandom.
    pub fn sign_raw(&self, msg: &[u8]) -> Vec<u8> {
        let rnd = Zeroizing::new(random::<32>());
        let dsa = self.dsa.expanded_key().sign_internal(&[&[0, 0], msg], &(*rnd).into());
        [&self.ed.sign(msg).to_bytes()[..], &dsa.encode()[..]].concat()
    }
}

/// Sign `plaintext/v1/<domain> ‖ msg`, so a signature for one purpose is never valid for another.
pub fn sign(key: &SignKey, domain: &str, msg: &[u8]) -> Vec<u8> {
    key.sign_raw(&[format!("plaintext/v1/{domain}").as_bytes(), msg].concat())
}

pub fn verify(pk: &[u8], domain: &str, msg: &[u8], sig: &[u8]) -> Result<(), Error> {
    verify_raw(pk, &[format!("plaintext/v1/{domain}").as_bytes(), msg].concat(), sig)
}

/// Both halves of a hybrid signature over `msg` as it is.
pub fn verify_raw(pk: &[u8], msg: &[u8], sig: &[u8]) -> Result<(), Error> {
    if pk.len() != SIGN_PK_LEN || sig.len() != SIG_LEN {
        return Err(Error::BadSignature);
    }
    let ed_pk = ed25519_dalek::VerifyingKey::from_bytes(pk[..32].try_into().expect("32 bytes")).map_err(|_| Error::BadSignature)?;
    let ed_sig = ed25519_dalek::Signature::from_slice(&sig[..64]).map_err(|_| Error::BadSignature)?;
    ed_pk.verify_strict(msg, &ed_sig).map_err(|_| Error::BadSignature)?;
    let dsa_pk = ml_dsa::VerifyingKey::<ml_dsa::MlDsa65>::decode(pk[32..].try_into().expect("1952 bytes"));
    let dsa_sig = ml_dsa::Signature::<ml_dsa::MlDsa65>::decode(sig[64..].try_into().expect("3309 bytes")).ok_or(Error::BadSignature)?;
    if dsa_pk.verify_with_context(msg, &[], &dsa_sig) { Ok(()) } else { Err(Error::BadSignature) }
}

/// A well-formed hybrid public key: a valid Ed25519 point and the right length
/// (any 1952 bytes decode as an ML-DSA-65 key).
pub fn valid_sign_pk(pk: &[u8]) -> bool {
    pk.len() == SIGN_PK_LEN && ed25519_dalek::VerifyingKey::from_bytes(pk[..32].try_into().expect("32 bytes")).is_ok()
}

/// The ML-KEM-768 half of an account's encryption key.
pub type KemKey = ml_kem::DecapsulationKey<ml_kem::MlKem768>;
type KemPk = ml_kem::EncapsulationKey<ml_kem::MlKem768>;
pub const KEM_PK_LEN: usize = 1184;
const KEM_CT_LEN: usize = 1088;

/// An account's ML-KEM-768 key from its own random 64-byte FIPS 203 seed (d ‖ z).
/// Never derive it from the X25519 secret: a quantum attacker who recovers that
/// would then get this too.
pub fn kem_key(seed: &[u8; 64]) -> KemKey {
    KemKey::from_seed((*seed).into())
}

pub fn kem_pk(k: &KemKey) -> Vec<u8> {
    use ml_kem::KeyExport;
    k.encapsulation_key().to_bytes().to_vec()
}

/// A well-formed ML-KEM-768 public key.
pub fn valid_kem_pk(pk: &[u8]) -> bool {
    pk.try_into().ok().is_some_and(|k| KemPk::new(k).is_ok())
}

/// Someone's public keys, well formed: a hybrid signing key, a 32-byte X25519 key
/// (low-order points are refused when sealing) and an ML-KEM-768 key. Fixed lengths
/// also keep `fingerprint`'s concatenation unambiguous.
pub fn valid_keys(sign_pk: &[u8], enc_pk: &[u8], kem_pk: &[u8]) -> bool {
    valid_sign_pk(sign_pk) && enc_pk.len() == 32 && valid_kem_pk(kem_pk)
}

/// Seal to someone's X25519 and ML-KEM-768 public keys:
/// `ephemeral_pk(32) ‖ ML-KEM ciphertext(1088) ‖ seal(k, ad, pt)`, with k from
/// X-Wing's combiner over both shared secrets, so it stays sealed unless both
/// are broken. Anyone can seal, so authenticity comes from whatever signs or
/// commits to the result.
pub fn seal_to(recipient: &[u8], kem: &[u8], ad: &[u8], pt: &[u8]) -> Result<Vec<u8>, Error> {
    let rpk: [u8; 32] = recipient.try_into().map_err(|_| Error::Tampered)?;
    let ek = KemPk::new(kem.try_into().map_err(|_| Error::Tampered)?).map_err(|_| Error::Tampered)?;
    let eph = x25519_dalek::StaticSecret::from(random::<32>());
    let epk = x25519_dalek::PublicKey::from(&eph);
    let shared = eph.diffie_hellman(&x25519_dalek::PublicKey::from(rpk));
    if !shared.was_contributory() {
        return Err(Error::Tampered);
    }
    let m = Zeroizing::new(random::<32>());
    let (ct, ss) = ek.encapsulate_deterministic(&(*m).into());
    let ss = Zeroizing::new(ss);
    let k = seal_to_key(&ss, shared.as_bytes(), epk.as_bytes(), &rpk);
    Ok([epk.as_bytes(), &ct[..], &seal(&k, ad, pt)].concat())
}

pub fn open_from(sk: &x25519_dalek::StaticSecret, kem: &KemKey, ad: &[u8], blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    use ml_kem::Decapsulate;
    if blob.len() < 32 + KEM_CT_LEN {
        return Err(Error::Tampered);
    }
    let epk: [u8; 32] = blob[..32].try_into().expect("32 bytes");
    let shared = sk.diffie_hellman(&x25519_dalek::PublicKey::from(epk));
    if !shared.was_contributory() {
        return Err(Error::Tampered);
    }
    let ss = Zeroizing::new(kem.decapsulate_slice(&blob[32..32 + KEM_CT_LEN]).expect("ciphertext size"));
    let rpk = x25519_dalek::PublicKey::from(sk);
    open(&seal_to_key(&ss, shared.as_bytes(), &epk, rpk.as_bytes()), ad, &blob[32 + KEM_CT_LEN..])
}

/// X-Wing's combiner (draft-connolly-cfrg-xwing-kem-11):
/// SHA3-256(ss_M ‖ ss_X ‖ ct_X ‖ pk_X ‖ label), then HKDF for our own domain.
fn seal_to_key(ss_m: &[u8], ss_x: &[u8; 32], epk: &[u8; 32], rpk: &[u8; 32]) -> Key {
    use sha3::Digest as _;
    let ss = Zeroizing::new(<[u8; 32]>::from(sha3::Sha3_256::new().chain_update(ss_m).chain_update(ss_x).chain_update(epk).chain_update(rpk).chain_update(b"\\.//^\\").finalize()));
    let mut k = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(None, &ss[..]).expand(b"plaintext/v1/seal-to", &mut k[..]).expect("valid length");
    k
}

// ---------- Pairing: a signed-in phone signs a new device in (DESIGN "Signing in by showing a code") ----------

/// A pairing mailbox's public keys: `X25519 (32) ‖ ML-KEM-768 (1184)`.
pub const PAIRING_PK_LEN: usize = 32 + KEM_PK_LEN;

/// The new device's one-off keys for a pairing mailbox, and the secret its QR code
/// carries but the server never sees.
pub struct PairingKey {
    enc: x25519_dalek::StaticSecret,
    kem: KemKey,
    pub secret: Zeroizing<[u8; 16]>,
}

impl PairingKey {
    pub fn generate() -> Self {
        PairingKey { enc: x25519_dalek::StaticSecret::from(random::<32>()), kem: kem_key(&random()), secret: Zeroizing::new(random()) }
    }

    /// What the mailbox holds for the phone to seal to.
    pub fn public(&self) -> Vec<u8> {
        [x25519_dalek::PublicKey::from(&self.enc).as_bytes(), &kem_pk(&self.kem)[..]].concat()
    }

    /// The phone's answer in mailbox `id`, if it came from someone who read the QR code.
    pub fn open(&self, id: &Id, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
        let ad = ad("pairing", &[id]);
        open(&pairing_secret_key(&self.secret), &ad, &open_from(&self.enc, &self.kem, &ad, blob)?)
    }
}

/// What the QR code commits to: the mailbox's keys and the device name the phone
/// shows, so the server can swap neither.
pub fn pairing_hash(pk: &[u8], device: &str) -> [u8; 16] {
    sha256(&[b"plaintext/v1/pairing-key".as_slice(), pk, &[0], device.as_bytes()].concat())[..16].try_into().expect("16 bytes")
}

/// Well-formed pairing keys.
pub fn valid_pairing_pk(pk: &[u8]) -> bool {
    pk.len() == PAIRING_PK_LEN && valid_kem_pk(&pk[32..])
}

/// The phone's side: seal `pt` to the mailbox's keys, and inside that under the
/// QR code's secret, since the server knows the keys and could seal an answer of
/// its own (its own account's Secret Key, to watch the person's password go by).
pub fn seal_pairing(pk: &[u8], secret: &[u8; 16], id: &Id, pt: &[u8]) -> Result<Vec<u8>, Error> {
    if !valid_pairing_pk(pk) {
        return Err(Error::Tampered);
    }
    let ad = ad("pairing", &[id]);
    seal_to(&pk[..32], &pk[32..], &ad, &seal(&pairing_secret_key(secret), &ad, pt))
}

fn pairing_secret_key(secret: &[u8; 16]) -> Key {
    let mut k = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(None, secret).expand(b"plaintext/v1/pairing-secret", &mut k[..]).expect("valid length");
    k
}

/// What two people compare to be sure they see each other's real keys.
pub fn fingerprint(username: &str, sign_pk: &[u8], enc_pk: &[u8], kem_pk: &[u8]) -> String {
    let h = sha256(&[b"plaintext/v1/fingerprint".as_slice(), username.as_bytes(), &[0], sign_pk, enc_pk, kem_pk].concat());
    let s = base32(&h[..15]);
    (0..4).map(|i| &s[i * 6..i * 6 + 6]).collect::<Vec<_>>().join(" ")
}

pub fn password_change_message(account_id: &Id, ts: u64, new_auth: &[u8], new_account_key: &[u8]) -> Vec<u8> {
    [b"plaintext/v1/password-change".as_slice(), account_id, &ts.to_be_bytes(), new_auth, &sha256(new_account_key)].concat()
}

/// Signed by the login key to delete the account, so a stolen session token alone
/// can't. Names the server's host like a login, so a look-alike can't relay it.
pub fn account_delete_message(account_id: &Id, ts: u64, host: &str) -> Vec<u8> {
    [b"plaintext/v1/account-delete".as_slice(), account_id, &ts.to_be_bytes(), host.as_bytes()].concat()
}

/// Signed by the admin's login key to delete someone's disabled account, so a stolen session token alone can't.
pub fn user_delete_message(admin_id: &Id, username: &str, ts: u64, host: &str) -> Vec<u8> {
    [b"plaintext/v1/user-delete".as_slice(), admin_id, &ts.to_be_bytes(), &sha256(username.as_bytes()), host.as_bytes()].concat()
}

/// Signed by the login key to add or remove a security key for sign-in, or to
/// replace the recovery codes, so a stolen session token (or an admin) can't.
pub fn signin_keys_message(account_id: &Id, ts: u64, host: &str, action: &[u8]) -> Vec<u8> {
    [b"plaintext/v1/signin-keys".as_slice(), account_id, &ts.to_be_bytes(), host.as_bytes(), &sha256(action)].concat()
}

/// The challenge a new sign-in key answers when it's added, tying the proof to that request.
pub fn signin_key_add_challenge(account_id: &Id, ts: u64) -> [u8; 32] {
    sha256(&[b"plaintext/v1/signin-key-add".as_slice(), account_id, &ts.to_be_bytes()].concat())
}

/// A WebAuthn relying party id: the host, without the port.
pub fn rp_id(host: &str) -> String {
    match host.strip_prefix('[') {
        Some(r) => r.split(']').next().unwrap_or_default().into(),
        None => host.split(':').next().unwrap_or_default().into(),
    }
}

/// clientDataJSON as a browser makes it, for clients that talk CTAP themselves
/// and the desktop apps answering the extension's WebAuthn calls. `origin` is
/// `scheme://host[:port]`. Keys in the spec's order, which some relying parties
/// check byte by byte.
pub fn client_data(kind: &str, challenge: &[u8], origin: &str) -> Vec<u8> {
    framed_client_data(kind, challenge, origin, None)
}

/// `client_data`, for a call from a frame when `top` is given: the origin of the page around it, another than `origin`.
pub fn framed_client_data(kind: &str, challenge: &[u8], origin: &str, top: Option<&str>) -> Vec<u8> {
    use base64::Engine;
    let c = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(challenge);
    let s = |v: &str| serde_json::to_string(v).expect("serializable");
    let around = top.map_or("false".into(), |t| format!(r#"true,"topOrigin":{}"#, s(t)));
    format!(r#"{{"type":{},"challenge":{},"origin":{},"crossOrigin":{around}}}"#, s(kind), s(&c), s(origin)).into_bytes()
}

/// The origin a browser at the server address `url` reports, for `client_data`:
/// its scheme (https when none is typed) and `server_host`.
pub fn origin(url: &str) -> String {
    let scheme = url.trim().split_once("://").map_or("https".into(), |(s, _)| s.to_ascii_lowercase());
    format!("{scheme}://{}", server_host(url))
}

/// A server address reduced to what both sides can agree on: lowercase host and
/// port, no scheme, path or default port. `https://Vault.Example.com:443/` and the
/// `Host` header `vault.example.com` both give `vault.example.com`.
pub fn server_host(url: &str) -> String {
    let rest = url.trim().split_once("://").map_or(url.trim(), |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    host.strip_suffix(":443").or_else(|| host.strip_suffix(":80")).map(String::from).unwrap_or(host)
}

/// Whether talking to `url` would expose sign-ins and session tokens to the
/// network: anything but `https://`, except plain `http://` to this machine, a
/// private or Tailscale network, `.local` names, or a single-label name (a LAN or
/// Docker host). Someone on the path could replay a sign-in sent in the clear.
pub fn insecure_url(url: &str) -> bool {
    let Some(rest) = url.trim().strip_prefix("http://") else { return !url.trim().starts_with("https://") };
    let host = server_host(rest);
    let host = match host.rsplit_once(':') {
        Some((h, port)) if port.chars().all(|c| c.is_ascii_digit()) && !h.ends_with(':') => h,
        _ => host.as_str(),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let local = match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local() || (ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
        Err(_) => !host.contains('.') || [".local", ".localhost", ".ts.net", ".internal", ".lan", ".home.arpa"].iter().any(|s| host.ends_with(s)),
    };
    !local
}

/// Signed at login. The host binds the signature to the server the client meant
/// to reach, so a look-alike server can't relay it to the real one for a session.
pub fn login_message(account_id: &Id, ts: u64, host: &str) -> Vec<u8> {
    [b"plaintext/v1/login".as_slice(), account_id, &ts.to_be_bytes(), host.as_bytes()].concat()
}

pub fn sign_login(d: &Derived, ts: u64, host: &str) -> Vec<u8> {
    d.auth.sign_raw(&login_message(&d.account_id, ts, host))
}

// ---------- Sealed blobs ----------

/// Associated data names what a blob is and where it lives, so the server can't
/// move a blob to another item, vault or role.
pub fn ad(kind: &str, ids: &[&Id]) -> Vec<u8> {
    let mut v = format!("plaintext/v1/{kind}").into_bytes();
    for id in ids {
        v.extend_from_slice(&id[..]);
    }
    v
}

/// `V1 || nonce(24) || XChaCha20-Poly1305(ciphertext || tag)`.
pub fn seal(key: &Key, ad: &[u8], plaintext: &[u8]) -> Vec<u8> {
    let nonce: [u8; 24] = random();
    let aad = [&[V1][..], ad].concat();
    let ct = XChaCha20Poly1305::new((&**key).into())
        .encrypt(&XNonce::from(nonce), Payload { msg: plaintext, aad: &aad })
        .expect("encrypt");
    [&[V1][..], &nonce, &ct].concat()
}

pub fn open(key: &Key, ad: &[u8], blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    if blob.len() < 1 + 24 + 16 || blob[0] != V1 {
        return Err(Error::Tampered);
    }
    let aad = [&[V1][..], ad].concat();
    XChaCha20Poly1305::new((&**key).into())
        .decrypt(&XNonce::try_from(&blob[1..25]).expect("24 bytes"), Payload { msg: &blob[25..], aad: &aad })
        .map(Zeroizing::new)
        .map_err(|_| Error::Tampered)
}

pub fn seal_key(wrapping: &Key, ad: &[u8], key: &Key) -> Vec<u8> {
    seal(wrapping, ad, &key[..])
}

pub fn open_key(wrapping: &Key, ad: &[u8], blob: &[u8]) -> Result<Key, Error> {
    let raw = open(wrapping, ad, blob)?;
    let arr: [u8; 32] = raw[..].try_into().map_err(|_| Error::Tampered)?;
    Ok(Zeroizing::new(arr))
}

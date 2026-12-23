//! Making SSH keys, opening files behind a passphrase, and what an item shows of its key (DESIGN "SSH keys").

use getrandom::{SysRng, rand_core::UnwrapErr};
use md5::{Digest, Md5};
use plaintext_core::item::{Field, Section};
use ssh_key::{Algorithm, Cipher, Kdf, LineEnding};

use super::*;

/// The kinds of key it makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ed25519,
    Rsa3072,
    Rsa4096,
}

/// A new key, from the OS's random source. RSA takes seconds: never on a thread that draws a window.
pub fn generate(kind: Kind) -> Key {
    let rsa = |bits| RsaKeypair::random(&mut UnwrapErr(SysRng), bits).map(KeypairData::Rsa).expect("an RSA key of a usual size");
    let pair = match kind {
        Kind::Ed25519 => KeypairData::Ed25519(Ed25519Keypair::random(&mut UnwrapErr(SysRng))),
        Kind::Rsa3072 => rsa(3072),
        Kind::Rsa4096 => rsa(4096),
    };
    // No comment: one would go wherever the public key is pasted.
    Key(pair, String::new())
}

impl Key {
    /// The private key as an OpenSSH file, without a passphrase.
    pub fn private(&self) -> Zeroizing<String> {
        PrivateKey::new(self.0.clone(), self.1.as_str()).and_then(|k| k.to_openssh(LineEnding::LF)).expect("a key that isn't encrypted")
    }

    /// The public key with the comment its file had, if any.
    pub fn public_line(&self) -> String {
        self.public(&self.1).trim_end().into()
    }

    /// The name `ssh-keygen` gives such a key's file.
    pub fn file_name(&self) -> &'static str {
        match self.0 {
            KeypairData::Rsa(_) => "id_rsa",
            KeypairData::Ecdsa(_) => "id_ecdsa",
            _ => "id_ed25519",
        }
    }
}

const NAMES: [&str; 2] = ["Public key", "Fingerprint"];

/// Put `key` into an item: its private key into the field `at` (section, field and the key it held when this one was asked
/// for), and the public key and fingerprint next to it. An editor may have changed while the key was made: a field that
/// moved is found by what it held, and one that's gone, or holds something else by now, takes nothing. Without `at` it's
/// the first field of that type, made if there's none.
pub fn fill(it: &mut Item, at: Option<(usize, usize, &str)>, key: &Key) {
    let new = |label: &str, kind: &str| Field { label: label.into(), kind: kind.into(), ..Default::default() };
    let mut keys = vec![];
    for (s, x) in it.sections.iter().enumerate() {
        keys.extend(x.fields.iter().enumerate().filter(|(_, f)| f.kind == "ssh_key").map(|(f, x)| (s, f, x.value.as_str())));
    }
    let (s, f) = match at {
        Some(at) => match keys.contains(&at).then_some(at).or_else(|| keys.into_iter().find(|k| k.2 == at.2)) {
            Some((s, f, _)) => (s, f),
            None => return,
        },
        None => keys.first().map(|k| (k.0, k.1)).unwrap_or_else(|| {
            if it.sections.is_empty() {
                it.sections.push(Section::default());
            }
            let s = it.sections.len() - 1;
            it.sections[s].fields.push(new("Private key", "ssh_key"));
            (s, it.sections[s].fields.len() - 1)
        }),
    };
    let ours = it.kind == "ssh_key";
    let fields = &mut it.sections[s].fields;
    fields[f].value = key.private().to_string();
    for (name, value) in NAMES.into_iter().zip([key.public_line(), key.fingerprint()]) {
        match fields.iter_mut().find(|f| f.kind != "ssh_key" && f.label.eq_ignore_ascii_case(name)) {
            // In an item of another kind, a field of that name may be about something else (a WireGuard key).
            Some(f) if ours || f.value.trim().is_empty() || ["ssh-", "ecdsa-", "SHA256:"].iter().any(|p| f.value.starts_with(p)) => f.value = value,
            None if ours => fields.push(Field { value, ..new(name, "text") }),
            _ => {}
        }
    }
}

/// What an item shows of its key beyond its own fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    /// The public key and the fingerprint worked out from the private key, each only where the item doesn't have it: one
    /// that's another key's (the private key was pasted over, or it's a WireGuard one) doesn't stand in for it.
    pub public: Option<String>,
    pub fingerprint: Option<String>,
    /// What to call the private key's file.
    pub file_name: &'static str,
}

/// `Shown`, for an item with a private key that can be read.
pub fn shown(it: &Item) -> Option<Shown> {
    let key = Key::of(it)?.ok()?;
    let has = |name: &str, what: &str| it.sections.iter().flat_map(|s| &s.fields).any(|f| f.label.eq_ignore_ascii_case(name) && f.value.contains(what));
    let fingerprint = key.fingerprint();
    Some(Shown {
        // Whatever its comment.
        public: (!has(NAMES[0], key.public("").trim_end())).then(|| key.public_line()),
        fingerprint: (!has(NAMES[1], &fingerprint)).then_some(fingerprint),
        file_name: key.file_name(),
    })
}

/// How slow a file may make its passphrase to try, so a crafted one doesn't keep an app busy for hours: some 10 times what
/// `ssh-keygen -a 100` asks for, and OpenSSL's PBKDF2 5,000 times over.
const MAX_BCRYPT: u32 = 1024;
const MAX_PBKDF2: u32 = 10_000_000;

/// An OpenSSH key, opened with its passphrase if it has one.
pub(super) fn open_openssh(k: PrivateKey, passphrase: &str) -> Result<PrivateKey, Refused> {
    if !k.is_encrypted() {
        return Ok(k);
    }
    // Which kind it is stands outside the encryption: no passphrase asked for a key it couldn't use.
    if !matches!(k.algorithm(), Algorithm::Ed25519 | Algorithm::Rsa { .. } | Algorithm::Ecdsa { .. }) {
        return Err(OTHER_KIND.into());
    }
    if matches!(k.kdf(), Kdf::Bcrypt { rounds, .. } if *rounds > MAX_BCRYPT) {
        return Err(CIPHER.into());
    }
    asked(passphrase)?;
    k.decrypt(passphrase).map_err(|e| if e == ssh_key::Error::Crypto { Refused::WrongPassphrase } else { UNREADABLE.into() })
}

/// PKCS#8's own encryption.
pub(super) fn open_pkcs8(der: &[u8], passphrase: &str) -> Result<Zeroizing<Vec<u8>>, Refused> {
    use pkcs8::{Error, pkcs5::Error::DecryptFailed};
    let info = pkcs8::EncryptedPrivateKeyInfoRef::try_from(der).map_err(|_| CIPHER)?;
    let kdf = &info.encryption_algorithm.pbes2().ok_or(CIPHER)?.kdf;
    // scrypt takes the memory the file says: OpenSSL's own is 16 MB, and more than 1 GB would end the app. A cost of 0
    // would too, in `pkcs5`.
    let scrypt = kdf.scrypt().is_none_or(|k| k.cost_parameter > 1 && k.parallelization <= 16 && k.cost_parameter.saturating_mul(128 * u64::from(k.block_size)) <= 1 << 30);
    if !scrypt || kdf.pbkdf2().is_some_and(|k| k.iteration_count > MAX_PBKDF2) {
        return Err(CIPHER.into());
    }
    asked(passphrase)?;
    match info.decrypt(passphrase) {
        Ok(k) => Ok(Zeroizing::new(k.as_bytes().to_vec())),
        // A wrong passphrase whose padding came out right by chance leaves no DER.
        Err(Error::EncryptedPrivateKey(DecryptFailed) | Error::Asn1(_)) => Err(Refused::WrongPassphrase),
        Err(_) => Err(CIPHER.into()),
    }
}

/// OpenSSL's old encryption of PKCS#1 and SEC1 (`Proc-Type: 4,ENCRYPTED`, then `DEK-Info: AES-128-CBC,<IV>`): the key is
/// MD5 over the passphrase and the IV's first 8 bytes, repeated until it's long enough (`EVP_BytesToKey`).
pub(super) fn open_pem(body: &str, passphrase: &str, decode: impl Fn(&str) -> Result<Zeroizing<Vec<u8>>, Refused>) -> Result<Zeroizing<Vec<u8>>, Refused> {
    let info = body.split_once("DEK-Info:").ok_or(UNREADABLE)?.1.trim_start();
    let (info, b64) = info.split_once(char::is_whitespace).ok_or(UNREADABLE)?;
    let (name, iv) = info.split_once(',').ok_or(UNREADABLE)?;
    let cipher = match name {
        "AES-128-CBC" => Cipher::Aes128Cbc,
        "AES-192-CBC" => Cipher::Aes192Cbc,
        "AES-256-CBC" => Cipher::Aes256Cbc,
        "DES-EDE3-CBC" => Cipher::TdesCbc,
        _ => return Err(CIPHER.into()),
    };
    let iv = hex::decode(iv).ok().filter(|iv| iv.len() == cipher.block_size()).ok_or(UNREADABLE)?;
    let mut data = decode(b64)?;
    asked(passphrase)?;
    let size = cipher.key_and_iv_size().ok_or(UNREADABLE)?.0;
    let mut key = Zeroizing::new(Vec::with_capacity(size + 16));
    while key.len() < size {
        let last = key.len().saturating_sub(16);
        let block = Md5::new().chain_update(&key[last..]).chain_update(passphrase).chain_update(&iv[..8]).finalize();
        key.extend_from_slice(&block);
    }
    cipher.decrypt(&key[..size], &iv, &mut data, None).map_err(|_| UNREADABLE)?;
    // The padding tells a wrong passphrase, but for one in 256 tries, where what follows isn't a key's DER.
    let pad = *data.last().ok_or(UNREADABLE)? as usize;
    let len = data.len().checked_sub(pad).filter(|n| pad > 0 && pad <= cipher.block_size() && data[*n..].iter().all(|b| *b as usize == pad));
    data.truncate(len.ok_or(Refused::WrongPassphrase)?);
    if data.first() != Some(&0x30) { Err(Refused::WrongPassphrase) } else { Ok(data) }
}

fn asked(passphrase: &str) -> Result<(), Refused> {
    if passphrase.is_empty() { Err(Refused::Passphrase) } else { Ok(()) }
}

#[cfg(test)]
mod tests;

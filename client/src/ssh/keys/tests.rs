use super::*;
use std::process::Command;

/// `ssh-keygen` on `file`, which only this user may read: what it prints.
fn keygen(args: &[&str]) -> String {
    let out = Command::new("ssh-keygen").args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

/// What `ssh-keygen -y` and `-l` say of the key's OpenSSH file is what's shown for it.
fn agrees(k: &Key, dir: &std::path::Path) {
    let file = dir.join("out");
    let _ = std::fs::remove_file(&file);
    std::fs::write(&file, k.private().as_bytes()).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let file = file.to_str().unwrap();
    assert_eq!(keygen(&["-y", "-P", "", "-f", file]).trim_end(), k.public_line());
    assert_eq!(keygen(&["-l", "-f", file]).split(' ').nth(1).unwrap(), k.fingerprint());
    // Read back, it's the same key.
    assert_eq!(Key::parse(&k.private()).unwrap().blob(), k.blob());
}

#[test]
fn ssh_keygen_agrees() {
    if Command::new("ssh-keygen").arg("-?").output().is_err() {
        eprintln!("no OpenSSH here: not tested");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pt-keys-{}", hex::encode(plaintext_core::crypto::random::<8>())));
    std::fs::create_dir(&dir).unwrap();
    for (kind, name) in [(Kind::Ed25519, "Ed25519"), (Kind::Rsa3072, "RSA 3072"), (Kind::Rsa4096, "RSA 4096")] {
        let k = generate(kind);
        assert_eq!(k.algorithm(), name);
        assert!(!k.public_line().ends_with(' ') && k.public_line().split(' ').count() == 2, "no comment");
        agrees(&k, &dir);
    }
    assert_ne!(generate(Kind::Ed25519).blob(), generate(Kind::Ed25519).blob());

    let file = dir.join("in");
    let at = file.to_str().unwrap();
    let types: [&[&str]; 5] = [&["ed25519"], &["rsa", "-b", "2048"], &["ecdsa", "-b", "256"], &["ecdsa", "-b", "384"], &["ecdsa", "-b", "521"]];
    for ty in types {
        // Its own format, also under the ciphers older versions used, then PKCS#8, and PKCS#1 or SEC1.
        for how in [&["-Z", "aes256-ctr"][..], &["-Z", "aes256-cbc"], &["-Z", "chacha20-poly1305@openssh.com"], &["-Z", "aes256-gcm@openssh.com"], &["-m", "PKCS8"], &["-m", "PEM"]] {
            // The other ciphers once is enough, and RSA keys take long to make.
            if ty[0] == "rsa" && how[0] == "-Z" && how[1] != "aes256-ctr" {
                continue;
            }
            // Not Ed25519, which ssh-keygen writes only in its own format on some systems (`files_openssl_encrypted` has it).
            if ty[0] == "ed25519" && how[0] == "-m" {
                continue;
            }
            for pass in ["", "pässword one"] {
                let _ = std::fs::remove_file(&file);
                keygen(&[&["-q", "-a", "1", "-t"], ty, how, &["-N", pass, "-C", "me@laptop", "-f", at]].concat());
                let text = std::fs::read_to_string(&file).unwrap();
                let what = format!("{ty:?} {how:?} {pass:?}");
                if !pass.is_empty() {
                    assert_eq!(Key::import(&text, "").err(), Some(Refused::Passphrase), "{what}");
                    assert_eq!(Key::import(&text, "password one").err(), Some(Refused::WrongPassphrase), "{what}");
                    assert_eq!(Key::parse(&text).err(), Some(PASSPHRASE), "{what}");
                }
                let k = Key::import(&text.replace('\n', " "), pass).unwrap_or_else(|e| panic!("{what}: {e:?}"));
                let public = std::fs::read_to_string(format!("{at}.pub")).unwrap();
                assert_eq!(k.public("me@laptop"), public.trim_end(), "{what}");
                agrees(&k, &dir);
            }
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// What `openssl` writes and `ssh-keygen` doesn't: PKCS#8 with scrypt, and with SHA-1 and triple DES as its older versions
/// did, SEC1 with triple DES, and PKCS#8's first encryption, which isn't read.
#[test]
fn files_openssl_encrypted() {
    let import = |text: &str| Key::import(text, "hunter2").map(|k| k.blob());
    let (ed, ec) = (import(ED).unwrap(), import(EC).unwrap());
    for (text, blob) in [(ED_SCRYPT, &ed), (ED_SHA1, &ed), (EC_DES3, &ec)] {
        assert_eq!(import(text).as_ref(), Ok(blob));
        assert_eq!((Key::import(text, "").err(), Key::import(text, "hunter3").err()), (Some(Refused::Passphrase), Some(Refused::WrongPassphrase)));
    }
    assert_eq!(import(ED_PBES1).err(), Some(CIPHER.into()));
    assert_eq!(import("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI me@laptop").err(), Some(PUBLIC.into()));
    assert_eq!(import(&EC_DES3.replace("DES-EDE3-CBC", "RC2-40-CBC")).err(), Some(CIPHER.into()));
    for (from, to) in [("3BDBD95FE7BC5D18", "3BDB"), ("DEK-Info", "Info"), ("S5M65eQfPcIg5s6kbUZi", "")] {
        assert!(import(&EC_DES3.replace(from, to)).is_err());
    }
}

/// A file that would take too much memory or time to try a passphrase on, or that the crates panic on, is refused unasked.
#[test]
fn a_file_that_asks_for_too_much() {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let pem = |label: &str, der: &[u8]| format!("-----BEGIN {label}-----\n{}\n-----END {label}-----", b64.encode(der));
    let der = |text: &str| b64.decode(text.lines().filter(|l| !l.starts_with('-')).collect::<String>()).unwrap();
    fn swap(der: &mut Vec<u8>, from: &[u8], to: &[u8]) {
        let i = der.windows(from.len()).position(|w| w == from).unwrap();
        der.splice(i..i + from.len(), to.iter().copied());
    }
    let refused = |label: &str, der: &[u8]| assert_eq!(Key::import(&pem(label, der), "hunter2").err(), Some(CIPHER.into()));
    // N = 16384, r = 8, p = 1, as OpenSSL writes them.
    let scrypt = der(ED_SCRYPT);
    let mut zero = scrypt.clone();
    swap(&mut zero, &[2, 2, 0x40, 0], &[2, 1, 0]);
    for (tag, len) in [(0x81, 0x9b), (0x30, 0x57), (0x30, 0x4a), (0x30, 0x29), (0x30, 0x1c)] {
        swap(&mut zero, &[tag, len], &[tag, len - 1]);
    }
    let mut wide = scrypt;
    swap(&mut wide, &[2, 1, 8, 2, 1, 1], &[2, 1, 8, 2, 1, 0x7f]);
    let mut rounds = der(ED_SHA1); // 2,048 iterations
    swap(&mut rounds, &[0x30, 0x16, 4, 0x10], &[0x30, 0x18, 4, 0x10]);
    swap(&mut rounds, &[2, 2, 8, 0], &[2, 4, 0x7f, 0, 0, 0]);
    for (tag, len) in [(0x81, 0x84), (0x30, 0x48), (0x30, 0x3b), (0x30, 0x23)] {
        swap(&mut rounds, &[tag, len], &[tag, len + 2]);
    }
    for der in [zero, wide, rounds] {
        refused("ENCRYPTED PRIVATE KEY", &der);
    }
    let locked = PrivateKey::new(generate(Kind::Ed25519).0, "").unwrap().encrypt(&mut UnwrapErr(SysRng), "hunter2").unwrap();
    let mut der = locked.to_bytes().unwrap().to_vec();
    let Kdf::Bcrypt { salt, rounds } = locked.kdf() else { panic!() };
    swap(&mut der, &[&salt[..], &rounds.to_be_bytes()].concat(), &[&salt[..], &(1u32 << 20).to_be_bytes()].concat());
    refused("OPENSSH PRIVATE KEY", &der);
}

/// An item can hold a megabyte, and it's read each time its page is drawn: parsing an RSA number that long overflowed the
/// stack.
#[test]
fn a_huge_key() {
    use base64::Engine;
    let int = |n: usize| [&[2, 0x83, (n >> 16) as u8, (n >> 8) as u8, n as u8][..], &vec![0x7f; n]].concat();
    let small = [2, 1, 3];
    let body = [&[2, 1, 0][..], &int(100_000), &small, &int(100_000), &small, &small, &small, &small, &small].concat();
    let n = body.len();
    let der = [&[0x30, 0x83, (n >> 16) as u8, (n >> 8) as u8, n as u8][..], &body].concat();
    let text = format!("-----BEGIN RSA PRIVATE KEY-----\n{}\n-----END RSA PRIVATE KEY-----", base64::engine::general_purpose::STANDARD.encode(der));
    // As small as an app's threads get.
    let read = std::thread::Builder::new().stack_size(512 << 10).spawn(move || Key::import(&text, "").err());
    assert_eq!(read.unwrap().join().unwrap(), Some(UNREADABLE.into()));
}

#[test]
fn goes_into_the_item_and_shows() {
    let values = |it: &Item| it.sections.iter().flat_map(|s| &s.fields).map(|f| (f.label.clone(), f.value.clone())).collect::<Vec<_>>();
    let (a, b) = (generate(Kind::Ed25519), generate(Kind::Ed25519));
    let row = |l: &str, v: &str| (l.to_string(), v.to_string());
    let all = |k: &Key| vec![row("Private key", &k.private()), row("Public key", &k.public_line()), row("Fingerprint", &k.fingerprint())];
    let mut it = plaintext_core::item::template("ssh_key");
    assert_eq!(shown(&it), None);
    fill(&mut it, None, &a);
    // `private` has a new check number each time: the key is what's compared.
    let same = |it: &Item, k: &Key| (Key::of(it).unwrap().unwrap().blob(), values(it)[1..].to_vec()) == (k.blob(), all(k)[1..].to_vec());
    assert!(same(&it, &a));
    // Another one takes its place, whole; fields taken out come back.
    let was = it.sections[0].fields[0].value.clone();
    fill(&mut it, Some((0, 0, &was)), &b);
    assert!(same(&it, &b));
    // Not over a key that came meanwhile.
    fill(&mut it, Some((0, 0, &was)), &a);
    assert!(same(&it, &b));
    // Its field moved down, then went away.
    let (now, mut moved) = (it.sections[0].fields[0].value.clone(), it.clone());
    moved.sections[0].fields.insert(0, Field { kind: "ssh_key".into(), value: "another".into(), ..Default::default() });
    fill(&mut moved, Some((0, 0, &now)), &a);
    assert_eq!((values(&moved)[0].1.as_str(), Key::parse(&values(&moved)[1].1).unwrap().blob()), ("another", a.blob()));
    moved.sections[0].fields.remove(1);
    let left = moved.clone();
    fill(&mut moved, Some((0, 1, &now)), &a);
    assert_eq!(values(&moved), values(&left));
    assert_eq!(shown(&it), Some(Shown { public: None, fingerprint: None, file_name: "id_ed25519" }));
    it.sections[0].fields.truncate(1);
    assert_eq!(shown(&it), Some(Shown { public: Some(b.public_line()), fingerprint: Some(b.fingerprint()), file_name: "id_ed25519" }));
    fill(&mut it, None, &a);
    assert!(same(&it, &a));
    // Another private key pasted over it: the public half left behind isn't its own.
    it.sections[0].fields[0].value = b.private().to_string();
    assert_eq!(shown(&it), Some(Shown { public: Some(b.public_line()), fingerprint: Some(b.fingerprint()), file_name: "id_ed25519" }));
    // Its own with a comment is.
    it.sections[0].fields[1].value = format!("{} me@laptop", b.public_line());
    assert_eq!(shown(&it).unwrap().public, None);
    // In another kind of item: the field, made if there's none, and nothing that's about something else.
    let mut it = plaintext_core::item::template("server");
    it.sections[0].fields.push(Field { label: "Public key".into(), kind: "text".into(), value: "a WireGuard key".into(), ..Default::default() });
    let n = values(&it).len();
    fill(&mut it, None, &a);
    fill(&mut it, None, &b);
    assert_eq!((values(&it).len(), values(&it)[n - 1].1.as_str()), (n + 1, "a WireGuard key"));
    assert_eq!(Key::of(&it).unwrap().unwrap().blob(), b.blob());
    assert_eq!(shown(&it).unwrap().public, Some(b.public_line()));
    // An item without a section, and a key nobody can read.
    let mut it = Item { kind: "login".into(), ..Default::default() };
    fill(&mut it, None, &a);
    assert_eq!(shown(&it).unwrap().public, Some(a.public_line()));
    it.sections[0].fields[0].value = "nonsense".into();
    assert_eq!(shown(&it), None);
}

const ED: &str = "-----BEGIN PRIVATE KEY-----
MC4CAQAwBQYDK2VwBCIEIOt7E4d2xxDZX9hnZP2VHam5TnBUlK+8Agad09iZ6iGM
-----END PRIVATE KEY-----
";
const EC: &str = "-----BEGIN EC PRIVATE KEY-----
MHcCAQEEIOOvS4weiNpX29BR2h8v9/v0W9X8+/vcnnjtDjqAJvrFoAoGCCqGSM49
AwEHoUQDQgAEupd7tHkvWc39hkCogsUx3bPGhQkNBFaC7AWTOAwEd0r8O8zr5M6j
WGB/dpklKHy132U2T4sMbqYSmWw2WGfUQg==
-----END EC PRIVATE KEY-----
";
const ED_SCRYPT: &str = "-----BEGIN ENCRYPTED PRIVATE KEY-----
MIGbMFcGCSqGSIb3DQEFDTBKMCkGCSsGAQQB2kcECzAcBBANKS5+LIvL/njj18Nb
ysQ/AgJAAAIBCAIBATAdBglghkgBZQMEASoEENZyjvzQYrI2OuNSbMF95rQEQGHa
fAOHcpH0ftCVKvYf6mYAqPI6XDWsn8U3cEbahu9qYqU3MvgzTJlxzO0DHTABtrLS
avhnPgy5rg4UX8IoJ00=
-----END ENCRYPTED PRIVATE KEY-----
";
const ED_SHA1: &str = "-----BEGIN ENCRYPTED PRIVATE KEY-----
MIGEMEgGCSqGSIb3DQEFDTA7MCMGCSqGSIb3DQEFDDAWBBDjpcmf+mb4XOZwI6V6
JwrtAgIIADAUBggqhkiG9w0DBwQIoNHLLpROyoQEOLMsyt30qCv+9b5t4A03gbrp
yEJUNsvQ4nMRg/tYEpCDmcoIRtNh+9B/inLpmTGUO1uWHM2XuW2V
-----END ENCRYPTED PRIVATE KEY-----
";
const EC_DES3: &str = "-----BEGIN EC PRIVATE KEY-----
Proc-Type: 4,ENCRYPTED
DEK-Info: DES-EDE3-CBC,3BDBD95FE7BC5D18

S5M65eQfPcIg5s6kbUZiPreXx7fJCiDmrTtQ3rGMzMlGMvCuYglBvwe66J16cwgz
0YqUoUHocFiUh93dWQl2QnZboHQkOUhcMzbNTS2uNphAiE03K0AWYA4tvWECBRUt
CYQvAUTh4SLmwUNedOOITnAVgBidZPCGfrqpfshTjj4=
-----END EC PRIVATE KEY-----
";
const ED_PBES1: &str = "-----BEGIN ENCRYPTED PRIVATE KEY-----
MFgwHAYKKoZIhvcNAQwBAzAOBAhjZYonEioGXwICCAAEOOpQjPE9VSzSOqD6i4Sj
VRBW/EAQXyvuG4hmWQwwhQft3NaPzbNFnT/RYOYlFmWrVBAg9bxjHKQG
-----END ENCRYPTED PRIVATE KEY-----
";

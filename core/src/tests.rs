use super::*;
use crate::item::{Field, FileRef, Passkey, Section};
use crate::vault::Vault;

const KEM_PK_VECTOR: &str = "c12e9e39db6758fc2ba63a638785b04f8efe3d7df23ba09803b4e39ba2fbc707";
const PQ_BLOB_VECTOR: &str = "88fb761c8914cb26d3129530cc8f9e1cf16dfe15b698db7dd94acea313cb4c70e425306be681f0fb3d4d67528fffa49819319877c6fe84423f80ef683a4c690154dacf4915741aa21942647d3e403816a6d9c088c6f1324600dc97e2b2a3c38ce1a1f2ba3f411a935a699b834e78099e26e0827fffc271293a15bbc2c4991010414320f45fa401af34040ceb0b515b21154e36cbf545f18aa5b774dcf65f2fc303d7f68c6c8e4240e444ce03113ea241b89fb28595f62df08a26b37e3c650f5d0243fd6c2fd81217f3313dc1c3f28a4ea83789fcc995045830de093a6b3f2f8a66a4213b02ea8b2c342ae282c26c33ceda92ab6ca0b401595d0cb0db4d77e5e1fc75e33b76bb08e533c7ec9b37bd3db1468463eb9a82d40342531fe159238835d9e0f1e2373aeb7eb313900ca02bd66906bdee3c7284a07f650baadba77f0aefe32895e0d73dfeb2d7f911fe2719b2c4221729fe072675bb7c01ef103ac582ae742542a5d5d6a3a90aff2419576bcdb23a90377dd264c436c7a73c355237f87d5b97682c8c041184ada8f378a08bea7aae5ec79b3921973863a1d37e6b639fc7e5eb27e807806af058ad8a8cfd3fba6c8b2ca5dcc0650bcc59520ed3b1c2d510e59251b0582320cc41c8bb5d104e076dc6238241ab716a09c29a26c4ae4a990a29d80f393a758b869cfa48f699bfa44c11374a15bde5040964e251b9269194ae208e62d63f4026857f1cb3744a5fd012ddd8e46bb5554937f64a5652a434d04e520f907cc0344246b4e9fd458686041ec2a11f245488c28581b0c372ff1055547ca1da394352669408950ca3f6fdcd2850cb954f66c9219f5fa7a54c33ad75569485eeb9f27d962626dd5db19ed451e7b9010ec112bdf4bad22e9212ef460ae1bd67aa7bd8e247c7c36decc324b757958ff04be04b1a2f4aaa9fb61bba5cd9c28961e98d76280dfa14e3138ede15bf63c08bdab367870aed732002d49d82a1f349dbe3d1c6f2219737953ac291a59f82b21b45e99cc4d129fc09c9cb44f1de2c010174d2bc81efda9f0457e3ee2a13df58b67c38e2b949ead70aa549f1a0bd8714cac4081973e70d324b94386b70edc206f3a7dadeff317267c45c9e5a4e20b8f1126228e9b8ad54f9b1a685b66179a412abf5ab1508dc305ecffd19ade2a87f568d8dbfd83a72281fbbed1cfae226353133f112c48653db237bcb9e537d0d646465ce1e35bd9ced140d54d8d9143b0e2f57f3642f7bc6a529873d01dff581e45c79d3f9c8eca63bec97697260d37b92caffcd01fdba546623c4f91feb092a2f1359d8889e056d5c4b114ce1b0b0d275fdc5ab806742acbb6b8894ce0bf0b2244c524c1efd850533825f1ebf21d93a7e1ade35c2959642345b55f1f1f774b69a2a6bb1841dd30f1f2f511ead24430a1e6586ac552520762a2f807df3fd13b88437ff6cfcc3cc724717d4727eefce4916209e6c1c533840540b89827f3ffa5e149bf9f75f1040dc771147e07b2c9f621ea19d15b91b1a954a01fd276d77895efea2ce3e8b5c9999be1ac59a23afe42367f1f49c3326c6de3b611dc571e2e7ad5d018110e22786fb3c15501470c9f272ca5beb9c6847affe345e3b7628670775c44bf76765a402b29ed7c717b932d7ddbeb35d";
const BLOB_VECTOR: &str = "01030303030303030303030303030303030303030303030303f46a2a721b55a38803873c9683da27fbe1fc928015e0d59931";

#[test]
fn secret_key_roundtrip_and_typos() {
    let sk = SecretKey::generate();
    let s = sk.encode();
    assert_eq!(s.len(), 3 + 4 * 7 + 3);
    assert_eq!(SecretKey::parse(&s).unwrap().0, sk.0);
    assert_eq!(SecretKey::parse(&s.to_lowercase().replace('-', " ")).unwrap().0, sk.0);
    // The check pair is 10 bits of SHA-256, so a data-character typo slips past it
    // 1 time in 1024 by design. A typo in a check character always fails (the data,
    // and so the expected check pair, is unchanged); a data typo is tested on a
    // fixed key below so the test can't flake.
    let mut typo: Vec<char> = s.chars().collect();
    let last = typo.len() - 1;
    typo[last] = if typo[last] == 'X' { 'Y' } else { 'X' };
    assert!(SecretKey::parse(&typo.into_iter().collect::<String>()).is_err());
    let fixed = "A1-60RK4CS-M6MV3EE-1SC5H66-S35CRKK";
    assert!(SecretKey::parse(fixed).is_ok());
    assert!(SecretKey::parse(&fixed.replacen("60RK", "60XK", 1)).is_err());
}

#[test]
fn secret_key_sealed_for_the_browser() {
    let sk = SecretKey::generate();
    let blob = seal_secret_key("correct horse", &sk);
    assert_eq!(open_secret_key("correct horse", &blob).unwrap().0, sk.0);
    assert_eq!(open_secret_key("wrong horse", &blob).err(), Some(Error::Tampered));
    assert_eq!(open_secret_key("correct horse", &blob[..10]).err(), Some(Error::Tampered));
    assert_ne!(seal_secret_key("correct horse", &sk)[..16], blob[..16], "a fresh salt each time");
}

#[test]
fn session_sealed_for_a_security_key() {
    let (out, id, key) = ([7u8; 32], [1u8; 16], random_key());
    let blob = seal_for_security_key(&out, &id, b"cred", &key, "token");
    let (k, t) = open_for_security_key(&out, &id, b"cred", &blob).unwrap();
    assert_eq!((*k, t.as_str()), (*key, "token"));
    for (o, i, c) in [([8u8; 32], id, &b"cred"[..]), (out, [2u8; 16], b"cred"), (out, id, b"other")] {
        assert_eq!(open_for_security_key(&o, &i, c, &blob).err(), Some(Error::Tampered), "another key, account or credential");
    }
}

#[test]
fn agent_key_roundtrip() {
    let k = AgentKey::generate();
    assert_eq!(AgentKey::parse(&k.encode()).unwrap().0, k.0);
    assert!(AgentKey::parse("ptk_abc").is_err());
}

/// Known-answer vectors, cross-checked by an independent Python implementation
/// (tools/kat.py). Every client must reproduce these.
#[test]
fn derivation_vector() {
    let sk = SecretKey(Zeroizing::new(*b"0123456789abcdef"));
    let d = derive("correct horse battery staple", &sk);
    assert_eq!(sk.encode(), "A1-60RK4CS-M6MV3EE-1SC5H66-S35CRKK");
    assert_eq!(hex::encode(d.account_id), "56b207c3195b23dae0bf24712ac02cc7");
    assert_eq!(hex::encode(&d.unlock_key[..]), "fd4d37679f671a8d07d5829c500f74121626736e1bd4eb50eeca35cc0427f572");
    assert_eq!(hex::encode(&d.auth.public()[..32]), "03e592d4a72ee252a9908027fe26d1ec1e0c17fc90f6a1c17dea91c18162cc20");
    assert_eq!(hex::encode(sha256(&d.auth.public()[32..])), "94488574009070d459d10738fa7fcb186dbcf4c4460db1e9426b23cb54e40c5e");
}

#[test]
fn blob_vector() {
    let key = Zeroizing::new([7u8; 32]);
    let blob = hex::decode(BLOB_VECTOR).unwrap();
    assert_eq!(&open(&key, &ad("item", &[&[1u8; 16], &[2u8; 16]]), &blob).unwrap()[..], b"plaintext");
}

#[test]
fn seal_to_roundtrip() {
    let kr = Keyring::new("alice");
    let me = kr.me();
    let kem = me.kem_pk().0;
    let blob = seal_to(&me.enc_pk().0, &kem, b"ad", b"hi").unwrap();
    assert_eq!(blob.len(), 32 + 1088 + 43);
    assert_eq!(&open_from(&me.enc, &me.kem, b"ad", &blob).unwrap()[..], b"hi");
    assert!(open_from(&me.enc, &me.kem, b"other", &blob).is_err());
    // Both keys are needed: the right X25519 key with another ML-KEM key (or
    // the reverse) doesn't open it, so breaking one of the two isn't enough.
    let other = Keyring::new("bob").me();
    assert!(open_from(&me.enc, &other.kem, b"ad", &blob).is_err());
    assert!(open_from(&other.enc, &me.kem, b"ad", &blob).is_err());
    // A low-order point, or a malformed ML-KEM key, is refused.
    assert!(seal_to(&[0u8; 32], &kem, b"ad", b"hi").is_err());
    assert!(seal_to(&me.enc_pk().0, &kem[..100], b"ad", b"hi").is_err());
    assert!(!valid_kem_pk(&[0xff; KEM_PK_LEN]));
}

#[test]
fn pairing_roundtrip() {
    let k = PairingKey::generate();
    let pk = k.public();
    assert!(valid_pairing_pk(&pk) && !valid_pairing_pk(&pk[1..]));
    let (id, other) = ([1u8; 16], [2u8; 16]);
    let blob = seal_pairing(&pk, &k.secret, &id, b"plaintext:device:alice:...").unwrap();
    assert_eq!(&k.open(&id, &blob).unwrap()[..], b"plaintext:device:alice:...");
    // Not in another mailbox.
    assert!(k.open(&other, &blob).is_err());
    // The server knows the keys but not the QR code's secret: an answer of its own doesn't open.
    assert!(k.open(&id, &seal_pairing(&pk, &[0u8; 16], &id, b"plaintext:device:mallory:...").unwrap()).is_err());
    // Nor one sealed to its own keys.
    assert!(k.open(&id, &seal_pairing(&PairingKey::generate().public(), &k.secret, &id, b"x").unwrap()).is_err());
    assert!(seal_pairing(&pk[..100], &k.secret, &id, b"x").is_err());
    // The hash covers the keys and the device name.
    assert_ne!(pairing_hash(&pk, "Linux"), pairing_hash(&pk, "Linux2"));
    assert_ne!(pairing_hash(&pk, "Linux"), pairing_hash(&PairingKey::generate().public(), "Linux"));
}

/// The ML-KEM key comes from the keyring's own 64-byte seed. Pinned, since a
/// change in derivation would lock every account out of its vault keys.
#[test]
fn kem_key_comes_from_its_seed() {
    assert_eq!(hex::encode(sha256(&kem_pk(&kem_key(&[7u8; 64])))), KEM_PK_VECTOR);
    assert_ne!(kem_pk(&kem_key(&[7u8; 64])), kem_pk(&kem_key(&[8u8; 64])));
}

/// The ML-KEM key is independent of the X25519 key: a quantum attacker who
/// recovers the X25519 secret from its public key learns nothing about it.
#[test]
fn kem_key_is_independent_of_the_enc_key() {
    let (a, b) = (Keyring::new("a"), Keyring::new("a"));
    let mut mixed: serde_json::Value = serde_json::to_value(&a).unwrap();
    mixed["kem_sk"] = serde_json::to_value(&b).unwrap()["kem_sk"].clone();
    let mixed: Keyring = serde_json::from_value(mixed).unwrap();
    assert_eq!(mixed.me().enc_pk(), a.me().enc_pk());
    assert_eq!(mixed.me().kem_pk(), b.me().kem_pk());
    assert_ne!(a.me().kem_pk(), b.me().kem_pk());
}

/// A blob sealed to the X25519 key from [7; 32] and the ML-KEM key from [7; 64] keeps opening: the format is fixed
/// once a server stores one (combiner per X-Wing draft 11).
#[test]
fn sealed_blob_vector_opens() {
    let sk = x25519_dalek::StaticSecret::from([7u8; 32]);
    let blob = hex::decode(PQ_BLOB_VECTOR).unwrap();
    assert_eq!(&open_from(&sk, &kem_key(&[7u8; 64]), b"vector", &blob).unwrap()[..], b"plaintext");
}

fn account_response(s: &Signup) -> AccountResponse {
    AccountResponse {
        username: s.keyring.username.clone(),
        admin: false,
        account_key: s.request.account_key.clone(),
        keyring: s.request.keyring.clone(),
        keyring_counter: 0,
        vaults: vec![],
        child_vaults: vec![],
        parents_ask: false,
        quota: None,
        plan: None,
        plans: false,
        checkout: None,
        lapsed: false,
        billed: None,
        manage: None,
        play: vec![],
        apple: vec![],
        notice: None,
        team_invites: vec![],
        usage: 0,
        paid: vec![],
    }
}

#[test]
fn unlock_and_password_change() {
    let (sk, s) = signup("alice", "hunter2", None).unwrap();
    let resp = account_response(&s);
    let (acct, kr) = unlock(&derive("hunter2", &sk), &resp).unwrap();
    assert_eq!(kr.username, "alice");
    assert_eq!(unlock(&derive("hunter3", &sk), &resp).err(), Some(Error::Tampered));
    assert_eq!(unlock(&derive("hunter2", &SecretKey::generate()), &resp).err(), Some(Error::Tampered));

    let pc = change_password(&derive("hunter2", &sk), &acct, &sk, "new pass", 1);
    let mut resp2 = resp.clone();
    resp2.account_key = pc.account_key.clone();
    assert!(unlock(&derive("new pass", &sk), &resp2).is_ok());
    assert!(unlock(&derive("hunter2", &sk), &resp2).is_err());
    assert_eq!(pc.auth_key.0, derive("new pass", &sk).auth.public());
}

/// Two users who have pinned each other.
fn pair() -> (Keyring, Keyring) {
    let mut a = Keyring::new("alice");
    let mut b = Keyring::new("bob");
    a.pin_identity(&b.identity(Kind::Human, None)).unwrap();
    b.pin_identity(&a.identity(Kind::Human, None)).unwrap();
    (a, b)
}

/// What an honest server would send a device that has seen nothing yet.
struct Log {
    rosters: Vec<Signed>,
    manifests: Vec<Signed>,
    keys: Vec<WrappedKey>,
    items: BTreeMap<Hex, B64>,
    /// The latest manifest's sealed part.
    sealed: B64,
}

use std::collections::BTreeMap;

impl Log {
    fn new(nv: &NewVault) -> Log {
        Log { rosters: vec![nv.roster.clone()], manifests: vec![nv.manifest.clone()], keys: nv.keys.clone(), items: BTreeMap::new(), sealed: nv.sealed.clone() }
    }
    fn put(&mut self, p: &VaultPut) {
        self.manifests.push(p.manifest.clone());
        self.sealed = p.sealed.clone();
        for u in &p.upserts {
            self.items.insert(u.id, u.blob.clone());
        }
        for d in &p.deletes {
            self.items.remove(d);
        }
    }
    fn roster(&mut self, u: &RosterUpdate) {
        self.rosters.push(u.roster.clone());
        self.keys.extend(u.keys.iter().cloned());
        if let Some(r) = &u.rotation {
            self.items.clear();
            self.put(r);
        }
    }
    fn full(&self, user: &str) -> VaultResponse {
        VaultResponse {
            counter: self.manifests.len() as u64,
            manifests: self.manifests.clone(),
            rosters: self.rosters.clone(),
            key: self.keys.iter().rev().find(|k| k.username == user).map(|k| k.key.clone()),
            items: self.items.iter().map(|(id, blob)| ItemBlob { id: *id, blob: blob.clone() }).collect(),
            sealed: Some(self.sealed.clone()),
            ..Default::default()
        }
    }
}

fn login(title: &str, pw: &str) -> Item {
    Item { kind: "login".into(), title: title.into(), password: pw.into(), ..Default::default() }
}

#[test]
fn sync_and_server_tampering() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v, nv) = Vault::create(&me, "Shared").unwrap();
    let mut log = Log::new(&nv);
    let (x, y) = (new_item_id(), new_item_id());
    v.put(x, login("x", "px"));
    v.put(y, login("y", "py"));
    let p = v.push(&me, 0).unwrap();
    v.pushed(&p);
    log.put(&p);
    let good = log.full("alice");

    let fresh = |kr: &mut Keyring, r: &VaultResponse| Vault::new(v.id).apply(r, kr, 0).map(|_| ());
    assert_eq!(fresh(&mut a, &good), Ok(()));

    let mut swapped = good.clone();
    let (i0, i1) = (swapped.items[0].id, swapped.items[1].id);
    swapped.items[0].id = i1;
    swapped.items[1].id = i0;
    assert!(fresh(&mut a, &swapped).is_err());

    let mut dropped = good.clone();
    dropped.items.pop();
    assert_eq!(fresh(&mut a, &dropped), Err(Error::ManifestMismatch));


    let mut lie = good.clone();
    lie.counter = 9;
    assert_eq!(fresh(&mut a, &lie), Err(Error::ManifestMismatch));

    // The server swaps in a vault key of its own, sealed to alice's real key.
    let mut subst = good.clone();
    let fake = seal_to(&me.enc_pk().0, &me.kem_pk().0, &[ad("vault-key", &[&v.id.0]), 0u64.to_be_bytes().to_vec(), b"alice".to_vec()].concat(), &[9u8; 32]).unwrap();
    subst.key = Some(B64(fake));
    assert_eq!(fresh(&mut a, &subst), Err(Error::Tampered));

    // A device that has seen counter 2 refuses to go back.
    let mut d = Vault::new(v.id);
    d.apply(&good, &mut a, 0).unwrap();
    let mut old = good.clone();
    old.manifests.clear();
    old.rosters.clear();
    old.items.clear();
    old.counter = 1;
    assert_eq!(d.apply(&old, &mut a, 0), Err(Error::Rollback));

    // A fork: a different manifest at the same counter doesn't link to ours.
    let mut f = Vault::new(v.id);
    let mut log2 = Log::new(&nv);
    f.apply(&log2.full("alice"), &mut a, 0).unwrap();
    f.put(new_item_id(), login("other branch", "z"));
    let pf = f.push(&me, 0).unwrap();
    log2.put(&pf);
    let mut next = Vault::new(v.id);
    next.apply(&good, &mut a, 0).unwrap();
    let fork = VaultResponse { counter: 3, manifests: vec![pf.manifest.clone()], rosters: vec![], key: None, items: pf.upserts.clone(), gone: vec![], sealed: Some(pf.sealed.clone()), ..Default::default() };
    assert_eq!(next.apply(&fork, &mut a, 0), Err(Error::Rollback));

    // Reset to its rollback guard, a device downloads the vault afresh, but neither
    // an older copy nor a different one at the counter it saw.
    assert_eq!(next.forget(), 0);
    assert_eq!(next.apply(&Log::new(&nv).full("alice"), &mut a, 0), Err(Error::Rollback));
    assert_eq!(next.apply(&log2.full("alice"), &mut a, 0), Err(Error::Rollback));
    // Nor the other branch grown past it, served whole or from its next manifest.
    f.pushed(&pf);
    f.put(new_item_id(), login("further", "w"));
    let pf2 = f.push(&me, 0).unwrap();
    log2.put(&pf2);
    let mut ahead = log2.full("alice");
    assert_eq!(next.apply(&ahead, &mut a, 0), Err(Error::Rollback));
    ahead.manifests.drain(..2);
    assert_eq!(next.apply(&ahead, &mut a, 0), Err(Error::Rollback));
    next.apply(&good, &mut a, 0).unwrap();
    assert_eq!(next.items().count(), 2);
}

#[test]
fn sharing_roles_and_revocation() {
    let (mut a, mut b) = pair();
    let (am, bm) = (a.me(), b.me());
    let (mut v, nv) = Vault::create(&am, "Family").unwrap();
    let mut log = Log::new(&nv);
    let id = new_item_id();
    v.put(id, login("Netflix", "n3tfl1x"));
    let p = v.push(&am, 0).unwrap();
    v.pushed(&p);
    log.put(&p);

    // Bob as reader: he can read, can't push, and a manifest he signs anyway is refused.
    let g = v.grant(&am, &a, "bob", Role::Reader, None, None, 0).unwrap();
    log.roster(&g);
    v.apply(&VaultResponse { counter: log.manifests.len() as u64, rosters: vec![g.roster.clone()], ..Default::default() }, &mut a, 0).unwrap();
    let mut vb = Vault::new(v.id);
    vb.apply(&log.full("bob"), &mut b, 0).unwrap();
    assert_eq!(vb.get(&id).unwrap().password, "n3tfl1x");
    vb.put(new_item_id(), login("sneaky", "x"));
    assert_eq!(vb.push(&bm, 0).err(), Some(Error::ReadOnly));

    // A server that lets the reader write anyway: everyone else refuses it.
    vb.roster.as_mut().unwrap().members.iter_mut().for_each(|m| m.role = Role::Owner);
    let forged = vb.push(&bm, 0).unwrap();
    let mut log_forged = Log { rosters: log.rosters.clone(), manifests: log.manifests.clone(), keys: log.keys.clone(), items: log.items.clone(), sealed: log.sealed.clone() };
    log_forged.put(&forged);
    assert_eq!(Vault::new(v.id).apply(&log_forged.full("alice"), &mut a, 0).err(), Some(Error::BadSignature));

    // Expiry: after it, bob is treated as removed.
    let g2 = v.grant(&am, &a, "bob", Role::Writer, Some(100), None, 0).unwrap();
    log.roster(&g2);
    assert!(Vault::new(v.id).apply(&log.full("bob"), &mut b, 50).is_ok());
    assert_eq!(Vault::new(v.id).apply(&log.full("bob"), &mut b, 100).err(), Some(Error::NotMember));

    // Revocation rotates the key: bob gets no new key and can't read what follows.
    let mut v = Vault::new(v.id);
    v.apply(&log.full("alice"), &mut a, 0).unwrap();
    let r = v.revoke(&am, &["bob"], 0).unwrap();
    log.roster(&r);
    assert!(r.keys.iter().all(|k| k.username != "bob"));
    let mut va = Vault::new(v.id);
    va.apply(&log.full("alice"), &mut a, 0).unwrap();
    assert_eq!(va.get(&id).unwrap().password, "n3tfl1x");
    assert_eq!(Vault::new(v.id).apply(&log.full("bob"), &mut b, 0).err(), Some(Error::NotMember));
}

#[test]
fn swapped_identity_key_is_caught() {
    let (mut a, mut b) = pair();
    let am = a.me();
    let (v, nv) = Vault::create(&am, "x").unwrap();
    let g = v.grant(&am, &a, "bob", Role::Reader, None, None, 0).unwrap();
    let mut log = Log::new(&nv);
    log.roster(&g);
    // Bob thinks alice has different keys than the roster's.
    b.contacts.get_mut("alice").unwrap().sign_pk = Keyring::new("alice").me().sign_pk();
    assert_eq!(Vault::new(v.id).apply(&log.full("bob"), &mut b, 0).err(), Some(Error::KeyChanged("alice".into())));
    // Granting to someone not pinned is refused outright.
    a.contacts.remove("bob");
    assert_eq!(v.grant(&am, &a, "bob", Role::Reader, None, None, 0).err(), Some(Error::UnknownUser("bob".into())));
}

#[test]
fn concurrent_edit_keeps_conflict_copy() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v1, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let id = new_item_id();
    v1.put(id, login("bank", "one"));
    let p = v1.push(&me, 0).unwrap();
    v1.pushed(&p);
    log.put(&p);
    let mut v2 = Vault::new(v1.id);
    v2.apply(&log.full("alice"), &mut a, 0).unwrap();

    // Device 1 also moved it to Recently Deleted, long ago by its clock.
    let mut trashed = login("bank", "from device 1");
    trashed.trash(1);
    v1.put(id, trashed);
    let p1 = v1.push(&me, 0).unwrap();
    v1.pushed(&p1);
    log.put(&p1);
    v2.put(id, login("bank", "from device 2"));
    let resp = VaultResponse { counter: 3, manifests: vec![p1.manifest.clone()], rosters: vec![], key: None, items: p1.upserts.clone(), gone: vec![], sealed: Some(p1.sealed.clone()), ..Default::default() };
    v2.apply(&resp, &mut a, 5000).unwrap();
    assert_eq!(v2.get(&id).unwrap().password, "from device 2");
    let copy = v2.items().find(|(_, i)| i.title == "bank (conflict)").unwrap().1;
    assert_eq!(copy.password, "from device 1");
    assert!(copy.is_trashed() && copy.trashed == 5_000_000, "a trashed copy gets its 30 days anew");
}

#[test]
fn edit_during_push_stays_dirty_and_snapshot_restores() {
    let (a, _) = pair();
    let me = a.me();
    let (mut v, _) = Vault::create(&me, "x").unwrap();
    let id = new_item_id();
    v.put(id, login("v1", ""));
    let put = v.push(&me, 0).unwrap();
    v.put(id, login("v2", ""));
    v.pushed(&put);
    assert!(v.has_changes());

    let acct = Account { id: random(), account_key: random_key() };
    let r = Vault::restore(&acct, v.id, &v.snapshot(&acct)).unwrap();
    assert_eq!((r.counter, r.get(&id).unwrap().title.as_str(), r.has_changes()), (2, "v2", true));
}

/// A link's note opens only for the account that made it and beside its own link, and stays within what the server takes.
#[test]
fn link_note() {
    let me = || Account { id: crypto::random(), account_key: crypto::random_key() };
    let (alice, id) = (me(), new_item_id());
    let mut item: Item = serde_json::from_value(serde_json::json!({"kind": "login", "title": "T".repeat(5000), "password": "pw"})).unwrap();
    let fields: Vec<_> = (0..500).map(|i| serde_json::json!({"label": format!("{i}{}", "é".repeat(500)), "value": "v"})).collect();
    item.sections = serde_json::from_value(serde_json::json!([{"title": "", "fields": fields}])).unwrap();
    let note = LinkNote::new(&item, "https://example.com/s/#x");
    assert_eq!((note.title.chars().count(), note.shows.len(), note.shows.iter().map(|s| s.chars().count()).max()), (201, 61, Some(61)));
    let sealed = note.seal(&alice, &id).unwrap();
    assert_eq!(LinkNote::open(&alice, &id, &sealed.0).unwrap(), note);
    assert!(LinkNote::open(&alice, &new_item_id(), &sealed.0).is_err());
    let other = Account { id: crypto::random(), account_key: alice.account_key.clone() };
    assert!(LinkNote::open(&other, &id, &sealed.0).is_err());
    assert!(LinkNote { url: "x".repeat(api::MAX_LINK_NOTE), ..note }.seal(&alice, &id).is_none());
}

#[test]
fn messages_and_links() {
    let (a, b) = pair();
    let item = login("wifi", "hunter2hunter2");
    let msg = send(&a.me(), &a, "bob", &Content::Item(Box::new(item.clone())), Some(100)).unwrap();
    let (m, c) = receive(&b, &msg, 50).unwrap();
    assert_eq!((m.kind, c), (MessageKind::Item, Content::Item(Box::new(item.clone()))));
    assert_eq!(receive(&b, &msg, 100).err(), Some(Error::Expired));
    // Someone else (or the server) can't read it or forge the sender.
    assert!(receive(&a, &msg, 0).is_err());
    let mut forged = msg.clone();
    forged.signer = "carol".into();
    assert!(receive(&b, &forged, 0).is_err());

    let (link, frag) = create_link(&item, 100, Some(1));
    assert_eq!(open_link(&link.id, &link.blob.0, &frag).unwrap(), item);
    assert!(open_link(&new_item_id(), &link.blob.0, &frag).is_err());
}

#[test]
fn links_carry_only_the_current_item() {
    let version = |pw: &str| Item {
        username: "me".into(),
        urls: vec!["https://x.test".into()],
        totp: "JBSWY3DPEHPK3PXP".into(),
        notes: "router in the hall".into(),
        sections: vec![Section { title: "s".into(), fields: vec![Field { label: "pin".into(), kind: "concealed".into(), value: "1234".into(), ..Default::default() }] }],
        tags: vec!["home".into()],
        ..login("wifi", pw)
    };
    let mut item = version("first-pw-1");
    item.edit(version("second-pw-2"), 10);
    item.edit(version("current-pw-3"), 20);
    item.favorite = true;
    item.archived = true;
    item.passkeys.push(Passkey {
        rp_id: "x.test".into(),
        credential_id: B64(vec![1]),
        user_handle: B64(vec![2]),
        user_name: "me".into(),
        private_key: B64(b"passkey-private".to_vec()),
        counter: 0,
        created: 0,
        extra: Default::default(),
    });
    item.files.push(FileRef { id: new_item_id(), name: "f".into(), size: 1, key: B64(b"file-key-bytes".to_vec()), hash: B64(vec![3]) });
    item.extra.insert("future".into(), "future-secret".into());
    assert!(!item.history.is_empty() && !item.password_history.is_empty());

    let (link, frag) = create_link(&item, 100, None);
    let got = open_link(&link.id, &link.blob.0, &frag).unwrap();
    let want = Item { history: vec![], password_history: vec![], passkeys: vec![], files: vec![], favorite: false, archived: false, extra: Default::default(), ..item.clone() };
    assert_eq!(got, want);
    let json = serde_json::to_string(&got).unwrap();
    for leak in ["first-pw-1", "second-pw-2", "future-secret"] {
        assert!(!json.contains(leak), "{leak} leaked into a link");
    }
}

#[test]
fn links_carry_only_the_picked_parts() {
    let field = |label: &str, kind: &str, value: &str| Field { label: label.into(), kind: kind.into(), value: value.into(), ..Default::default() };
    let mut item = Item {
        username: "me".into(),
        urls: vec!["https://x.test".into()],
        totp: "JBSWY3DPEHPK3PXP".into(),
        notes: "the-notes".into(),
        tags: vec!["home".into()],
        sections: vec![
            Section { title: "Recovery".into(), fields: vec![field("backup codes", "concealed", "1111-2222"), field("empty", "text", ""), field("hint", "text", "blue")] },
            Section { title: "Keys".into(), fields: vec![field("api key", "concealed", "sk-secret")] },
        ],
        ..login("Shop", "hunter2")
    };
    let ids = |it: &Item| it.share_parts().into_iter().map(|p| p.id).collect::<Vec<_>>();
    assert_eq!(ids(&item), ["username", "password", "totp", "urls", "field/0/0/backup codes", "field/0/2/hint", "field/1/0/api key", "notes", "tags"]);
    // Every part is the whole of what a link carries, less the empty field.
    let mut all = item.shareable();
    all.sections[0].fields.remove(1);
    assert_eq!(item.shareable_parts(&ids(&item)).unwrap(), all);
    // A new kind of content in `shareable` needs a part of its own: with none picked, only this is left.
    let none = item.shareable_parts(&[]).unwrap();
    assert_eq!(none, Item { kind: "login".into(), title: "Shop".into(), created: item.created, updated: item.updated, ..Default::default() });

    let picked = item.shareable_parts(&["password".into(), "totp".into(), "field/0/2/hint".into()]).unwrap();
    let (link, frag) = create_link(&picked, 100, None);
    let got = open_link(&link.id, &link.blob.0, &frag).unwrap();
    assert_eq!((got.password.as_str(), got.totp.as_str(), got.sections.len()), ("hunter2", "JBSWY3DPEHPK3PXP", 1));
    let json = serde_json::to_string(&got).unwrap();
    for left_out in ["1111-2222", "backup", "Keys", "api key", "sk-secret", "x.test", "the-notes", "home", "\"me\""] {
        assert!(!json.contains(left_out), "{left_out} left out, but in the link");
    }
    // Another device put a field in front of the one picked: refused, not shared in its place.
    item.sections[0].fields.insert(0, field("pin", "concealed", "9999"));
    assert_eq!(item.shareable_parts(&["field/0/2/hint".into()]), None);
}

#[test]
fn invites_verify_both_sides() {
    let mut admin = Keyring::new("admin");
    let (_, code) = admin.new_invite();
    let (_, s) = signup("newbie", "pw", Some(&code)).unwrap();
    let user = UserInfo { identity: s.request.identity.clone(), admin: false, disabled: false, invite: s.request.invite.clone() };
    assert_eq!(admin.verify_invitees(std::slice::from_ref(&user)).0, vec!["newbie".to_string()]);
    assert!(admin.contacts["newbie"].verified && admin.invites.is_empty());

    // A server substituting the new user's identity can't produce the proof.
    let mut admin2 = Keyring::new("admin");
    let (_, code2) = admin2.new_invite();
    let (_, s2) = signup("newbie", "pw", Some(&code2)).unwrap();
    let swapped = UserInfo { identity: Keyring::new("newbie").identity(Kind::Human, None), invite: s2.request.invite.clone(), ..user };
    assert!(admin2.verify_invitees(&[swapped]).0.is_empty());
}

#[test]
fn agents_are_pinned_by_their_owner() {
    let mut owner = Keyring::new("alice");
    let (key, s) = create_agent(&mut owner, "deploy-bot").unwrap();
    assert!(owner.contacts["deploy-bot"].verified);
    assert!(s.vault.is_none());
    let id: Identity = serde_json::from_slice(&s.request.identity.body.0).unwrap();
    assert_eq!((id.kind, id.owner.as_deref()), (Kind::Agent, Some("alice")));
    assert_eq!(derive_agent(&AgentKey::parse(&key.encode()).unwrap()).account_id, s.account.id);
}

#[test]
fn expired_writer_history_stays_valid_and_demotion_rotates() {
    let (mut a, mut b) = pair();
    let (am, bm) = (a.me(), b.me());
    let (v, nv) = Vault::create(&am, "Team").unwrap();
    let mut log = Log::new(&nv);
    let g = v.grant(&am, &a, "bob", Role::Writer, Some(100), None, 0).unwrap();
    assert!(g.rotation.is_none());
    log.roster(&g);
    // Bob writes last, before his access expires.
    let mut vb = Vault::new(v.id);
    vb.apply(&log.full("bob"), &mut b, 50).unwrap();
    vb.put(new_item_id(), login("bob's", "x"));
    let p = vb.push(&bm, 50).unwrap();
    log.put(&p);
    // Long after the expiry, a new device of alice's still syncs: bob could write then.
    let mut fresh = Vault::new(v.id);
    fresh.apply(&log.full("alice"), &mut a, 10_000).unwrap();
    assert_eq!(fresh.items().count(), 1);
    assert_eq!(fresh.creator, "alice");

    // Demoting bob to reader replaces the key; he keeps reading under the new one.
    let d = fresh.grant(&am, &a, "bob", Role::Reader, None, None, 10_000).unwrap();
    assert!(d.rotation.is_some());
    log.roster(&d);
    let mut vb2 = Vault::new(v.id);
    vb2.apply(&log.full("bob"), &mut b, 10_000).unwrap();
    assert_eq!(vb2.items().count(), 1);
    assert_eq!(vb2.role("bob", 10_000), Some(Role::Reader));
}

#[test]
fn fresh_device_can_start_from_the_latest_manifest() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    for i in 0..3 {
        v.put(new_item_id(), login(&format!("i{i}"), "p"));
        let p = v.push(&me, 0).unwrap();
        v.pushed(&p);
        log.put(&p);
    }
    let mut latest = log.full("alice");
    latest.manifests = vec![latest.manifests.pop().unwrap()];
    let mut d = Vault::new(v.id);
    d.apply(&latest, &mut a, 0).unwrap();
    assert_eq!((d.items().count(), d.counter), (3, 4));
    // But a device with state still needs every link.
    let mut stale = log.full("alice");
    stale.manifests.truncate(2);
    stale.counter = 2;
    stale.items.clear();
    let mut e = Vault::new(v.id);
    e.apply(&Log::new(&nv).full("alice"), &mut a, 0).unwrap();
    let mut skip = log.full("alice");
    skip.manifests = vec![skip.manifests.pop().unwrap()];
    skip.rosters.clear();
    assert_eq!(e.apply(&skip, &mut a, 0).err(), Some(Error::Rollback));
}

/// Envelopes sign the hash of their sealed part, which travels beside them; ones
/// written before that carry the part themselves and still verify, at the start
/// of a new device's pull and in the middle of a chain.
#[test]
fn manifests_sign_the_hash_of_their_sealed_part() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    v.put(new_item_id(), login("old", "p"));
    let mut p = v.push(&me, 0).unwrap();
    // As an old client wrote it: the sealed part inside the signed envelope.
    let mut env: ManifestEnvelope = serde_json::from_slice(&p.manifest.body.0).unwrap();
    (env.sealed, env.sealed_hash) = (Some(p.sealed.clone()), None);
    p.manifest = me.sign_doc("manifest", &env);
    p.sealed = B64::default();
    v.pushed(&p);
    log.put(&p);
    let mut latest = log.full("alice");
    (latest.manifests, latest.sealed) = (vec![p.manifest.clone()], None);
    let mut d = Vault::new(v.id);
    d.apply(&latest, &mut a, 0).unwrap();
    assert_eq!(d.items().count(), 1);

    v.put(new_item_id(), login("new", "p"));
    let p = v.push(&me, 0).unwrap();
    v.pushed(&p);
    log.put(&p);
    let next = delta(&log, &p);
    // The sealed part must be the one the envelope signed, and it must come.
    let mut bad = next.clone();
    bad.sealed = Some(B64(p.sealed.0.iter().map(|b| b ^ 1).collect()));
    assert_eq!(d.apply(&bad, &mut a, 0), Err(Error::ManifestMismatch));
    bad.sealed = None;
    assert_eq!(d.apply(&bad, &mut a, 0), Err(Error::ManifestMismatch));
    d.apply(&next, &mut a, 0).unwrap();
    assert_eq!((d.items().count(), d.counter), (2, 3));

    // An envelope with both forms, or neither, is refused.
    let mut env: ManifestEnvelope = serde_json::from_slice(&p.manifest.body.0).unwrap();
    env.sealed = Some(p.sealed.clone());
    let both = VaultResponse { manifests: vec![me.sign_doc("manifest", &env)], ..log.full("alice") };
    env.sealed_hash = None;
    env.sealed = None;
    let neither = VaultResponse { manifests: vec![me.sign_doc("manifest", &env)], ..log.full("alice") };
    for resp in [both, neither] {
        let mut e = Vault::new(v.id);
        assert_eq!(e.apply(&resp, &mut a, 0), Err(Error::BadJson));
    }
}

/// A pull's later pages continue each list after the last entry the device has,
/// at the counter its first page showed.
#[test]
fn pull_query_pages() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let mut d = Vault::new(v.id);
    assert_eq!(d.pull_query(None).unwrap(), "since=0&latest=true");
    d.apply(&log.full("alice"), &mut a, 0).unwrap();
    assert_eq!(d.pull_query(None).unwrap(), "since=1&roster=0");
    let id = new_item_id();
    v.put(id, login("i", "p"));
    let p = v.push(&me, 0).unwrap();
    v.pushed(&p);
    log.put(&p);
    let page = VaultResponse { counter: 2, manifests: vec![p.manifest.clone()], more: true, ..Default::default() };
    assert_eq!(d.pull_query(Some(&page)).unwrap(), "since=1&roster=0&from=2&at=2");
    let page = VaultResponse { rosters: vec![nv.roster.clone()], items: p.upserts.clone(), ..page };
    assert_eq!(d.pull_query(Some(&page)).unwrap(), format!("since=1&roster=0&from=2&after={id}&at=2"));
}

/// Cross-checked by tools/kat.py.
#[test]
fn agent_and_fingerprint_vectors() {
    let d = derive_agent(&AgentKey(Zeroizing::new([5u8; 32])));
    assert_eq!(hex::encode(d.account_id), "272662a8c3c49ef130dfea9152628f6a");
    assert_eq!(hex::encode(&d.auth.public()[..32]), "c4fad018f30f508ab8f9d287954471fb8c8fdf4b6a1b028bb6eb9072f8d10bfa");
    assert_eq!(hex::encode(sha256(&d.auth.public()[32..])), "8c3935e512e6d347fdd2717fd75ddf03b7cd70314a81a3ebec5485c4cdc79598");
    assert_eq!(fingerprint("alice", &[1u8; 32], &[2u8; 32], &[3u8; 1184]), "DZ7P16 RZF157 GMT5E7 4S6SN1");
}

#[test]
fn server_host_normalizes() {
    use crate::crypto::server_host;
    for (url, host) in [
        ("https://Vault.Example.com/", "vault.example.com"),
        ("https://vault.example.com:443/x?y#z", "vault.example.com"),
        ("http://192.168.1.5:8080", "192.168.1.5:8080"),
        ("vault.example.com", "vault.example.com"),
        ("http://[::1]:80", "[::1]"),
    ] {
        assert_eq!(server_host(url), host, "{url}");
    }
}

// ---------- Attacks from the 2026-11 security audit; each must stay fixed ----------

/// Advance an owner's own vault after a roster change it signed.
fn adopt(v: &mut Vault, log: &Log, u: &RosterUpdate, kr: &mut Keyring) {
    v.apply(&VaultResponse { counter: log.manifests.len() as u64, rosters: vec![u.roster.clone()], ..Default::default() }, kr, 0).unwrap();
}

#[test]
fn audit_rejected_roster_still_pins() {
    let (mut a, _) = pair();
    let am = a.me();
    let (v, nv) = Vault::create(&am, "x").unwrap();
    let mut d = Vault::new(v.id);
    d.apply(&Log::new(&nv).full("alice"), &mut a, 0).unwrap();
    // The server appends roster v1 "signed by alice", adding its own "carol"; alice never signed it.
    let mut server_carol = Keyring::new("carol");
    let mut r: Roster = serde_json::from_slice(&nv.roster.body.0).unwrap();
    r.version = 1;
    r.prev = B64(sha256(&nv.roster.body.0).to_vec());
    r.members.push(server_carol.me().member(Role::Reader));
    let mut forged = server_carol.me().sign_doc("roster", &r);
    forged.signer = "alice".into();
    assert_eq!(d.apply(&VaultResponse { counter: 1, rosters: vec![forged], ..Default::default() }, &mut a, 0), Err(Error::BadSignature));
    // Rejected, but the keyring was already changed. What alice sends "carol" now is the server's.
    server_carol.pin_identity(&a.identity(Kind::Human, None)).unwrap();
    let leaked = send(&am, &a, "carol", &Content::Request("prod DB password is hunter2".into()), None)
        .ok()
        .and_then(|m| receive(&server_carol, &m, 0).ok())
        .map(|(_, c)| c);
    assert!(!a.contacts.contains_key("carol"), "a rejected roster pinned carol to the server's key; server then read {leaked:?}");
}

/// A roster pins nobody (#1611), so another owner may list a member under other keys than the ones this owner pins
/// later from the directory. Sharing with them again is then refused while the pin is unverified (the directory's word
/// against the roster's), and replaces the vault key once it's verified.
#[test]
fn regrant_under_other_keys_than_the_pin() {
    let (mut a, m, carol, fake) = (Keyring::new("alice"), Keyring::new("mallory"), Keyring::new("carol"), Keyring::new("carol"));
    let (am, mm) = (a.me(), m.me());
    let (_, nv) = Vault::create_with(&mm, "x", vec![mm.member(Role::Owner), am.member(Role::Owner), fake.me().member(Role::Reader)]).unwrap();
    let mut v = Vault::new(serde_json::from_slice::<Roster>(&nv.roster.body.0).unwrap().vault_id);
    v.apply(&Log::new(&nv).full("alice"), &mut a, 0).unwrap();
    assert!(a.contacts.is_empty(), "nobody in the roster was pinned");
    a.pin_identity(&carol.identity(Kind::Human, None)).unwrap();
    assert_eq!(v.grant(&am, &a, "carol", Role::Writer, None, None, 0).err(), Some(Error::KeyChanged("carol".into())));
    a.mark_verified("carol");
    // The newest roster is still checked: on its own, version 0 lists a carol other than the verified one.
    assert_eq!(Vault::new(v.id).apply(&Log::new(&nv).full("alice"), &mut a.clone(), 0).err(), Some(Error::KeyChanged("carol".into())));
    let g = v.grant(&am, &a, "carol", Role::Reader, None, None, 0).unwrap();
    assert!(g.rotation.is_some(), "a new key, which the made-up carol's holder doesn't get");
    let r: Roster = serde_json::from_slice(&g.roster.body.0).unwrap();
    assert!(r.members.iter().any(|m| m.username == "carol" && m.sign_pk == carol.me().sign_pk()));
    assert!(g.keys.iter().any(|k| k.username == "carol") && r.epoch == 1);
    // Version 0 still lists the made-up carol: a new device of either reads the chain from there, and opens it.
    let mut log = Log::new(&nv);
    log.roster(&g);
    let mut c = carol.clone();
    Vault::new(v.id).apply(&log.full("carol"), &mut c, 0).unwrap();
    Vault::new(v.id).apply(&log.full("alice"), &mut a.clone(), 0).unwrap();
}

#[test]
fn audit_agent_accepts_vault_from_servers_own_owner() {
    let mut owner = Keyring::new("alice");
    let (_, agent) = create_agent(&mut owner, "ci-bot").unwrap();
    let mut agent_kr = agent.keyring; // the agent's keyring as stored at signup
    assert!(agent_kr.contacts["alice"].verified && agent_kr.owner.as_deref() == Some("alice"));
    // The server's own "alice" makes a vault "CI" holding the real agent as a writer.
    let mut fake = Keyring::new("alice");
    fake.pin_identity(&agent.request.identity).unwrap();
    let fm = fake.me();
    let (mut fv, fnv) = Vault::create(&fm, "CI").unwrap();
    let mut log = Log::new(&fnv);
    let g = fv.grant(&fm, &fake, "ci-bot", Role::Writer, None, None, 0).unwrap();
    log.roster(&g);
    adopt(&mut fv, &log, &g, &mut fake);
    fv.put(new_item_id(), login("Deploy token", "attacker-chosen-token"));
    let p = fv.push(&fm, 0).unwrap();
    fv.pushed(&p);
    log.put(&p);
    let mut av = Vault::new(fv.id);
    // The agent knows its owner's real keys, so the look-alike "alice" is caught.
    assert_eq!(av.apply(&log.full("ci-bot"), &mut agent_kr, 0).err(), Some(Error::KeyChanged("alice".into())));
}

#[test]
fn audit_new_device_stays_on_pre_revocation_epoch() {
    let (mut a, mut b) = pair();
    let (am, bm) = (a.me(), b.me());
    let (mut v, nv) = Vault::create(&am, "Team").unwrap();
    let mut log = Log::new(&nv);
    let g = v.grant(&am, &a, "bob", Role::Writer, None, None, 0).unwrap();
    log.roster(&g);
    adopt(&mut v, &log, &g, &mut a);
    let mut fork = Log { rosters: log.rosters.clone(), manifests: log.manifests.clone(), keys: log.keys.clone(), items: log.items.clone(), sealed: log.sealed.clone() };
    let mut vb = Vault::new(v.id);
    vb.apply(&fork.full("bob"), &mut b, 0).unwrap();
    // Alice removes bob: new epoch, new key, every item re-sealed. Her device
    // pulls the new roster, which records it in her (synced) keyring.
    let r = v.revoke(&am, &["bob"], 0).unwrap();
    log.roster(&r);
    let rot = r.rotation.as_ref().unwrap();
    let delta = VaultResponse { counter: log.manifests.len() as u64, manifests: vec![rot.manifest.clone()], rosters: vec![r.roster.clone()], key: log.full("alice").key, items: rot.upserts.clone(), gone: vec![], sealed: Some(rot.sealed.clone()), ..Default::default() };
    v.apply(&delta, &mut a, 0).unwrap();
    // Removed bob writes on the old branch; the server serves that branch to alice's new phone.
    vb.put(new_item_id(), login("Bank", "planted-by-removed-bob"));
    let pb = vb.push(&bm, 0).unwrap();
    vb.pushed(&pb);
    fork.put(&pb);
    let mut phone = Vault::new(v.id);
    // The phone gets the keyring: a server still serving the old branch is caught.
    // (A server that also serves the phone an old keyring isn't: see DESIGN, Known limits.)
    assert_eq!(phone.apply(&fork.full("alice"), &mut a, 0), Err(Error::Rollback));
}

#[test]
fn audit_server_drops_concurrent_edit_without_conflict_copy() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v1, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let id = new_item_id();
    v1.put(id, login("bank", "one"));
    let p = v1.push(&me, 0).unwrap();
    v1.pushed(&p);
    log.put(&p);
    let mut v2 = Vault::new(v1.id);
    v2.apply(&log.full("alice"), &mut a, 0).unwrap();
    v1.put(id, login("bank", "rotated-on-device-1"));
    let p1 = v1.push(&me, 0).unwrap();
    v1.pushed(&p1);
    log.put(&p1);
    v2.put(id, login("bank", "stale-edit-on-device-2"));
    // Same response as concurrent_edit_keeps_conflict_copy, minus the changed item's blob.
    let resp = VaultResponse { counter: 3, manifests: vec![p1.manifest.clone()], rosters: vec![], key: None, items: vec![], gone: vec![], sealed: Some(p1.sealed.clone()), ..Default::default() };
    // Refused: the other edit would otherwise vanish instead of becoming a conflict copy.
    assert_eq!(v2.apply(&resp, &mut a, 0), Err(Error::ManifestMismatch));
}

#[test]
fn audit_message_resigned_by_other_sender() {
    let (a, mut b) = pair();
    let mallory = Keyring::new("mallory");
    b.pin_identity(&mallory.identity(Kind::Human, None)).unwrap();
    let msg = send(&a.me(), &a, "bob", &Content::Item(Box::new(login("Prod DB", "s3cret-from-alice"))), None).unwrap();
    // Whoever holds the envelope (the server) re-signs alice's ciphertext as mallory.
    let body: Message = serde_json::from_slice(&msg.body.0).unwrap();
    let resigned = mallory.me().sign_doc("message", &body);
    let got = receive(&b, &resigned, 0);
    assert!(got.is_err(), "bob accepts alice's item as sent by {}: {:?}", resigned.signer, got.map(|(_, c)| c));
}

#[test]
fn audit_unpadded_message_and_keyring_lengths() {
    let (a, _) = pair();
    let len = |pw: &str| {
        let s = send(&a.me(), &a, "bob", &Content::Item(Box::new(login("wifi", pw))), None).unwrap();
        serde_json::from_slice::<Message>(&s.body.0).unwrap().sealed.0.len()
    };
    let acct = Account { id: random(), account_key: random_key() };
    let mut k = a.clone();
    let before = k.seal(&acct).len();
    k.mark_verified("bob");
    let after = k.seal(&acct).len();
    assert!(len("12345678") == len("123456789") && before == after,
        "message: 8-char pw {} bytes, 9-char pw {} bytes; keyring {} bytes before verifying bob, {} after", len("12345678"), len("123456789"), before, after);
}

#[test]
fn audit_expired_owner_makes_history_unverifiable() {
    let (mut a, mut b) = pair();
    let (am, bm) = (a.me(), b.me());
    let (mut v, nv) = Vault::create(&am, "Team").unwrap();
    // Owners can't expire: a roster they signed has to stay checkable forever.
    assert_eq!(v.grant(&am, &a, "bob", Role::Owner, Some(100), None, 0).err(), Some(Error::OwnerExpiry));
    let mut log = Log::new(&nv);
    let g = v.grant(&am, &a, "bob", Role::Owner, None, None, 0).unwrap();
    log.roster(&g);
    adopt(&mut v, &log, &g, &mut a);
    // While he is an owner, bob adds carol; later alice removes bob.
    let carol = Keyring::new("carol");
    b.pin_identity(&carol.identity(Kind::Human, None)).unwrap();
    let mut vb = Vault::new(v.id);
    vb.apply(&log.full("bob"), &mut b, 50).unwrap();
    let g2 = vb.grant(&bm, &b, "carol", Role::Reader, None, None, 50).unwrap();
    log.roster(&g2);
    v.apply(&VaultResponse { counter: log.manifests.len() as u64, rosters: vec![g2.roster.clone()], ..Default::default() }, &mut a, 60).unwrap();
    let r = v.revoke(&am, &["bob"], 200).unwrap();
    log.roster(&r);
    let later = Vault::new(v.id).apply(&log.full("alice"), &mut a, 300);
    assert!(later.is_ok(), "a fresh device of the vault's creator after bob left: {later:?}");
}

#[test]
fn audit_invite_proof_loses_to_server_prepin() {
    let mut admin = Keyring::new("admin");
    let (_, code) = admin.new_invite();
    // Before the invitee signs up, the server lists a vault of its own in admin's account, roster v0 signed by its own
    // "newbie". Syncing it pins nobody (#1611): a roster's entry isn't the member's own word.
    let mut fake = Keyring::new("newbie");
    fake.pin_identity(&admin.identity(Kind::Human, None)).unwrap();
    let fm = fake.me();
    let (fv, fnv) = Vault::create(&fm, "Welcome").unwrap();
    let mut log = Log::new(&fnv);
    let g = fv.grant(&fm, &fake, "admin", Role::Reader, None, None, 0).unwrap();
    log.roster(&g);
    Vault::new(fv.id).apply(&log.full("admin"), &mut admin, 0).unwrap();
    assert!(admin.contacts.is_empty(), "a roster pins nobody");
    // The server's directory, though, is first use: it lists its "newbie" before the real one signs up.
    let mut admin2 = admin.clone();
    admin2.pin_identity(&fake.identity(Kind::Human, None)).unwrap();
    // The real newbie signs up with the code; the proof checks out.
    let (_, s) = signup("newbie", "pw", Some(&code)).unwrap();
    let user = UserInfo { identity: s.request.identity.clone(), admin: false, disabled: false, invite: s.request.invite.clone() };
    // Neither wins silently: the proof only shows that whoever held the code made
    // this identity, and the server chose which name it's listed under.
    let (done, conflicts) = admin2.verify_invitees(std::slice::from_ref(&user));
    assert!(done.is_empty());
    assert_eq!(conflicts, vec!["newbie".to_string()], "the conflict is reported");
    assert_eq!(admin2.contacts["newbie"].sign_pk, fm.sign_pk(), "the earlier pin is kept until the user compares fingerprints");
    assert!(!admin2.invites.is_empty(), "the invite stays, so it verifies once the pin is fixed");
    // With only the vault seen, the real newbie is verified, and the server's vault can't list its own one again.
    let (done, conflicts) = admin.verify_invitees(&[user]);
    assert_eq!((done, conflicts), (vec!["newbie".to_string()], vec![]));
    assert!(admin.contacts["newbie"].verified && admin.contacts["newbie"].sign_pk == s.keyring.me().sign_pk());
    assert!(matches!(Vault::new(fv.id).apply(&log.full("admin"), &mut admin, 0), Err(Error::KeyChanged(n)) if n == "newbie"));
}

#[test]
fn audit_agent_only_obeys_vaults_its_owner_signed() {
    let mut owner = Keyring::new("alice");
    let (_, agent) = create_agent(&mut owner, "ci-bot").unwrap();
    let mut agent_kr = agent.keyring;
    // A server-made "mallory" shares a vault with the agent: refused.
    let mut mallory = Keyring::new("mallory");
    mallory.pin_identity(&agent.request.identity).unwrap();
    let mm = mallory.me();
    let (mut fv, fnv) = Vault::create(&mm, "CI").unwrap();
    let mut log = Log::new(&fnv);
    let g = fv.grant(&mm, &mallory, "ci-bot", Role::Writer, None, None, 0).unwrap();
    log.roster(&g);
    adopt(&mut fv, &log, &g, &mut mallory);
    assert_eq!(Vault::new(fv.id).apply(&log.full("ci-bot"), &mut agent_kr, 0).err(), Some(Error::NotFromOwner));
    // Bob's vault, which alice co-owns, shared with the agent by alice: accepted.
    let mut bob = Keyring::new("bob");
    bob.pin_identity(&owner.identity(Kind::Human, None)).unwrap();
    owner.pin_identity(&bob.identity(Kind::Human, None)).unwrap();
    let bm = bob.me();
    let (mut bv, bnv) = Vault::create(&bm, "Infra").unwrap();
    let mut log = Log::new(&bnv);
    let g = bv.grant(&bm, &bob, "alice", Role::Owner, None, None, 0).unwrap();
    log.roster(&g);
    adopt(&mut bv, &log, &g, &mut bob);
    let mut av = Vault::new(bv.id);
    av.apply(&log.full("alice"), &mut owner, 0).unwrap();
    let g2 = av.grant(&owner.me(), &owner, "ci-bot", Role::Reader, None, None, 0).unwrap();
    log.roster(&g2);
    assert!(Vault::new(bv.id).apply(&log.full("ci-bot"), &mut agent_kr, 0).is_ok());
}

#[test]
fn audit_delayed_rotation_undoes_a_delete() {
    let (mut a, _) = pair();
    let am = a.me();
    let (mut v, nv) = Vault::create(&am, "x").unwrap();
    let mut log = Log::new(&nv);
    let id = new_item_id();
    v.put(id, login("leaked api key", "compromised"));
    let p = v.push(&am, 0).unwrap();
    v.pushed(&p);
    log.put(&p);
    let g = v.grant(&am, &a, "bob", Role::Reader, None, None, 0).unwrap();
    log.roster(&g);
    adopt(&mut v, &log, &g, &mut a);
    // Alice's second device, in sync.
    let mut d2 = Vault::new(v.id);
    d2.apply(&log.full("alice"), &mut a, 0).unwrap();
    // The laptop removes bob (key rotation); the server holds that back from device 2 for now.
    let r = v.revoke(&am, &["bob"], 0).unwrap();
    log.roster(&r);
    // Device 2 deletes the item, then pulls before pushing (as sync_vault does).
    d2.delete(id);
    let resp = VaultResponse { counter: log.manifests.len() as u64, manifests: vec![r.rotation.as_ref().unwrap().manifest.clone()], rosters: vec![r.roster.clone()], key: log.full("alice").key, items: r.rotation.as_ref().unwrap().upserts.clone(), gone: vec![], sealed: Some(r.rotation.as_ref().unwrap().sealed.clone()), ..Default::default() };
    d2.apply(&resp, &mut a, 0).unwrap();
    assert!(d2.get(&id).is_none() && d2.has_changes(), "delete undone by a re-seal: item back = {:?}, pending delete = {}", d2.get(&id).map(|i| &i.title), d2.has_changes());
}

#[test]
fn attachment_names_are_never_paths() {
    use crate::item::safe_file_name;
    for (name, safe) in [
        ("passport.pdf", "passport.pdf"),
        ("../../Library/Preferences/x.plist", "x.plist"),
        ("/etc/passwd", "passwd"),
        ("C:\\Windows\\evil.dll", "evil.dll"),
        ("..", "attachment"),
        ("dir/..", "attachment"),
        ("", "attachment"),
        ("a\u{1b}]52;c;x\u{7}b.txt", "a]52;c;xb.txt"),
    ] {
        assert_eq!(safe_file_name(name), safe, "{name:?}");
    }
}

#[test]
fn attachments_are_padded() {
    let (key, vault, file) = (random_key(), random::<16>(), random::<16>());
    for (len, want) in [(0, 256), (1, 256), (300, 304), (5000, 5120), (1_000_000, 1_015_808), (40_000_000, 40_894_464)] {
        assert_eq!(padded_file_len(len), want, "{len}");
    }
    let mut last = 0;
    for len in (0..MAX_FILE).step_by(9973).chain([MAX_FILE - SEAL_OVERHEAD]) {
        let p = padded_file_len(len);
        assert!(p >= len && p >= last && p + SEAL_OVERHEAD <= MAX_FILE.max(len + SEAL_OVERHEAD), "{len}");
        assert!(len < PAD || p - len <= len / 8, "{len}: at most 12.5% bigger");
        last = p;
    }
    assert_eq!(padded_file_len(MAX_FILE - SEAL_OVERHEAD) + SEAL_OVERHEAD, MAX_FILE, "the biggest file the server takes still fits");
    assert_eq!(padded_file_len(usize::MAX), usize::MAX);
    let blob = seal_file(&key, &vault, &file, b"%PDF scan");
    assert_eq!(blob.len(), 256 + SEAL_OVERHEAD);
    assert_eq!(&open_file(&key, &vault, &file, 9, &blob).unwrap()[..], b"%PDF scan");
    assert_eq!(open_file(&key, &vault, &file, 257, &blob), Err(Error::Tampered), "a size past the blob");
    let big = seal_file(&key, &vault, &file, &[7; 5000]);
    assert_eq!(open_file(&key, &vault, &file, 5000, &big).unwrap().len(), 5000);
    let raw = open(&key, &ad("file", &[&vault, &file]), &big).unwrap();
    assert_eq!((raw.len(), raw[5000..].iter().all(|&b| b == 0)), (5120, true), "zero padding");
    assert_eq!(open_file(&key, &vault, &file, u64::MAX, &blob), Err(Error::Tampered));
    // Files uploaded before padding are exactly their size.
    let old = seal(&key, &ad("file", &[&vault, &file]), b"old file");
    assert_eq!(&open_file(&key, &vault, &file, 8, &old).unwrap()[..], b"old file");
}

/// A pull with just this manifest and its blobs (what the server sends after `p`).
fn delta(log: &Log, p: &VaultPut) -> VaultResponse {
    VaultResponse { counter: log.manifests.len() as u64, manifests: vec![p.manifest.clone()], rosters: vec![], key: None, items: p.upserts.clone(), gone: vec![], sealed: Some(p.sealed.clone()), ..Default::default() }
}

fn titles(v: &Vault) -> Vec<String> {
    let mut t: Vec<String> = v.items().map(|(_, i)| format!("{}={}", i.title, i.password)).collect();
    t.sort();
    t
}

/// #987: an item edited here while the server also changed it keeps syncing
/// afterwards, though later pulls don't resend that item's blob.
#[test]
fn pending_edit_keeps_syncing_after_a_conflict() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v1, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let id = new_item_id();
    v1.put(id, login("bank", "one"));
    let p = v1.push(&me, 0).unwrap();
    v1.pushed(&p);
    log.put(&p);
    let mut v2 = Vault::new(v1.id);
    v2.apply(&log.full("alice"), &mut a, 0).unwrap();
    v1.put(id, login("bank", "from device 1"));
    let p1 = v1.push(&me, 0).unwrap();
    v1.pushed(&p1);
    log.put(&p1);
    v2.put(id, login("bank", "from device 2"));
    v2.apply(&delta(&log, &p1), &mut a, 0).unwrap();
    // Device 1 adds something else; device 2 pulls again, its edit still pending.
    v1.put(new_item_id(), login("other", "x"));
    let p2 = v1.push(&me, 0).unwrap();
    v1.pushed(&p2);
    log.put(&p2);
    v2.apply(&delta(&log, &p2), &mut a, 0).unwrap();
    let p3 = v2.push(&me, 0).unwrap();
    v2.pushed(&p3);
    log.put(&p3);
    let mut fresh = Vault::new(v1.id);
    fresh.apply(&log.full("alice"), &mut a, 0).unwrap();
    assert_eq!(titles(&fresh), ["bank (conflict)=from device 1", "bank=from device 2", "other=x"]);
}

/// #987, the re-seal case: a key rotation re-seals an item edited or deleted here.
#[test]
fn pending_edit_and_delete_keep_syncing_after_a_rotation() {
    let (mut a, _) = pair();
    let am = a.me();
    let (mut v, nv) = Vault::create(&am, "x").unwrap();
    let mut log = Log::new(&nv);
    let (x, y) = (new_item_id(), new_item_id());
    v.put(x, login("edit me", "old"));
    v.put(y, login("delete me", "y"));
    let p = v.push(&am, 0).unwrap();
    v.pushed(&p);
    log.put(&p);
    let g = v.grant(&am, &a, "bob", Role::Reader, None, None, 0).unwrap();
    log.roster(&g);
    adopt(&mut v, &log, &g, &mut a);
    let mut d2 = Vault::new(v.id);
    d2.apply(&log.full("alice"), &mut a, 0).unwrap();
    let r = v.revoke(&am, &["bob"], 0).unwrap();
    log.roster(&r);
    let rot = r.rotation.as_ref().unwrap();
    let rotation = VaultResponse { counter: log.manifests.len() as u64, manifests: vec![rot.manifest.clone()], rosters: vec![r.roster.clone()], key: log.full("alice").key, items: rot.upserts.clone(), gone: vec![], sealed: Some(rot.sealed.clone()), ..Default::default() };
    v.apply(&rotation, &mut a, 0).unwrap();
    d2.put(x, login("edit me", "new"));
    d2.delete(y);
    d2.apply(&rotation, &mut a, 0).unwrap();
    // The laptop adds an item; device 2 pulls again with both changes pending.
    v.put(new_item_id(), login("later", "z"));
    let p2 = v.push(&am, 0).unwrap();
    v.pushed(&p2);
    log.put(&p2);
    d2.apply(&delta(&log, &p2), &mut a, 0).unwrap();
    let p3 = d2.push(&am, 0).unwrap();
    d2.pushed(&p3);
    log.put(&p3);
    let mut fresh = Vault::new(v.id);
    fresh.apply(&log.full("alice"), &mut a, 0).unwrap();
    assert_eq!(titles(&fresh), ["edit me=new", "later=z"]);
}

#[test]
fn unicode_hosts_match_their_punycode() {
    let on = |url: &str, page: &str, exact_host: bool| {
        Item { urls: vec![url.into()], exact_host, ..login("x", "pw") }.matches_page(page)
    };
    for exact in [false, true] {
        assert!(on("https://bücher.de/login", "https://xn--bcher-kva.de/", exact));
        assert!(on("https://xn--bcher-kva.de", "https://bücher.de/", exact));
        assert!(on("BÜCHER.de", "https://xn--bcher-kva.de", exact));
        assert!(on("https://bücher。de", "https://xn--bcher-kva.de", exact)); // ideographic full stop
        assert!(!on("https://bücher.de", "https://bucher.de", exact));
        // Non-transitional, as browsers do it: ß stays ß, not ss.
        assert!(on("https://faß.de", "https://xn--fa-hia.de", exact));
        assert!(!on("https://faß.de", "https://fass.de", exact));
        // U+1FAEA is newer than the idna tables: the same punycode still matches itself.
        assert!(on("https://xn--c39h.la", "https://XN--C39H.la/", exact));
        // The URL deny list, not STD3: underscores are fine in Unicode hosts too.
        assert!(on("https://my_bücher.de", "https://MY_BÜCHER.de", exact));
        // Undecoded escapes and empty labels name no real host.
        assert!(!on("https://bucket%2es3.amazonaws.com", "https://foo.amazonaws.com", exact));
        assert!(!on("https://a..com", "https://b..com", exact));
    }
    assert!(on("https://login.bücher.de", "https://www.xn--bcher-kva.de", false));
    // The public suffix list names 公司.cn in punycode: two sites under it stay apart.
    assert!(!on("https://a.公司.cn", "https://b.xn--55qx5d.cn", false));
    assert!(on("https://x.a.公司.cn", "https://y.a.xn--55qx5d.cn", false));
    assert_eq!(site::site("a.公司.cn"), "a.xn--55qx5d.cn");
    // ℀ maps to `a/c`: a host no browser loads matches nothing.
    assert!(!on("https://a℀.com", "https://a", false));
    assert!(!on("https://a℀.com", "https://c.com", false));
    // What matched before still does; full-width digits are the same IP to the browser.
    assert!(on("https://my_host.example.com", "https://my_host.example.com", true));
    assert!(on("http://１２７．０．０．１:8080", "http://127.0.0.1:8080/", true));
    assert_eq!(site::host("https://www.Bücher.de/x").as_deref(), Some("xn--bcher-kva.de"));
}

/// An item deleted here and elsewhere, then saved here again: a partial push
/// mustn't list it at the copy the server dropped.
#[test]
fn partial_push_leaves_out_an_item_deleted_elsewhere() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut va, nv) = Vault::create(&me, "Shared").unwrap();
    let mut log = Log::new(&nv);
    let (x, y) = (new_item_id(), new_item_id());
    va.put(x, login("x", "px"));
    va.put(y, login("y", "py"));
    let p = va.push(&me, 0).unwrap();
    va.pushed(&p);
    log.put(&p);
    let mut vb = Vault::new(va.id);
    vb.apply(&log.full("alice"), &mut a, 0).unwrap();
    // Both delete x; b's goes out first, and a pulls it.
    va.delete(x);
    vb.delete(x);
    let pb = vb.push(&me, 0).unwrap();
    vb.pushed(&pb);
    log.put(&pb);
    va.apply(&delta(&log, &pb), &mut a, 0).unwrap();
    // a saves x again (undo) and deletes y; over the quota it sends the deletes alone.
    va.put(x, login("x", "px2"));
    va.delete(y);
    let pd = va.push_part(&me, 0, 0).unwrap();
    assert!(pd.upserts.is_empty());
    va.pushed(&pd);
    log.put(&pd);
    vb.apply(&delta(&log, &pd), &mut a, 0).unwrap();
    assert!(titles(&vb).is_empty());
    let p = va.push(&me, 0).unwrap();
    va.pushed(&p);
    log.put(&p);
    vb.apply(&delta(&log, &p), &mut a, 0).unwrap();
    assert_eq!(titles(&vb), ["x=px2"]);
}

/// A pending delete of an item the server doesn't have would remove nothing
/// (over the quota it's refused), so a pull drops it: one another device deleted
/// too, one of an edit to an item deleted elsewhere, and one of an addition never
/// stored (even one sealed for a push the server refused). One whose push may
/// have been stored (its answer lost) still goes out.
#[test]
fn deletes_of_items_the_server_lacks_are_dropped() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut va, nv) = Vault::create(&me, "Shared").unwrap();
    let mut log = Log::new(&nv);
    let (x, y) = (new_item_id(), new_item_id());
    va.put(x, login("x", "px"));
    va.put(y, login("y", "py"));
    let p = va.push(&me, 0).unwrap();
    va.pushed(&p);
    log.put(&p);
    let mut vb = Vault::new(va.id);
    vb.apply(&log.full("alice"), &mut a, 0).unwrap();
    va.delete(x);
    vb.delete(x);
    va.put(y, login("y", "py2"));
    vb.delete(y);
    let pb = vb.push(&me, 0).unwrap();
    vb.pushed(&pb);
    log.put(&pb);
    va.apply(&delta(&log, &pb), &mut a, 0).unwrap();
    assert_eq!(va.changes(), 1, "x's delete is done; y's edit stays");
    va.delete(y);
    let w = new_item_id();
    va.put(w, login("w", "pw"));
    let _refused = va.push(&me, 0).unwrap();
    va.delete(w);
    assert_eq!(va.changes(), 2);
    let idle = VaultResponse { counter: log.manifests.len() as u64, ..Default::default() };
    va.apply(&idle, &mut a, 0).unwrap();
    assert!(!va.has_changes());
    let z = new_item_id();
    va.put(z, login("z", "pz"));
    let lost = va.push(&me, 0).unwrap();
    log.put(&lost);
    va.put(z, login("z", "pz2"));
    va.delete(z);
    va.apply(&delta(&log, &lost), &mut a, 0).unwrap();
    assert_eq!(va.push(&me, 0).unwrap().deletes, [z]);
}

/// A push in parts: each lists the server's copies of what it leaves out, so
/// other devices take every part (another device's push in between included),
/// and a device starting afresh sees the same.
#[test]
fn pushes_in_parts() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v1, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let (e, d) = (new_item_id(), new_item_id());
    v1.put(e, login("edit", "old"));
    v1.put(d, login("delete", "d"));
    let p = v1.push(&me, 0).unwrap();
    v1.pushed(&p);
    log.put(&p);
    let mut v2 = Vault::new(v1.id);
    v2.apply(&log.full("alice"), &mut a, 0).unwrap();
    v1.put(e, login("edit", "new"));
    v1.delete(d);
    for i in 0..3 {
        v1.put(new_item_id(), login(&format!("new{i}"), "n"));
    }
    let mut parts = 0;
    while v1.has_changes() {
        let p = v1.push_part(&me, 0, 1).unwrap();
        assert_eq!(p.upserts.len(), 1);
        assert_eq!(p.deletes.is_empty(), parts > 0);
        v1.pushed(&p);
        log.put(&p);
        v2.apply(&delta(&log, &p), &mut a, 0).unwrap();
        let mut fresh = Vault::new(v1.id);
        fresh.apply(&log.full("alice"), &mut a, 0).unwrap();
        assert_eq!(titles(&fresh), titles(&v2));
        parts += 1;
        if parts == 1 {
            // Another device pushes in between (a 409 for this one, which pulls).
            v2.put(new_item_id(), login("other", "o"));
            let p2 = v2.push(&me, 0).unwrap();
            v2.pushed(&p2);
            log.put(&p2);
            v1.apply(&delta(&log, &p2), &mut a, 0).unwrap();
        }
    }
    assert_eq!(parts, 4);
    assert_eq!(titles(&v2), titles(&v1));
    assert_eq!(titles(&v2), ["edit=new", "new0=n", "new1=n", "new2=n", "other=o"]);
}

/// An item changed again while its push was in flight: the next push (whole or
/// in part) and the next pull start from what that push left on the server.
#[test]
fn a_change_during_a_push_starts_from_what_it_sent() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v1, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let (x, y) = (new_item_id(), new_item_id());
    v1.put(x, login("x", "1"));
    v1.put(y, login("y", "y"));
    let p = v1.push(&me, 0).unwrap();
    v1.pushed(&p);
    log.put(&p);
    let mut v2 = Vault::new(v1.id);
    v2.apply(&log.full("alice"), &mut a, 0).unwrap();
    v1.put(x, login("x", "2"));
    let p = v1.push(&me, 0).unwrap();
    v1.put(x, login("x", "3"));
    v1.pushed(&p);
    log.put(&p);
    v2.apply(&delta(&log, &p), &mut a, 0).unwrap();
    // Another device pushes; this one pulls that, then sends its delete alone.
    v2.put(new_item_id(), login("z", "z"));
    let p = v2.push(&me, 0).unwrap();
    v2.pushed(&p);
    log.put(&p);
    v1.apply(&delta(&log, &p), &mut a, 0).unwrap();
    v1.delete(y);
    let p = v1.push_part(&me, 0, 0).unwrap();
    v1.pushed(&p);
    log.put(&p);
    v2.apply(&delta(&log, &p), &mut a, 0).unwrap();
    let p = v1.push(&me, 0).unwrap();
    v1.pushed(&p);
    log.put(&p);
    v2.apply(&delta(&log, &p), &mut a, 0).unwrap();
    let mut fresh = Vault::new(v1.id);
    fresh.apply(&log.full("alice"), &mut a, 0).unwrap();
    assert_eq!(titles(&v2), ["x=3", "z=z"]);
    assert_eq!(titles(&fresh), titles(&v2));
    assert_eq!(titles(&v1), titles(&v2));
}

/// A push whose answer was lost comes back with the next pull: that's no conflict.
#[test]
fn a_lost_answer_makes_no_conflict_copy() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let x = new_item_id();
    v.put(x, login("x", "1"));
    let p = v.push(&me, 0).unwrap();
    v.pushed(&p);
    log.put(&p);
    v.put(x, login("x", "2"));
    let p = v.push(&me, 0).unwrap();
    log.put(&p);
    v.apply(&delta(&log, &p), &mut a, 0).unwrap();
    assert_eq!(titles(&v), ["x=2"]);
}

/// A vault saved by an older app sends its changes whole until a pull brings a
/// manifest, and in parts after that.
#[test]
fn older_snapshots_split_after_a_pull_with_a_manifest() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v1, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let (x, y) = (new_item_id(), new_item_id());
    v1.put(x, login("x", "x"));
    v1.put(y, login("y", "y"));
    let p = v1.push(&me, 0).unwrap();
    v1.pushed(&p);
    log.put(&p);
    let mut v2 = Vault::new(v1.id);
    v2.apply(&log.full("alice"), &mut a, 0).unwrap();
    v1.put(x, login("x", "edited"));
    v1.delete(y);
    let mut json = serde_json::to_value(&v1).unwrap();
    json.as_object_mut().unwrap().remove("exact_base");
    let mut old: Vault = serde_json::from_value(json).unwrap();
    assert_eq!(old.push_part(&me, 0, 0).unwrap().upserts.len(), 1);
    v2.put(new_item_id(), login("z", "z"));
    let p = v2.push(&me, 0).unwrap();
    v2.pushed(&p);
    log.put(&p);
    old.apply(&delta(&log, &p), &mut a, 0).unwrap();
    let p = old.push_part(&me, 0, 0).unwrap();
    assert_eq!((p.upserts.len(), p.deletes.len()), (0, 1));
    old.pushed(&p);
    log.put(&p);
    v2.apply(&delta(&log, &p), &mut a, 0).unwrap();
    assert_eq!(titles(&v2), ["x=x", "z=z"]);
}

#[test]
fn vault_keys_and_identities_carry_ml_kem() {
    let me = Keyring::new("alice").me();
    let (_, nv) = Vault::create(&me, "Personal").unwrap();
    assert_eq!(nv.keys[0].key.0.len(), 32 + 1088 + 73);
    // A self-signed identity whose ML-KEM key isn't one is refused.
    let bad = me.sign_doc("identity", &Identity { username: "alice".into(), kind: Kind::Human, owner: None, sign_pk: me.sign_pk(), enc_pk: me.enc_pk(), kem_pk: B64(vec![0xff; KEM_PK_LEN]) });
    assert_eq!(identity::check_identity(&bad).err(), Some(Error::BadSignature));
    assert!(Keyring::new("bob").pin_identity(&bad).is_err());
}

/// Who created a vault travels with the roster checkpoint: the newer one wins a
/// merge unless it names another creator, and a keyring without it (an older
/// client's) still reads.
#[test]
fn keyring_merges_creators_with_checkpoints() {
    let id = Hex([9; 16]);
    let at = |v: u64| (v, B64(vec![v as u8]));
    let mut a = Keyring::new("alice");
    let mut b = Keyring::new("alice");
    a.creators.insert(id, (at(1), "alice".into(), true));
    b.creators.insert(id, (at(2), "alice".into(), false));
    assert!(!a.merge_from(&b));
    assert_eq!(a.creators[&id], (at(2), "alice".into(), false));
    a.creators.insert(id, (at(3), "alice".into(), true));
    assert!(a.merge_from(&b), "this copy's newer entry wins and gets uploaded");
    assert_eq!(a.creators[&id].0, at(3));
    // A vault's creator never changes: a newer record naming another is forged.
    b.creators.insert(id, (at(9), "mallory".into(), false));
    assert!(a.merge_from(&b));
    assert_eq!(a.creators[&id].1, "alice");
    let mut json = serde_json::to_value(&a).unwrap();
    json.as_object_mut().unwrap().remove("creators");
    assert!(serde_json::from_value::<Keyring>(json).unwrap().creators.is_empty());
}

/// An older app's snapshot with changes pending takes its `base`s from the
/// latest manifest, fetched on its own, also one an older app wrote (with its
/// sealed part inside): then it pushes in parts and drops a delete the server
/// doesn't need. Another manifest at the same counter is a fork.
#[test]
fn older_snapshots_take_their_bases_from_the_latest_manifest() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v1, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let (x, y) = (new_item_id(), new_item_id());
    v1.put(x, login("x", "x"));
    let mut p = v1.push(&me, 0).unwrap();
    // As an older app wrote it: the sealed part inside the envelope.
    let mut env: ManifestEnvelope = serde_json::from_slice(&p.manifest.body.0).unwrap();
    (env.sealed, env.sealed_hash) = (Some(p.sealed.clone()), None);
    p.manifest = me.sign_doc("manifest", &env);
    log.put(&p);
    let mut v = Vault::new(v1.id);
    v.apply(&log.full("alice"), &mut a, 0).unwrap();
    v.put(x, login("x", "edited"));
    v.delete(y);
    v.put(new_item_id(), login("z", "z"));
    let mut json = serde_json::to_value(&v).unwrap();
    json.as_object_mut().unwrap().remove("exact_base");
    // An older app kept the `base` of an item deleted here though a pull showed it gone.
    let stale = json["base"][x.to_string()].clone();
    json["base"][y.to_string()] = stale;
    let mut old: Vault = serde_json::from_value(json).unwrap();
    assert!(old.exact_base_query().is_some());
    let p0 = old.push_part(&me, 0, 0).unwrap();
    assert_eq!((p0.upserts.len(), p0.deletes.len()), (2, 1));
    let latest = |m: &Signed, counter| VaultResponse { counter, manifests: vec![m.clone()], sealed: None, ..Default::default() };

    // The server moved on meanwhile: the next pull brings that manifest.
    assert_eq!(old.exact_base_from(&latest(&p.manifest, 3)), Ok(false));
    let fork = v1.push(&me, 0).unwrap();
    assert_eq!(old.exact_base_from(&latest(&fork.manifest, 2)), Err(Error::Rollback));

    assert_eq!(old.exact_base_from(&latest(&p.manifest, 2)), Ok(true));
    assert!(old.exact_base_query().is_none());
    let p = old.push_part(&me, 0, 0).unwrap();
    assert_eq!((p.upserts.len(), p.deletes.len()), (0, 0), "no delete of an item the server doesn't have");
    assert_eq!(old.push_part(&me, 0, 1).unwrap().upserts.len(), 1);
}

fn counted(title: &str, pw: &str, c: u32) -> Item {
    let mut i = login(title, pw);
    i.passkeys.push(Passkey { rp_id: "x.test".into(), credential_id: B64(vec![1]), user_handle: B64(vec![2]), user_name: "me".into(), private_key: B64(b"k".to_vec()), counter: c, created: 0, extra: Default::default() });
    i
}

/// Another device only signed in with a passkey while this one holds an edit:
/// the edit takes the higher count, and no conflict copy.
#[test]
fn a_sign_count_makes_no_conflict_copy() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v1, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let id = new_item_id();
    v1.put(id, counted("bank", "pw", 5));
    let p = v1.push(&me, 0).unwrap();
    v1.pushed(&p);
    log.put(&p);
    let mut v2 = Vault::new(v1.id);
    v2.apply(&log.full("alice"), &mut a, 0).unwrap();
    let mut e = v2.get(&id).unwrap().clone();
    e.title = "bank edited".into();
    v2.put(id, e);
    let mut r = v1.get(&id).unwrap().clone();
    r.passkeys[0].counter = 6;
    v1.put(id, r.clone());
    let p = v1.push(&me, 0).unwrap();
    v1.pushed(&p);
    log.put(&p);
    v2.apply(&delta(&log, &p), &mut a, 0).unwrap();
    assert_eq!(titles(&v2), ["bank edited=pw"]);
    assert_eq!(v2.get(&id).unwrap().passkeys[0].counter, 6);
    // Anything else changed there is still kept.
    r.password = "new".into();
    r.passkeys[0].counter = 7;
    // And a PRF secret a merge there gave it comes over.
    r.passkeys[0].extra.insert("fido2_extensions".into(), serde_json::json!({ "hmacCredentials": { "credWithUV": "AAECAwQFBgcICQoLDA0ODw" } }));
    v1.put(id, r);
    let p = v1.push(&me, 0).unwrap();
    log.put(&p);
    v2.apply(&delta(&log, &p), &mut a, 0).unwrap();
    assert_eq!(titles(&v2), ["bank (conflict)=new", "bank edited=pw"]);
    assert_eq!(v2.get(&id).unwrap().passkeys[0].counter, 7);
    assert!(v2.get(&id).unwrap().passkeys[0].prf(&[0; 32]).is_some());
}

/// A new item never pushed from here, which an extension pushed from this
/// device's copies with the next count: this device's push doesn't take it back.
#[test]
fn a_new_items_sign_count_goes_on() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let id = new_item_id();
    v.put(id, counted("bank", "pw", 7));
    let mut ext: Vault = serde_json::from_value(serde_json::to_value(&v).unwrap()).unwrap();
    let mut i = ext.get(&id).unwrap().clone();
    i.passkeys[0].counter = 8;
    ext.put(id, i);
    let p = ext.push(&me, 0).unwrap();
    log.put(&p);
    v.apply(&delta(&log, &p), &mut a, 0).unwrap();
    assert_eq!((titles(&v).len(), v.get(&id).unwrap().passkeys[0].counter), (1, 8));
    let p = v.push(&me, 0).unwrap();
    log.put(&p);
    let mut fresh = Vault::new(v.id);
    fresh.apply(&log.full("alice"), &mut a, 0).unwrap();
    assert_eq!(fresh.get(&id).unwrap().passkeys[0].counter, 8);
}

fn add_key(i: &mut Item, cred: u8) {
    i.passkeys.push(Passkey { rp_id: "x.test".into(), credential_id: B64(vec![cred]), user_handle: B64(vec![2]), user_name: "me".into(), private_key: B64(vec![cred; 4]), counter: 0, created: 0, extra: Default::default() });
}

fn keys(v: &Vault, id: &Hex) -> Vec<u8> {
    v.get(id).unwrap().passkeys.iter().map(|p| p.credential_id.0[0]).collect()
}

/// An extension saves a passkey into an item this device hasn't pushed yet (new,
/// or edited), from this device's copies or from the server's: the item here takes
/// it, with no conflict copy, so the key the site holds isn't lost.
#[test]
fn a_passkey_saved_elsewhere_joins_an_unsent_item() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let copy = |v: &Vault| -> Vault { serde_json::from_value(serde_json::to_value(v).unwrap()).unwrap() };
    // A new item, never pushed from here.
    let new = new_item_id();
    v.put(new, login("new", "pw"));
    let mut ext = copy(&v);
    let mut i = ext.get(&new).unwrap().clone();
    add_key(&mut i, 1);
    ext.put(new, i);
    let p = ext.push(&me, 0).unwrap();
    log.put(&p);
    v.apply(&delta(&log, &p), &mut a, 0).unwrap();
    assert_eq!((titles(&v), keys(&v, &new)), (vec!["new=pw".to_string()], vec![1]));
    let p = v.push(&me, 0).unwrap();
    v.pushed(&p);
    log.put(&p);
    let mut fresh = Vault::new(v.id);
    fresh.apply(&log.full("alice"), &mut a, 0).unwrap();
    assert_eq!(keys(&fresh, &new), [1]);

    // An edit here; the extension saves from the server's copy, then from this edit.
    let mut d2 = Vault::new(v.id);
    d2.apply(&log.full("alice"), &mut a, 0).unwrap();
    let mut e = d2.get(&new).unwrap().clone();
    e.title = "edited".into();
    d2.put(new, e);
    let mut i = v.get(&new).unwrap().clone();
    add_key(&mut i, 2);
    v.put(new, i);
    let p = v.push(&me, 0).unwrap();
    v.pushed(&p);
    log.put(&p);
    d2.apply(&delta(&log, &p), &mut a, 0).unwrap();
    assert_eq!((titles(&d2), keys(&d2, &new)), (vec!["edited=pw".to_string()], vec![1, 2]));
    let mut ext = copy(&d2);
    let mut i = ext.get(&new).unwrap().clone();
    add_key(&mut i, 3);
    ext.put(new, i);
    let p = ext.push(&me, 0).unwrap();
    log.put(&p);
    d2.apply(&delta(&log, &p), &mut a, 0).unwrap();
    assert_eq!((titles(&d2), keys(&d2, &new)), (vec!["edited=pw".to_string()], vec![1, 2, 3]));
    let p = d2.push(&me, 0).unwrap();
    log.put(&p);
    let mut fresh = Vault::new(v.id);
    fresh.apply(&log.full("alice"), &mut a, 0).unwrap();
    assert_eq!((titles(&fresh), keys(&fresh, &new)), (vec!["edited=pw".to_string()], vec![1, 2, 3]));
}

/// A passkey deleted in an unsent edit stays deleted when the server only re-seals
/// the item. If the server changed something else, it can't be told from one saved
/// there, so it comes back (with the conflict copy).
#[test]
fn a_passkey_deleted_here_stays_deleted() {
    let (mut a, _) = pair();
    let am = a.me();
    let (mut v, nv) = Vault::create(&am, "x").unwrap();
    let mut log = Log::new(&nv);
    let x = new_item_id();
    let mut i = login("bank", "pw");
    add_key(&mut i, 1);
    add_key(&mut i, 2);
    v.put(x, i);
    let p = v.push(&am, 0).unwrap();
    v.pushed(&p);
    log.put(&p);
    let g = v.grant(&am, &a, "bob", Role::Reader, None, None, 0).unwrap();
    log.roster(&g);
    adopt(&mut v, &log, &g, &mut a);
    let mut d2 = Vault::new(v.id);
    d2.apply(&log.full("alice"), &mut a, 0).unwrap();
    let mut e = d2.get(&x).unwrap().clone();
    e.passkeys.retain(|p| p.credential_id.0 != [2]);
    d2.put(x, e);
    let r = v.revoke(&am, &["bob"], 0).unwrap();
    log.roster(&r);
    let rot = r.rotation.as_ref().unwrap();
    let rotation = VaultResponse { counter: log.manifests.len() as u64, manifests: vec![rot.manifest.clone()], rosters: vec![r.roster.clone()], key: log.full("alice").key, items: rot.upserts.clone(), gone: vec![], sealed: Some(rot.sealed.clone()), ..Default::default() };
    v.apply(&rotation, &mut a, 0).unwrap();
    d2.apply(&rotation, &mut a, 0).unwrap();
    assert_eq!((titles(&d2), keys(&d2, &x)), (vec!["bank=pw".to_string()], vec![1]));
    let mut i = v.get(&x).unwrap().clone();
    i.password = "new".into();
    v.put(x, i);
    let p = v.push(&am, 0).unwrap();
    log.put(&p);
    d2.apply(&delta(&log, &p), &mut a, 0).unwrap();
    assert_eq!((titles(&d2), keys(&d2, &x)), (vec!["bank (conflict)=new".to_string(), "bank=pw".to_string()], vec![1, 2]));
    assert!(d2.items().all(|(id, it)| *id == x || it.passkeys.is_empty()), "the keys are in the kept item only");
}

/// Trashed here, unsent, while another device changed the item: the live
/// conflict copy keeps the passkeys, or they'd sit only in Recently Deleted.
#[test]
fn a_trashed_item_leaves_its_passkeys_in_the_live_copy() {
    for archive in [false, true] {
        for password in [false, true] {
            hidden_item_keeps_its_passkeys_live(archive, password);
        }
    }
}

fn hidden_item_keeps_its_passkeys_live(archive_only: bool, password: bool) {
    let (mut a, _) = pair();
    let am = a.me();
    let (mut v, nv) = Vault::create(&am, "x").unwrap();
    let mut log = Log::new(&nv);
    let x = new_item_id();
    let mut i = login("bank", "pw");
    add_key(&mut i, 1);
    v.put(x, i);
    let p = v.push(&am, 0).unwrap();
    v.pushed(&p);
    log.put(&p);
    let mut d2 = Vault::new(v.id);
    d2.apply(&log.full("alice"), &mut a, 0).unwrap();
    let mut t = d2.get(&x).unwrap().clone();
    if archive_only {
        t.archived = true;
    } else {
        t.trash(1);
    }
    d2.put(x, t);
    // Only a passkey, as `passkey_register` adds one, or with an edit too.
    let mut i = v.get(&x).unwrap().clone();
    if password {
        i.password = "new".into();
    }
    add_key(&mut i, 2);
    v.put(x, i);
    let p = v.push(&am, 0).unwrap();
    log.put(&p);
    d2.apply(&delta(&log, &p), &mut a, 0).unwrap();
    let live: Vec<_> = d2.items().filter(|(_, it)| !it.archived).map(|(_, it)| it.passkeys.len()).collect();
    assert_eq!((d2.get(&x).unwrap().archived, live), (true, vec![2]), "archive only: {archive_only}, password: {password}");
}

#[test]
fn a_hidden_conflict_copy_leaves_the_keys_to_the_kept_item() {
    for password in [false, true] {
        hidden_copy_leaves_the_keys(password);
    }
}

fn hidden_copy_leaves_the_keys(password: bool) {
    let (mut a, _) = pair();
    let am = a.me();
    let (mut v, nv) = Vault::create(&am, "x").unwrap();
    let mut log = Log::new(&nv);
    let x = new_item_id();
    // In Archive on both, then trashed here.
    let mut i = login("bank", "pw");
    i.archived = true;
    add_key(&mut i, 1);
    v.put(x, i);
    let p = v.push(&am, 0).unwrap();
    v.pushed(&p);
    log.put(&p);
    let mut d2 = Vault::new(v.id);
    d2.apply(&log.full("alice"), &mut a, 0).unwrap();
    let mut t = d2.get(&x).unwrap().clone();
    t.trash(1);
    d2.put(x, t);
    // Both copies are hidden, so the keys stay in the kept item only, and a new
    // key alone makes no conflict copy.
    let mut i = v.get(&x).unwrap().clone();
    if password {
        i.password = "new".into();
    }
    add_key(&mut i, 2);
    v.put(x, i);
    let p = v.push(&am, 0).unwrap();
    log.put(&p);
    d2.apply(&delta(&log, &p), &mut a, 0).unwrap();
    let mut all: Vec<_> = d2.items().map(|(_, it)| (it.title.clone(), it.passkeys.len())).collect();
    all.sort();
    let want: Vec<(String, usize)> = if password { vec![("bank".into(), 2), ("bank (conflict)".into(), 0)] } else { vec![("bank".into(), 2)] };
    assert_eq!(all, want, "password: {password}");
}

/// This device also signed in while it held the edit (5 to 6) and another one
/// signed in too (7): sign counts alone are no change there, so no conflict copy,
/// a passkey deleted in the edit stays deleted, and a pending delete still goes.
#[test]
fn sign_counts_alone_are_no_change() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v1, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let (id, gone) = (new_item_id(), new_item_id());
    let mut i = counted("bank", "pw", 5);
    add_key(&mut i, 2);
    v1.put(id, i);
    v1.put(gone, counted("old", "pw", 5));
    let p = v1.push(&me, 0).unwrap();
    v1.pushed(&p);
    log.put(&p);
    let mut v2 = Vault::new(v1.id);
    v2.apply(&log.full("alice"), &mut a, 0).unwrap();
    let mut e = v2.get(&id).unwrap().clone();
    e.title = "bank edited".into();
    e.passkeys[0].counter = 6;
    e.passkeys.retain(|p| p.credential_id.0 != [2]);
    v2.put(id, e);
    v2.delete(gone);
    for x in [id, gone] {
        let mut r = v1.get(&x).unwrap().clone();
        r.passkeys[0].counter = 7;
        v1.put(x, r);
    }
    let p = v1.push(&me, 0).unwrap();
    log.put(&p);
    v2.apply(&delta(&log, &p), &mut a, 0).unwrap();
    assert_eq!(titles(&v2), ["bank edited=pw"]);
    assert_eq!((v2.get(&id).unwrap().passkeys[0].counter, keys(&v2, &id), v2.deleted()), (7, vec![1], 1));
    let p = v2.push(&me, 0).unwrap();
    log.put(&p);
    let mut fresh = Vault::new(v1.id);
    fresh.apply(&log.full("alice"), &mut a, 0).unwrap();
    assert_eq!((titles(&fresh), fresh.get(&id).unwrap().passkeys[0].counter), (vec!["bank edited=pw".to_string()], 7));
}

/// A snapshot from before the base's hash left sign counts out still takes a
/// count gone up elsewhere without a conflict copy, as it did.
#[test]
fn an_older_snapshots_base_still_matches() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v1, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let id = new_item_id();
    v1.put(id, counted("bank", "pw", 5));
    let p = v1.push(&me, 0).unwrap();
    v1.pushed(&p);
    log.put(&p);
    let mut v2 = Vault::new(v1.id);
    v2.apply(&log.full("alice"), &mut a, 0).unwrap();
    let mut e = v2.get(&id).unwrap().clone();
    e.title = "bank edited".into();
    v2.put(id, e);
    let mut j = serde_json::to_value(&v2).unwrap();
    let full = B64(crypto::sha256(&serde_json::to_vec(v1.get(&id).unwrap()).unwrap()).to_vec());
    j["base_content"][serde_json::to_value(id).unwrap().as_str().unwrap()] = serde_json::to_value(full).unwrap();
    let mut v2: Vault = serde_json::from_value(j).unwrap();
    let mut r = v1.get(&id).unwrap().clone();
    r.passkeys[0].counter = 7;
    v1.put(id, r);
    let p = v1.push(&me, 0).unwrap();
    log.put(&p);
    v2.apply(&delta(&log, &p), &mut a, 0).unwrap();
    assert_eq!((titles(&v2), v2.get(&id).unwrap().passkeys[0].counter), (vec!["bank edited=pw".to_string()], 7));
}

/// A put taken back after a pull (its push failed): the item goes back as it was
/// (clean, or as the edit made before), and the pull's head stays. One the pull
/// merged the server's newer copy into isn't taken back, unless that copy is a
/// delete of an item clean before.
#[test]
fn a_put_taken_back() {
    let (mut a, _) = pair();
    let me = a.me();
    let (mut v1, nv) = Vault::create(&me, "x").unwrap();
    let mut log = Log::new(&nv);
    let copy = |v: &Vault| -> Vault { serde_json::from_value(serde_json::to_value(v).unwrap()).unwrap() };
    let id = new_item_id();
    v1.put(id, login("bank", "pw"));
    let push = |v1: &mut Vault, log: &mut Log, id: Hex, item: Item| {
        v1.put(id, item);
        let p = v1.push(&me, 0).unwrap();
        v1.pushed(&p);
        log.put(&p);
        p
    };
    push(&mut v1, &mut log, new_item_id(), login("a", "1"));
    let mut v2 = Vault::new(v1.id);
    v2.apply(&log.full("alice"), &mut a, 0).unwrap();
    let before = copy(&v2);
    v2.put(id, login("bank", "mine"));
    let p2 = push(&mut v1, &mut log, new_item_id(), login("b", "2"));
    v2.apply(&delta(&log, &p2), &mut a, 0).unwrap();
    assert!(v2.take_back(id, &before));
    assert!(!v2.has_changes() && v2.same_head(&v1) && !v2.same_head(&before));
    assert_eq!(titles(&v2), ["a=1", "b=2", "bank=pw"]);
    // Later pulls still work, with or without that item.
    let p3 = push(&mut v1, &mut log, new_item_id(), login("c", "3"));
    v2.apply(&delta(&log, &p3), &mut a, 0).unwrap();
    let p4 = push(&mut v1, &mut log, id, login("bank", "theirs"));
    v2.apply(&delta(&log, &p4), &mut a, 0).unwrap();
    assert_eq!(titles(&v2), ["a=1", "b=2", "bank=theirs", "c=3"]);

    // An edit made before goes back as that edit.
    v2.put(id, login("bank", "edit 1"));
    let before = copy(&v2);
    v2.put(id, login("bank", "edit 2"));
    let p5 = push(&mut v1, &mut log, new_item_id(), login("d", "4"));
    v2.apply(&delta(&log, &p5), &mut a, 0).unwrap();
    assert!(v2.take_back(id, &before));
    assert_eq!((v2.get(&id).unwrap().password.as_str(), v2.changes()), ("edit 1", 1));

    // The pull brought the server's newer copy of it: not taken back.
    let before = copy(&v2);
    v2.put(id, login("bank", "edit 3"));
    let p6 = push(&mut v1, &mut log, id, login("bank", "theirs 2"));
    v2.apply(&delta(&log, &p6), &mut a, 0).unwrap();
    assert!(!v2.take_back(id, &before));
    assert!(!v2.take_back(new_item_id(), &before), "nothing queued");

    // Deleted there since: a put of an item clean before goes, as there, and later
    // pulls still work. An edit made before stays (it wins over the delete).
    let gone = new_item_id();
    let p7 = push(&mut v1, &mut log, gone, login("e", "5"));
    v2.apply(&delta(&log, &p7), &mut a, 0).unwrap();
    let before = copy(&v2);
    v2.put(gone, login("e", "mine"));
    v2.put(id, login("bank", "edit 4"));
    v1.delete(gone);
    v1.delete(id);
    let p8 = v1.push(&me, 0).unwrap();
    v1.pushed(&p8);
    log.put(&p8);
    v2.apply(&delta(&log, &p8), &mut a, 0).unwrap();
    let n = v2.changes();
    assert!(v2.take_back(gone, &before));
    assert_eq!((v2.get(&gone), v2.changes()), (None, n - 1));
    assert!(!v2.take_back(id, &before));
    let p9 = push(&mut v1, &mut log, new_item_id(), login("g", "7"));
    v2.apply(&delta(&log, &p9), &mut a, 0).unwrap();
    assert!(v2.get(&gone).is_none() && v2.get(&id).is_some());
}


/// A hybrid signature counts only if both halves verify.
#[test]
fn hybrid_signature_needs_both_halves() {
    let a = SignKey::new(&[1; 32], &[2; 32]);
    let b = SignKey::new(&[1; 32], &[3; 32]); // same Ed25519 key, another ML-DSA key
    let (pk, sig, other) = (a.public(), sign(&a, "roster", b"m"), sign(&b, "roster", b"m"));
    assert!(verify(&pk, "roster", b"m", &sig).is_ok());
    assert!(verify(&pk, "manifest", b"m", &sig).is_err());
    assert!(verify(&pk, "roster", b"m", &[&sig[..64], &other[64..]].concat()).is_err());
    assert!(verify(&pk, "roster", b"m", &[&[0u8; 64][..], &sig[64..]].concat()).is_err());
    assert!(verify(&pk[..32], "roster", b"m", &sig[..64]).is_err());
    assert_eq!((pk.len(), sig.len()), (SIGN_PK_LEN, SIG_LEN));
}

/// Signing keys, signatures and the keyring fit in a small stack: iOS gives other
/// threads 512 KiB, browsers' WebAssembly about 1 MiB.
#[test]
fn hybrid_signing_fits_a_small_stack() {
    std::thread::Builder::new()
        .stack_size(256 << 10)
        .spawn(|| {
            let me = Keyring::new("alice").me();
            let sig = sign(&me.sign, "roster", b"m");
            verify(&me.sign_pk().0, "roster", b"m", &sig).unwrap();
            let d = derive_agent(&AgentKey(Zeroizing::new([5u8; 32])));
            verify_raw(&d.auth.public(), b"m", &d.auth.sign_raw(b"m")).unwrap();
        })
        .unwrap()
        .join()
        .unwrap();
}

/// A keyring whose keys have the wrong size (one from before hybrid signing keys)
/// is refused when opened, not a panic later.
#[test]
fn old_keyring_is_refused() {
    let account = Account { id: [1; 16], account_key: random_key() };
    let mut v = serde_json::to_value(Keyring::new("alice")).unwrap();
    v["sign_sk"] = serde_json::to_value(B64(vec![7; 32])).unwrap();
    let blob = crate::seal_json(&account.account_key, &ad("keyring", &[&account.id]), &v);
    assert!(matches!(Keyring::open(&account, &blob), Err(Error::BadJson)));
}

/// Only a Stripe page gets the Subscribe button, whatever the server sends.
#[test]
fn stripe_page() {
    for ok in ["https://buy.stripe.com/x?client_reference_id=ab", "https://checkout.stripe.com/c/pay/cs_1", "https://buy.stripe.com"] {
        assert!(crate::api::stripe_page(ok), "{ok}");
    }
    for bad in [
        "https://pay.example/x",
        "http://buy.stripe.com/x",
        "https://buy.stripe.com.evil.example/x",
        "https://buy.stripe.com@evil.example/x",
        "https://evil.example\\@buy.stripe.com/x",
        "https://buy.stripe.com:8443/x",
        "https://evil.example/buy.stripe.com",
        "https://buy.stripe.com/x y",
        "https://buy.stripe.com\\.evil.example/x",
    ] {
        assert!(!crate::api::stripe_page(bad), "{bad}");
    }
}

/// Only Stripe's portal or a store's subscriptions page gets Manage subscription.
#[test]
fn manage_page() {
    for ok in ["https://billing.stripe.com/p/login/x", "https://play.google.com/store/account/subscriptions?package=com.borodutch.plaintext", "https://apps.apple.com/account/subscriptions"] {
        assert!(crate::api::manage_page(ok), "{ok}");
    }
    for bad in ["https://buy.stripe.com/x", "http://apps.apple.com/x", "https://apps.apple.com.evil.example/x", "https://play.google.com@evil.example/", "https://evil.example\\@play.google.com/", "https://billing.stripe.com/x y"] {
        assert!(!crate::api::manage_page(bad), "{bad}");
    }
}

#[test]
fn hidden_notes_flag() {
    // Absent means off, and an item without it serializes exactly as before.
    let old = r#"{"kind":"note","title":"Plan","notes":"step one","created":1,"updated":2}"#;
    let it: Item = serde_json::from_str(old).unwrap();
    assert!(!it.conceal_notes);
    assert_eq!(serde_json::to_string(&it).unwrap(), old);
    // On: it round-trips, survives an editor's save and a share, and keeps the notes out of the list row.
    let hidden = Item { conceal_notes: true, ..it.clone() };
    let json = serde_json::to_string(&hidden).unwrap();
    assert!(json.contains(r#""conceal_notes":true"#));
    assert_eq!(serde_json::from_str::<Item>(&json).unwrap(), hidden);
    assert_eq!(it.subtitle(), "step one");
    assert_eq!(hidden.subtitle(), "");
    // A date never stands for an item: its label is what says which.
    let mut p = item::template("passport");
    p.sections[0].fields.iter_mut().filter(|f| f.kind == "date").for_each(|f| f.value = "2031-12-05".into());
    assert_eq!(p.subtitle(), "");
    assert!(it.edited(hidden.clone()).conceal_notes);
    assert!(!hidden.edited(it.clone()).conceal_notes);
    assert!(hidden.shareable().conceal_notes);
    assert!(hidden.matches("step"), "search still finds it");
}

/// An editor's save keeps a section for its fields, filled in or not, never for its name alone.
#[test]
fn a_section_without_fields_isnt_kept() {
    let s = |title: &str, fields: Vec<item::Field>| item::Section { title: title.into(), fields };
    let empty = item::Field { label: "Text".into(), kind: "text".into(), ..Default::default() };
    let next = Item { title: "Visa".into(), sections: vec![s("", vec![]), s("Address", vec![]), s("Bank", vec![empty.clone()]), s("", vec![empty])], ..Default::default() };
    // One an older app saved goes with the next save too.
    let kept = next.clone().edited(next).sections;
    assert_eq!(kept.iter().map(|s| (s.title.as_str(), s.fields.len())).collect::<Vec<_>>(), [("Bank", 1), ("", 1)]);
}

/// Watchtower dismissals sync sealed with the item: code from before the field
/// (or that doesn't know a name in it) saves the item without losing any.
#[test]
fn watchtower_exclusions_survive_older_code() {
    let json = r#"{"kind":"login","title":"Router","urls":["http://192.168.1.1"],"watchtower_exclusions":["no_two_factor","passkey_available"],"created":1,"updated":2}"#;
    // Code that doesn't know the field: it rides along in `extra`.
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Older {
        title: String,
        #[serde(flatten)]
        extra: serde_json::Map<String, serde_json::Value>,
    }
    let mut old: Older = serde_json::from_str(json).unwrap();
    old.title = "Home router".into();
    let it: Item = serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
    assert_eq!(it.title, "Home router");
    assert_eq!(it.watchtower_exclusions, ["no_two_factor", "passkey_available"]);
    // This code keeps a name it doesn't know, through an editor's save and a round trip.
    let edited = it.edited(Item { kind: "login".into(), title: "Router".into(), ..Default::default() });
    assert_eq!(edited.watchtower_exclusions, it.watchtower_exclusions);
    let back: Item = serde_json::from_str(&serde_json::to_string(&edited).unwrap()).unwrap();
    assert_eq!(back.watchtower_exclusions, it.watchtower_exclusions);
    // A share doesn't carry it; an item without it serializes as before.
    assert!(it.shareable().watchtower_exclusions.is_empty());
    assert!(!serde_json::to_string(&Item::default()).unwrap().contains("watchtower"));
}

/// A Secret Key with a multi-byte character where the 26 data characters end is
/// refused, not a panic (a scanned device code can hold anything).
#[test]
fn secret_key_with_non_ascii_is_refused() {
    for s in [format!("A1{}€", "0".repeat(25)), format!("A1{}é1", "0".repeat(25)), "A1€€€€€€€€€".into()] {
        assert_eq!(SecretKey::parse(&s).err(), Some(Error::BadSecretKey), "{s}");
    }
}

/// Keys nobody could seal to, or whose fingerprint could shift bytes from one
/// field to the next, are never pinned: not from an identity, nor from a roster.
/// (An identity must also have a valid signing key; a roster member needn't.)
#[test]
fn malformed_keys_are_never_pinned() {
    let (mut a, b) = pair();
    let bm = b.me();
    let (s, e, k) = (bm.sign_pk(), bm.enc_pk(), bm.kem_pk());
    let mut fresh = Keyring::new("carol");
    for (e2, k2) in [(&B64(vec![9; 31]), &k), (&B64([&e.0[..], &[0]].concat()), &k), (&e, &B64(vec![0; 1183]))] {
        assert_eq!(fresh.pin("bob", &s, e2, k2), Err(Error::BadJson));
    }
    // A signing key nobody can verify with is harmless, and an honest owner's older roster may list one.
    assert_eq!(fresh.pin("mallory", &B64(s.0[..32].to_vec()), &e, &k), Ok(true));
    assert_eq!(fresh.pin("bob", &s, &e, &k), Ok(true));
    // A self-signed identity with a 33-byte X25519 key.
    let id = Identity { username: "bob".into(), kind: Kind::Human, owner: None, sign_pk: s.clone(), enc_pk: B64(vec![1; 33]), kem_pk: k.clone() };
    assert_eq!(crate::identity::check_identity(&bm.sign_doc("identity", &id)).err(), Some(Error::BadSignature));
    // A roster an owner signed that lists someone with such a key doesn't verify.
    let (am, a0) = (a.me(), a.clone());
    let (v, nv) = Vault::create(&am, "x").unwrap();
    let mut g = v.grant(&am, &a, "bob", Role::Reader, None, None, 0).unwrap();
    let mut r: Roster = serde_json::from_slice(&g.roster.body.0).unwrap();
    r.members.iter_mut().find(|m| m.username == "bob").unwrap().enc_pk = B64(vec![1; 33]);
    g.roster = am.sign_doc("roster", &r);
    let mut log = Log::new(&nv);
    log.roster(&g);
    a.contacts.remove("bob");
    assert_eq!(Vault::new(v.id).apply(&log.full("alice"), &mut a, 0).err(), Some(Error::BadJson));
    // One listing someone with a signing key nobody can verify with still opens: an older owner's
    // `grant` copied that key unchecked, and such a member can sign nothing.
    let mut g = v.grant(&am, &a0, "bob", Role::Reader, None, None, 0).unwrap();
    let mut r: Roster = serde_json::from_slice(&g.roster.body.0).unwrap();
    r.members.iter_mut().find(|m| m.username == "bob").unwrap().sign_pk = B64(vec![1; 32]);
    g.roster = am.sign_doc("roster", &r);
    let mut log = Log::new(&nv);
    log.roster(&g);
    let mut fresh_a = a0.clone();
    fresh_a.contacts.remove("bob");
    assert!(Vault::new(v.id).apply(&log.full("alice"), &mut fresh_a, 0).is_ok());
}

/// The depth scanner skips strings and their escapes.
#[test]
fn json_depth_skips_strings() {
    assert_eq!(json_depth(br#"{"a":["[[[","\\\"{{"],{"b":{}}}"#), 3);
}

/// A host longer than DNS allows isn't a site, and checking one takes no time.
#[test]
fn absurdly_long_hosts_are_cheap() {
    let host = format!("{}com", "a.".repeat(200_000));
    let t = std::time::Instant::now();
    let _ = crate::site::site(&host);
    assert!(t.elapsed().as_secs() < 2, "{:?}", t.elapsed());
}

/// A received item keeps only what `send` sends, whatever an older or hostile sender put in.
#[test]
fn received_items_are_only_their_current_fields() {
    let (a, b) = pair();
    let mut it = login("Bank", "hunter2");
    add_key(&mut it, 7);
    it.history.push(serde_json::json!({"title": "Bank", "password": "old"}));
    let id = Hex(random());
    let mut json = serde_json::to_vec(&Content::Item(Box::new(it))).unwrap();
    pad(&mut json);
    let c = a.me();
    let bob = a.contacts.get("bob").unwrap();
    let sealed = seal_to(&bob.enc_pk.0, &bob.kem_pk.0, &message_ad(&id, "alice", "bob"), &json).unwrap();
    let s = c.sign_doc("message", &Message { id, to: "bob".into(), kind: MessageKind::Item, expires: None, sealed: B64(sealed) });
    let Content::Item(got) = receive(&b, &s, 0).unwrap().1 else { panic!("an item") };
    assert_eq!((got.password.as_str(), got.passkeys.len(), got.history.len()), ("hunter2", 0, 0));
}

/// Links in the server's account answer go only to Stripe's and the stores' own pages.
#[test]
fn manage_links_are_the_stores_subscription_pages() {
    for bad in ["https://play.google.com/store/apps/details?id=evil", "https://apps.apple.com/app/id1", "https://play.google.com/store/account/subscriptions/../x"] {
        assert!(!crate::api::manage_page(bad), "{bad}");
    }
    assert!(crate::api::manage_page("https://play.google.com/store/account/subscriptions"));
}

/// Invisible characters a server could hide text with are dropped from what it names.
#[test]
fn safe_text_drops_tag_characters() {
    assert_eq!(crate::api::safe_text("a\u{e0041}\u{206a}\u{2800}\u{fffb}b", 10, false), "ab");
    let wales = "\u{1f3f4}\u{e0067}\u{e0062}\u{e0077}\u{e006c}\u{e0073}\u{e007f}";
    assert_eq!(crate::api::safe_text(&format!("Team {wales}"), 20, false), format!("Team {wales}"));
    // Nothing hides behind one: not past the cancel tag, nor capitals or spaces.
    assert_eq!(crate::api::safe_text("a\u{1f3f4}\u{e0067}\u{e007f}\u{e0041}\u{e0020}\u{e0069}b", 20, false), "a\u{1f3f4}\u{e0067}\u{e007f}b");
    assert_eq!(crate::api::safe_text("\u{1f3f4}\u{e0041}x", 20, false), "\u{1f3f4}x");
    // Unended, or too long, a run goes; a real flag after it stays.
    let (hidden, flag, cancel) = ("\u{e0068}\u{e0069}\u{e0064}\u{e0065}", "\u{1f3f4}", "\u{e007f}");
    assert_eq!(crate::api::safe_text(&format!("{flag}{hidden}x{wales}"), 30, false), format!("{flag}x{wales}"));
    assert_eq!(crate::api::safe_text(&format!("{flag}{hidden}{hidden}{cancel}"), 30, false), "\u{1f3f4}");
    assert_eq!(crate::api::safe_text(&format!("{flag}{hidden}"), 30, false), "\u{1f3f4}");
    // Cut short, a flag stays bare rather than keep tags its cancel tag no longer ends.
    assert_eq!(crate::api::safe_text(&format!("Team {wales}"), 8, false), "Team \u{1f3f4}");
    assert_eq!(crate::api::safe_text(&format!("Team {wales}ab"), 8, false), "Team \u{1f3f4}");
    assert_eq!(crate::api::safe_text("abcdef", 3, false), "abc");
}

/// An attachment's name is never a Windows device or a drive-relative path.
#[test]
fn attachment_names_are_never_windows_devices() {
    use crate::item::safe_file_name;
    assert_eq!(safe_file_name("C:secret.txt"), "Csecret.txt");
    assert_eq!(safe_file_name("a.txt:stream"), "a.txtstream");
    assert_eq!(safe_file_name("CON"), "_CON");
    assert_eq!(safe_file_name("nul.txt"), "_nul.txt");
    assert_eq!(safe_file_name("com1.log"), "_com1.log");
    assert_eq!(safe_file_name("comic.txt"), "comic.txt");
    assert_eq!(safe_file_name("COM¹"), "_COM¹");
    assert_eq!(safe_file_name("lpt9.txt"), "_lpt9.txt");
}

/// No device stores an item its other devices would refuse: it's refused on the way
/// in from the inbox, and a push won't send one.
#[test]
fn too_deep_items_never_go_out() {
    let nested = serde_json::from_str::<serde_json::Value>(&format!("{}1{}", "[".repeat(125), "]".repeat(125))).unwrap();
    let mut deep = login("deep", "pw");
    deep.sections.push(Section { title: String::new(), fields: vec![Field { label: "x".into(), kind: "text".into(), value: String::new(), extra: [("x".to_string(), nested)].into_iter().collect() }] });
    assert!(too_deep(&deep) && !too_deep(&login("fine", "pw")));
    let me = Keyring::new("alice").me();
    let (mut v, _) = Vault::create(&me, "x").unwrap();
    v.put(Hex([1; 16]), deep.clone());
    assert_eq!(v.push(&me, 0).err(), Some(Error::BadJson));
    // From the inbox: `send` would send it as it is (sections are shareable).
    let (a, b) = pair();
    let s = send(&a.me(), &a, "bob", &Content::Item(Box::new(deep)), None).unwrap();
    assert_eq!(receive(&b, &s, 0).err(), Some(Error::BadJson));
}

/// An item just under the cap stays under it when edited: the earlier version, two
/// levels deeper, is left out of its history rather than stopping the vault's pushes.
#[test]
fn editing_an_item_at_the_cap_still_pushes() {
    let mut depth = 100;
    let item = |n: usize| {
        let mut it = login("deep", "pw");
        it.extra.insert("x".into(), serde_json::from_str(&format!("{}1{}", "[".repeat(n), "]".repeat(n))).unwrap());
        it
    };
    while !too_deep(&item(depth + 1)) {
        depth += 1;
    }
    let mut it = item(depth);
    assert!(!too_deep(&it));
    it.edit(Item { password: "new".into(), ..it.clone() }, 1);
    assert!(!too_deep(&it) && it.history.is_empty() && it.password_history.len() == 1);
    let me = Keyring::new("alice").me();
    let (mut v, _) = Vault::create(&me, "x").unwrap();
    v.put(Hex([1; 16]), it);
    assert!(v.push(&me, 0).is_ok());
}

/// The cap is exactly what the device's snapshot can hold: an item at it restores,
/// one level more is too deep.
#[test]
fn the_depth_cap_is_what_a_snapshot_holds() {
    let at = |n: usize| {
        let mut it = login("deep", "pw");
        it.extra.insert("x".into(), serde_json::from_str(&format!("{}1{}", "[".repeat(n), "]".repeat(n))).unwrap());
        it
    };
    let n = (1..200).find(|&n| too_deep(&at(n))).unwrap() - 1;
    assert_eq!(json_depth(&serde_json::to_vec(&at(n)).unwrap()), MAX_DEPTH);
    let me = Keyring::new("alice").me();
    let (mut v, _) = Vault::create(&me, "x").unwrap();
    v.put(Hex([1; 16]), at(n));
    let account = Account { id: [1; 16], account_key: random_key() };
    assert!(Vault::restore(&account, v.id, &v.snapshot(&account)).is_ok());
    v.put(Hex([2; 16]), at(n + 1));
    assert!(Vault::restore(&account, v.id, &v.snapshot(&account)).is_err(), "one level more breaks the snapshot");
}

#[test]
fn new_logins_fill_only_on_their_subdomain() {
    let on = |it: &Item, page: &str| it.matches_page(page);
    let mut it = item::template("login");
    assert!(it.exact_host);
    it.urls = vec!["https://login.example.com".into()];
    assert!(on(&it, "https://login.example.com/x"));
    assert!(on(&it, "https://www.login.example.com/"));
    assert!(on(&it, "https://eu.login.example.com/"));
    assert!(!on(&it, "https://example.com/"));
    assert!(!on(&it, "https://app.example.com/"));
    assert!(!on(&it, "https://login.example.com:8443/"));
    // `www.` is the same host either way.
    let www = Item { urls: vec!["www.example.com".into()], ..it.clone() };
    assert!(on(&www, "https://example.com/") && on(&www, "https://mail.example.com/"));
    // ...but not on a public suffix, where `www.` is somebody else's site.
    for (saved, page) in [("https://github.io", "https://www.github.io/"), ("https://www.herokuapp.com", "https://herokuapp.com/")] {
        assert!(!on(&Item { urls: vec![saved.into()], ..it.clone() }, page), "{saved} on {page}");
    }
    // Unticked, the whole site.
    let site = it.edited(Item { exact_host: false, ..it.clone() });
    assert!(!site.exact_host && on(&site, "https://app.example.com/"));
    // Editing keeps what the editor says, and the history names the flip.
    let back = site.edited(it.clone());
    assert!(back.exact_host);
    assert_eq!(back.changes(&site), ["Fills only on its subdomain"]);
    // Items from before the flag stay site-wide.
    let old: Item = serde_json::from_str(r#"{"kind":"login","urls":["https://login.example.com"]}"#).unwrap();
    assert!(!old.exact_host && on(&old, "https://example.com/"));
}

mod golden;

/// A location (`place`) is an ordinary field: in the picker of what a share shows, taken out with its value for an agent
/// that sees names only, and to an app that doesn't know the type a line of text it keeps, coordinates and all.
#[test]
fn a_location_is_a_field() {
    use crate::item::{Field, Item, Section, template};
    let field = |kind: &str| Field { label: "Location".into(), kind: kind.into(), value: "Gym (52.52190, 13.41320)".into(), ..Default::default() };
    let mut it = Item { title: "Locker".into(), ..template("password") };
    it.sections = vec![Section { title: String::new(), fields: vec![field(place::KIND)] }];

    assert_eq!(it.share_parts().iter().map(|p| (p.label.as_str(), p.secret)).collect::<Vec<_>>(), [("Location", false)]);
    assert_eq!(it.shareable(), it);
    assert!(it.shareable_parts(&[]).unwrap().sections.is_empty());
    let id = crate::new_item_id();
    let copy = |level| it.child_copy(id, id, level).sections[0].fields[0].value.clone();
    assert_eq!((copy(api::Contents::Names), copy(api::Contents::Use)), (String::new(), it.sections[0].fields[0].value.clone()));
    assert_eq!(it.subtitle(), "Gym");

    // An app from before it is this one with a type it doesn't know: an edit of something else saves the field as it was.
    let mut old = it.clone();
    old.sections[0].fields[0] = field("place_of_the_future");
    let edited = old.edited(Item { title: "Locker 12".into(), ..old.clone() });
    assert_eq!((edited.title.as_str(), &edited.sections), ("Locker 12", &old.sections));
    let back: Item = serde_json::from_str(&serde_json::to_string(&edited).unwrap()).unwrap();
    assert_eq!(back.sections, old.sections);
    // And its one-line editor adds or takes nothing: no line break to lose the coordinates at.
    assert!(!place::moved("Main St 5\nBerlin", 52.5, 13.4).contains('\n'));

    // An editor's save tidies it.
    let mut next = it.clone();
    next.sections[0].fields[0].value = "geo:52.5219,13.4132".into();
    assert_eq!(it.edited(next).sections[0].fields[0].value, "52.52190, 13.41320");
}

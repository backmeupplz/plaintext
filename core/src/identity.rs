//! Identity keys and the keyring: each account's private keys plus the public
//! keys it has pinned for everyone else. Pinning is what stops a server from
//! swapping someone's key to read what you share with them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;
use x25519_dalek::StaticSecret;

use crate::Error;
use crate::api::*;
use crate::crypto::*;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Contact {
    pub sign_pk: B64,
    pub enc_pk: B64,
    pub kem_pk: B64,
    /// Confirmed out of band: by fingerprint, QR, or an invite this account sent.
    #[serde(default)]
    pub verified: bool,
}

/// The vaults to share with whoever signs up with an invite (DESIGN "Users, invites and verification"). Only our devices
/// hold the vaults' keys, so the first of them to sync after the signup shares them.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct InviteVaults {
    /// The invite's secret, kept here too: `Keyring::invites` drops it once the person is verified, which an older
    /// client may do without sharing anything.
    pub secret: B64,
    /// When this is forgotten (seconds since 1970), whatever is left in it.
    pub until: u64,
    /// What's still to share, and the vault's roster version when it was picked. One shared goes, and an empty record
    /// stays until `until`, so a device with an older copy doesn't look at it again. What keeps someone removed since
    /// from getting it back is the rosters after that version (`Vault::listed_since`), which the server can't roll back
    /// as it can the keyring.
    pub vaults: BTreeMap<Hex, (Role, u64)>,
    /// The invite was taken back (`Keyring::take_back`), so a device with an older copy drops its secret too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub taken_back: bool,
}

impl InviteVaults {
    /// What's left of an invite taken back: the same in every copy, so devices agree on it.
    fn gone(until: u64) -> InviteVaults {
        InviteVaults { secret: B64(Vec::new()), until, vaults: BTreeMap::new(), taken_back: true }
    }
}

/// Sealed with the Account Key and synced, so pins follow the user to new devices.
#[derive(Serialize, Deserialize, Clone)]
pub struct Keyring {
    pub username: String,
    /// Two independent 32-byte seeds: Ed25519 ‖ ML-DSA-65 (crypto::SignKey).
    sign_sk: B64,
    enc_sk: B64,
    /// The ML-KEM-768 seed (d ‖ z), independent of `enc_sk`.
    kem_sk: B64,
    #[serde(default)]
    pub contacts: BTreeMap<String, Contact>,
    /// Secrets of invites this account sent and nobody has used yet.
    #[serde(default)]
    pub invites: BTreeMap<Hex, B64>,
    /// By invite id: the vaults whoever signs up with it gets.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub invite_vaults: BTreeMap<Hex, InviteVaults>,
    /// The vault this account made for itself at signup: where new items go
    /// unless told otherwise (never a vault someone else shared).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_vault: Option<Hex>,
    /// For an agent: the person who made it. Pinned and verified from the start,
    /// and the only one whose vaults the agent accepts (see `Vault::apply`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// For a child agent: the person who owns its parent (`owner`), who answers its sessions' requests to open a vault
    /// that asks first (DESIGN "Agents"). Set by the parent when it makes the child.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// For an agent: an organizer (DESIGN "Agents"), set by its owner when it was made. Its own client then never
    /// returns or uses an item's contents, only its names, labels and kinds.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub organizer: bool,
    /// This account's agents that are organizers, so its apps can say so (the agent's own keyring is sealed for it).
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub organizers: std::collections::BTreeSet<String>,
    /// The newest roster version (and its hash) seen for each vault, so a new
    /// device can't be shown a vault as it was before someone was removed.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rosters: BTreeMap<Hex, (u64, B64)>,
    /// For a vault in `rosters`: the checkpoint it goes with, who created the vault
    /// and whether we were an owner then, so a device that can't open it can still
    /// tell ours from others' (`Vault::apply`). Kept apart from `rosters` so older
    /// clients still read the keyring.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub creators: BTreeMap<Hex, ((u64, B64), String, bool)>,
    /// Set when the person deletes the Account vault, which recorded it until then: the first key epoch of the vault
    /// made at signup whose key never sealed the account's login (DESIGN "The account's own login").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub personal_epoch: Option<u64>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Drop for Keyring {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.sign_sk.0.zeroize();
        self.enc_sk.0.zeroize();
        self.kem_sk.0.zeroize();
    }
}

/// The unlocked keys of the signed-in account.
pub struct Me {
    pub username: String,
    pub sign: SignKey,
    pub enc: StaticSecret,
    pub kem: KemKey,
}

impl Me {
    pub fn sign_pk(&self) -> B64 {
        B64(self.sign.public())
    }
    pub fn enc_pk(&self) -> B64 {
        B64(x25519_dalek::PublicKey::from(&self.enc).as_bytes().to_vec())
    }
    pub fn kem_pk(&self) -> B64 {
        B64(kem_pk(&self.kem))
    }
    pub fn member(&self, role: Role) -> Member {
        Member { username: self.username.clone(), sign_pk: self.sign_pk(), enc_pk: self.enc_pk(), kem_pk: self.kem_pk(), role, expires: None, policy: None }
    }
    pub fn fingerprint(&self) -> String {
        fingerprint(&self.username, &self.sign_pk().0, &self.enc_pk().0, &self.kem_pk().0)
    }

    pub fn sign_doc<T: Serialize>(&self, domain: &str, v: &T) -> Signed {
        let body = serde_json::to_vec(v).expect("serializable");
        let sig = sign(&self.sign, domain, &body);
        Signed { body: B64(body), signer: self.username.clone(), sig: B64(sig) }
    }
}

/// Check `s` is signed by `sign_pk` and parse its body.
pub fn verify_doc<T: DeserializeOwned>(s: &Signed, domain: &str, sign_pk: &[u8]) -> Result<T, Error> {
    verify(sign_pk, domain, &s.body.0, &s.sig.0)?;
    serde_json::from_slice(&s.body.0).map_err(|_| Error::BadJson)
}

pub fn valid_username(u: &str) -> bool {
    (2..=32).contains(&u.len())
        && u.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
        && u.as_bytes()[0].is_ascii_alphanumeric()
}

impl Keyring {
    pub fn new(username: &str) -> Keyring {
        Keyring {
            username: username.into(),
            sign_sk: B64(random::<64>().to_vec()),
            enc_sk: B64(random::<32>().to_vec()),
            kem_sk: B64(random::<64>().to_vec()),
            contacts: BTreeMap::new(),
            invites: BTreeMap::new(),
            invite_vaults: BTreeMap::new(),
            default_vault: None,
            owner: None,
            person: None,
            organizer: false,
            organizers: Default::default(),
            rosters: BTreeMap::new(),
            creators: BTreeMap::new(),
            personal_epoch: None,
            extra: Default::default(),
        }
    }

    /// For an agent: who answers its sessions' requests, its owner or, for a child agent, the person who owns its
    /// parent.
    pub fn approver(&self) -> Option<&str> {
        self.person.as_deref().or(self.owner.as_deref())
    }

    pub fn me(&self) -> Me {
        let s = zeroize::Zeroizing::<[u8; 64]>::new(self.sign_sk.0.as_slice().try_into().expect("64-byte seeds"));
        let e: [u8; 32] = self.enc_sk.0.as_slice().try_into().expect("32-byte key");
        let k = zeroize::Zeroizing::<[u8; 64]>::new(self.kem_sk.0.as_slice().try_into().expect("64-byte seed"));
        Me { username: self.username.clone(), sign: SignKey::new(s[..32].try_into().expect("32 bytes"), s[32..].try_into().expect("32 bytes")), enc: StaticSecret::from(e), kem: kem_key(&k) }
    }

    pub fn seal(&self, account: &crate::Account) -> Vec<u8> {
        crate::seal_json(&account.account_key, &ad("keyring", &[&account.id]), self)
    }

    pub fn open(account: &crate::Account, blob: &[u8]) -> Result<Keyring, Error> {
        let raw = open(&account.account_key, &ad("keyring", &[&account.id]), blob)?;
        let k: Keyring = serde_json::from_slice(&raw).map_err(|_| Error::BadJson)?;
        // Checked here so `me` can't panic, such as on a keyring from before hybrid signing keys (32-byte `sign_sk`).
        if k.sign_sk.0.len() != 64 || k.enc_sk.0.len() != 32 || k.kem_sk.0.len() != 64 {
            return Err(Error::BadJson);
        }
        Ok(k)
    }

    /// This account's self-signed public identity.
    pub fn identity(&self, kind: Kind, owner: Option<String>) -> Signed {
        let me = self.me();
        me.sign_doc("identity", &Identity { username: me.username.clone(), kind, owner, sign_pk: me.sign_pk(), enc_pk: me.enc_pk(), kem_pk: me.kem_pk() })
    }

    /// The pinned signing key for `username` (ourselves included).
    pub fn sign_pk(&self, username: &str) -> Option<Vec<u8>> {
        if username == self.username {
            return Some(self.me().sign_pk().0);
        }
        self.contacts.get(username).map(|c| c.sign_pk.0.clone())
    }

    /// Whether these are the keys pinned for `username` (ourselves included): true if so, false if nobody is pinned
    /// under that name and they're well formed, `KeyChanged` if other keys are pinned.
    pub fn check_pin(&self, username: &str, sign_pk: &B64, enc_pk: &B64, kem_pk: &B64) -> Result<bool, Error> {
        if username == self.username {
            let me = self.me();
            return if me.sign_pk() == *sign_pk && me.enc_pk() == *enc_pk && me.kem_pk() == *kem_pk { Ok(true) } else { Err(Error::KeyChanged(username.into())) };
        }
        match self.contacts.get(username) {
            Some(c) if c.sign_pk == *sign_pk && c.enc_pk == *enc_pk && c.kem_pk == *kem_pk => Ok(true),
            Some(_) => Err(Error::KeyChanged(username.into())),
            // A roster's members aren't self-signed identities, so their sealing keys are checked here (a rotation
            // wraps to them). Not the signing key: `grant` never checked it, so an honest owner's roster may list one
            // a hostile owner made up, and nothing can verify with such a key anyway.
            None if enc_pk.0.len() != 32 || !valid_kem_pk(&kem_pk.0) => Err(Error::BadJson),
            None => Ok(false),
        }
    }

    /// Pin a user's keys on first sight; refuse if they differ from the pinned ones.
    /// Returns true if the keyring changed (the caller then syncs it).
    pub fn pin(&mut self, username: &str, sign_pk: &B64, enc_pk: &B64, kem_pk: &B64) -> Result<bool, Error> {
        if self.check_pin(username, sign_pk, enc_pk, kem_pk)? {
            return Ok(false);
        }
        self.contacts.insert(username.into(), Contact { sign_pk: sign_pk.clone(), enc_pk: enc_pk.clone(), kem_pk: kem_pk.clone(), verified: false });
        Ok(true)
    }

    /// Check a user's self-signed identity and pin it.
    pub fn pin_identity(&mut self, signed: &Signed) -> Result<Identity, Error> {
        let id = check_identity(signed)?;
        self.pin(&id.username, &id.sign_pk, &id.enc_pk, &id.kem_pk)?;
        Ok(id)
    }

    /// Replace whatever is pinned for this user with `signed`, marked verified.
    /// Only for keys confirmed out of band (a fingerprint compared in person, an
    /// invite proof): it overrides the refusal that protects every other path.
    pub fn repin_verified(&mut self, signed: &Signed) -> Result<Identity, Error> {
        let id = check_identity(signed)?;
        if id.username == self.username {
            return Err(Error::KeyChanged(id.username));
        }
        self.contacts.insert(id.username.clone(), Contact { sign_pk: id.sign_pk.clone(), enc_pk: id.enc_pk.clone(), kem_pk: id.kem_pk.clone(), verified: true });
        Ok(id)
    }

    /// Fold another copy of this keyring (the server's) into this one, which wins:
    /// pins are only ever added, a pin this copy holds is never replaced, and
    /// verification marks carry over only for identical keys. Returns true if
    /// the result differs from `other` (so it should be uploaded).
    pub fn merge_from(&mut self, other: &Keyring) -> bool {
        for (name, c) in &other.contacts {
            let mine = self.contacts.entry(name.clone()).or_insert_with(|| c.clone());
            if mine.sign_pk == c.sign_pk && mine.enc_pk == c.enc_pk && mine.kem_pk == c.kem_pk {
                mine.verified |= c.verified;
            }
        }
        for (id, s) in &other.invites {
            self.invites.entry(*id).or_insert_with(|| s.clone());
        }
        for (id, v) in &other.invite_vaults {
            // Whatever either copy has shared is done.
            let mine = self.invite_vaults.entry(*id).or_insert_with(|| v.clone());
            mine.vaults.retain(|vault, _| v.vaults.contains_key(vault));
            // An empty secret says the same: an older client writes the record back without the mark.
            if [&*mine, v].iter().any(|r| r.taken_back || r.secret.0.is_empty()) {
                *mine = InviteVaults::gone(mine.until.max(v.until));
            }
        }
        self.invites.retain(|id, _| !self.invite_vaults.get(id).is_some_and(|v| v.taken_back));
        if self.default_vault.is_none() {
            self.default_vault = other.default_vault;
        }
        if self.owner.is_none() {
            self.owner.clone_from(&other.owner);
        }
        if self.person.is_none() {
            self.person.clone_from(&other.person);
        }
        self.organizer |= other.organizer;
        self.organizers.extend(other.organizers.iter().cloned());
        for (id, (v, h)) in &other.rosters {
            if self.rosters.get(id).is_none_or(|(mine, _)| v > mine) {
                self.rosters.insert(*id, (*v, h.clone()));
            }
        }
        // A vault's creator never changes, so a record naming another comes from a
        // forged chain: keep ours, which then matches no checkpoint, or no record.
        for (id, c) in &other.creators {
            if self.creators.get(id).is_none_or(|mine| c.0.0 > mine.0.0 && c.1 == mine.1) {
                self.creators.insert(*id, c.clone());
            }
        }
        self.personal_epoch = self.personal_epoch.max(other.personal_epoch);
        self.contacts != other.contacts
            || self.invites != other.invites
            || self.invite_vaults != other.invite_vaults
            || self.default_vault != other.default_vault
            || self.owner != other.owner
            || self.person != other.person
            || self.organizer != other.organizer
            || self.organizers != other.organizers
            || self.rosters != other.rosters
            || self.creators != other.creators
            || self.personal_epoch != other.personal_epoch
    }

    pub fn mark_verified(&mut self, username: &str) -> bool {
        self.contacts.get_mut(username).map(|c| !std::mem::replace(&mut c.verified, true)).unwrap_or(false)
    }

    /// Make an invite: the server gets the id; the code carries id, secret, and
    /// our username and fingerprint, so each side verifies the other on signup.
    pub fn new_invite(&mut self) -> (Hex, String) {
        let id = Hex(random());
        let secret: [u8; 16] = random();
        self.invites.insert(id, B64(secret.to_vec()));
        (id, self.invite_code(&id).expect("just made"))
    }

    /// The code of an invite of ours nobody has used (`new_invite`), if its secret is here.
    pub fn invite_code(&self, id: &Hex) -> Option<String> {
        let secret = self.invites.get(id)?;
        Some(format!("{id}.{}.{}.{}", hex::encode(&secret.0), self.username, self.me().fingerprint().replace(' ', "")))
    }

    /// An invite of ours was taken back: its secret goes, so whoever still has the code is verified by no device of
    /// ours, and nothing is shared for it. The record stays until `until`, for devices with an older copy.
    pub fn take_back(&mut self, id: &Hex, until: u64) {
        self.invites.remove(id);
        self.invite_vaults.insert(*id, InviteVaults::gone(until));
    }

    /// Mark users who signed up with one of our invites as verified, using the
    /// proof only the invite link's holder could make. Returns who was verified,
    /// and the names where the proof checks out but different keys are already
    /// pinned. Neither side wins those silently: a first-use pin is the server's
    /// word, and an invite proof only shows that someone holding the code made
    /// that identity, not that the name is theirs (the server lists the names).
    /// The user settles it by comparing fingerprints; the invite stays until then.
    pub fn verify_invitees(&mut self, users: &[UserInfo]) -> (Vec<String>, Vec<String>) {
        let (mut done, mut conflicts) = (Vec::new(), Vec::new());
        for u in users {
            let Some(inv) = &u.invite else { continue };
            let Some(secret) = self.invites.get(&inv.id) else { continue };
            if !hmac_ok(&secret.0, &u.identity.body.0, &inv.proof.0) {
                continue;
            }
            match self.pin_identity(&u.identity) {
                Ok(_) => {
                    self.mark_verified(&u.identity.signer);
                    self.invites.remove(&inv.id);
                    done.push(u.identity.signer.clone());
                }
                Err(Error::KeyChanged(name)) => conflicts.push(name),
                Err(_) => {}
            }
        }
        (done, conflicts)
    }

    /// What's still to share with people who signed up with our invites: `(invite, username, vault, role, roster
    /// version)`. Only with
    /// someone whose proof checks out and who is verified under those very keys, so the server can't name anyone else.
    pub fn invitees_vaults(&self, users: &[UserInfo]) -> Vec<(Hex, String, Hex, Role, u64)> {
        let mut out = Vec::new();
        for u in users.iter().filter(|u| !u.disabled) {
            let Some((inv, plan)) = u.invite.as_ref().and_then(|i| Some((i, self.invite_vaults.get(&i.id)?))) else { continue };
            if plan.vaults.is_empty() || !hmac_ok(&plan.secret.0, &u.identity.body.0, &inv.proof.0) {
                continue;
            }
            let Ok(id) = check_identity(&u.identity) else { continue };
            if self.contacts.get(&id.username).is_some_and(|c| c.verified && (&c.sign_pk, &c.enc_pk, &c.kem_pk) == (&id.sign_pk, &id.enc_pk, &id.kem_pk)) {
                out.extend(plan.vaults.iter().map(|(vault, (role, since))| (inv.id, id.username.clone(), *vault, *role, *since)));
            }
        }
        out
    }
}

/// A self-signed identity, checked: signed by its own key, under its own name.
pub fn check_identity(signed: &Signed) -> Result<Identity, Error> {
    let unverified: Identity = serde_json::from_slice(&signed.body.0).map_err(|_| Error::BadJson)?;
    let id: Identity = verify_doc(signed, "identity", &unverified.sign_pk.0)?;
    if signed.signer != id.username || !valid_keys(&id.sign_pk.0, &id.enc_pk.0, &id.kem_pk.0) {
        return Err(Error::BadSignature);
    }
    Ok(id)
}

/// Who sent an invite code and their fingerprint, if the code carries them.
pub fn invite_sender(code: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = code.trim().split('.').collect();
    // Usernames may contain dots: the fingerprint is last, the username in between.
    (parts.len() >= 4).then(|| (parts[2..parts.len() - 1].join("."), parts[parts.len() - 1].to_string()))
}

/// Parse an invite code (`<id>.<secret>[.<inviter>.<fingerprint>]`) into what signup sends.
pub fn invite_proof(code: &str, identity: &Signed) -> Result<InviteProof, Error> {
    let mut parts = code.trim().split('.');
    let (Some(id), Some(secret)) = (parts.next(), parts.next()) else { return Err(Error::BadInvite) };
    let id: Hex = id.parse().map_err(|_| Error::BadInvite)?;
    let secret = hex::decode(secret).map_err(|_| Error::BadInvite)?;
    Ok(InviteProof { id, proof: B64(hmac(&secret, &identity.body.0).to_vec()) })
}

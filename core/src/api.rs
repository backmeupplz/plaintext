//! Wire types shared by the server and every client. Ids are hex, blobs base64.
//! Anything signed travels as `Signed { body, signer, sig }`: the exact bytes that
//! were signed, so nobody has to agree on a JSON canonical form.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::crypto::Id;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Hex(pub Id);

impl Serialize for Hex {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(self.0))
    }
}
impl<'de> Deserialize<'de> for Hex {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        let mut id = [0u8; 16];
        hex::decode_to_slice(&s, &mut id).map_err(serde::de::Error::custom)?;
        Ok(Hex(id))
    }
}
impl std::fmt::Display for Hex {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}
impl std::str::FromStr for Hex {
    type Err = hex::FromHexError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut id = [0u8; 16];
        hex::decode_to_slice(s, &mut id)?;
        Ok(Hex(id))
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct B64(pub Vec<u8>);

impl Serialize for B64 {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(&self.0))
    }
}
impl<'de> Deserialize<'de> for B64 {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        STANDARD.decode(s).map(B64).map_err(serde::de::Error::custom)
    }
}

/// A signed document: `sig` signs `plaintext/v1/<domain> ‖ body` with `signer`'s identity key.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Signed {
    pub body: B64,
    pub signer: String,
    pub sig: B64,
}

// ---------- Identity ----------

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Human,
    Agent,
}

/// A user's public identity, self-signed (domain `identity`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Identity {
    pub username: String,
    pub kind: Kind,
    /// For agents: the human who created and controls it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub sign_pk: B64,
    pub enc_pk: B64,
    /// ML-KEM-768, sealed to together with `enc_pk` (`crypto::seal_to`).
    pub kem_pk: B64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct InviteProof {
    pub id: Hex,
    /// HMAC(invite secret, identity body): lets the inviter's devices verify the
    /// new user's keys without trusting the server.
    pub proof: B64,
}

// ---------- Vaults ----------

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Reader,
    Writer,
    Owner,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Member {
    pub username: String,
    pub sign_pk: B64,
    pub enc_pk: B64,
    pub kem_pk: B64,
    pub role: Role,
    /// Unix seconds; after this the member is treated as removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<u64>,
    /// For an agent: what it may do here beyond what its role's keys allow (DESIGN "Agents"). Signed with the rest of
    /// the roster, so its owner can change it later, which the agent's own keyring (sealed for the agent) can't do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<Policy>,
}

/// How much of an item's contents an agent's tools show it (DESIGN "Agents"), least first. A level from a later
/// version reads as the least.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "lowercase", from = "String")]
pub enum Contents {
    /// Titles, usernames, URLs, tags and field names.
    Names,
    /// Secrets go into commands, never printed or returned.
    Use,
    /// Everything, as a reader.
    #[default]
    See,
}

impl Contents {
    /// As the access summaries say it: "names only", "uses without seeing", "sees contents".
    pub fn word(self) -> &'static str {
        match self {
            Contents::Names => "names only",
            Contents::Use => "uses without seeing",
            Contents::See => "sees contents",
        }
    }
}

/// What an agent may change in a vault, least first. All but `None` need the writer role. A level from a later version
/// reads as the least.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "lowercase", from = "String")]
pub enum Changes {
    None,
    /// New items only: never change or delete one (the server checks this too).
    Add,
    Edit,
    /// Edit, and move items to Recently Deleted.
    #[default]
    Delete,
}

impl From<String> for Contents {
    fn from(s: String) -> Self {
        match s.as_str() {
            "see" => Contents::See,
            "use" => Contents::Use,
            _ => Contents::Names,
        }
    }
}

impl From<String> for Changes {
    fn from(s: String) -> Self {
        match s.as_str() {
            "delete" => Changes::Delete,
            "edit" => Changes::Edit,
            "add" => Changes::Add,
            _ => Changes::None,
        }
    }
}

/// An agent's access to one vault, on its roster entry (`Member::policy`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Policy {
    pub contents: Contents,
    pub changes: Changes,
    /// Only items with one of these tags (any case); none means every item.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Ask me first: each new session of the agent waits for its owner's approval before the server serves it this
    /// vault (DESIGN "Agents").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ask: bool,
    /// Let it compare values: with names only, its tools show a keyed fingerprint of each value (`Vault::fingerprint`),
    /// so it can tell which items share one (DESIGN "Agents"). Read as off with more than names only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub compare: bool,
}

impl Policy {
    /// The role its keys need: a reader holds the key but can't write.
    pub fn role(&self) -> Role {
        if self.changes == Changes::None { Role::Reader } else { Role::Writer }
    }

    /// Whether an item with `tags` is within this policy's tags.
    pub fn covers(&self, tags: &[String]) -> bool {
        self.tags.is_empty() || tags.iter().any(|t| self.tags.iter().any(|p| p.eq_ignore_ascii_case(t.trim())))
    }

    /// Whether this allows nothing `was` didn't: no more contents or changes, no tag `was` lacks, still asking first
    /// and comparing values only if `was` did.
    pub fn within(&self, was: &Policy) -> bool {
        let tags = was.tags.is_empty() || (!self.tags.is_empty() && self.tags.iter().all(|t| was.covers(std::slice::from_ref(t))));
        self.contents <= was.contents && self.changes <= was.changes && tags && (self.ask || !was.ask) && (!self.compare || was.compare)
    }

    /// In the apps' words: "names only · can add".
    pub fn summary(&self) -> String {
        let c = self.contents.word();
        let w = match self.changes {
            Changes::None => "no changes",
            Changes::Add => "adds items",
            Changes::Edit => "edits",
            Changes::Delete => "edits and deletes",
        };
        let mut out = format!("{c} · {w}");
        if !self.tags.is_empty() {
            out += &format!(" · tagged {}", self.tags.join(", "));
        }
        if self.ask {
            out += " · asks you first";
        }
        if self.compare && self.contents == Contents::Names {
            out += " · compares values";
        }
        out
    }

    /// `names`, `use+add`, `see+delete+ask`, `names+delete+compare`, with `:tag1,tag2` at the end: the CLI's spelling (`--vault V:LEVEL`).
    pub fn parse(s: &str) -> Result<Policy, String> {
        let (levels, tags) = s.split_once(':').unwrap_or((s, ""));
        let mut p = Policy { contents: Contents::Names, changes: Changes::None, tags: tags.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect(), ask: false, compare: false };
        // What it may see is always said: a default would widen an agent given only "add".
        let (mut seen, mut changes) = (false, false);
        for w in levels.split('+').map(|w| w.trim().to_lowercase()) {
            match w.as_str() {
                "names" | "use" | "see" if seen => return Err("say once what it may see: names, use or see".into()),
                "names" => (p.contents, seen) = (Contents::Names, true),
                "use" => (p.contents, seen) = (Contents::Use, true),
                "see" => (p.contents, seen) = (Contents::See, true),
                "none" | "add" | "edit" | "delete" if changes => return Err("say once what it may change: none, add, edit or delete".into()),
                "none" => (p.changes, changes) = (Changes::None, true),
                "add" => (p.changes, changes) = (Changes::Add, true),
                "edit" => (p.changes, changes) = (Changes::Edit, true),
                "delete" => (p.changes, changes) = (Changes::Delete, true),
                "ask" => p.ask = true,
                "compare" => p.compare = true,
                _ => return Err(format!("{w:?} isn't an access level: names, use or see, then none, add, edit or delete, ask to approve each session first, and compare to compare values with names only (such as use+add+ask)")),
            }
        }
        if !seen {
            return Err("say what it may see: names, use or see, then what it may change, such as use+add".into());
        }
        // Where it may set a value it chose, fingerprints would let it check guesses (DESIGN "Agents").
        if p.compare && p.contents != Contents::Names {
            return Err("compare is for names only, such as names+edit+compare: where it may use or see secrets it can save a value it chose, and compare that with the others'".into());
        }
        Ok(p)
    }
}

/// Who may use a vault (domain `roster`). Each version is signed by an owner of
/// the previous version and links to it by hash.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Roster {
    pub vault_id: Hex,
    pub version: u64,
    /// SHA-256 of the previous version's signed body; empty for version 0.
    pub prev: B64,
    /// Bumped whenever the vault key is replaced (a member was removed).
    pub epoch: u64,
    /// HMAC(vault key, "plaintext/v1/key-check" ‖ vault_id ‖ epoch): proves a
    /// wrapped key handed out by the server is the owner's real key.
    pub key_check: B64,
    pub members: Vec<Member>,
}

/// The public part of a manifest (domain `manifest`): the chain links stay
/// verifiable after a key change because they're outside the encryption.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ManifestEnvelope {
    pub vault_id: Hex,
    pub counter: u64,
    pub epoch: u64,
    /// The roster version the writer acted under: their role is checked there.
    pub roster: u64,
    /// SHA-256 of the previous manifest's signed body; empty for the first.
    pub prev: B64,
    /// SHA-256 of the sealed `{meta, items: {id → hash}}`, which travels beside the
    /// envelope (`VaultPut::sealed`, `VaultResponse::sealed`): the server keeps it
    /// only for the latest manifest, so the history it keeps stays small.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed_hash: Option<B64>,
    /// Manifests from before `sealed_hash` carry the sealed part itself. Still read,
    /// never written (the server refuses new ones).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed: Option<B64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct WrappedKey {
    pub username: String,
    pub epoch: u64,
    pub key: B64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NewVault {
    pub roster: Signed,
    pub keys: Vec<WrappedKey>,
    pub manifest: Signed,
    /// The first manifest's sealed part (`ManifestEnvelope::sealed_hash`).
    #[serde(default)]
    pub sealed: B64,
    /// For a child agent's vault, made by its parent: the vaults its copies come from (DESIGN "Agents").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Hex>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ItemBlob {
    pub id: Hex,
    pub blob: B64,
}

/// `GET /v1/vaults/{id}?since=N&roster=V`, in pages (see `more`).
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct VaultResponse {
    pub counter: u64,
    /// Every manifest after `since`, oldest first.
    pub manifests: Vec<Signed>,
    /// Every roster version after `roster` (all of them when `roster` is absent), oldest first.
    pub rosters: Vec<Signed>,
    /// This user's wrapped key for the current epoch.
    pub key: Option<B64>,
    /// Items written after `since` (all items when the epoch changed since then).
    pub items: Vec<ItemBlob>,
    /// Members of the current roster whose accounts were deleted. The server no
    /// longer serves them; an owner's device removes them for real (new key).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<String>,
    /// Expired members whose removal would move the vault onto the caller's
    /// account, which has no room for it (507). An owner's device leaves them out
    /// when it removes expired members.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep: Vec<String>,
    /// The rest comes in further pages: rosters, then manifests, then items (by
    /// id), each in order. The client asks again with `roster`, `from` and `after`
    /// set to the last of each it has, and `at` to this page's counter (409 once
    /// the vault moved on: start over), and applies all pages as one response.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
    /// The sealed part of the latest manifest, in the page that carries it
    /// (`ManifestEnvelope::sealed_hash`; none for an older manifest, which holds its own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed: Option<B64>,
}

/// `PUT /v1/vaults/{id}`: applied only if the server is still at `expected_counter`.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct VaultPut {
    pub expected_counter: u64,
    pub manifest: Signed,
    /// The manifest's sealed part (`ManifestEnvelope::sealed_hash`).
    #[serde(default)]
    pub sealed: B64,
    pub upserts: Vec<ItemBlob>,
    pub deletes: Vec<Hex>,
    /// Item blobs sent ahead with `POST /v1/vaults/{id}/stage`, committed with this push.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged: Option<Staged>,
}

/// The `count` item blobs this member staged under `id`; the push fails (409) if
/// the server doesn't hold exactly that many.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Staged {
    pub id: Hex,
    pub count: u64,
}

/// `POST /v1/vaults/{id}/leave`, signed (domain `leave`) by the member leaving.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LeaveVault {
    pub vault_id: Hex,
    /// Unix milliseconds; the server takes it within ±120 s.
    pub ts: u64,
    /// Delete the vault for everyone if none of the others has room for it, rather
    /// than be refused as its creator (409): the leaver's device can't open it, so
    /// can't make room in it or remove the others (DESIGN "Leaving").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub delete: bool,
}

/// `POST /v1/vaults/{id}/stage`: part of the items of a push (or a key rotation)
/// too big for one request. The server holds them, uncommitted, until the push
/// that names `stage`, or a day after the first part. Staging under a new id drops
/// what the member staged before in that vault, and so does a refused part or push.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct StageRequest {
    pub stage: Hex,
    pub upserts: Vec<ItemBlob>,
}

/// `POST /v1/vaults/{id}/roster`: a new roster version, plus keys for new members.
/// With `rotation`, the vault key changes and every item is re-sealed.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RosterUpdate {
    pub roster: Signed,
    pub keys: Vec<WrappedKey>,
    pub rotation: Option<VaultPut>,
}

// ---------- Account ----------

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SignupRequest {
    pub account_id: Hex,
    /// Ed25519 login public key derived from (password, Secret Key) or the agent key.
    pub auth_key: B64,
    /// Account Key sealed with the Account Unlock Key.
    pub account_key: B64,
    pub identity: Signed,
    /// Private keys and pinned contacts, sealed with the Account Key.
    pub keyring: B64,
    /// Humans get a personal vault at signup; agents get none.
    pub vault: Option<NewVault>,
    pub invite: Option<InviteProof>,
    /// For the first account on a server started with PLAINTEXT_SETUP_CODE.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LoginRequest {
    pub account_id: Hex,
    /// Unix milliseconds. Must be newer than the account's last login (no replay).
    pub ts: u64,
    pub sig: B64,
    pub device: String,
    /// Seconds the session should last, at most the server's limit (30 days).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl: Option<u64>,
    /// The client can finish a sign-in with a security key (`LoginResponse::key`).
    /// Without it, an account that needs one is refused with a message saying so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keys: bool,
    /// This device's `LoginResponse::trust` from an earlier sign-in with a security
    /// key: it isn't asked for one again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LoginResponse {
    /// Empty when `key` is set.
    #[serde(default)]
    pub token: String,
    /// The account needs a security key: finish with `POST /v1/login/finish`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<KeyNeeded>,
    /// After a sign-in with a security key or a recovery code: send it with later
    /// logins from this device (`LoginRequest::trust`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<String>,
}

// ---------- Security keys for sign-in (DESIGN "Signing in with a security key") ----------

/// A login whose account needs a security key, waiting to be finished.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct KeyNeeded {
    /// Finishes the sign-in. Only the client that signed the login gets it.
    pub pending: String,
    /// The WebAuthn challenge. Its hex names the approval page, `/v1/login/key#<hex>`.
    pub challenge: B64,
    pub keys: Vec<KeyCred>,
    /// The account refuses the approval page (`SigninKeyAction::DirectOnly`): only the
    /// key asked by this device, or a recovery code, finishes the sign-in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub direct_only: bool,
}

/// A security key's credential and the relying party (a host of the server) it was made for.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct KeyCred {
    pub id: B64,
    pub rp_id: String,
}

/// A WebAuthn assertion, as a browser or a CTAP client returns it.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Assertion {
    /// The credential id.
    pub id: B64,
    /// clientDataJSON
    pub client_data: B64,
    pub auth_data: B64,
    pub signature: B64,
}

/// `POST /v1/login/finish`: an assertion, a recovery code, or neither once the
/// approval page has taken the assertion.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LoginFinish {
    pub pending: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assertion: Option<Assertion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<String>,
}

/// `GET /v1/login/approve/{challenge}`: what the approval page shows and asks the key for.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Approval {
    pub username: String,
    pub device: String,
    pub keys: Vec<KeyCred>,
    /// The address the sign-in was started from, and when (unix seconds).
    #[serde(default)]
    pub ip: String,
    #[serde(default)]
    pub started: u64,
    /// The page's own address, when it's on another network than `ip`.
    #[serde(default)]
    pub yours: Option<String>,
}

/// `POST /v1/account/signin-keys`, signed by the login key over
/// `crypto::signin_keys_message`, so only the password changes them.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SigninKeysChange {
    pub ts: u64,
    /// A `SigninKeyAction` as JSON: the exact bytes signed.
    pub action: B64,
    pub sig: B64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum SigninKeyAction {
    /// `registration` is the new credential's authenticatorData; `proof` an
    /// assertion by it over `crypto::signin_key_add_challenge`. `trust`: the
    /// device's current trusted-device token, which the new one replaces.
    Add {
        name: String,
        rp_id: String,
        registration: B64,
        proof: Assertion,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trust: Option<String>,
    },
    Remove { id: B64 },
    /// New recovery codes, replacing the old ones.
    Codes,
    /// Refuse the approval page: only a key asked by the device signing in (or a
    /// recovery code) finishes a sign-in (DESIGN "Approving someone else's sign-in").
    DirectOnly { on: bool },
}

/// `GET /v1/account/signin-keys`. Any key listed means sign-in needs one.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SigninKeys {
    pub keys: Vec<SigninKey>,
    pub codes_left: u32,
    /// `SigninKeyAction::DirectOnly` is on.
    #[serde(default)]
    pub direct_only: bool,
    /// This session may change the keys: the account has none yet, or the key itself or a recovery code
    /// let it in, not the approval page. An older server doesn't say: assume so, and it refuses if not.
    #[serde(default = "yes")]
    pub let_in: bool,
}

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SigninKey {
    pub id: B64,
    pub name: String,
    pub rp_id: String,
    pub added: u64,
}

/// The answer to a `SigninKeysChange`: new recovery codes (adding the first key,
/// or `Codes`), shown once; otherwise none.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct RecoveryCodes {
    pub codes: Vec<String>,
    /// Adding a key: a token that spares the device that added it the key at
    /// sign-in, as after a sign-in with it (`LoginResponse::trust`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<String>,
}

/// An account's plan on a hosted server (DESIGN "Plans"), which its admin or its
/// billing sets. An account without one gets the server's quota for good.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Plan {
    /// What the apps call it ("trial", "personal").
    pub name: String,
    /// Bytes it may store (`None`: the server's quota).
    #[serde(default)]
    pub quota: Option<u64>,
    /// When it lapses, in seconds since 1970 (`None`: never). From then on the
    /// account is read-only: reading, exporting and deleting items for good still work.
    #[serde(default)]
    pub until: Option<u64>,
}

impl Plan {
    /// Whether it has lapsed by `now` (seconds since 1970), so the account is read-only.
    pub fn lapsed(&self, now: u64) -> bool {
        self.until.is_some_and(|u| u <= now)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AccountResponse {
    pub username: String,
    pub admin: bool,
    pub account_key: B64,
    pub keyring: B64,
    pub keyring_counter: u64,
    pub vaults: Vec<Hex>,
    /// Child agents' vaults this account is an owner of, as a parent agent or as the person who owns the parent
    /// (DESIGN "Agents"). Kept out of `vaults` so no app lists them; only the copy refresh and the Agents page use them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub child_vaults: Vec<Hex>,
    /// The server holds a parent agent's sessions out of its child vaults until they're let into every vault where it
    /// asks first (DESIGN "Agents"), so the person's apps may keep copies current for a child that asks too. Left out by
    /// servers from before that.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub parents_ask: bool,
    /// Storage this account may use, in bytes (`None`: unlimited): its plan's, or
    /// the server's.
    #[serde(default)]
    pub quota: Option<u64>,
    /// Its plan on a hosted server, if it has one.
    #[serde(default)]
    pub plan: Option<Plan>,
    /// The server has plans, so other accounts' storage may be limited even when
    /// this one's isn't (`limited`). Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plans: bool,
    /// Where this account can pay for a plan, while it's on a trial or its plan
    /// has lapsed: the server's checkout page, naming this account (DESIGN "Plans").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout: Option<String>,
    /// Its plan has lapsed, by the server's clock, so the account is read-only
    /// (DESIGN "Plans"). Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lapsed: bool,
    /// Where the subscription paying for the plan was bought: "stripe", "play" or
    /// "apple" (DESIGN "Plans"). An app sells no second one, and offers `manage`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billed: Option<String>,
    /// Where the person manages (cancels, changes) that subscription: Stripe's
    /// customer portal, Google Play's or the App Store's subscriptions page.
    /// Open it only if `manage_page` says it's one of those.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manage: Option<String>,
    /// The Google Play and App Store subscription products an app may sell this
    /// account now, as for `checkout` (empty: none, or this server doesn't sell there).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub play: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apple: Vec<String>,
    /// Bytes counted against the quota: the vaults in `paid` and the share links and
    /// messages this account and its agents sent (DESIGN "Servers and accounts").
    #[serde(default)]
    pub usage: u64,
    /// Every vault that counts against this account (`usage`): the ones it created,
    /// and ones that moved to it from someone else (DESIGN "Servers and accounts"),
    /// including ones it isn't a current member of (only an agent of its is, or its
    /// membership expired).
    /// `POST /v1/vaults/{id}/leave` takes it and its agents out of any of them.
    #[serde(default)]
    pub paid: Vec<Hex>,
    /// A notice from the server's operator this account hasn't dismissed yet, such
    /// as an announced change to the server's terms (DESIGN "Plans"). Only people get one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<Notice>,
    /// The teams inviting this account (`TeamView::invites`), here too so every sync brings them to its Inbox.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub team_invites: Vec<TeamInvite>,
}

/// A notice from the server's operator (`AccountResponse::notice`). The server is
/// untrusted, so apps say it's from the server, show `text` as plain text and open
/// only an `https://` `url`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Notice {
    /// Changes whenever the text does. `POST /v1/account/notice` with it dismisses the notice.
    pub id: String,
    pub text: String,
    /// Where to read more (the terms, say).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// An `https://` address every app reads the same way, so the host its button names is
/// the one it opens: printable ASCII that needs no escaping, no `\` or `@` (a user
/// part, or a host that parsers split differently), and a host of letters, digits,
/// dots and hyphens, with a port (1 to 65535) maybe.
pub fn notice_link_ok(u: &str) -> bool {
    let Some(rest) = u.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let name = host.split_once(':').map_or(host, |(h, port)| if port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p > 0) { h } else { "" });
    !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && u.bytes().all(|b| b.is_ascii_graphic() && !b"\\@<>\"^`{|}".contains(&b))
}

/// Whether a checkout link is a Stripe Checkout or Payment Link page. Any server can send one,
/// and the apps show it as "Subscribe at <host>", so only Stripe's own hosts get the button.
/// The whole URL must be plain, so the apps' own URL parsers see the same host.
// ponytail: Stripe's hosts only; a custom Payment Link domain goes in this list.
pub fn stripe_page(url: &str) -> bool {
    let host = url.strip_prefix("https://").and_then(|r| r.split(['/', '?', '#']).next());
    matches!(host, Some("buy.stripe.com" | "checkout.stripe.com")) && !url.chars().any(|c| c == '\\' || c == '@' || c.is_whitespace() || c.is_control())
}

/// Whether a `manage` link is Stripe's customer portal or Google Play's or the App
/// Store's subscriptions page, on exactly that host and plain, as for `stripe_page`.
pub fn manage_page(url: &str) -> bool {
    // Stripe's portal on any path; the stores' subscriptions pages only, not any listing a server names.
    let rest = url.strip_prefix("https://").unwrap_or_default();
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    let ok = rest.split(['/', '?', '#']).next() == Some("billing.stripe.com")
        || path == "play.google.com/store/account/subscriptions"
        || path == "apps.apple.com/account/subscriptions";
    ok && !url.chars().any(|c| c == '\\' || c == '@' || c.is_whitespace() || c.is_control())
}

/// The `appAccountToken` an App Store purchase for account `id` carries, so the
/// server knows whom it pays for: the id itself, written as a UUID.
pub fn app_account_token(id: &crate::crypto::Id) -> String {
    let h = hex::encode(id);
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// `POST /v1/billing/play`: a Google Play subscription bought with the
/// account id (hex) as its `obfuscatedAccountId`.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PlayPurchase {
    /// The purchase's `purchaseToken`.
    pub token: String,
}

/// `POST /v1/billing/apple`: an App Store subscription bought with
/// `app_account_token` as its `appAccountToken`.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ApplePurchase {
    /// The transaction's JWS (StoreKit 2's `jwsRepresentation`).
    pub transaction: String,
}

/// `POST /v1/account/notice`: the person has read this notice, so it isn't shown again.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NoticeSeen {
    pub id: String,
}

impl AccountResponse {
    /// Whether this server limits storage, so a vault handed on needs room
    /// (DESIGN "Leaving"). Servers from before plans send only `quota`.
    pub fn limited(&self) -> bool {
        self.quota.is_some() || self.plans
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct KeyringPut {
    pub expected_counter: u64,
    pub keyring: B64,
    /// The keyring this replaces didn't open (a stolen session's bytes): the server keeps the copy it kept before
    /// instead (`GET /v1/account/keyring/previous`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_previous: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PasswordChange {
    pub ts: u64,
    pub auth_key: B64,
    pub account_key: B64,
    /// Signed by the current login key over `password_change_message`.
    pub sig: B64,
}

/// `DELETE /v1/account`, signed by the login key over `account_delete_message`, and
/// `DELETE /v1/users/{name}`, signed by the admin's over `user_delete_message`.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AccountDelete {
    pub ts: u64,
    pub sig: B64,
    /// Vaults to delete for everyone if none of the others has room for them, as
    /// with `LeaveVault::delete`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delete: Vec<Hex>,
}

/// A session of one of your agents waiting for you to let it into a vault it asks you first for (DESIGN "Agents"):
/// `GET /v1/approvals`, answered with `POST /v1/approvals/{id}` (`ApprovalAnswer`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SessionApproval {
    pub id: Hex,
    pub agent: String,
    pub vault: Hex,
    /// When it asked (Unix seconds).
    pub asked: u64,
    /// The session's code (`session_code`), which the agent shows where it waits, so the owner allows the one they
    /// started and not another sign-in with the same key.
    #[serde(default)]
    pub session: String,
}

/// A session's short code, from its token: the server's `sessions.token_hash` is `sha256(token)`.
pub fn session_code(token_hash: &[u8]) -> String {
    hex::encode_upper(&token_hash[..3.min(token_hash.len())])
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ApprovalAnswer {
    pub allow: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DeviceSession {
    pub id: String,
    pub device: String,
    pub created: u64,
    pub current: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UserInfo {
    pub identity: Signed,
    pub admin: bool,
    pub disabled: bool,
    pub invite: Option<InviteProof>,
}

/// `GET /v1/info`, unauthenticated: what an app needs before showing the signup form.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ServerInfo {
    pub version: String,
    /// Anyone may sign up (`true`), or only with an invite.
    pub open: bool,
    /// No accounts yet and the first one needs the setup code.
    pub setup: bool,
    /// No accounts yet: whoever signs up next becomes the admin, with no invite.
    #[serde(default)]
    pub first: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NewInvite {
    pub id: Hex,
    /// Also invite whoever signs up with it to the inviter's team, which they own (DESIGN "Teams").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub team: bool,
}

/// `GET /v1/invites`: an invite the caller made that nobody has used and that hasn't expired.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct OpenInvite {
    pub id: Hex,
    /// Seconds since 1970.
    pub expires: u64,
    /// It also invites to the caller's team (`NewInvite::team`), which they still own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub team: bool,
}

// ---------- Teams (DESIGN "Teams") ----------

/// `GET /v1/team`: the caller's team, if any, and the teams inviting them.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct TeamView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<Team>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invites: Vec<TeamInvite>,
}

/// A team as its members see it; `members`, `invited`, `checkout` and `manage` only
/// for its owner. `name` is the server's word: show it as plain text (`safe_text`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Team {
    pub id: Hex,
    pub name: String,
    pub owner: String,
    /// Members it has paid for, the owner's seat included (0 before it pays).
    pub seats: u32,
    /// Seats the owner asked for: what `checkout` sells. People may join only
    /// up to `seats`, so these open once they're paid for.
    #[serde(default)]
    pub asked: u32,
    /// How far its payments reach (seconds since 1970; `None`: it has never paid).
    /// Its members keep its cover for as long again as it covered them, up to 30 days more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
    /// It pays now, by the server's clock.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paid: bool,
    /// The caller bought its subscription: a seat change charges or credits their card
    /// (anyone else's changes only `asked`), and leaving cancels it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bought: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<TeamMember>,
    /// People invited and not yet joined.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invited: Vec<String>,
    /// Unused invite codes that also invite to the team (`OpenInvite::team`): whoever signs up with one is after a seat too.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub links: u32,
    /// Where the owner pays for `seats` seats: a Stripe Checkout Session, offered
    /// where an app may offer `AccountResponse::checkout`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout: Option<String>,
    /// Stripe's customer portal, for the owner who bought the subscription.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manage: Option<String>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TeamMember {
    pub username: String,
    /// When they joined (seconds since 1970).
    pub joined: u64,
    /// Their last sign-in, by their device's clock (ms since 1970; 0: never).
    pub last_active: u64,
    /// The team pays for them: they're within its seats (the owner first, then by joining).
    pub covered: bool,
}

/// A team inviting the caller: its name (plain text, `safe_text`) and owner.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TeamInvite {
    pub team: Hex,
    pub name: String,
    pub owner: String,
}

/// `POST /v1/team`.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NewTeam {
    pub name: String,
    pub seats: u32,
}

/// `POST /v1/team/join`, `/v1/team/decline`.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TeamChoice {
    pub team: Hex,
}

/// `POST /v1/team/invites`, `PUT /v1/team/owner`.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TeamPerson {
    pub username: String,
}

/// `PUT /v1/team/seats`.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TeamSeats {
    pub seats: u32,
}

/// The longest team name, in characters.
pub const TEAM_NAME_MAX: usize = 64;

/// Text from the server (or a device that names itself) made safe to show as plain
/// text: no control, line-breaking, direction-changing or invisible characters (but `\n`
/// when `lines`; joiners stay, for emoji and scripts that need them), at most `max`
/// characters, trimmed.
pub fn safe_text(s: &str, max: usize, lines: bool) -> String {
    let bidi = |c: char| {
        matches!(
            c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
                | '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e007f}'
        )
    };
    // Tag characters only as a subdivision flag spells them (🏴 gbwls ␡ is Wales): up to 6 digits or lowercase
    // letters right after a black flag, kept only once the cancel tag ends them.
    // `max` counts as it goes, so a flag is kept whole or bare, never cut inside its tags.
    let (mut out, mut run, mut n) = (String::new(), None::<String>, 0);
    for c in s.chars() {
        if n >= max {
            break;
        }
        let sub = matches!(c, '\u{e0030}'..='\u{e0039}' | '\u{e0061}'..='\u{e007a}');
        if let Some(r) = &mut run {
            if sub && r.chars().count() < 6 {
                r.push(c);
                continue;
            }
            if c == '\u{e007f}' && !r.is_empty() {
                let len = r.chars().count() + 1;
                if n + len > max {
                    break;
                }
                out.push_str(r);
                out.push(c);
                n += len;
                run = None;
                continue;
            }
            run = None;
        }
        if (lines && c == '\n') || !(c.is_control() || bidi(c)) {
            out.push(c);
            n += 1;
        }
        if c == '\u{1f3f4}' {
            run = Some(String::new());
        }
    }
    out.trim().into()
}

// ---------- Inbox, links, audit ----------

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MessageKind {
    /// An item someone shared with you.
    Item,
    /// An agent asking its owner for access.
    Request,
}

/// A message to one user (domain `message`), sealed to their encryption key.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Message {
    pub id: Hex,
    pub to: String,
    pub kind: MessageKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<u64>,
    pub sealed: B64,
}

/// A link anyone can open (no account): the item is sealed with a random key
/// that travels only in the link's `#fragment`.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NewLink {
    pub id: Hex,
    pub blob: B64,
    /// Unix seconds.
    pub expires: u64,
    pub max_views: Option<u32>,
    /// What the creator's own devices list it by (`LinkNote`), sealed with their Account Key. A server from before it
    /// drops it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<B64>,
}

/// `GET /v1/links`: one of the caller's own links that still opens, newest first.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LinkInfo {
    pub id: Hex,
    /// Unix seconds. `created`: not known for a link from before the server kept it.
    #[serde(default)]
    pub created: Option<u64>,
    pub expires: u64,
    /// `None`: no limit.
    #[serde(default)]
    pub views_left: Option<u32>,
    #[serde(default)]
    pub note: Option<B64>,
}

/// Most bytes a link's sealed note may have.
pub const MAX_LINK_NOTE: usize = 64 << 10;

/// `GET /v1/vaults/{id}/files[?after=<file id>]`: the uploaded files by id, and
/// the server's clock (unix seconds), which times collection so a device's own
/// clock can't. `more`: the next page starts after the last file here.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FileList {
    pub now: u64,
    pub files: Vec<FileInfo>,
    #[serde(default)]
    pub more: bool,
}

/// An uploaded file; `size` is the sealed blob's.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FileInfo {
    pub id: Hex,
    pub size: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AuditEntry {
    pub ts: u64,
    pub username: String,
    pub action: String,
    /// What it names, by id (titles are sealed): a write's saved items, a file read's file, the items an agent says it
    /// used (`AuditUse`). At most `AUDIT_IDS`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Hex>,
    /// A write's deleted items, at most `AUDIT_IDS`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted: Vec<Hex>,
}

/// Ids an audit entry keeps of each kind; a write's counts say how many more there were.
pub const AUDIT_IDS: usize = 50;

/// The tools an agent may say it used (`AuditUse`): Plaintext's CLI commands and MCP tools that read items.
pub const AUDIT_TOOLS: &[&str] = &[
    "cli:get", "cli:read", "cli:run", "cli:inject", "cli:totp", "cli:download", "cli:ls", "cli:ssh-agent",
    "mcp:get_item", "mcp:read_secret", "mcp:run_with_secrets", "mcp:list_items", "mcp:search_items", "mcp:find_duplicates", "mcp:watchtower", "mcp:list_tags",
    "mcp:sign_in_with_passkey",
];

/// `POST /v1/vaults/{id}/audit` (agents): what one of Plaintext's tools did with the vault it pulled, which the server
/// can't tell, logged as `use TOOL`. The agent's own word: code of its own can leave it out.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AuditUse {
    /// One of `AUDIT_TOOLS`.
    pub tool: String,
    #[serde(default)]
    pub items: Vec<Hex>,
}

/// An agent's entry in `GET /v1/agents/{name}/activity`: `seq` orders them across vaults, newest first.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ActivityEntry {
    pub seq: u64,
    pub vault: Hex,
    pub ts: u64,
    pub action: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Hex>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted: Vec<Hex>,
}

/// `GET /v1/agents/{name}/activity[?before=SEQ&limit=N]`: the agent's entries in the vaults the caller owns, newest
/// first; `more`: older ones wait (`before` = the last one's `seq`).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ActivityPage {
    pub entries: Vec<ActivityEntry>,
    pub more: bool,
}

/// `POST /v1/pairing` (no session): a new device opens a mailbox for a signed-in
/// device to answer (DESIGN "Signing in by showing a code").
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PairingStart {
    /// `crypto::PairingKey::public`.
    pub pk: B64,
    /// What the signed-in device shows it as.
    pub device: String,
}

/// Its mailbox, and the token only the new device reads the answer with.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PairingStarted {
    pub id: Hex,
    pub token: String,
}

/// `GET /v1/pairing/{id}` (a session): what the signed-in device seals to and shows.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PairingInfo {
    pub pk: B64,
    pub device: String,
    /// The address the mailbox was opened from.
    pub ip: String,
}

/// `PUT /v1/pairing/{id}` (a session): the answer, `crypto::seal_pairing`.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PairingAnswer {
    pub sealed: B64,
}

/// `POST /v1/pairing/{id}/take`: the new device waits up to about 20 seconds for
/// the answer, which the server then deletes with the mailbox.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PairingTake {
    pub token: String,
}

/// Its answer: `None` while there's none yet.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PairingTaken {
    pub sealed: Option<B64>,
}

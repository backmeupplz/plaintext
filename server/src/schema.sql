PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS accounts(
  id BLOB PRIMARY KEY,
  username TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL,                -- human | agent
  owner TEXT,                        -- for agents: the human who controls it
  identity TEXT NOT NULL,            -- self-signed Identity (Signed JSON)
  auth_key BLOB NOT NULL,            -- login public key: Ed25519 ‖ ML-DSA-65 (crypto::SignKey)
  account_key BLOB NOT NULL,         -- sealed with the Account Unlock Key
  keyring BLOB NOT NULL,             -- sealed with the Account Key
  keyring_counter INTEGER NOT NULL DEFAULT 0,
  admin INTEGER NOT NULL DEFAULT 0,
  disabled INTEGER NOT NULL DEFAULT 0,
  invite_id BLOB,
  invite_proof BLOB,
  last_login INTEGER NOT NULL DEFAULT 0,
  direct_keys INTEGER NOT NULL DEFAULT 0, -- 1: refuse the approval page, only a key asked directly
  created INTEGER NOT NULL);
-- An account's agents, which every storage sum (`usage`) looks up.
CREATE INDEX IF NOT EXISTS accounts_owner ON accounts(owner);

CREATE TABLE IF NOT EXISTS sessions(
  token_hash BLOB PRIMARY KEY,
  account_id BLOB NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  device TEXT NOT NULL,
  created INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS sessions_account ON sessions(account_id);

CREATE TABLE IF NOT EXISTS invites(
  id BLOB PRIMARY KEY,
  created_by TEXT NOT NULL,
  expires INTEGER NOT NULL,
  used INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS invites_creator ON invites(created_by);

CREATE TABLE IF NOT EXISTS vaults(
  id BLOB PRIMARY KEY,
  counter INTEGER NOT NULL,
  epoch INTEGER NOT NULL,
  roster_version INTEGER NOT NULL,
  roster_hash BLOB,
  manifest_hash BLOB);

CREATE TABLE IF NOT EXISTS rosters(
  vault_id BLOB NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
  version INTEGER NOT NULL,
  signed TEXT NOT NULL,
  PRIMARY KEY(vault_id, version));

-- Derived from the current roster, for access checks.
CREATE TABLE IF NOT EXISTS members(
  vault_id BLOB NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
  username TEXT NOT NULL,
  role TEXT NOT NULL,
  expires INTEGER,
  PRIMARY KEY(vault_id, username));
CREATE INDEX IF NOT EXISTS members_user ON members(username);

CREATE TABLE IF NOT EXISTS vault_keys(
  vault_id BLOB NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
  username TEXT NOT NULL,
  epoch INTEGER NOT NULL,
  key BLOB NOT NULL,
  PRIMARY KEY(vault_id, username, epoch));

-- ponytail: every manifest is kept so any device can verify the chain from where
-- it left off; add signed checkpoints if this ever gets large.
CREATE TABLE IF NOT EXISTS manifests(
  vault_id BLOB NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
  counter INTEGER NOT NULL,
  signed TEXT NOT NULL,
  PRIMARY KEY(vault_id, counter));

CREATE TABLE IF NOT EXISTS items(
  vault_id BLOB NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
  id BLOB NOT NULL,
  blob BLOB NOT NULL,
  counter INTEGER NOT NULL,
  PRIMARY KEY(vault_id, id));
-- Pull pages go through items in id order, filtering by counter in the index:
-- neither sorts nor reads a blob it doesn't send (`ITEM_PAGE`).
DROP INDEX IF EXISTS items_since;
CREATE INDEX IF NOT EXISTS items_page ON items(vault_id, id, counter);

CREATE TABLE IF NOT EXISTS files(
  vault_id BLOB NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
  id BLOB NOT NULL,
  blob BLOB NOT NULL,
  PRIMARY KEY(vault_id, id));

CREATE TABLE IF NOT EXISTS messages(
  id BLOB PRIMARY KEY,
  to_user TEXT NOT NULL,
  signed TEXT NOT NULL,
  expires INTEGER,
  created INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS messages_to ON messages(to_user);
CREATE INDEX IF NOT EXISTS messages_expires ON messages(expires);

CREATE TABLE IF NOT EXISTS links(
  id BLOB PRIMARY KEY,
  creator TEXT NOT NULL,
  blob BLOB NOT NULL,
  expires INTEGER NOT NULL,
  views_left INTEGER);
CREATE INDEX IF NOT EXISTS links_expires ON links(expires);
CREATE INDEX IF NOT EXISTS links_creator ON links(creator);

CREATE TABLE IF NOT EXISTS audit(
  vault_id BLOB NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
  ts INTEGER NOT NULL,
  username TEXT NOT NULL,
  action TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS audit_vault ON audit(vault_id, ts);
-- One agent's entries across vaults (`agent_activity`), newest first by rowid.
CREATE INDEX IF NOT EXISTS audit_user ON audit(username);

-- Item blobs of a push too big for one request, until the push that names the
-- stage commits them. One stage per member and vault; deleted a day after its first part.
CREATE TABLE IF NOT EXISTS staged(
  vault_id BLOB NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
  username TEXT NOT NULL,
  stage BLOB NOT NULL,
  id BLOB NOT NULL,
  blob BLOB NOT NULL,
  created INTEGER NOT NULL,
  PRIMARY KEY(vault_id, username, id));
CREATE INDEX IF NOT EXISTS staged_created ON staged(created);

-- Security keys that signing in needs (DESIGN "Signing in with a security key").
-- An account with any needs one, its recovery codes or a device it trusts.
CREATE TABLE IF NOT EXISTS signin_keys(
  account_id BLOB NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  cred_id BLOB NOT NULL,
  name TEXT NOT NULL,
  rp_id TEXT NOT NULL,
  public_key BLOB NOT NULL,          -- COSE
  sign_count INTEGER NOT NULL DEFAULT 0,
  added INTEGER NOT NULL,
  PRIMARY KEY(account_id, cred_id));

CREATE TABLE IF NOT EXISTS recovery_codes(
  account_id BLOB NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  code_hash BLOB NOT NULL,
  PRIMARY KEY(account_id, code_hash));

-- Devices that signed in with a key or a recovery code once; only the hash of their token.
-- sessions.trust names the token each session came with: ending that session revokes it.
CREATE TABLE IF NOT EXISTS trusted_devices(
  token_hash BLOB PRIMARY KEY,
  account_id BLOB NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  created INTEGER NOT NULL,
  used INTEGER NOT NULL);              -- last sign-in; unused for 90 days, it lapses
CREATE INDEX IF NOT EXISTS trusted_account ON trusted_devices(account_id);

-- Signed logins waiting for a security key, for a few minutes.
CREATE TABLE IF NOT EXISTS pending_logins(
  pending_hash BLOB PRIMARY KEY,
  challenge BLOB NOT NULL UNIQUE,
  account_id BLOB NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  device TEXT NOT NULL,
  ttl INTEGER NOT NULL,
  approved INTEGER NOT NULL DEFAULT 0,
  expires INTEGER NOT NULL,
  ip TEXT NOT NULL DEFAULT '');

-- An agent session's answer for a vault it must ask its owner for first (DESIGN "Agents"): waiting (answer NULL),
-- let in until `until`, or turned down. Goes with the session.
CREATE TABLE IF NOT EXISTS approvals(
  id BLOB PRIMARY KEY,
  token_hash BLOB NOT NULL REFERENCES sessions(token_hash) ON DELETE CASCADE,
  vault_id BLOB NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
  agent TEXT NOT NULL,
  owner TEXT NOT NULL,
  asked INTEGER NOT NULL,
  answer INTEGER,
  until INTEGER NOT NULL DEFAULT 0,
  UNIQUE(token_hash, vault_id));
CREATE INDEX IF NOT EXISTS approvals_owner ON approvals(owner);
CREATE INDEX IF NOT EXISTS approvals_agent ON approvals(agent);
CREATE INDEX IF NOT EXISTS approvals_vault ON approvals(vault_id);

-- Pairing mailboxes (DESIGN "Signing in by showing a code"): a new device's keys, waiting a
-- few minutes for a signed-in device's sealed answer, which only the token's holder takes.
CREATE TABLE IF NOT EXISTS pairings(
  id BLOB PRIMARY KEY,
  token_hash BLOB NOT NULL,
  pk BLOB NOT NULL,
  device TEXT NOT NULL,
  ip TEXT NOT NULL,
  sealed BLOB,
  expires INTEGER NOT NULL);

-- Accounts' plans on a hosted server (DESIGN "Plans"). Without one, the server's quota for good.
CREATE TABLE IF NOT EXISTS plans(
  account_id BLOB PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  quota INTEGER,                     -- bytes; NULL: the server's quota
  until INTEGER);                    -- when it lapses and the account turns read-only; NULL: never

-- Stripe customers: the account each one paid for (from its checkout) and how
-- far its paid invoices reach, whichever event arrives first. `open_db` adds
-- `subscription`: the one its checkout started, and `created`: when that checkout was made.
CREATE TABLE IF NOT EXISTS billing(
  customer TEXT PRIMARY KEY,
  account_id BLOB REFERENCES accounts(id) ON DELETE CASCADE,
  until INTEGER NOT NULL DEFAULT 0);

-- Subscriptions bought in Google Play (`id`: the purchase token) and the App Store
-- (its originalTransactionId): the account each pays for (deleted with it), how far
-- it pays (when it stopped, once refunded, revoked, expired or on hold, or a free
-- trial's end), whether it ever paid, and when the store said so last (ms). DESIGN "Plans".
CREATE TABLE IF NOT EXISTS store_subs(
  store TEXT NOT NULL,               -- play | apple
  id TEXT NOT NULL,
  account_id BLOB NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  until INTEGER NOT NULL DEFAULT 0,
  paid INTEGER NOT NULL DEFAULT 0,
  signed INTEGER NOT NULL DEFAULT 0,
  retrying INTEGER NOT NULL DEFAULT 0, -- the store is retrying a failed renewal
  PRIMARY KEY(store, id));
CREATE INDEX IF NOT EXISTS store_subs_account ON store_subs(account_id);
-- Store subscriptions forgotten with their account, and the latest word taken about each
-- (ms): an older one (a transaction kept from before a refund) pays for nobody again.
CREATE TABLE IF NOT EXISTS store_gone(
  store TEXT NOT NULL,
  id TEXT NOT NULL,
  signed INTEGER NOT NULL,
  PRIMARY KEY(store, id));

-- Teams (DESIGN "Teams"): one owner pays for its members' plans, per seat through Stripe.
-- `open_db` makes the `team_cover`, `team_ranked`, `plan_now` and `plan_all` views from these.
CREATE TABLE IF NOT EXISTS teams(
  id BLOB PRIMARY KEY,
  name TEXT NOT NULL,
  owner BLOB NOT NULL UNIQUE REFERENCES accounts(id),
  seats INTEGER NOT NULL DEFAULT 0,  -- members it has paid for (Stripe's word), the owner's seat included
  asked INTEGER NOT NULL,            -- seats the owner asked for: what its checkout sells
  seats_at INTEGER NOT NULL DEFAULT 0, -- when `seats` last changed (Stripe's clock for its events)
  until INTEGER NOT NULL DEFAULT 0,  -- how far its payments reach, with BILLING_GRACE; 0: never paid
  customer TEXT,                     -- the Stripe customer and subscription paying for it
  subscription TEXT,
  buyer BLOB,                        -- the account that bought that subscription (its owner then)
  sub_made INTEGER,                  -- when that subscription's checkout was made: a later one wins
  created INTEGER NOT NULL);

CREATE TABLE IF NOT EXISTS team_members(
  account_id BLOB PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
  team_id BLOB NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
  joined INTEGER NOT NULL,
  covered_since INTEGER);            -- since when it pays for them (`team::refresh`); NULL: it doesn't
CREATE INDEX IF NOT EXISTS team_members_team ON team_members(team_id);

CREATE TABLE IF NOT EXISTS team_invites(
  team_id BLOB NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
  account_id BLOB NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  created INTEGER NOT NULL,
  PRIMARY KEY(team_id, account_id));
CREATE INDEX IF NOT EXISTS team_invites_account ON team_invites(account_id);

-- When a rule that refuses what was taken before starts to (`open_db`).
CREATE TABLE IF NOT EXISTS rules_since(rule TEXT PRIMARY KEY, since INTEGER NOT NULL);

-- Team subscriptions that pay for nothing any more (replaced, or their team deleted):
-- a late event for one changes nothing.
CREATE TABLE IF NOT EXISTS team_gone(subscription TEXT PRIMARY KEY);

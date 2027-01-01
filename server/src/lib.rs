//! Plaintext server: stores opaque blobs and signed documents, and enforces who may
//! read or write them. It holds no keys, salts or KDF parameters, and no emails.
//! Every rule here is also checked by the clients; the server's checks only stop
//! honest-but-buggy or unauthorized callers, never the server itself.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, Request, State};
use axum::handler::Handler;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use plaintext_core::api::*;
use plaintext_core::crypto::{
    Id, valid_pairing_pk, valid_sign_pk, verify_raw,
    account_delete_message, insecure_url, login_message, password_change_message, rp_id, server_host, sha256, signin_key_add_challenge, signin_keys_message, user_delete_message, verify,
};
use plaintext_core::identity::valid_username;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use serde::Deserialize;
use serde::de::DeserializeOwned;

mod s3;
mod store;
mod team;
#[cfg(test)]
mod testdir;
mod web;
mod webauthn;

pub use store::{Apple, Play};
#[doc(hidden)]
pub use webauthn::soft::SoftKey;
pub use s3::S3;
pub use web::{ORIGIN as WEB_ORIGIN, origin_ok as web_origin_ok};

// ponytail: one connection behind a mutex; a self-hosted vault server is nowhere
// near SQLite's single-writer limit. Pool readers if that ever changes.
type Db = Arc<Mutex<Connection>>;

/// A panic while holding a lock leaves the data as it was (SQLite rolls back the
/// open transaction when it drops), so later requests carry on rather than fail.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

type R<T> = Result<T, (StatusCode, &'static str)>;

const MAX_BLOB: usize = 1 << 20;
pub(crate) const MAX_FILE: usize = 64 << 20;
const LOGIN_SKEW_MS: u64 = 120_000;
/// The longest a session lasts, in seconds; a login may ask for less.
const SESSION_TTL: u64 = 30 * 86400;
/// A manifest lists every item (~90 bytes each), so it gets more room than an item.
const MAX_MANIFEST: usize = 16 * MAX_BLOB;
/// The keyring pins every contact with their ML-KEM and signing keys (~4.4 KB
/// each, so about 3,800 contacts), so being in a few big vaults outgrows MAX_BLOB.
const MAX_KEYRING: usize = 16 * MAX_BLOB;
const MAX_MEMBERS: usize = 1000;
/// Largest inbox response; the rest waits until these are deleted.
const INBOX_BYTES: usize = 32 << 20;
/// Largest list of the caller's links.
const LINKS_BYTES: usize = 4 << 20;

/// Request body limits. Most requests are small; the larger ones need a session,
/// which is checked before the body is read.
const SMALL_BODY: usize = 64 << 10;
/// A blob up to MAX_BLOB, base64 (twice inside a signed message), with room for the JSON.
const BLOB_BODY: usize = 2 << 20;
/// Vault create, push, stage and roster requests. A push or key rotation with
/// more items than fit sends them ahead in parts (`/stage`).
const VAULT_BODY: usize = 32 << 20;
/// How long staged items wait for the push that commits them, in seconds.
const STAGE_TTL: u64 = 86400;
/// Stored bytes one pull response carries, past which the rest comes in further
/// pages (`Config::pull_page`). With one entry over it (a roster, an old manifest
/// of up to 16 MiB in base64 twice, or an item) and the latest manifest's sealed
/// part, a page stays well under the 128 MiB clients read.
const PULL_PAGE: usize = 16 << 20;
/// A pull page's items, in id order: ids only, so nothing sorts or reads blobs it
/// won't send (the `items_page` index), then each blob by its key (`ITEM_BLOB`).
/// Without a quota, a member may stage the vault's item bytes (a key change of
/// any size) plus this much (a big push), and no more, unseen for a day.
const STAGE_SLACK: u64 = 64 << 20;
const ITEM_PAGE: &str = "SELECT id FROM items WHERE vault_id = ?1 AND counter > ?2 AND id > ?3 ORDER BY id";
const ITEM_BLOB: &str = "SELECT blob FROM items WHERE vault_id = ?1 AND id = ?2";

const BAD: StatusCode = StatusCode::BAD_REQUEST;
const DENIED: (StatusCode, &str) = (StatusCode::FORBIDDEN, "not allowed");
/// A stage past `STAGE_SLACK` on a server without a quota.
const TOO_BIG: (StatusCode, &str) = (StatusCode::PAYLOAD_TOO_LARGE, "too much waiting to be added to this vault at once: send fewer changes at a time");
/// Removing the member a vault counts against moves it onto the remover.
const TAKES_ON: (StatusCode, &str) = (
    StatusCode::INSUFFICIENT_STORAGE,
    "removing this member moves the vault's storage onto your account, which doesn't have room for it: delete items from the vault, or make room in your account, first",
);
/// 507, not 413: clients tell a full account from a request that's too big.
const FULL: (StatusCode, &str) =
    (StatusCode::INSUFFICIENT_STORAGE, "the account this counts against is out of storage: delete items (larger ones first: each deletion stores a small record, so deleting a tiny item may free nothing), share links or sent messages, or leave a vault someone handed you, to make room (attachments are freed about two weeks later, by a device that syncs the vault)");
/// A lapsed plan's refusal: 507 too, so clients keep the change for later as when full.
/// The only 507 text that says "plan": the client and the extension tell it apart from the others by that word.
const LAPSED: (StatusCode, &str) = (
    StatusCode::INSUFFICIENT_STORAGE,
    "the plan of the account this counts against has ended, so it's read-only until the plan is renewed: reading, exporting and deleting items for good still work",
);
/// How long a paid invoice keeps a plan going past its period, so a renewal that
/// takes a while to charge doesn't turn the account read-only meanwhile.
const BILLING_GRACE: u64 = 3 * 86400;

/// Whether `url` will do as `PLAINTEXT_CHECKOUT_URL` (`Config::checkout`): an
/// `https://` address without a `#fragment`, which would swallow the account id added to it.
pub fn checkout_url_ok(url: &str) -> bool {
    url.starts_with("https://") && !url.contains('#')
}

pub fn open_db(path: &str) -> rusqlite::Result<Connection> {
    let mut c = Connection::open(path)?;
    // A transaction that reads and then writes takes the write lock up front, so
    // another writer (`move-files-to-s3`) makes it wait rather than fail.
    c.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
    c.execute_batch(include_str!("schema.sql"))?;
    // Who a vault's storage counts against. Added after v1 shipped, so every
    // database (new ones too) gets it here: roster v0's signer if still a current
    // member, otherwise one, owners first (as when the creator's account is deleted).
    if !has_col(&c, "vaults", "creator")? {
        c.execute_batch(
            "BEGIN;
             ALTER TABLE vaults ADD COLUMN creator TEXT;
             UPDATE vaults SET creator = (SELECT COALESCE(a.owner, m.username) FROM members m JOIN accounts a ON a.username = m.username
               WHERE m.vault_id = vaults.id AND (m.expires IS NULL OR m.expires > unixepoch()) AND a.disabled = 0
               ORDER BY m.username = (SELECT json_extract(signed, '$.signer') FROM rosters r WHERE r.vault_id = m.vault_id AND r.version = 0) DESC,
                        m.role = 'owner' DESC, m.username LIMIT 1);
             CREATE INDEX vaults_creator ON vaults(creator);
             COMMIT;",
        )?;
    }
    // Sessions end on the server too. Existing ones get the full term from now.
    if !has_col(&c, "sessions", "expires")? {
        c.execute_batch(&format!(
            "BEGIN;
             ALTER TABLE sessions ADD COLUMN expires INTEGER NOT NULL DEFAULT 0;
             UPDATE sessions SET expires = unixepoch() + {SESSION_TTL};
             CREATE INDEX sessions_expires ON sessions(expires);
             COMMIT;"
        ))?;
    }
    // The trusted-device token a session came with (DESIGN "Signing in with a security key").
    if !has_col(&c, "sessions", "trust")? {
        c.execute_batch("ALTER TABLE sessions ADD COLUMN trust BLOB;")?;
    }
    // The last signed change to an account's sign-in keys (ms): a captured one can't be replayed.
    if !has_col(&c, "accounts", "last_signin_change")? {
        c.execute_batch("ALTER TABLE accounts ADD COLUMN last_signin_change INTEGER NOT NULL DEFAULT 0;")?;
    }
    // An account that takes only a key asked directly (DESIGN "Approving someone else's sign-in").
    if !has_col(&c, "accounts", "direct_keys")? {
        c.execute_batch("ALTER TABLE accounts ADD COLUMN direct_keys INTEGER NOT NULL DEFAULT 0;")?;
    }
    // Where a sign-in waiting for its key was started from, for the approval page.
    if !has_col(&c, "pending_logins", "ip")? {
        c.execute_batch("ALTER TABLE pending_logins ADD COLUMN ip TEXT NOT NULL DEFAULT '';")?;
    }
    // Messages count against their sender's quota.
    if !has_col(&c, "messages", "sender")? {
        c.execute_batch(
            "BEGIN;
             ALTER TABLE messages ADD COLUMN sender TEXT;
             UPDATE messages SET sender = json_extract(signed, '$.signer');
             CREATE INDEX messages_sender ON messages(sender);
             COMMIT;",
        )?;
    }
    // A manifest's sealed part travels beside its envelope, which signs its hash, and
    // is kept only while the manifest is the latest (then emptied to x''). NULL for
    // manifests from before, which carry it inside `signed`.
    if !has_col(&c, "manifests", "sealed")? {
        c.execute_batch("ALTER TABLE manifests ADD COLUMN sealed BLOB;")?;
    }
    // Roster versions count against the quota from then on; earlier ones only while
    // they're the latest (as for manifests: nobody can delete them).
    if !has_col(&c, "rosters", "counted")? {
        c.execute_batch("ALTER TABLE rosters ADD COLUMN counted INTEGER NOT NULL DEFAULT 0;")?;
    }
    // An agent that may only add items (DESIGN "Agents"), from its roster entry's policy.
    if !has_col(&c, "members", "add_only")? {
        c.execute_batch("ALTER TABLE members ADD COLUMN add_only INTEGER NOT NULL DEFAULT 0;")?;
    }
    // An agent whose every session waits for its owner's approval (DESIGN "Agents"), from its roster entry's policy.
    if !has_col(&c, "members", "ask")? {
        c.execute_batch("ALTER TABLE members ADD COLUMN ask INTEGER NOT NULL DEFAULT 0;")?;
    }
    // What an agent's tools show it of a vault's items (its roster entry's policy), so a child vault's sources are
    // checked without parsing their rosters (`check_child_vault`). Filled from each vault's current roster in the same
    // transaction; a row without it (written by an older server, say) reads as the least, so none reads as more than
    // its roster gives.
    if !has_col(&c, "members", "contents")? {
        c.execute_batch("BEGIN; ALTER TABLE members ADD COLUMN contents TEXT;")?;
        let mut rosters = c.prepare("SELECT v.id, r.signed FROM vaults v JOIN rosters r ON r.vault_id = v.id AND r.version = v.roster_version")?;
        let mut rows = rosters.query([])?;
        while let Some(row) = rows.next()? {
            let (vault, signed): (Vec<u8>, String) = (row.get(0)?, row.get(1)?);
            let roster = serde_json::from_str::<Signed>(&signed).ok().and_then(|s| parse::<Roster>(&s).ok());
            let Some(roster) = roster else {
                // Unreadable (never stored so): the least, so it gives nobody more.
                c.execute("UPDATE members SET contents = 'names' WHERE vault_id = ?", [&vault])?;
                continue;
            };
            for m in &roster.members {
                c.execute("UPDATE members SET contents = ? WHERE vault_id = ? AND username = ?", params![contents(m), vault, m.username])?;
            }
        }
        drop(rows);
        drop(rosters);
        c.execute_batch("COMMIT;")?;
    }
    // Whether a member of a vault's current roster may have left it since (`leave_vault`), which a pull then names
    // (`gone`) by parsing the roster: never, until someone does, so pulls don't parse it under the lock. Unknown (1)
    // for a vault from before, until its next roster or a pull that finds nobody gone.
    if !has_col(&c, "vaults", "someone_left")? {
        c.execute_batch("ALTER TABLE vaults ADD COLUMN someone_left INTEGER NOT NULL DEFAULT 1;")?;
    }
    // The subscription a Stripe customer's checkout started, to cancel when its account is deleted.
    if !has_col(&c, "billing", "subscription")? {
        c.execute_batch("ALTER TABLE billing ADD COLUMN subscription TEXT;")?;
    }
    // When the checkout that tied the customer was made (Stripe's `created`): only an older one's subscription is replaced.
    if !has_col(&c, "billing", "created")? {
        c.execute_batch("ALTER TABLE billing ADD COLUMN created INTEGER;")?;
    }
    // The last operator notice the account dismissed (`Config::notice`).
    if !has_col(&c, "accounts", "notice_seen")? {
        c.execute_batch("ALTER TABLE accounts ADD COLUMN notice_seen TEXT;")?;
    }
    // What an audit entry names, by id (`AuditEntry`): space-separated hex, NULL for none or rows from before.
    if !has_col(&c, "audit", "items")? {
        c.execute_batch("ALTER TABLE audit ADD COLUMN items TEXT; ALTER TABLE audit ADD COLUMN deleted TEXT;")?;
    }
    // When `purge` emailed that the account will be deleted (seconds; 0: never).
    if !has_col(&c, "accounts", "purge_notice")? {
        c.execute_batch("ALTER TABLE accounts ADD COLUMN purge_notice INTEGER NOT NULL DEFAULT 0;")?;
    }
    // Attachments may live in a bucket (`Config::s3`): `object` is its key there
    // and `size` its sealed size (`blob` is then x''). Both come after `blob` in
    // the row, so `FILE_SIZE` reads a size from the row's header alone.
    if !has_col(&c, "files", "size")? {
        c.execute_batch(
            "BEGIN;
             ALTER TABLE files ADD COLUMN size INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE files ADD COLUMN object TEXT;
             COMMIT;",
        )?;
    }
    // Objects to delete from the bucket once `after` has passed (`sweep`): every
    // deleted file's, however it went (a vault's deletion cascades here too), and
    // each upload's until its row is written, so a failed or interrupted one leaves nothing.
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS gone_objects(object TEXT PRIMARY KEY, after INTEGER NOT NULL);
         CREATE TRIGGER IF NOT EXISTS files_gone AFTER DELETE ON files WHEN OLD.object IS NOT NULL
           BEGIN INSERT OR REPLACE INTO gone_objects(object, after) VALUES(OLD.object, 0); END;",
    )?;
    // Deleted files, held for `FILE_HOLD` so a device can bring them back (`restore_file`), as `files` holds them.
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS held_files(
           vault_id BLOB NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
           id BLOB NOT NULL,
           blob BLOB NOT NULL,
           size INTEGER NOT NULL,
           object TEXT,
           until INTEGER NOT NULL,
           PRIMARY KEY(vault_id, id));
         CREATE INDEX IF NOT EXISTS held_files_until ON held_files(until);
         CREATE TRIGGER IF NOT EXISTS held_files_gone AFTER DELETE ON held_files WHEN OLD.object IS NOT NULL
           BEGIN INSERT OR REPLACE INTO gone_objects(object, after) VALUES(OLD.object, 0); END;",
    )?;
    // The keyring as it stood before the session that last wrote it first did (`put_keyring`), and that session.
    if !has_col(&c, "accounts", "keyring_prev")? {
        c.execute_batch(
            "BEGIN;
             ALTER TABLE accounts ADD COLUMN keyring_prev BLOB;
             ALTER TABLE accounts ADD COLUMN keyring_by BLOB;
             -- Once, whatever its size, so a keyring already past FREE_KEYRING has one kept too.
             UPDATE accounts SET keyring_prev = keyring;
             COMMIT;",
        )?;
    }
    // Until when a person who left a team keeps its cover (DESIGN "Teams"; 0: never in one).
    if !has_col(&c, "accounts", "team_grace")? {
        c.execute_batch("ALTER TABLE accounts ADD COLUMN team_grace INTEGER NOT NULL DEFAULT 0;")?;
    }
    // The team an invite code also invites its new account to.
    if !has_col(&c, "invites", "team")? {
        c.execute_batch("ALTER TABLE invites ADD COLUMN team BLOB;")?;
    }
    // Child agents (DESIGN "Agents"): the agent that made a child account, and the one whose child vault a vault is.
    if !has_col(&c, "accounts", "parent")? {
        c.execute_batch("BEGIN; ALTER TABLE accounts ADD COLUMN parent TEXT; CREATE INDEX accounts_parent ON accounts(parent); COMMIT;")?;
    }
    if !has_col(&c, "vaults", "parent")? {
        c.execute_batch("BEGIN; ALTER TABLE vaults ADD COLUMN parent TEXT; CREATE INDEX vaults_parent ON vaults(parent); COMMIT;")?;
    }
    // And the child agent whose vault it is: only that child is ever listed it as a vault.
    if !has_col(&c, "vaults", "child")? {
        c.execute_batch("BEGIN; ALTER TABLE vaults ADD COLUMN child TEXT; CREATE INDEX vaults_child ON vaults(child); COMMIT;")?;
    }
    // Who signed each roster version, for `asks_owner`, which a vault's creator could otherwise slow with many versions.
    c.execute_batch("CREATE INDEX IF NOT EXISTS rosters_signer ON rosters(vault_id, json_extract(signed, '$.signer'));")?;
    // How far the team's current subscription has paid by itself (`team::more_seats`). Teams from
    // before count their whole paid time as their subscription's.
    if !has_col(&c, "teams", "sub_until")? {
        c.execute_batch("BEGIN; ALTER TABLE teams ADD COLUMN sub_until INTEGER NOT NULL DEFAULT 0; UPDATE teams SET sub_until = until; COMMIT;")?;
    }
    // What Stripe knows the account by (`stripe_ref`), made the first time it's offered a checkout.
    if !has_col(&c, "accounts", "stripe_ref")? {
        c.execute_batch("BEGIN; ALTER TABLE accounts ADD COLUMN stripe_ref BLOB; CREATE UNIQUE INDEX accounts_stripe_ref ON accounts(stripe_ref); COMMIT;")?;
    }
    // When a rule that refuses what was taken before starts to (seconds): the first start of the
    // server that has it, and an hour for the one before, still answering while it starts. `checkout_metadata`:
    // personal Checkout Sessions made since count only with the account in their metadata (`stripe`).
    c.execute("INSERT OR IGNORE INTO rules_since(rule, since) VALUES('checkout_metadata', ?)", [now() + 3600])?;
    team::views(&c)?;
    // Plans of accounts deleted before deletion dropped them (foreign keys aren't enforced).
    c.execute("DELETE FROM plans WHERE account_id NOT IN (SELECT id FROM accounts)", [])?;
    // Their Stripe customers too: untied, as `delete_account` does now.
    let customers: Vec<String> = c
        .prepare("UPDATE billing SET account_id = NULL, until = 0 WHERE account_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM accounts WHERE id = billing.account_id) RETURNING customer")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for customer in customers {
        eprintln!("stripe: customer {customer}'s account was deleted: cancel its subscription in Stripe");
    }
    // A disabled person's agents are disabled with them (databases from before that rule).
    c.execute("UPDATE accounts SET disabled = 1 WHERE disabled = 0 AND owner IN (SELECT username FROM accounts WHERE disabled = 1)", [])?;
    // New accounts a day (`campaign` ''), and those whose sign-up link carried a campaign code (`signup`), as bare
    // counters (`stats`). A new table starts from the accounts there are.
    if !c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'signup_counts')", [], |r| r.get::<_, bool>(0))? {
        c.execute_batch(
            "BEGIN;
             CREATE TABLE signup_counts(day TEXT NOT NULL, campaign TEXT NOT NULL, count INTEGER NOT NULL, PRIMARY KEY(day, campaign)) WITHOUT ROWID;
             INSERT INTO signup_counts SELECT date(created, 'unixepoch'), '', COUNT(*) FROM accounts WHERE kind = 'human' GROUP BY 1;
             COMMIT;",
        )?;
    }
    // When a store subscription first said it was paid (`stats`' renewals); those from before this count from then.
    if !has_col(&c, "store_subs", "first_paid")? {
        c.execute_batch("BEGIN; ALTER TABLE store_subs ADD COLUMN first_paid INTEGER; UPDATE store_subs SET first_paid = unixepoch() WHERE paid = 1; COMMIT;")?;
    }
    // The campaign code a person's sign-up link carried, the only thing kept about how they came, so the stats can
    // count which campaigns' sign-ups go on to use and pay for Plaintext (`stats`, cohorts of at least 5).
    if !has_col(&c, "accounts", "campaign")? {
        c.execute_batch("ALTER TABLE accounts ADD COLUMN campaign TEXT;")?;
    }
    // What a creator's list of links shows (`list_links`): when it was made and its sealed note, NULL for links from
    // before.
    if !has_col(&c, "links", "note")? {
        c.execute_batch("BEGIN; ALTER TABLE links ADD COLUMN created INTEGER; ALTER TABLE links ADD COLUMN note BLOB; COMMIT;")?;
    }
    // `LIST_LINKS`' order and all it reads, note included: in the table that comes after the sealed item, up to a
    // mebibyte to walk past. It stands in for the older index on the creator alone, too.
    c.execute_batch("CREATE INDEX IF NOT EXISTS links_list ON links(creator, created DESC, expires DESC, id, views_left, note); DROP INDEX IF EXISTS links_creator;")?;
    // Visits to getplaintext.org, as bare counters of how far each got (`count`); nothing about anyone. The stats
    // look up each account's Stripe customer.
    c.execute_batch(
        "CREATE INDEX IF NOT EXISTS billing_account ON billing(account_id);
         CREATE TABLE IF NOT EXISTS visit_counts(day TEXT NOT NULL, step TEXT NOT NULL, source TEXT NOT NULL, landing TEXT NOT NULL,
           campaign TEXT NOT NULL, device TEXT NOT NULL, country TEXT NOT NULL, count INTEGER NOT NULL,
           PRIMARY KEY(day, step, source, landing, campaign, device, country)) WITHOUT ROWID;",
    )?;
    Ok(c)
}

/// A roster entry's level as `members.contents` keeps it: with no policy, everything.
fn contents(m: &Member) -> &'static str {
    match m.policy.as_ref().map_or(plaintext_core::api::Contents::See, |p| p.contents) {
        plaintext_core::api::Contents::Names => "names",
        plaintext_core::api::Contents::Use => "use",
        plaintext_core::api::Contents::See => "see",
    }
}

fn has_col(c: &Connection, table: &str, col: &str) -> rusqlite::Result<bool> {
    c.query_row("SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2", [table, col], |r| r.get(0))
}

/// A file's sealed size, wherever it's kept. A size column after the blob would
/// make SQLite read the whole blob to get at it; `object` (NULL) and the blob's
/// length come from the row's header.
const FILE_SIZE: &str = "CASE WHEN object IS NULL THEN length(blob) ELSE size END";

const SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// Deletes the objects `gone_objects` has due from the bucket, locking `db` only
/// between requests to it. Logs a failure once, until it changes or goes away.
fn sweep(db: &Mutex<Connection>, s3: &S3) {
    static LAST: Mutex<Option<String>> = Mutex::new(None);
    let due: rusqlite::Result<Vec<String>> =
        lock(db).prepare("SELECT object FROM gone_objects WHERE after <= ? ORDER BY after LIMIT 1000").and_then(|mut st| st.query_map([now()], |r| r.get(0))?.collect());
    let mut failed = None;
    for object in due.unwrap_or_else(|e| {
        failed = Some(e.to_string());
        vec![]
    }) {
        match s3.delete(&object) {
            Ok(()) => {
                if let Err(e) = lock(db).execute("DELETE FROM gone_objects WHERE object = ?", [&object]) {
                    failed = Some(e.to_string());
                }
            }
            // The bucket is down or refuses this one: it goes to the back of the
            // queue, and the rest waits for the next sweep.
            Err(e) => {
                let _ = lock(db).execute("UPDATE gone_objects SET after = ? WHERE object = ?", params![now(), object]);
                failed = Some(e);
                break;
            }
        }
    }
    let mut last = lock(&LAST);
    if failed.is_some() && *last != failed {
        eprintln!("deleting files from the bucket failed, will retry: {}", failed.as_deref().unwrap_or_default());
    }
    *last = failed;
}

/// Moves the attachments still in database `db` to `s3`, one at a
/// time, while the server runs (`plaintext-server move-files-to-s3`). Each is
/// uploaded, then its row points at the object instead, unless it changed in
/// the meantime. Returns how many files and bytes moved.
pub fn move_files_to_s3(db: &Connection, s3: &S3) -> Result<(u64, u64), String> {
    let (mut n, mut bytes, mut last) = (0, 0, 0i64);
    loop {
        // A file uploaded meanwhile goes to the bucket itself, with the server
        // running with `PLAINTEXT_S3_*` as it should.
        let next = db
            .query_row("SELECT rowid, vault_id, id, blob FROM files WHERE object IS NULL AND rowid > ? ORDER BY rowid LIMIT 1", [last], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?, r.get::<_, Vec<u8>>(2)?, r.get::<_, Vec<u8>>(3)?))
            })
            .optional()
            .map_err(|e| e.to_string())?;
        let Some((rowid, vault, file, blob)) = next else {
            return Ok((n, bytes));
        };
        last = rowid;
        let object = new_object(&vault, &file).map_err(|(_, e)| e.to_string())?;
        db.execute("INSERT INTO gone_objects(object, after) VALUES(?, ?)", params![object, now() + UPLOAD_TTL]).map_err(|e| e.to_string())?;
        let moved = s3.put(&object, &blob).and_then(|()| {
            let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
            let moved = tx
                .execute(
                    "UPDATE files SET object = ?1, size = length(blob), blob = x'' WHERE vault_id = ?2 AND id = ?3 AND object IS NULL AND blob = ?4",
                    params![object, vault, file, blob],
                )
                .map_err(|e| e.to_string())?;
            if moved == 0 {
                tx.execute("UPDATE gone_objects SET after = 0 WHERE object = ?", [&object]).map_err(|e| e.to_string())?;
            // Already due: the server's sweep may be deleting it as an abandoned upload.
            } else if tx.execute("DELETE FROM gone_objects WHERE object = ? AND after > ?", params![object, now()]).map_err(|e| e.to_string())? != 1 {
                return Err("an upload took over an hour".into());
            }
            tx.commit().map_err(|e| e.to_string())?;
            Ok(moved == 1)
        });
        match moved {
            Ok(true) => (n, bytes) = (n + 1, bytes + blob.len() as u64),
            // Replaced or deleted meanwhile: its upload goes, and the loop sees what's there now.
            Ok(false) => {}
            Err(e) => {
                let _ = db.execute("UPDATE gone_objects SET after = 0 WHERE object = ?", [&object]);
                return Err(e);
            }
        }
    }
}

/// Deletes expired links, messages and sessions. Requests skip expired rows
/// themselves, so this only keeps the tables small.
fn cleanup(db: &Connection) -> rusqlite::Result<()> {
    let t = now();
    db.execute("DELETE FROM links WHERE expires <= ?", [t])?;
    db.execute("DELETE FROM messages WHERE expires <= ?", [t])?;
    db.execute("DELETE FROM sessions WHERE expires <= ?", [t])?;
    db.execute("DELETE FROM staged WHERE created <= ?", [t - STAGE_TTL])?;
    db.execute("DELETE FROM held_files WHERE until <= ?", [t])?;
    db.execute("DELETE FROM pending_logins WHERE expires <= ?", [t])?;
    db.execute("DELETE FROM pairings WHERE expires <= ?", [t])?;
    // The stats read 90 days of visits (`stats`).
    db.execute("DELETE FROM visit_counts WHERE day < date('now', '-91 days')", [])?;
    db.execute("DELETE FROM trusted_devices WHERE used <= ?", [t.saturating_sub(TRUST_TTL)])?;
    // Used ones stay: the directory finds who joined with whose invite by them (`users`).
    db.execute("DELETE FROM invites WHERE used = 0 AND expires <= ?", [t])?;
    // Expired child agents' vaults go, and with them the children (DESIGN "Agents")...
    drop_child_vaults(db, None)?;
    // ...as do children whose vault never came (its parent's run stopped between the two requests).
    let off = "parent IS NOT NULL AND disabled = 0 AND created <= ? AND NOT EXISTS (SELECT 1 FROM vaults v WHERE v.child = accounts.username)";
    db.execute(&format!("DELETE FROM sessions WHERE account_id IN (SELECT id FROM accounts WHERE {off})"), [t - CHILD_GRACE])?;
    db.execute(&format!("UPDATE accounts SET disabled = 1 WHERE {off}"), [t - CHILD_GRACE])?;
    Ok(())
}

/// How long a new child agent may wait for its vault (seconds), and still get it (`check_child_vault`).
const CHILD_GRACE: u64 = 3600;

/// Deletes the child vaults that are done, and turns their children off for good (DESIGN "Agents"): a child agent
/// never outlives its vault, nor its vault the child. Done: its child is off, or one of its three members has left
/// (or the child's access expired). With `only`, that child vault, whatever its state.
// ponytail: scans every child vault, fine while there are a few thousand; keep a due list if there are ever many.
fn drop_child_vaults(db: &Connection, only: Option<&[u8]>) -> rusqlite::Result<()> {
    let which = "child IS NOT NULL AND (id = ?1 OR (?1 IS NULL AND (child IN (SELECT username FROM accounts WHERE disabled = 1)
                 OR (SELECT COUNT(*) FROM members m WHERE m.vault_id = vaults.id AND (m.expires IS NULL OR m.expires > ?2)) < 3)))";
    let p = params![only, now()];
    let children = format!("SELECT child FROM vaults WHERE {which}");
    db.execute(&format!("DELETE FROM sessions WHERE account_id IN (SELECT id FROM accounts WHERE username IN ({children}))"), p)?;
    db.execute(&format!("UPDATE accounts SET disabled = 1 WHERE username IN ({children})"), p)?;
    db.execute(&format!("DELETE FROM vaults WHERE {which}"), p)?;
    Ok(())
}

/// 12 months or more.
const PURGE_AFTER: u64 = 366 * 86400;

/// How long before deleting an account Stripe has a customer for `purge` emails the
/// address it paid with (Quebec's Consumer Protection Act, s. 11.3, asks for 60 days).
const PURGE_NOTICE: u64 = 60 * 86400;

/// Who `purge` deletes as of `?1` (the cutoff), all of them or just account `?2`, with
/// when it emailed them (`accounts.purge_notice`) and their latest Stripe customer
/// (or their team's, for an owner without one). A team's cover counts as a plan (`{plan}`:
/// `plan_all` for the list, `plan_now` for one account).
const PURGE_DUE: &str = "SELECT a.id, a.username, a.purge_notice,
       COALESCE((SELECT b.customer FROM billing b WHERE b.account_id = a.id ORDER BY b.created DESC LIMIT 1),
                (SELECT t.customer FROM teams t WHERE t.buyer = a.id))
     FROM accounts a JOIN {plan} p ON p.account_id = a.id
     WHERE a.kind = 'human' AND a.admin = 0 AND a.disabled = 0 AND p.until <= ?1 AND a.created <= ?1
       AND NOT EXISTS (SELECT 1 FROM accounts s WHERE (s.id = a.id OR s.owner = a.username) AND s.last_login > ?1 * 1000)
       AND NOT EXISTS (SELECT 1 FROM billing b WHERE b.account_id = a.id AND b.until > ?1)
       AND NOT EXISTS (SELECT 1 FROM store_subs s WHERE s.account_id = a.id AND s.paid = 1)
       AND NOT EXISTS (SELECT 1 FROM teams t WHERE t.buyer = a.id AND t.until > ?1)
       AND (?2 IS NULL OR a.id = ?2)";

/// Deletes the accounts whose plan lapsed `PURGE_AFTER` ago, with no sign-in since
/// by them or their agents, once `purge_since` is that long ago too (DESIGN
/// "Plans"). Never the admin's or a disabled one, nor one Stripe has paid for
/// since. One Stripe has a customer for is first emailed (`purge_mail`), and
/// deleted only `PURGE_NOTICE` after that email, if it's still due; one that can't
/// be emailed stays. An account whose deletion would be refused, or would take a
/// vault from others (`erase_account`), stays. Locks `db` per account, so requests
/// aren't held up for the whole run. Logs only counts (and why emails failed), when
/// something was deleted or emailed or the numbers kept changed. Returns the Stripe
/// customers to cancel.
// ponytail: accounts kept that way are tried again every run, and the agent check
// scans `accounts` per candidate; remember them, or index `owner`, if there are ever many.
fn purge(db: &Mutex<Connection>, cfg: &Config) -> Vec<(String, Option<String>)> {
    let t = now();
    let Some(cutoff) = cfg.purge_since.and_then(|since| t.checked_sub(PURGE_AFTER).filter(|&c| c >= since)) else {
        return vec![];
    };
    type Due = (Vec<u8>, String, u64, Option<String>);
    let due = |c: &Connection, id: Option<&[u8]>| -> rusqlite::Result<Vec<Due>> {
        // Every account's plan at once for the list, one account's for its recheck (`team::views`).
        c.prepare(&PURGE_DUE.replace("{plan}", if id.is_some() { "plan_now" } else { "plan_all" }))?.query_map(params![cutoff as i64, id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect()
    };
    // An email counts if it came after the plan lapsed and the last sign-in, which is
    // the client's clock, so up to `LOGIN_SKEW_MS` behind ours.
    let fresh = |notice: u64| notice > cutoff + LOGIN_SKEW_MS / 1000;
    // Deletable: nobody to email, or emailed long enough ago.
    let ready = |notice: u64, customer: &Option<String>| customer.is_none() || (fresh(notice) && notice + PURGE_NOTICE <= t);
    let (all, when) = {
        let conn = lock(db);
        (due(&conn, None), conn.query_row("SELECT date(?, 'unixepoch')", [(t + PURGE_NOTICE) as i64], |r| r.get::<_, String>(0)))
    };
    let (all, when) = match (all, when) {
        (Ok(all), Ok(when)) => (all, when),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("purge failed: {e}");
            return vec![];
        }
    };
    static LAST: Mutex<(usize, usize)> = Mutex::new((0, 0));
    let (mut gone, mut kept, mut mailed, mut unmailed, mut why, mut customers) = (0, 0, 0, 0, vec![], vec![]);
    for (id, username, notice, customer) in &all {
        if let Some(customer) = customer.as_deref().filter(|_| !fresh(*notice)) {
            if cfg.mailgun.is_none() || cfg.stripe_key.is_none() {
                unmailed += 1;
                continue;
            }
            // Nobody is told of a deletion that would be refused: a trial run, rolled back.
            let refused = lock(db).transaction().map_err(db_err).and_then(|tx| erase_account(&tx, cfg, id, username, &|_| false, true));
            if let Err((code, e)) = refused {
                match code {
                    StatusCode::CONFLICT => kept += 1,
                    _ => eprintln!("purge failed: {e}"),
                }
                continue;
            }
            match purge_mail(cfg, customer, username, &when) {
                Ok(()) => match lock(db).execute("UPDATE accounts SET purge_notice = ? WHERE id = ?", params![now() as i64, id]) {
                    Ok(_) => mailed += 1,
                    Err(e) => eprintln!("purge: emailed Stripe customer {customer} that its account will be deleted, but couldn't note it, so it will be emailed again: {e}"),
                },
                Err(e) => {
                    unmailed += 1;
                    why.extend(e.map(|e| format!("purge: couldn't email Stripe customer {customer} that its account will be deleted ({e}), so the account stays")));
                }
            }
            continue;
        }
        if !ready(*notice, customer) {
            continue;
        }
        let mut conn = lock(db);
        // Dropping the transaction on a refusal rolls it back. It may have signed in,
        // or been paid for, since the list was made.
        let done = conn.transaction().map_err(db_err).and_then(|tx| {
            if !due(&tx, Some(id)).map_err(db_err)?.first().is_some_and(|(_, _, n, c)| ready(*n, c)) {
                return Ok(None);
            }
            let c = erase_account(&tx, cfg, id, username, &|_| false, true)?;
            tx.commit().map_err(db_err)?;
            Ok(Some(c))
        });
        match done {
            Ok(None) => {}
            Ok(Some(c)) => {
                gone += 1;
                customers.extend(c);
            }
            Err((StatusCode::CONFLICT, _)) => kept += 1,
            Err((_, e)) => eprintln!("purge failed: {e}"),
        }
    }
    let changed = std::mem::replace(&mut *lock(&LAST), (kept, unmailed)) != (kept, unmailed);
    if gone > 0 || mailed > 0 || changed {
        why.iter().for_each(|w| eprintln!("{w}"));
        eprintln!(
            "purge: accounts read-only for 12 months with no sign-in: {gone} deleted, {mailed} emailed that they will be on or after {when}, {kept} kept as others would lose a vault, {unmailed} kept as they couldn't be emailed"
        );
    }
    customers
}

/// Emails the address Stripe customer `customer` paid with that account `username`
/// will be deleted on or after `when` (`purge`). The address comes from the
/// customer's latest complete Checkout Session (the restricted key can read those,
/// not customers) and is neither stored nor logged. `Err(None)`: there's no Mailgun
/// or Stripe key to do it with.
fn purge_mail(cfg: &Config, customer: &str, username: &str, when: &str) -> Result<(), Option<String>> {
    use base64::Engine;
    let (Some((mail_key, domain)), Some(stripe_key)) = (&cfg.mailgun, &cfg.stripe_key) else { return Err(None) };
    let web: ureq::Agent = ureq::Agent::config_builder().tls_config(crate::tls()).timeout_global(Some(std::time::Duration::from_secs(10))).http_status_as_error(false).build().into();
    let url = format!("{}/v1/checkout/sessions", cfg.stripe_api.as_deref().unwrap_or("https://api.stripe.com"));
    let mut r = web
        .get(&url)
        .query("customer", customer)
        .query("status", "complete")
        .query("limit", "1")
        .header("authorization", format!("Bearer {stripe_key}"))
        .call()
        .map_err(|e| Some(e.to_string()))?;
    let body: serde_json::Value = serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or_default();
    let Some(to) = body["data"][0]["customer_details"]["email"].as_str().filter(|_| r.status().is_success()) else {
        return Err(Some(format!("Stripe answered {} with no email address: {}", r.status().as_u16(), body["error"]["message"].as_str().unwrap_or_default())));
    };
    let text = format!(
        "Hello,\n\n\
         The Plaintext Cloud account {username} has been read-only for more than a year, since its plan ended, and nobody has signed in to it in that time. As our terms say (https://getplaintext.org/terms/#lapsed), we'll delete it on or after {when}, along with the vaults nobody else uses.\n\n\
         To keep it, sign in to it in any Plaintext app before then, or renew its plan. To keep your items but not the account, sign in, export them and then delete the account.\n\n\
         We're writing to the email address you paid with, which Stripe keeps for us and our server doesn't store. If you have a question, just reply.\n\n\
         Plaintext Cloud\n"
    );
    let url = format!("{}/v3/{domain}/messages", cfg.mailgun_api.as_deref().unwrap_or("https://api.mailgun.net"));
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("api:{mail_key}"));
    let form = [
        ("from", format!("Plaintext Cloud <plaintext@{domain}>")),
        ("h:Reply-To", "support@borodutch.com".into()),
        ("to", to.into()),
        ("subject", format!("Your Plaintext Cloud account {username} will be deleted on or after {when}")),
        ("text", text),
    ];
    match web.post(&url).header("authorization", format!("Basic {auth}")).send_form(form) {
        Ok(r) if r.status().is_success() => Ok(()),
        Ok(r) => Err(Some(format!("Mailgun answered {}", r.status().as_u16()))),
        Err(e) => Err(Some(e.to_string())),
    }
}

/// Writes a consistent copy of the database at `db_path` to `<dir>/backup/<name>`,
/// for volume backups that copy files one by one while the server writes. Uses
/// its own connection (WAL lets it read while requests write) and replaces the
/// previous copy atomically, so a backup sees either the old or the new copy.
pub fn backup_copy(db_path: &str) -> std::io::Result<std::path::PathBuf> {
    let db = std::path::Path::new(db_path);
    let dir = db.parent().unwrap_or(std::path::Path::new("")).join("backup");
    std::fs::create_dir_all(&dir)?;
    let name = db.file_name().ok_or(std::io::ErrorKind::InvalidInput)?;
    let dest = dir.join(name);
    let mut tmp_name = name.to_os_string();
    tmp_name.push(".tmp");
    let tmp = dir.join(tmp_name);
    match std::fs::remove_file(&tmp) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let c = Connection::open(db).map_err(std::io::Error::other)?;
    let tmp_str = tmp.to_str().ok_or(std::io::ErrorKind::InvalidInput)?;
    if let Err(e) = c.execute("VACUUM INTO ?1", [tmp_str]) {
        let _ = std::fs::remove_file(&tmp);
        return Err(std::io::Error::other(e));
    }
    std::fs::File::open(&tmp)?.sync_all()?;
    std::fs::rename(&tmp, &dest)?;
    std::fs::File::open(&dir)?.sync_all()?;
    Ok(dest)
}

/// TLS for the server's own calls out (the bucket, Stripe, Google, Mailgun): the apps' key exchange, X25519MLKEM768
/// first (`plaintext_client::pqtls`), so what's recorded of them today stays closed to a later quantum computer
/// wherever the other side picks the hybrid, as S3 and Google do.
pub(crate) fn tls() -> ureq::tls::TlsConfig {
    ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(plaintext_client::pqtls::provider()).build()
}

#[derive(Clone, Default)]
pub struct Config {
    /// If set, the first account must present it (so nobody can race you to
    /// become admin of a fresh public server).
    pub setup_code: Option<String>,
    /// Anyone may sign up without an invite (a hosted server). The directory then
    /// stops listing everyone: people are looked up by exact username.
    pub open_signup: bool,
    /// The hosts clients reach this server at (`crypto::server_host`). Logins
    /// signed for any other host are refused. Empty: the request's Host header,
    /// which is weaker if the port is also reachable directly.
    pub hosts: Vec<String>,
    /// `PLAINTEXT_URL`'s addresses as given, which the page at `/` lists.
    pub urls: Vec<String>,
    /// Bytes of items and files each account may keep in the vaults it created.
    /// `None`: unlimited (the self-hosting default).
    pub quota: Option<u64>,
    /// Behind a reverse proxy: rate-limit by the last `X-Forwarded-For` address
    /// (the one the proxy added) instead of the connection's.
    pub trust_proxy: bool,
    /// Clients reach this server over HTTPS (a `PLAINTEXT_URL` entry starts with
    /// `https://`): every response tells browsers to keep using it.
    pub hsts: bool,
    /// The clock (seconds since 1970) the hourly rate-limit windows follow.
    /// `None`: the system clock. Tests pin it so a run can't straddle an hour.
    pub limit_clock: Option<fn() -> u64>,
    /// Bytes of rosters, manifests and items one pull response carries before
    /// the client asks for the next page. `None`: `PULL_PAGE` (tests page sooner).
    pub pull_page: Option<usize>,
    /// Without a quota, how far past the vault's items a member's staged bytes may
    /// go (`stage`). `None`: `STAGE_SLACK` (tests use less).
    pub stage_slack: Option<u64>,
    /// Seconds of the "trial" plan every account but the first starts on (DESIGN
    /// "Plans"). `None`: new accounts get no plan, so the server's quota for good.
    pub trial: Option<u64>,
    /// Bytes the trial plan may store (its `plans.quota`). `None`: the server's
    /// quota. Paying replaces it with the server's (`stripe`).
    pub trial_quota: Option<u64>,
    /// Stripe's webhook signing secret: `POST /v1/billing/stripe` works only with it.
    pub stripe_secret: Option<String>,
    /// The Stripe price ids a plan is sold under: only invoice lines for these extend one.
    pub stripe_prices: Vec<String>,
    /// Where people pay for a plan (an `https://` Stripe Payment Link, say):
    /// `GET /v1/account` hands it, naming the account, to one on a trial or
    /// whose plan has lapsed (DESIGN "Plans").
    pub checkout: Option<String>,
    /// A Stripe API key that may cancel subscriptions (a restricted key with
    /// Subscriptions: write): deleting an account cancels its subscription with it.
    pub stripe_key: Option<String>,
    /// Where Stripe's API is. `None`: `https://api.stripe.com` (tests run their own).
    pub stripe_api: Option<String>,
    /// Origins the web app is served from, which may call the API (CORS):
    /// `WEB_ORIGIN` and any the operator adds (DESIGN "The web app").
    pub web_origins: Vec<String>,
    /// Serve the web app's static bundle at `/app/` (`PLAINTEXT_WEB=1`).
    pub web: bool,
    /// `/app/` sends people to the copy at getplaintext.org instead (`PLAINTEXT_WEB=moved`):
    /// for a server that served the app and stopped.
    pub web_moved: bool,
    /// Where Stripe sends people once they've paid. With it, instead of `checkout`,
    /// the server makes a Stripe Checkout Session for each person it offers one to
    /// (`checkout_session`), with `stripe_key` (which may then create Checkout Sessions too).
    pub stripe_success: Option<String>,
    /// Sell those sessions through Stripe's Managed Payments (`managed_payments[enabled]`):
    /// Stripe is the merchant of record and handles sales tax (`PLAINTEXT_STRIPE_MANAGED_PAYMENTS=1`).
    pub stripe_managed: bool,
    /// Stripe's customer portal (its login link), where people paying through Stripe
    /// manage their subscription: `GET /v1/account`'s `manage` for them.
    pub stripe_portal: Option<String>,
    /// Google Play billing (`store::play`): the app, its products and the service account.
    pub play: Option<Play>,
    /// Where Google's Play Developer API is. `None`: Google's (tests run their own).
    pub play_api: Option<String>,
    /// App Store billing (`store::apple`): the app and its products.
    pub apple: Option<Apple>,
    /// The root App Store JWS chains lead to (DER). `None`: Apple Root CA - G3 (tests make their own).
    pub apple_root: Option<Vec<u8>>,
    /// Take the stores' test purchases too (Play's license testers, the App Store's
    /// sandbox: TestFlight and App Review), which cost nothing.
    pub store_tests: bool,
    /// What `GET /v1/account` shows each person until they dismiss it (`notice`).
    pub notice: Option<Notice>,
    /// When every app started warning that an account read-only for 12 months with
    /// no sign-in may be deleted (seconds since 1970): `purge` deletes such accounts,
    /// counting those 12 months from here at the earliest. `None`: it never runs
    /// (`PLAINTEXT_PURGE_SINCE`, unset on self-hosted servers).
    pub purge_since: Option<u64>,
    /// A Mailgun API key and sending domain (`PLAINTEXT_MAILGUN_API_KEY`,
    /// `PLAINTEXT_MAILGUN_DOMAIN`): `purge` emails an account Stripe has a customer
    /// for `PURGE_NOTICE` before deleting it. `None`: it never deletes such an account.
    pub mailgun: Option<(String, String)>,
    /// Where Mailgun's API is. `None`: `https://api.mailgun.net` (tests run their own).
    pub mailgun_api: Option<String>,
    /// The bucket attachments are kept in (`PLAINTEXT_S3_*`). `None`: the
    /// database, as files that are already there stay until `move_files_to_s3`.
    pub s3: Option<S3>,
    /// Teams (`PLAINTEXT_TEAMS=1`, DESIGN "Teams"): one person pays for others,
    /// per seat through Stripe. Off: every `/v1/team` route is 404.
    pub teams: bool,
    /// `PLAINTEXT_STATS_TOKEN`: the bearer token `GET /v1/stats` asks for. Unset: that route is 404. Not public,
    /// since a made-up campaign code sent to one person would tell whoever polled it whether they signed up.
    pub stats_token: Option<String>,
}

// ---------- Pairing (DESIGN "Signing in by showing a code") ----------

/// How long a pairing mailbox stays open.
const PAIRING_TTL: u64 = 300;
/// Mailboxes one address (or IPv6 /64) may open an hour, on every server.
const PAIRINGS_PER_HOUR: u32 = 20;
/// Mailboxes open at once, from everyone: past this, new ones wait for old ones to expire.
const PAIRINGS_OPEN: u64 = 10_000;
/// How long `take` waits for an answer: well under clients' and proxies' timeouts.
const PAIRING_WAIT: std::time::Duration = std::time::Duration::from_secs(20);
/// The largest answer: a sign-in code sealed twice.
const PAIRING_ANSWER: usize = 4096;
const PAIRING_GONE: (StatusCode, &str) = (StatusCode::NOT_FOUND, "this code expired or was already used: show a new one on the new device");

/// A new device opens a mailbox for its keys. No session: it has none yet.
async fn start_pairing(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    axum::Extension(limiter): axum::Extension<Arc<Limiter>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Json(req): Json<PairingStart>,
) -> R<Json<PairingStarted>> {
    if !valid_pairing_pk(&req.pk.0) || req.device.trim().is_empty() || req.device.len() > 200 {
        return Err((BAD, "pairing key or device name"));
    }
    let ip = peer_ip(&cfg, &h, peer.ip());
    if !limiter.take((net(ip), Limit::Pairing), PAIRINGS_PER_HOUR) {
        return Err((StatusCode::TOO_MANY_REQUESTS, "too many sign-in codes from your address; try again in an hour"));
    }
    let db = lock(&db);
    let open: u64 = db.query_row("SELECT COUNT(*) FROM pairings WHERE expires > ?", [now()], |r| r.get(0)).map_err(db_err)?;
    if open >= PAIRINGS_OPEN {
        // A refusal here doesn't use up the address's hour.
        limiter.give_back((net(ip), Limit::Pairing));
        return Err((StatusCode::SERVICE_UNAVAILABLE, "too many sign-in codes are open on this server; try again in a few minutes"));
    }
    let (id, token) = (random::<16>()?, hex::encode(random::<32>()?));
    db.execute(
        "INSERT INTO pairings(id, token_hash, pk, device, ip, expires) VALUES (?, ?, ?, ?, ?, ?)",
        params![&id[..], &sha256(token.as_bytes())[..], req.pk.0, req.device, ip.to_string(), now() + PAIRING_TTL],
    )
    .map_err(db_err)?;
    Ok(Json(PairingStarted { id: Hex(id), token }))
}

/// A signed-in person's device reads the mailbox it scanned the code of.
async fn pairing(State(db): State<Db>, h: HeaderMap, Path(id): Path<Hex>) -> R<Json<PairingInfo>> {
    let db = lock(&db);
    if !caller(&db, &h)?.human {
        return Err(DENIED);
    }
    let (pk, device, ip) = db
        .query_row("SELECT pk, device, ip FROM pairings WHERE id = ? AND expires > ? AND sealed IS NULL", params![&id.0[..], now()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()
        .map_err(db_err)?
        .ok_or(PAIRING_GONE)?;
    Ok(Json(PairingInfo { pk: B64(pk), device, ip }))
}

/// Its answer, once.
async fn answer_pairing(State(db): State<Db>, axum::Extension(takers): axum::Extension<Takers>, h: HeaderMap, Path(id): Path<Hex>, Json(req): Json<PairingAnswer>) -> R<StatusCode> {
    check_size(&req.sealed, PAIRING_ANSWER)?;
    let db = lock(&db);
    if !caller(&db, &h)?.human {
        return Err(DENIED);
    }
    let n = db
        .execute("UPDATE pairings SET sealed = ? WHERE id = ? AND expires > ? AND sealed IS NULL", params![req.sealed.0, &id.0[..], now()])
        .map_err(db_err)?;
    if n == 0 {
        return Err(PAIRING_GONE);
    }
    takers.1.notify_waiters();
    Ok(StatusCode::NO_CONTENT)
}

/// Mailboxes a `take` is waiting on, each with the one wait it serves: a new take ends
/// the one before (a client whose connection dropped without a FIN comes back to a
/// wait the server still holds, which would otherwise take the answer to nowhere), so
/// whoever opened one can't hold many waits open on it. Waits sleep until some mailbox
/// is answered (the `Notify`), rather than asking the database over and over.
#[derive(Clone, Default)]
struct Takers(Arc<Mutex<HashMap<Id, Arc<tokio::sync::Notify>>>>, Arc<tokio::sync::Notify>);

/// A `take` in progress, woken when a newer one ends it; its mailbox is free again
/// when it ends, or its client goes, unless a newer one took over.
struct Taking(Takers, Id, Arc<tokio::sync::Notify>);

impl Taking {
    fn current(&self) -> bool {
        lock(&(self.0).0).get(&self.1).is_some_and(|n| Arc::ptr_eq(n, &self.2))
    }
}

impl Drop for Taking {
    fn drop(&mut self) {
        let mut takers = lock(&(self.0).0);
        if takers.get(&self.1).is_some_and(|n| Arc::ptr_eq(n, &self.2)) {
            takers.remove(&self.1);
        }
    }
}

/// The new device waits for the answer, and takes it and the mailbox away.
async fn take_pairing(State(db): State<Db>, axum::Extension(takers): axum::Extension<Takers>, Path(id): Path<Hex>, Json(req): Json<PairingTake>) -> R<Json<PairingTaken>> {
    let deadline = tokio::time::Instant::now() + PAIRING_WAIT;
    let token = sha256(req.token.as_bytes());
    let mut taking: Option<Taking> = None;
    loop {
        // Listening before the look, so an answer between the two still wakes this.
        let answered = takers.1.notified();
        tokio::pin!(answered);
        answered.as_mut().enable();
        {
            let db = lock(&db);
            let sealed: Option<Vec<u8>> = db
                .query_row("SELECT sealed FROM pairings WHERE id = ? AND token_hash = ? AND expires > ?", params![&id.0[..], &token[..], now()], |r| r.get(0))
                .optional()
                .map_err(db_err)?
                .ok_or(PAIRING_GONE)?;
            match &taking {
                // Only the token's holder gets here, so only it ends an older wait.
                None => {
                    let me = Arc::new(tokio::sync::Notify::new());
                    if let Some(old) = lock(&takers.0).insert(id.0, me.clone()) {
                        // A permit, so the old wait ends even if it isn't asleep yet.
                        old.notify_one();
                    }
                    taking = Some(Taking(takers.clone(), id.0, me));
                }
                // Checked under the database's lock, so an ended wait never takes the answer.
                Some(t) if !t.current() => return Err((StatusCode::CONFLICT, "a newer wait for this code's answer took over")),
                Some(_) => {}
            }
            if let Some(sealed) = sealed {
                db.execute("DELETE FROM pairings WHERE id = ?", [&id.0[..]]).map_err(db_err)?;
                return Ok(Json(PairingTaken { sealed: Some(B64(sealed)) }));
            }
        }
        let ended = taking.as_ref().expect("registered above").2.clone();
        let woken = async {
            tokio::select! {
                _ = answered => {}
                _ = ended.notified() => {}
            }
        };
        if tokio::time::timeout_at(deadline, woken).await.is_err() {
            return Ok(Json(PairingTaken { sealed: None }));
        }
    }
}

/// The longest notice text (`PLAINTEXT_NOTICE`), in bytes: room to quote an old and a
/// new paragraph of the terms, still short enough to read in a dialog.
pub const NOTICE_MAX: usize = 4000;

/// `Config::notice` from `PLAINTEXT_NOTICE` and `PLAINTEXT_NOTICE_URL`: its id is
/// the hash of both, so a notice that's reworded shows again, even to those who dismissed it.
pub fn notice(text: &str, url: Option<&str>) -> Notice {
    let id = hex::encode(&sha256(format!("{text}\0{}", url.unwrap_or_default()).as_bytes())[..16]);
    Notice { id, text: text.into(), url: url.map(Into::into) }
}

/// Whether any comma-separated `PLAINTEXT_URL` entry is an `https://` address
/// (`Config::hsts`); read before `crypto::server_host` drops the scheme.
pub fn https_url(urls: &str) -> bool {
    urls.split(',').any(|u| u.trim().get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")))
}

/// Serve `app` with each connection's address, which the rate limits need.
pub async fn serve(listener: tokio::net::TcpListener, db: Connection, cfg: Config) -> std::io::Result<()> {
    axum::serve(listener, app(db, cfg).into_make_service_with_connect_info::<SocketAddr>()).await
}

fn app(db: Connection, cfg: Config) -> Router {
    let db: Db = Arc::new(Mutex::new(db));
    let weak = Arc::downgrade(&db);
    let purge_cfg = cfg.clone();
    std::thread::spawn(move || {
        while let Some(db) = weak.upgrade() {
            if let Err(e) = cleanup(&lock(&db)) {
                eprintln!("cleanup failed: {e}");
            }
            let customers = purge(&db, &purge_cfg);
            drop(db);
            if !customers.is_empty() {
                cancel_subscriptions(&purge_cfg, customers, "its account was deleted after a year read-only with no sign-in");
            }
            std::thread::sleep(std::time::Duration::from_secs(600));
        }
    });
    if let Some(s3) = cfg.s3.clone() {
        let weak = Arc::downgrade(&db);
        std::thread::spawn(move || {
            while let Some(db) = weak.upgrade() {
                sweep(&db, &s3);
                drop(db);
                std::thread::sleep(SWEEP_EVERY);
            }
        });
    }
    let hsts = cfg.hsts;
    let (web, web_moved) = (cfg.web, cfg.web_moved);
    let home: Arc<str> = home_page(&cfg).into();
    let origins = Arc::new(cfg.web_origins.clone());
    let limiter = Arc::new(Limiter::new(cfg.limit_clock.unwrap_or(now)));
    let limits = axum::middleware::from_fn(rate_limit);
    let gate = Arc::new(Gate::new(BODIES_KIB, BODIES_KIB_EACH));
    let big = |max: usize, role: Option<Role>| (axum::middleware::from_fn_with_state(Big { db: db.clone(), gate: gate.clone(), max, role }, signed_in), DefaultBodyLimit::max(max));
    Router::new()
        .route("/v1/signup", post(signup).layer(limits.clone()))
        .route("/v1/agents", post(create_agent))
        .route("/v1/login", post(login).layer(limits.clone()))
        .route("/v1/login/finish", post(finish_login).layer(limits.clone()))
        .route("/v1/login/approve/{challenge}", get(approval).post(approve).layer(limits))
        .route("/v1/pairing", post(start_pairing))
        .route("/v1/pairing/{id}", get(pairing).put(answer_pairing))
        .route("/v1/pairing/{id}/take", post(take_pairing))
        .route("/v1/login/key", get(|| async { page(include_str!("key.html"), "text/html; charset=utf-8") }))
        .route("/v1/login/key.js", get(|| async { page(include_str!("key.js"), "text/javascript; charset=utf-8") }))
        .route("/v1/account/signin-keys", get(signin_keys).post(change_signin_keys))
        .route("/v1/logout", post(logout))
        .route("/v1/account/trust/revoke", post(revoke_trust))
        .route("/v1/account", get(account).delete(delete_account))
        .route("/v1/account/notice", post(dismiss_notice))
        .route("/v1/account/keyring", put(put_keyring.layer(big(VAULT_BODY, None))))
        .route("/v1/account/keyring/previous", get(previous_keyring))
        .route("/v1/account/password", post(change_password))
        .route("/v1/sessions", get(sessions))
        .route("/v1/sessions/{id}", axum::routing::delete(end_session))
        .route("/v1/info", get(info))
        .route("/v1/stats", get(stats))
        .route("/v1/count", post(count))
        .route("/v1/users", get(users))
        .route("/v1/users/{name}", get(user).delete(delete_user))
        .route("/v1/users/{name}/disable", post(disable_user))
        .route("/v1/users/{name}/enable", post(enable_user))
        .route("/v1/users/{name}/plan", put(set_plan))
        .route("/v1/billing/stripe", post(stripe.layer(DefaultBodyLimit::max(BLOB_BODY))))
        .route("/v1/billing/play", post(store::play))
        .route("/v1/billing/play/rtdn", post(store::play_rtdn))
        .route("/v1/billing/apple", post(store::apple))
        .route("/v1/billing/apple/notify", post(store::apple_notify.layer(DefaultBodyLimit::max(BLOB_BODY))))
        .route("/v1/invites", get(list_invites).post(create_invite))
        .route("/v1/invites/{id}", axum::routing::delete(take_back_invite))
        .route("/v1/team", get(team::get).post(team::create).delete(team::remove))
        .route("/v1/team/invites", post(team::invite))
        .route("/v1/team/invites/{name}", axum::routing::delete(team::uninvite))
        .route("/v1/team/join", post(team::join))
        .route("/v1/team/decline", post(team::decline))
        .route("/v1/team/members/{name}", axum::routing::delete(team::remove_member))
        .route("/v1/team/seats", put(team::set_seats))
        .route("/v1/team/owner", put(team::set_owner))
        .route("/v1/vaults", post(create_vault.layer(big(VAULT_BODY, None))))
        .route("/v1/vaults/{id}", get(get_vault).put(put_vault.layer(big(VAULT_BODY, Some(Role::Writer)))))
        .route("/v1/vaults/{id}/roster", post(update_roster.layer(big(VAULT_BODY, Some(Role::Owner)))))
        .route("/v1/vaults/{id}/stage", post(stage.layer(big(VAULT_BODY, Some(Role::Writer)))))
        .route("/v1/vaults/{id}/leave", post(leave))
        .route("/v1/vaults/{id}/audit", get(audit).post(report_use))
        .route("/v1/agents/{name}/activity", get(agent_activity).delete(clear_activity))
        .route("/v1/vaults/{id}/files", get(list_files))
        .route("/v1/vaults/{id}/files/{fid}", get(get_file).put(put_file.layer(big(MAX_FILE, Some(Role::Writer)))).delete(delete_file))
        .route("/v1/vaults/{id}/files/{fid}/restore", post(restore_file))
        .route("/v1/approvals", get(approvals).delete(withdraw_approvals))
        .route("/v1/approvals/{id}", post(answer_approval))
        .route("/v1/messages", get(inbox).post(send_message.layer(big(BLOB_BODY, None))))
        .route("/v1/messages/{id}", axum::routing::delete(delete_message))
        .route("/v1/links", get(list_links).post(create_link.layer(big(BLOB_BODY, None))))
        // HEAD would otherwise run the GET handler and use up a view.
        .route("/v1/links/{id}", get(open_link).head(|| async { StatusCode::METHOD_NOT_ALLOWED }).delete(delete_link))
        .route("/health", get(|| async { "ok" }))
        // What a browser opening the server's address sees, as self-hosting dashboards do: where the web app is
        // served here, the app; otherwise a static page saying how to connect.
        .route("/", get(move || async move {
            if web {
                axum::response::Redirect::to("/app/").into_response()
            } else if web_moved {
                // This address opened the app while it was served here, so it is bookmarked too (`web::routes`).
                ([web::CLEAR], page(home.as_ref().to_owned(), "text/html; charset=utf-8")).into_response()
            } else {
                page(home.as_ref().to_owned(), "text/html; charset=utf-8")
            }
        }))
        // Lets Plaintext's iPhone, iPad and Mac app ask a security key for this host's RP ID, where the app
        // names it among its associated domains (Plaintext Cloud: DESIGN "Where security keys work").
        // Harmless elsewhere: Apple reads it only for the domains an app's own signature lists.
        .route("/.well-known/apple-app-site-association", get(|| async { ([(header::CONTENT_TYPE, "application/json")], APPLE_APP_SITE_ASSOCIATION) }))
        .layer(DefaultBodyLimit::max(SMALL_BODY))
        .layer(axum::middleware::map_response(|mut r: Response| async {
            r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            r
        }))
        .layer(axum::Extension(cfg))
        .layer(axum::Extension(limiter))
        .layer(axum::Extension(Takers::default()))
        .with_state(db)
        .merge(web::routes(web, web_moved))
        // Outer, so preflights never reach the routes, and refusals carry it too.
        .layer(axum::middleware::from_fn_with_state(origins, web::cors))
        // Outermost, so 404s and body-limit refusals carry it too.
        .layer(axum::middleware::map_response(move |mut r: Response| async move {
            if hsts {
                r.headers_mut().insert(header::STRICT_TRANSPORT_SECURITY, HeaderValue::from_static("max-age=31536000"));
            }
            r.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
            r
        }))
}

/// Apple's associated-domains file: the app (team ACWP4F58HZ) may use this host's passkeys and security keys.
pub const APPLE_APP_SITE_ASSOCIATION: &str = r#"{"webcredentials":{"apps":["ACWP4F58HZ.com.borodutch.plaintext"]}}"#;

/// Bytes of large request bodies the server holds at once, in KiB (`Gate`); parsing one takes a few times its size.
const BODIES_KIB: u32 = 512 << 10;
/// One person's share of that, their agents' requests included: room for the largest body (`MAX_FILE`).
const BODIES_KIB_EACH: u32 = 128 << 10;
/// The slowest a large body may come, in bytes a second after a first half minute, counted from its start; nor may it
/// pause for half a minute. One that falls behind or stops (a stalled upload, a client that went away) fails and gives
/// its room in the `Gate` back.
const BODY_RATE: u64 = 16 << 10;

/// Holds the large request bodies being read and handled to a total, and each person to a share of it: a request
/// waits for room before its body is read, so parallel uploads from signed-in accounts can't fill the memory.
struct Gate {
    all: Arc<Semaphore>,
    each_kib: u32,
    each: Mutex<HashMap<String, Arc<Semaphore>>>,
}

/// Room a request holds in the `Gate` until every copy (the request's, an upload's) is dropped; none for a body of at
/// most `SMALL_BODY`, which any route takes anyway.
#[derive(Clone)]
struct Held(#[allow(dead_code)] Option<Arc<(OwnedSemaphorePermit, OwnedSemaphorePermit)>>);

impl Gate {
    fn new(all_kib: u32, each_kib: u32) -> Self {
        Gate { all: Arc::new(Semaphore::new(all_kib as usize)), each_kib, each: Mutex::default() }
    }

    /// Waits for room for `bytes` of `payer`'s, theirs first, so one person waiting never holds up the rest.
    async fn admit(&self, payer: &str, bytes: usize) -> Held {
        let kib = (bytes.div_ceil(1024).max(1) as u32).min(self.each_kib);
        let mine = {
            let mut each = lock(&self.each);
            // Shares nobody holds or waits for go, now and then.
            if each.len() >= 1000 {
                each.retain(|_, s| Arc::strong_count(s) > 1);
            }
            each.entry(payer.to_owned()).or_insert_with(|| Arc::new(Semaphore::new(self.each_kib as usize))).clone()
        };
        let mine = mine.acquire_many_owned(kib).await.expect("never closed");
        let all = self.all.clone().acquire_many_owned(kib).await.expect("never closed");
        Held(Some(Arc::new((mine, all))))
    }
}

/// When a body started at `start` must have brought more than `read` bytes (`BODY_RATE`).
fn body_deadline(start: tokio::time::Instant, read: u64) -> tokio::time::Instant {
    start + std::time::Duration::from_secs(30) + std::time::Duration::from_millis(read * 1000 / BODY_RATE)
}

/// A request body that fails once it falls behind `BODY_RATE` (a whole body of `len` bytes comes by
/// `body_deadline(start, len)`) or brings nothing for half a minute.
struct Timed {
    body: axum::body::Body,
    start: tokio::time::Instant,
    read: u64,
    until: std::pin::Pin<Box<tokio::time::Sleep>>,
}

impl Timed {
    fn new(body: axum::body::Body) -> Self {
        let start = tokio::time::Instant::now();
        Timed { body, start, read: 0, until: Box::pin(tokio::time::sleep_until(body_deadline(start, 0))) }
    }
}

impl axum::body::HttpBody for Timed {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Result<http_body::Frame<Bytes>, axum::Error>>> {
        let this = self.get_mut();
        if this.until.as_mut().poll(cx).is_ready() {
            return std::task::Poll::Ready(Some(Err(axum::Error::new("the request body came too slowly"))));
        }
        let frame = std::pin::Pin::new(&mut this.body).poll_frame(cx);
        if let std::task::Poll::Ready(Some(Ok(f))) = &frame {
            this.read += f.data_ref().map_or(0, |d| d.len() as u64);
            let idle = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
            this.until.as_mut().reset(body_deadline(this.start, this.read).min(idle));
        }
        frame
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.body.size_hint()
    }
}

/// Reads and drops what's left of a refused request's body, up to `max` and as long as it keeps up (`Timed`), holding
/// none of it, so a client still sending it then reads the refusal rather than a broken connection. Not when the
/// client waits to be asked for it (`Expect: 100-continue`): it then gets the refusal before it sends anything.
async fn drain(req: Request, max: usize) {
    if req.headers().get(header::EXPECT).is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"100-continue")) {
        return;
    }
    let mut body = Timed::new(req.into_body());
    while body.read <= max as u64 {
        match std::future::poll_fn(|cx| axum::body::HttpBody::poll_frame(std::pin::Pin::new(&mut body), cx)).await {
            Some(Ok(_)) => {}
            _ => return,
        }
    }
}

/// A large-body route's checks before its body is read (`signed_in`): bodies up to `max`, and with `role`, that
/// role in the vault the path names.
#[derive(Clone)]
struct Big {
    db: Db,
    gate: Arc<Gate>,
    max: usize,
    role: Option<Role>,
}

/// Refuses a request without a valid session before its body is read, and with `Big::role`, one without that role
/// in the path's vault, and a file the account it counts against has no room for. Then waits for room to hold the
/// body (`Gate`), which the handler keeps as `Held`, and reads it against a deadline (`BODY_RATE`).
async fn signed_in(State(big): State<Big>, req: Request, next: axum::middleware::Next) -> Response {
    let len = req.headers().get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    if len.is_some_and(|n| n > big.max) {
        // In the words axum uses once the body is read.
        return (StatusCode::PAYLOAD_TOO_LARGE, "Failed to buffer the request body: length limit exceeded").into_response();
    }
    let checked = (|| -> R<String> {
        let db = lock(&big.db);
        let c = caller(&db, req.headers())?;
        // /v1/vaults/{id}, and /files/{fid} for a file.
        let path: Vec<&str> = req.uri().path().split('/').collect();
        if let (Some(min), Some(id)) = (big.role, path.get(3)) {
            let vault = hex_id(id)?;
            // The role only: an agent's approval is the handler's to ask for.
            if let Err(e) = has_role(&db, &vault, &c, min) {
                // As `put_vault` does with a refused push: its stage is never used again.
                if req.method() == axum::http::Method::PUT && path.len() == 4 {
                    db.execute("DELETE FROM staged WHERE vault_id = ? AND username = ?", params![&vault[..], c.username]).map_err(db_err)?;
                }
                return Err(e);
            }
            // Not for an agent whose access here asks first: its approval comes first, in the handler.
            let asks: bool = !c.human
                && db.query_row("SELECT ask FROM members WHERE vault_id = ? AND username = ?", params![&vault[..], c.username], |r| r.get(0)).map_err(db_err)?;
            if let (Some(&"files"), Some(fid), Some(n), Some(cfg), false) = (path.get(4), path.get(5), len, req.extensions().get::<Config>(), asks) {
                file_fits(&db, cfg, &vault, &hex_id(fid)?, n)?;
            }
        }
        Ok(c.payer)
    })();
    let payer = match checked {
        Ok(p) => p,
        Err(e) => {
            // The refusal goes out at once, to a client that reads it before sending the rest too.
            tokio::spawn(drain(req, big.max));
            return e.into_response();
        }
    };
    // A small body (a keyring, most pushes) waits for nobody: any route takes that much anyway. Not a file, whose
    // upload to the bucket goes on holding it after the client has gone (`put_file`).
    let held = match len {
        Some(n) if n <= SMALL_BODY && big.max < MAX_FILE => Held(None),
        _ => big.gate.admit(&payer, len.unwrap_or(big.max)).await,
    };
    let (mut parts, body) = req.into_parts();
    // Kept here as well: a handler's extractors drop the request's extensions before it runs.
    parts.extensions.insert(held.clone());
    let res = next.run(Request::from_parts(parts, axum::body::Body::new(Timed::new(body)))).await;
    drop(held);
    res
}

/// Never a file over one that's there or held (`delete_file`): clients upload each file under a new id, so only a
/// stolen session would replace one, and the sealed bytes an item's hash names would be gone.
fn file_new(db: &Connection, vault: &[u8], file: &[u8]) -> R<()> {
    let there: bool = db
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM files WHERE vault_id = ?1 AND id = ?2) OR EXISTS (SELECT 1 FROM held_files WHERE vault_id = ?1 AND id = ?2)",
            params![vault, file],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    if there {
        return Err((StatusCode::CONFLICT, "this file is already stored"));
    }
    Ok(())
}

/// Whether a new `file` of `len` bytes fits the account `vault` counts against, as `put_file` judges the upload once
/// it's read, so it's refused before it's sent.
fn file_fits(db: &Connection, cfg: &Config, vault: &[u8], file: &[u8], len: usize) -> R<()> {
    file_new(db, vault, file)?;
    let payer = creator(db, vault)?;
    let Some((quota, full)) = limit(db, cfg, payer.as_deref())? else { return Ok(()) };
    let before = usage(db, payer.as_deref())?;
    let after = before + len as u64;
    if after > quota && after > before {
        return Err(full);
    }
    Ok(())
}

// ---------- Rate limits ----------

/// Signups, and failed logins, per client address and hour on open servers.
const SIGNUPS_PER_HOUR: u32 = 10;
const FAILED_LOGINS_PER_HOUR: u32 = 30;

/// Addresses tracked per hour; past this, new addresses are refused until the hour ends.
const LIMITER_KEYS: usize = 100_000;

// ponytail: in-memory windows per clock hour, so they reset on restart and aren't
// shared between processes. Move to SQLite or the proxy if the server ever runs as several.
struct Limiter {
    clock: fn() -> u64,
    windows: Mutex<(u64, HashMap<LimitKey, u32>)>,
}

/// What a client address is limited in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Limit {
    Login,
    Signup,
    Pairing,
    /// Steps of visits to getplaintext.org (`count`).
    Count,
    /// Failed Google Play purchase checks, each a call to Google (`store::play`).
    Billing,
}

type LimitKey = (IpAddr, Limit);

impl Limiter {
    fn new(clock: fn() -> u64) -> Self {
        Limiter { clock, windows: Mutex::default() }
    }

    /// Takes one attempt for `key` if it has any left this hour.
    fn take(&self, key: LimitKey, max: u32) -> bool {
        let mut guard = lock(&self.windows);
        let (hour, map) = &mut *guard;
        let this_hour = (self.clock)() / 3600;
        if *hour != this_hour {
            *hour = this_hour;
            map.clear();
        }
        // Visit steps take at most half the table, so counting visits never crowds out signups or pairings.
        if key.1 == Limit::Count && map.len() >= LIMITER_KEYS / 2 && !map.contains_key(&key) {
            return false;
        }
        // A full table refuses new signups and pairings but lets logins and purchases through, so
        // nobody can lock everyone out by filling it (a login needs the Secret Key anyway).
        if map.len() >= LIMITER_KEYS && !map.contains_key(&key) {
            return matches!(key.1, Limit::Login | Limit::Billing);
        }
        let n = map.entry(key).or_insert(0);
        if *n >= max {
            return false;
        }
        *n += 1;
        true
    }

    fn give_back(&self, key: LimitKey) {
        if let Some(n) = lock(&self.windows).1.get_mut(&key) {
            *n = n.saturating_sub(1);
        }
    }
}

/// The hosts logins and account deletions must be signed for.
fn own_hosts(cfg: &Config, h: &HeaderMap) -> R<Vec<String>> {
    if !cfg.hosts.is_empty() {
        return Ok(cfg.hosts.clone());
    }
    // Without PLAINTEXT_URL the Host header is all we have, and a look-alike
    // server relaying a login sets it to anything. Only this machine can be trusted.
    let host = h.get(header::HOST).and_then(|v| v.to_str().ok()).map(server_host).filter(|h| loopback(h));
    Ok(vec![host.ok_or((StatusCode::FORBIDDEN, "this server doesn't know its own address: its operator needs to set PLAINTEXT_URL"))?])
}

/// `localhost`, a loopback IPv4 address or `[::1]`, optionally with a port, and nothing else.
fn loopback(host: &str) -> bool {
    let (name, rest) = match host.strip_prefix('[') {
        Some(r) => r.split_once(']').unwrap_or(("", "")),
        None => host.find(':').map_or((host, ""), |i| host.split_at(i)),
    };
    let port_ok = rest.is_empty() || rest.strip_prefix(':').is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    port_ok && (name == "localhost" || name.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()))
}

/// The network an address is on: IPv6 counts per /64, since one host usually has the whole block.
fn net(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !((1u128 << 64) - 1))),
        v4 => v4,
    }
}

/// The client's own address: the connection's, or behind a trusted proxy the one it adds.
fn peer_ip(cfg: &Config, h: &HeaderMap, peer: IpAddr) -> IpAddr {
    // Proxies append to the header or add another one; either way the last entry is theirs.
    let forwarded = || {
        let last = h.get_all("x-forwarded-for").iter().next_back()?.to_str().ok()?.rsplit(',').next()?.trim();
        // Some proxies add a port (`1.2.3.4:5678`, `[::1]:80`) or brackets.
        last.parse::<SocketAddr>().map(|a| a.ip()).or_else(|_| last.trim_start_matches('[').trim_end_matches(']').parse()).ok()
    };
    if cfg.trust_proxy { forwarded().unwrap_or(peer) } else { peer }.to_canonical()
}

async fn rate_limit(
    axum::Extension(cfg): axum::Extension<Config>,
    axum::Extension(limiter): axum::Extension<Arc<Limiter>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
    next: axum::middleware::Next,
) -> Response {
    if !cfg.open_signup {
        return next.run(req).await;
    }
    let signup = req.uri().path() == "/v1/signup";
    let finish = req.uri().path() == "/v1/login/finish";
    let key = (net(peer_ip(&cfg, req.headers(), peer.ip())), if signup { Limit::Signup } else { Limit::Login });
    let allowed = limiter.take(key, if signup { SIGNUPS_PER_HOUR } else { FAILED_LOGINS_PER_HOUR });
    let too_many = || (StatusCode::TOO_MANY_REQUESTS, "too many attempts from your address; try again in an hour").into_response();
    if signup {
        return if allowed { next.run(req).await } else { too_many() };
    }
    // A correct login always works, even past the limit: others behind the same
    // address mustn't be able to lock everyone out, and the login key can't be guessed.
    // Successful logins don't count either: agents sign in on every run. Nor does asking
    // whether the approval page has approved a sign-in yet (409), which clients repeat while waiting.
    let resp = next.run(req).await;
    match (resp.status().is_success() || (finish && resp.status() == StatusCode::CONFLICT), allowed) {
        (true, true) => {
            limiter.give_back(key);
            resp
        }
        (false, false) => too_many(),
        _ => resp,
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).expect("clock after 1970").as_millis() as u64
}

fn now() -> u64 {
    now_ms() / 1000
}

fn db_err<E>(_: E) -> (StatusCode, &'static str) {
    (StatusCode::INTERNAL_SERVER_ERROR, "database error")
}

fn check_blob(b: &B64) -> R<()> {
    check_size(b, MAX_BLOB)
}

fn check_size(b: &B64, max: usize) -> R<()> {
    if b.0.is_empty() || b.0.len() > max {
        return Err((BAD, "blob size"));
    }
    Ok(())
}

fn parse<T: DeserializeOwned>(s: &Signed) -> R<T> {
    serde_json::from_slice(&s.body.0).map_err(|_| (BAD, "malformed document"))
}

fn json(s: &Signed) -> String {
    serde_json::to_string(s).expect("serializable")
}

fn hex_id(s: &str) -> R<[u8; 16]> {
    let mut id = [0u8; 16];
    hex::decode_to_slice(s, &mut id).map_err(|_| (BAD, "bad id"))?;
    Ok(id)
}

/// The signed-in caller.
struct Caller {
    id: Vec<u8>,
    username: String,
    human: bool,
    admin: bool,
    token_hash: Vec<u8>,
    /// Whose quota the caller's links and messages count against: an agent's owner.
    payer: String,
    /// A child agent (DESIGN "Agents"), which makes no agents or vaults.
    child: bool,
}

fn caller(db: &Connection, h: &HeaderMap) -> R<Caller> {
    let token = h
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or((StatusCode::UNAUTHORIZED, "no token"))?;
    let th = sha256(token.as_bytes()).to_vec();
    db.query_row(
        "SELECT a.id, a.username, a.kind, a.admin, COALESCE(a.owner, a.username), a.parent IS NOT NULL FROM sessions s JOIN accounts a ON a.id = s.account_id
         WHERE s.token_hash = ? AND s.expires > ? AND a.disabled = 0",
        params![&th, now()],
        |r| Ok(Caller { id: r.get(0)?, username: r.get(1)?, human: r.get::<_, String>(2)? == "human", admin: r.get(3)?, token_hash: th.clone(), payer: r.get(4)?, child: r.get(5)? }),
    )
    .optional()
    .map_err(db_err)?
    .ok_or((StatusCode::UNAUTHORIZED, "bad token"))
}

/// The identity signing key the server holds for `username`.
fn sign_pk(db: &Connection, username: &str) -> R<Vec<u8>> {
    let s: String = db
        .query_row("SELECT identity FROM accounts WHERE username = ?", [username], |r| r.get(0))
        .optional()
        .map_err(db_err)?
        .ok_or((BAD, "unknown user"))?;
    let signed: Signed = serde_json::from_str(&s).map_err(db_err)?;
    Ok(parse::<Identity>(&signed)?.sign_pk.0)
}

/// The largest signed body of each kind: its sealed part in base64, with room
/// for the rest. Checked before anything is parsed.
fn max_body(domain: &str) -> usize {
    match domain {
        // An ML-KEM-768 key is 1184 bytes and a signing key (Ed25519 ‖ ML-DSA-65)
        // 1984, 4228 in base64 together.
        "identity" => 8 << 10,
        // Up to 1000 members, each with an ML-KEM key and a signing key.
        "roster" => 6 << 20,
        "leave" => 256,
        "message" => MAX_BLOB / 3 * 4 + (4 << 10),
        // Only the envelope, which signs the sealed part's hash (that part is kept
        // only for the latest manifest; envelopes are kept for good).
        "manifest" => 512,
        _ => 0,
    }
}

fn verify_signed(db: &Connection, s: &Signed, domain: &str, expected_signer: &str) -> R<()> {
    if s.signer != expected_signer {
        return Err((BAD, "signer must be you"));
    }
    if s.body.0.len() > max_body(domain) {
        return Err((BAD, "document too large"));
    }
    verify(&sign_pk(db, &s.signer)?, domain, &s.body.0, &s.sig.0).map_err(|_| (BAD, "bad signature"))
}

/// The caller's active role in a vault.
fn role(db: &Connection, vault: &[u8], username: &str) -> R<Option<Role>> {
    let r: Option<String> = db
        .query_row(
            "SELECT role FROM members WHERE vault_id = ? AND username = ? AND (expires IS NULL OR expires > ?)",
            params![vault, username, now()],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_err)?;
    Ok(r.and_then(|r| serde_json::from_value(serde_json::Value::String(r)).ok()))
}

/// Whether `username` may only add to the vault: no item or file it writes may already be there, and it deletes none.
fn add_only(db: &Connection, vault: &[u8], username: &str) -> R<bool> {
    db.query_row("SELECT add_only FROM members WHERE vault_id = ? AND username = ?", params![vault, username], |r| r.get(0))
        .optional()
        .map(|x| x.unwrap_or(false))
        .map_err(db_err)
}

const ADD_ONLY: (StatusCode, &str) = (StatusCode::FORBIDDEN, "you may only add new items to this vault");

/// Every vault request but leaving goes through here: the role, and an agent's approval (`need_approval`). Leaving
/// checks the approval only where it would let a parent into its child vaults (`leave`).
fn need_role(db: &Connection, vault: &[u8], c: &Caller, min: Role) -> R<()> {
    has_role(db, vault, c, min)?;
    need_approval(db, vault, c)
}

/// `need_role` without the approval.
fn has_role(db: &Connection, vault: &[u8], c: &Caller, min: Role) -> R<()> {
    match role(db, vault, &c.username)? {
        Some(r) if r >= min => Ok(()),
        Some(_) => Err(DENIED),
        None => Err((StatusCode::NOT_FOUND, "no such vault")),
    }
}

/// How long an owner's approval of an agent's session lasts at most, in seconds; then it asks again.
const APPROVAL_TTL: u64 = 12 * 3600;
/// How long a request waits unanswered: an agent still trying after that asks afresh, so one that gave up fades away.
const ASK_TTL: u64 = 3600;
/// Requests of one agent an owner is shown at once, the newest; the others wait their turn. Each is a session (a
/// sign-in, which the login limits slow) and a vault, and goes with the session.
const MAX_ASKING: u64 = 20;
/// 423, which clients tell from every other refusal: the agent waits, rather than drop the vault.
const WAITING: (StatusCode, &str) = (StatusCode::LOCKED, "waiting for the agent's owner to approve this session in their Inbox");
const TURNED_DOWN: (StatusCode, &str) = (StatusCode::FORBIDDEN, "the agent's owner turned this session down for this vault");

/// An agent whose access to `vault` asks its owner first gets nothing of it (roster, manifests, items, key or
/// files) in a session the owner hasn't let in (DESIGN "Agents"). The first refusal asks them, in their Inbox.
fn need_approval(db: &Connection, vault: &[u8], c: &Caller) -> R<()> {
    if c.human {
        return Ok(());
    }
    let parent: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM vaults WHERE id = ? AND parent = ?)", params![vault, c.username], |r| r.get(0)).map_err(db_err)?;
    if parent {
        let_in_everywhere(db, c)?;
    }
    let ask: bool = db
        .query_row(
            "SELECT ask FROM members WHERE vault_id = ? AND username = ? AND (expires IS NULL OR expires > ?)",
            params![vault, c.username, now()],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if !ask {
        return Ok(());
    }
    let t = now();
    let row: Option<(Option<bool>, u64, u64)> = db
        .query_row("SELECT answer, until, asked FROM approvals WHERE token_hash = ? AND vault_id = ?", params![c.token_hash, vault], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()
        .map_err(db_err)?;
    match row {
        Some((Some(true), until, _)) if until > t => Ok(()),
        Some((Some(false), _, _)) => Err(TURNED_DOWN),
        Some((None, _, asked)) => {
            // Still asking after an hour: the same request, shown again (its id stays, so an answer still lands).
            if asked + ASK_TTL <= t {
                db.execute("UPDATE approvals SET asked = ? WHERE token_hash = ? AND vault_id = ?", params![t, c.token_hash, vault]).map_err(db_err)?;
            }
            Err(WAITING)
        }
        // Never asked, or let in for longer than an approval lasts: a new request.
        _ => {
            db.execute("DELETE FROM approvals WHERE token_hash = ? AND vault_id = ?", params![c.token_hash, vault]).map_err(db_err)?;
            db.execute(
                "INSERT INTO approvals(id, token_hash, vault_id, agent, owner, asked) VALUES(?,?,?,?,?,?)",
                params![&random::<16>()?[..], c.token_hash, vault, c.username, c.payer, t],
            )
            .map_err(db_err)?;
            Err(WAITING)
        }
    }
}

/// A parent agent reads and writes its child vaults' copies only in a session let into every vault where it asks first
/// (`asks_owner`, DESIGN "Agents"): the copies may come from any of them (what a child vault holds is sealed, and the
/// sources it declares are only its word), and those vaults' own requests are what its owner answers, so the copies
/// never ask about it themselves. One turned down turns it down here too. Making a child agent or its vault needs the same.
fn let_in_everywhere(db: &Connection, c: &Caller) -> R<()> {
    let mut first = Ok(());
    for v in asks_owner(db, c)? {
        match need_approval(db, &v, c) {
            Err(e) if e == TURNED_DOWN => {
                return Err((StatusCode::FORBIDDEN, "the agent's owner turned this session down for a vault where it asks first, so it can't make child agents or use their vaults"));
            }
            // On through the rest, so each one asks.
            Err(e) if e == WAITING => {
                if first.is_ok() {
                    first = Err((StatusCode::LOCKED, "waiting for the agent's owner to approve this session in their Inbox, for every vault where it asks first"));
                }
            }
            r => r?,
        }
    }
    first
}

/// The vaults where agent `c` asks its owner first that hold it out of its child vaults (`let_in_everywhere`) and that
/// it doesn't leave while it waits (`leave`): never a child vault (the person may leave an agent's entry there asking),
/// and only one whose roster its owner (or it) signed at some point, the vaults its client accepts (`Vault::apply`).
/// Anyone may list an agent in a vault of theirs, asking first: that holds it out of nothing else.
fn asks_owner(db: &Connection, c: &Caller) -> R<Vec<Vec<u8>>> {
    db.prepare(
        "SELECT m.vault_id FROM members m JOIN vaults v ON v.id = m.vault_id
         WHERE m.username = ?1 AND m.ask = 1 AND (m.expires IS NULL OR m.expires > ?2) AND v.parent IS NULL
           AND EXISTS(SELECT 1 FROM rosters r WHERE r.vault_id = m.vault_id AND json_extract(r.signed, '$.signer') IN (?1, ?3))",
    )
    .map_err(db_err)?
    .query_map(params![c.username, now(), c.payer], |r| r.get(0))
    .map_err(db_err)?
    .collect::<Result<_, _>>()
    .map_err(db_err)
}

/// `GET /v1/approvals`: your agents' sessions waiting for you (`need_approval`), oldest first.
async fn approvals(State(db): State<Db>, h: HeaderMap) -> R<Json<Vec<SessionApproval>>> {
    let db = lock(&db);
    let c = caller(&db, &h)?;
    if !c.human {
        return Err(DENIED);
    }
    let t = now();
    // Only while the session lasts, the agent is still the caller's and still asks there.
    let list = db
        .prepare(
            "SELECT id, agent, vault_id, asked, token_hash FROM (
               SELECT p.id, p.agent, p.vault_id, p.asked, p.token_hash, p.rowid AS n, ROW_NUMBER() OVER (PARTITION BY p.agent ORDER BY p.asked DESC, p.rowid DESC) AS k
               FROM approvals p
               JOIN sessions s ON s.token_hash = p.token_hash
               JOIN accounts a ON a.username = p.agent
               JOIN members m ON m.vault_id = p.vault_id AND m.username = p.agent AND (m.expires IS NULL OR m.expires > ?3)
               WHERE p.owner = ?1 AND a.owner = ?1 AND a.disabled = 0 AND m.ask = 1 AND p.answer IS NULL AND p.asked > ?2 AND s.expires > ?3)
             WHERE k <= ?4 ORDER BY asked, n",
        )
        .map_err(db_err)?
        .query_map(params![c.username, t.saturating_sub(ASK_TTL), t, MAX_ASKING], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?, r.get::<_, Vec<u8>>(2)?, r.get::<_, u64>(3)?, r.get::<_, Vec<u8>>(4)?))
        })
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?
        .into_iter()
        .filter_map(|(id, agent, vault, asked, th)| {
            Some(SessionApproval { id: Hex(id.try_into().ok()?), agent, vault: Hex(vault.try_into().ok()?), asked, session: session_code(&th) })
        })
        .collect();
    Ok(Json(list))
}

/// `DELETE /v1/approvals`: an agent's session takes back its unanswered requests (it stopped waiting), keeping what
/// its owner already allowed.
async fn withdraw_approvals(State(db): State<Db>, h: HeaderMap) -> R<StatusCode> {
    let db = lock(&db);
    let c = caller(&db, &h)?;
    db.execute("DELETE FROM approvals WHERE token_hash = ? AND answer IS NULL", [&c.token_hash]).map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /v1/approvals/{id}`: let one of your agents' sessions into the vault it waits for, or turn it down.
async fn answer_approval(State(db): State<Db>, h: HeaderMap, Path(id): Path<String>, Json(a): Json<ApprovalAnswer>) -> R<StatusCode> {
    let id = hex_id(&id)?;
    let db = lock(&db);
    let c = caller(&db, &h)?;
    if !c.human {
        return Err(DENIED);
    }
    let t = now();
    let n = db
        .execute(
            "UPDATE approvals SET answer = ?1, until = ?2 WHERE id = ?3 AND owner = ?4 AND answer IS NULL AND asked > ?5
               AND agent IN (SELECT username FROM accounts WHERE owner = ?4 AND disabled = 0)
               AND token_hash IN (SELECT token_hash FROM sessions WHERE expires > ?6)
               AND EXISTS (SELECT 1 FROM members m WHERE m.vault_id = approvals.vault_id AND m.username = approvals.agent
                             AND m.ask = 1 AND (m.expires IS NULL OR m.expires > ?6))",
            params![a.allow, if a.allow { t + APPROVAL_TTL } else { 0 }, &id[..], c.username, t.saturating_sub(ASK_TTL), t],
        )
        .map_err(db_err)?;
    if n == 0 {
        return Err((StatusCode::NOT_FOUND, "that request isn't waiting any more: it was answered, or the agent's session ended or stopped asking"));
    }
    Ok(StatusCode::NO_CONTENT)
}

fn audit_log(db: &Connection, vault: &[u8], who: &str, action: &str) -> R<()> {
    audit_log_ids(db, vault, who, action, &[], &[])
}

/// Space-separated hex, at most `AUDIT_IDS` of them; NULL for none.
fn ids_col(ids: &[Hex]) -> Option<String> {
    (!ids.is_empty()).then(|| ids.iter().take(AUDIT_IDS).map(|i| i.to_string()).collect::<Vec<_>>().join(" "))
}

fn ids_from(col: Option<String>) -> Vec<Hex> {
    col.unwrap_or_default().split(' ').filter_map(|h| h.parse().ok()).collect()
}

/// An audit entry naming `items` (and a write's `deleted`). Kept for good: only the agent's owner clears an agent's
/// (`clear_activity`), and deleting the vault takes its log with it.
fn audit_log_ids(db: &Connection, vault: &[u8], who: &str, action: &str, items: &[Hex], deleted: &[Hex]) -> R<()> {
    db.execute(
        "INSERT INTO audit(vault_id, ts, username, action, items, deleted) VALUES(?,?,?,?,?,?)",
        params![vault, now(), who, action, ids_col(items), ids_col(deleted)],
    )
    .map_err(db_err)?;
    Ok(())
}

/// Whether `who`'s report of `action` naming `items` is the vault's newest entry, from the last minute: logged once,
/// so an MCP session calling one tool again and again adds a row a minute.
fn just_logged(db: &Connection, vault: &[u8], who: &str, action: &str, items: &[Hex]) -> R<bool> {
    let last: Option<(String, String, Option<String>, u64)> = db
        .query_row("SELECT username, action, items, ts FROM audit WHERE vault_id = ? ORDER BY ts DESC, rowid DESC LIMIT 1", [vault], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()
        .map_err(db_err)?;
    Ok(last.is_some_and(|(u, a, i, ts)| u == who && a == action && i == ids_col(items) && ts > now().saturating_sub(60)))
}

/// Whether `who`'s pull is already logged: its own read from the last minute, with nobody else's entry since. So a
/// pull in pages, or an MCP call syncing before each tool, shows once, while a pull after someone else's change shows
/// again. Only a read counts: the agent's own reports (`report_use`) never stand in for the server's record.
fn read_logged(db: &Connection, vault: &[u8], who: &str) -> R<bool> {
    let read: Option<(i64, u64)> = db
        .query_row(
            "SELECT rowid, ts FROM audit WHERE username = ? AND vault_id = ? AND action = 'read' AND ts > ? ORDER BY rowid DESC LIMIT 1",
            params![who, vault, now().saturating_sub(60)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(db_err)?;
    let Some((read, ts)) = read else { return Ok(false) };
    // `ts >=` keeps it to the last minute's rows (`audit_vault`).
    let other: bool = db
        .query_row("SELECT COUNT(*) FROM audit WHERE vault_id = ? AND ts >= ? AND rowid > ? AND username != ?", params![vault, ts, read, who], |r| r.get(0))
        .map_err(db_err)?;
    Ok(!other)
}

/// An agent's reports a vault keeps a minute at most: the log is kept for good, so a key with code of its own can't
/// fill it faster.
const USES_A_MINUTE: i64 = 30;

// ---------- Accounts ----------

/// `parent`: for a child agent, the agent that made it, which its identity names as its owner (DESIGN "Agents").
fn insert_account(tx: &Transaction, req: &SignupRequest, kind: Kind, owner: Option<&str>, parent: Option<&str>, admin: bool) -> R<Identity> {
    check_size(&req.account_key, MAX_ACCOUNT_KEY)?;
    // A new account's keyring is about 600 bytes; a person's this size never counts (`usage`).
    check_size(&req.keyring, FREE_KEYRING)?;
    if req.identity.body.0.len() > max_body("identity") {
        return Err((BAD, "document too large"));
    }
    if !valid_sign_pk(&req.auth_key.0) {
        return Err((BAD, "auth key"));
    }
    let id: Identity = parse(&req.identity)?;
    verify(&id.sign_pk.0, "identity", &req.identity.body.0, &req.identity.sig.0).map_err(|_| (BAD, "bad signature"))?;
    if req.identity.signer != id.username
        || !valid_username(&id.username)
        || id.kind != kind
        || id.owner.as_deref() != parent.or(owner)
        || parent.is_some_and(|p| !id.username.strip_prefix(p).and_then(|n| n.strip_prefix('.')).is_some_and(|n| !n.is_empty() && !n.contains('.')))
        || !plaintext_core::crypto::valid_kem_pk(&id.kem_pk.0)
    {
        return Err((BAD, "bad identity"));
    }
    let (invite_id, proof) = req.invite.as_ref().map(|i| (i.id.0.to_vec(), i.proof.0.clone())).unzip();
    let inserted = tx
        .execute(
            // The keyring kept too (`put_keyring`), from the start: an agent's first write then grows nothing it pays for.
            "INSERT OR IGNORE INTO accounts(id, username, kind, owner, identity, auth_key, account_key, keyring, admin, invite_id, invite_proof, created, parent, keyring_prev)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?8)",
            params![
                &req.account_id.0[..],
                id.username,
                if kind == Kind::Human { "human" } else { "agent" },
                owner,
                json(&req.identity),
                &req.auth_key.0[..],
                req.account_key.0,
                req.keyring.0,
                admin,
                invite_id,
                proof,
                now(),
                parent
            ],
        )
        .map_err(db_err)?;
    if inserted == 0 {
        return Err((StatusCode::CONFLICT, "that username or account is taken"));
    }
    Ok(id)
}

async fn info(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>) -> R<Json<ServerInfo>> {
    let db = lock(&db);
    let empty = !db.query_row("SELECT EXISTS(SELECT 1 FROM accounts)", [], |r| r.get::<_, bool>(0)).map_err(db_err)?;
    Ok(Json(ServerInfo { version: env!("CARGO_PKG_VERSION").into(), open: cfg.open_signup, setup: empty && cfg.setup_code.is_some(), first: empty }))
}

/// The campaign code a sign-up link carried (`POST /v1/signup?c=`), as Radiant writes them: anything else counts the
/// account without one, and never fails the sign-up.
fn campaign(q: Option<&str>) -> &str {
    q.into_iter().flat_map(|q| q.split('&')).find_map(|p| p.strip_prefix("c=")).filter(|c| {
        (1..=64).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    }).unwrap_or("")
}

async fn signup(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    axum::extract::RawQuery(q): axum::extract::RawQuery,
    h: HeaderMap,
    Json(req): Json<SignupRequest>,
) -> R<StatusCode> {
    let mut db = lock(&db);
    let tx = db.transaction().map_err(db_err)?;
    let first = !tx.query_row("SELECT EXISTS(SELECT 1 FROM accounts)", [], |r| r.get::<_, bool>(0)).map_err(db_err)?;
    if first && let Some(code) = &cfg.setup_code {
        let given = req.setup.as_deref().unwrap_or_default();
        if !bool::from(subtle::ConstantTimeEq::ct_eq(given.as_bytes(), code.as_bytes())) {
            return Err((StatusCode::FORBIDDEN, "this server needs its setup code for the first account"));
        }
    }
    // On open servers an invite is optional, but one that's given must be valid.
    if !first && (!cfg.open_signup || req.invite.is_some()) {
        let inv = req.invite.as_ref().ok_or((StatusCode::FORBIDDEN, "signups need an invite"))?;
        let used = tx
            .execute("UPDATE invites SET used = 1 WHERE id = ? AND used = 0 AND expires > ?", params![&inv.id.0[..], now()])
            .map_err(db_err)?;
        if used == 0 {
            return Err((StatusCode::FORBIDDEN, "that invite is used or expired"));
        }
    }
    let id = insert_account(&tx, &req, Kind::Human, None, None, first)?;
    if let Some(inv) = &req.invite {
        team::invite_on_signup(&tx, &inv.id.0, &req.account_id.0)?;
    }
    if !first && let Some(trial) = cfg.trial {
        tx.execute(
            "INSERT INTO plans(account_id, name, quota, until) SELECT id, 'trial', ?, ? FROM accounts WHERE username = ?",
            params![cfg.trial_quota, now().saturating_add(trial).min(i64::MAX as u64), id.username],
        )
            .map_err(db_err)?;
    }
    insert_vault(&tx, req.vault.as_ref().ok_or((BAD, "a personal vault is required"))?, &id.username, &id.username, None)?;
    // A day's distinct campaigns stop at 200, so made-up codes can't grow the table without bound.
    let tag = campaign(q.as_deref());
    // Not from a browser that asks not to be tracked (`Sec-GPC: 1`, `DNT: 1`): it still counts for the day, as everyone does.
    if !tag.is_empty() && cfg.stats_token.as_deref().is_some_and(|t| !t.is_empty()) && !declined(&h) {
        tx.execute("UPDATE accounts SET campaign = ? WHERE username = ?", params![tag, id.username]).map_err(db_err)?;
    }
    for c in std::iter::once("").chain(Some(tag).filter(|t| !t.is_empty())) {
        tx.execute(
            "INSERT INTO signup_counts(day, campaign, count) SELECT date('now'), ?1, 1
             WHERE ?1 = '' OR (SELECT COUNT(*) FROM signup_counts WHERE day = date('now') AND campaign != '') < 200
               OR EXISTS(SELECT 1 FROM signup_counts WHERE day = date('now') AND campaign = ?1)
             ON CONFLICT(day, campaign) DO UPDATE SET count = count + 1",
            [c],
        )
        .map_err(db_err)?;
    }
    tx.commit().map_err(db_err)?;
    Ok(StatusCode::CREATED)
}

#[derive(serde::Serialize)]
struct DayCount {
    day: String,
    #[serde(skip_serializing_if = "str::is_empty")]
    campaign: String,
    count: u64,
}

/// New accounts a day, and per campaign code, over the last 90 days and today so far (UTC), the steps visits to
/// getplaintext.org reached over the same days (`count`), and how each sign-up day's people per campaign code went on:
/// for whoever holds `Config::stats_token` (Plaintext Cloud's marketing). Nothing in them is about anyone: a cohort's
/// counts under 5 read "<5".
async fn stats(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap) -> R<Json<serde_json::Value>> {
    let given = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or_default();
    if !cfg.stats_token.as_ref().is_some_and(|t| !t.is_empty() && bool::from(subtle::ConstantTimeEq::ct_eq(given.as_bytes(), t.as_bytes()))) {
        return Err((StatusCode::NOT_FOUND, "not found"));
    }
    let db = lock(&db);
    let mut s = db
        .prepare("SELECT day, campaign, count FROM signup_counts WHERE day >= date('now', '-90 days') ORDER BY day, campaign")
        .map_err(db_err)?;
    let rows = s.query_map([], |r| Ok(DayCount { day: r.get(0)?, campaign: r.get(1)?, count: r.get(2)? })).map_err(db_err)?;
    let (accounts, campaigns): (Vec<_>, Vec<_>) = rows.collect::<Result<Vec<_>, _>>().map_err(db_err)?.into_iter().partition(|r| r.campaign.is_empty());
    let funnel = db
        .prepare(
            "SELECT day, source, landing, campaign, device, country, step, count FROM visit_counts WHERE day >= date('now', '-90 days')
             ORDER BY day, source, landing, campaign, device, country, step",
        )
        .map_err(db_err)?
        .query_map([], |r| {
            Ok(serde_json::json!({ "day": r.get::<_, String>(0)?, "source": r.get::<_, String>(1)?, "landing": r.get::<_, String>(2)?,
                "campaign": r.get::<_, String>(3)?, "device": r.get::<_, String>(4)?, "country": r.get::<_, String>(5)?,
                "step": r.get::<_, String>(6)?, "count": r.get::<_, u64>(7)? }))
        })
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;
    let sources = db
        .prepare("SELECT source, SUM(count) FROM visit_counts WHERE step = 'view' AND day >= date('now', '-90 days') GROUP BY source ORDER BY source")
        .map_err(db_err)?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, serde_json::Value::from(r.get::<_, u64>(1)?))))
        .map_err(db_err)?
        .collect::<Result<serde_json::Map<_, _>, _>>()
        .map_err(db_err)?;
    // ponytail: "renewed" is a payment reaching past ~13 months from the checkout (Stripe) or from the store's first
    // paid notice (`store_subs.first_paid`), so a year's plan renewed once, or a month's kept that long; team plans
    // count as paid only. Keep each payment's day if a cohort's second and third years matter.
    const YEAR_ON: i64 = 400 * 86400;
    // A cohort's count shows only as a range of at least five values when it's under 5 or within 5 of its sign-ups,
    // so no count says what any one person did ("all 6 paid").
    let shown = |n: u64, of: u64| match (n, of - n) {
        (..5, _) => serde_json::Value::from("<5"),
        (_, ..5) => format!(">{}", of - 5).into(),
        _ => n.into(),
    };
    let cohorts = db
        .prepare(
            "SELECT date(a.created, 'unixepoch'), COALESCE(a.campaign, ''), COUNT(*),
               SUM((SELECT COUNT(*) FROM (SELECT 1 FROM vaults v JOIN items i ON i.vault_id = v.id WHERE v.creator = a.username LIMIT 2)) >= 2),
               SUM(EXISTS(SELECT 1 FROM billing b WHERE b.account_id = a.id AND b.until > 0)
                OR EXISTS(SELECT 1 FROM store_subs s WHERE s.account_id = a.id AND s.paid = 1)
                OR EXISTS(SELECT 1 FROM teams t WHERE t.owner = a.id AND t.until > 0)),
               SUM(EXISTS(SELECT 1 FROM billing b WHERE b.account_id = a.id AND b.until > COALESCE(b.created, a.created) + ?1)
                OR EXISTS(SELECT 1 FROM store_subs s WHERE s.account_id = a.id AND s.paid = 1 AND s.until > s.first_paid + ?1))
             FROM accounts a WHERE a.kind = 'human' AND a.created >= unixepoch() - 800 * 86400 GROUP BY 1, 2 ORDER BY 1, 2",
        )
        .map_err(db_err)?
        .query_map([YEAR_ON], |r| {
            let signups: u64 = r.get(2)?;
            let mut c = serde_json::json!({ "day": r.get::<_, String>(0)?, "signups": shown(signups, u64::MAX), "activated": shown(r.get(3)?, signups),
                "paid": shown(r.get(4)?, signups), "renewed": shown(r.get(5)?, signups) });
            let campaign: String = r.get(1)?;
            if !campaign.is_empty() {
                c["campaign"] = campaign.into();
            }
            Ok(c)
        })
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;
    Ok(Json(serde_json::json!({ "accounts": accounts, "campaigns": campaigns, "funnel": funnel, "sources": sources, "cohorts": cohorts })))
}

/// Whether the browser asks not to be tracked (`Sec-GPC: 1` or `DNT: 1`).
fn declined(h: &HeaderMap) -> bool {
    ["sec-gpc", "dnt"].iter().any(|name| h.get(*name).is_some_and(|v| v.as_bytes().trim_ascii() == b"1"))
}

/// What a visit to getplaintext.org can reach, each counted once a visit by the site's `count.js` (DESIGN "Counting
/// visits"): it landed, stayed (10 s in view or half the page), saw the pricing or another page, clicked to a store,
/// a download or the web app, opened its sign-up form and made an account.
const STEPS: [&str; 19] = [
    "view", "engaged", "pricing", "docs", "privacy", "terms", "appstore", "play", "chrome", "firefox", "edge", "mac", "windows", "linux", "cli",
    "selfhost", "webapp", "signup_open", "signup",
];
/// Steps one address (or IPv6 /64) may count an hour: a few dozen visits.
const COUNTS_PER_HOUR: u32 = 300;
/// Distinct rows a day, so made-up values can't grow the table without bound: past it a step that has no row yet
/// counts in its device's catch-all row (`source` and `campaign` "other", `landing` "/other", `country` "ZZ").
const COUNT_ROWS_A_DAY: u64 = 5000;

#[derive(serde::Deserialize)]
struct VisitStep {
    step: String,
    /// Where it came from: `utm_source` or `ref` on its link, else the referring site's host; "" typed or bookmarked.
    #[serde(default)]
    source: String,
    /// The site path it first landed on.
    #[serde(default)]
    landing: String,
    /// `c` or `utm_campaign` on its link.
    #[serde(default)]
    campaign: String,
    #[serde(default)]
    device: String,
    /// Cloudflare's two-letter country code for the visitor, as the page asked it (`/cdn-cgi/trace`); "" unknown.
    #[serde(default)]
    country: String,
}

impl VisitStep {
    /// The web app's sign-up steps, which keep only the source and campaign: nothing that, on a day with few
    /// sign-ups, would point at who made which account.
    fn signup(&self) -> bool {
        self.step.starts_with("signup")
    }

    fn ok(&self) -> bool {
        let made_of = |s: &str, max: usize, ok: fn(u8) -> bool| s.len() <= max && s.bytes().all(ok);
        if self.signup() && !(self.landing.is_empty() && self.device.is_empty() && self.country.is_empty()) {
            return false;
        }
        STEPS.contains(&self.step.as_str())
            && made_of(&self.source, 64, |b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
            && (self.signup() || self.landing.starts_with('/'))
            && made_of(&self.landing, 64, |b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"/._-".contains(&b))
            && made_of(&self.campaign, 64, |b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            && (self.signup() || ["phone", "tablet", "desktop"].contains(&self.device.as_str()))
            && (self.country.is_empty() || (self.country.len() == 2 && made_of(&self.country, 2, |b| b.is_ascii_uppercase() || b.is_ascii_digit())))
    }
}

/// One step of a visit to getplaintext.org (`STEPS`), from the site's `navigator.sendBeacon` (so `text/plain`, no
/// preflight): adds one to that day's count for its source, landing, campaign, device class and country, and keeps
/// nothing else, not the address it came from. Only where the stats are read (`Config::stats_token`), else 404; a step
/// from another site's page (`Origin`), from a browser asking not to be tracked (`Sec-GPC: 1`, `DNT: 1`), or not
/// well-formed, counts nothing. Always 204.
async fn count(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    axum::Extension(limiter): axum::Extension<Arc<Limiter>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    body: Bytes,
) -> StatusCode {
    if cfg.stats_token.as_deref().is_none_or(str::is_empty) {
        return StatusCode::NOT_FOUND;
    }
    let Some(v) = serde_json::from_slice::<VisitStep>(&body).ok().filter(VisitStep::ok) else { return StatusCode::NO_CONTENT };
    if h.get(header::ORIGIN).is_none_or(|o| o.as_bytes() != web::ORIGIN.as_bytes()) || declined(&h) || !limiter.take((net(peer_ip(&cfg, &h, peer.ip())), Limit::Count), COUNTS_PER_HOUR) {
        return StatusCode::NO_CONTENT;
    }
    // The exact row while the day has room or the row is there already, else the device's catch-all row.
    let added = lock(&db).execute(
        "INSERT INTO visit_counts(day, step, source, landing, campaign, device, country, count)
         SELECT date('now'), ?1, s, l, c, ?5, k, 1 FROM (
           SELECT 0 o, ?2 s, ?3 l, ?4 c, ?6 k WHERE (SELECT COUNT(*) FROM visit_counts WHERE day = date('now')) < ?7
             OR EXISTS(SELECT 1 FROM visit_counts WHERE day = date('now') AND step = ?1 AND source = ?2 AND landing = ?3 AND campaign = ?4 AND device = ?5 AND country = ?6)
           UNION ALL SELECT 1, 'other', '/other', 'other', 'ZZ' ORDER BY o LIMIT 1) WHERE true
         ON CONFLICT(day, step, source, landing, campaign, device, country) DO UPDATE SET count = count + 1",
        params![v.step, v.source, v.landing, v.campaign, v.device, v.country, COUNT_ROWS_A_DAY],
    );
    if let Err(e) = added {
        eprintln!("count: {e}");
    }
    StatusCode::NO_CONTENT
}

async fn create_agent(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Json(req): Json<SignupRequest>) -> R<StatusCode> {
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    if req.vault.is_some() || req.invite.is_some() {
        return Err(DENIED);
    }
    if c.child {
        return Err((StatusCode::FORBIDDEN, "a child agent can't make agents"));
    }
    // A child is no use without its vault, which needs this (`create_vault`): checked first, so none is made for nothing.
    if !c.human {
        let_in_everywhere(&db, &c)?;
    }
    let tx = db.transaction().map_err(db_err)?;
    // Disabled ones count only towards a far higher limit: there's no deleting an agent, only disabling it.
    // A person's children of their agents count towards each agent's own limits (DESIGN "Agents").
    let (col, max, max_all) = if c.human { ("owner = ? AND parent IS NULL", MAX_AGENTS, MAX_ALL_AGENTS) } else { ("parent = ?", MAX_CHILDREN, MAX_ALL_CHILDREN) };
    let (on, all): (i64, i64) = tx
        .query_row(&format!("SELECT COUNT(*) FILTER (WHERE disabled = 0), COUNT(*) FROM accounts WHERE {col}"), [&c.username], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(db_err)?;
    if all >= max_all {
        return Err((StatusCode::CONFLICT, if c.human { "you've made 1000 agents, the most an account can" } else { "you've made 500 child agents, the most an agent can" }));
    }
    if on >= max {
        return Err((StatusCode::CONFLICT, if c.human { "you have 100 agents already: disable one you no longer use first" } else { "you have 50 child agents already: remove one you no longer use first" }));
    }
    // A child belongs to the person (plan, quota, their switch), with the agent that made it as its parent.
    let parent = (!c.human).then_some(c.username.as_str());
    // Its account counts against the person in full (`usage`).
    within_quota(&tx, &cfg, Some(&c.payer), || insert_account(&tx, &req, Kind::Agent, Some(&c.payer), parent, false))?;
    tx.commit().map_err(db_err)?;
    Ok(StatusCode::CREATED)
}

/// Agents one person may have that aren't disabled.
const MAX_AGENTS: i64 = 100;
/// Agents one person may ever make, disabled ones included.
const MAX_ALL_AGENTS: i64 = 1000;
/// Child agents one agent may have that aren't disabled, and ever (DESIGN "Agents").
const MAX_CHILDREN: i64 = 50;
const MAX_ALL_CHILDREN: i64 = 500;
/// The largest sealed Account Key (73 bytes as clients make it).
const MAX_ACCOUNT_KEY: usize = 4 << 10;
/// Keyring bytes a person stores whatever the quota (about 60 contacts), so pinning a contact
/// never fails on a full or lapsed account: only what their keyring holds past it counts
/// (`usage`), and growing it then needs room (`put_keyring`). People only: an agent's
/// account counts in full, so making agents never multiplies it.
const FREE_KEYRING: usize = 256 << 10;

async fn login(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Json(req): Json<LoginRequest>,
) -> R<Json<LoginResponse>> {
    let denied = (StatusCode::UNAUTHORIZED, "login failed");
    if req.ts.abs_diff(now_ms()) > LOGIN_SKEW_MS || req.device.len() > 200 {
        return Err(denied);
    }
    let db = lock(&db);
    let (auth, last, direct_only): (Vec<u8>, u64, bool) = db
        .query_row("SELECT auth_key, last_login, direct_keys FROM accounts WHERE id = ? AND disabled = 0", [&req.account_id.0[..]], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()
        .map_err(db_err)?
        .ok_or(denied)?;
    // Strictly newer timestamps only: a captured login can't be replayed.
    let hosts = own_hosts(&cfg, &h)?;
    if req.ts <= last || !hosts.iter().any(|host| verify_raw(&auth, &login_message(&req.account_id.0, req.ts, host), &req.sig.0).is_ok()) {
        return Err(denied);
    }
    db.execute("UPDATE accounts SET last_login = ? WHERE id = ?", params![req.ts, &req.account_id.0[..]]).map_err(db_err)?;
    let id = &req.account_id.0[..];
    let ttl = req.ttl.unwrap_or(SESSION_TTL).min(SESSION_TTL);
    let keys = key_creds(&db, id)?;
    // A trusted device's token, which this login renews (it lapses unused for TRUST_TTL).
    let trusted = match &req.trust {
        Some(t) if !keys.is_empty() => {
            let th = sha256(t.as_bytes());
            let n = db
                .execute("UPDATE trusted_devices SET used = ?1 WHERE token_hash = ?2 AND account_id = ?3 AND used > ?1 - ?4", params![now(), &th[..], id, TRUST_TTL])
                .map_err(db_err)?;
            (n > 0).then_some(th)
        }
        _ => None,
    };
    if keys.is_empty() || trusted.is_some() {
        return Ok(Json(LoginResponse { token: new_session(&db, id, &req.device, ttl, trusted.as_ref())?, key: None, trust: None }));
    }
    if !req.keys {
        return Err((StatusCode::FORBIDDEN, "this account needs a security key to sign in, which this version of Plaintext can't do: update it"));
    }
    // The signed login is spent (last_login); a security key, or a recovery code, finishes it.
    let (pending, challenge) = (hex::encode(random::<32>()?), random::<32>()?);
    db.execute(
        "INSERT INTO pending_logins(pending_hash, challenge, account_id, device, ttl, expires, ip) VALUES(?,?,?,?,?,?,?)",
        params![&sha256(pending.as_bytes())[..], &challenge[..], id, req.device, ttl, now() + PENDING_TTL, peer_ip(&cfg, &h, peer.ip()).to_string()],
    )
    .map_err(db_err)?;
    Ok(Json(LoginResponse { token: String::new(), key: Some(KeyNeeded { pending, challenge: B64(challenge.to_vec()), keys, direct_only }), trust: None }))
}

/// How long a signed login waits for its security key, in seconds.
const PENDING_TTL: u64 = 300;
/// A trusted device that hasn't signed in for this long needs the key again, in seconds.
const TRUST_TTL: u64 = 90 * 24 * 3600;

fn random<const N: usize>() -> R<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(db_err)?;
    Ok(b)
}

/// `trust`: the hash of the trusted-device token the session came with, which
/// ending the session revokes (DESIGN "Signing in with a security key").
/// Sessions one account can have at once; one more ends its oldest.
const MAX_SESSIONS: i64 = 2000;

fn new_session(db: &Connection, account: &[u8], device: &str, ttl: u64, trust: Option<&[u8; 32]>) -> R<String> {
    let token = hex::encode(random::<32>()?);
    db.execute(
        "INSERT INTO sessions(token_hash, account_id, device, created, expires, trust) VALUES(?,?,?,?,?,?)",
        params![&sha256(token.as_bytes())[..], account, device, now(), now() + ttl, trust.map(|t| &t[..])],
    )
    .map_err(db_err)?;
    // Signing in is free and unlimited, so the count is what bounds the rows one account keeps here.
    db.execute(
        "DELETE FROM sessions WHERE account_id = ?1 AND token_hash IN (SELECT token_hash FROM sessions WHERE account_id = ?1 ORDER BY created DESC, rowid DESC LIMIT -1 OFFSET ?2)",
        params![account, MAX_SESSIONS],
    )
    .map_err(db_err)?;
    Ok(token)
}

/// The account's security keys for sign-in; any at all means signing in needs one.
fn key_creds(db: &Connection, account: &[u8]) -> R<Vec<KeyCred>> {
    db.prepare("SELECT cred_id, rp_id FROM signin_keys WHERE account_id = ? ORDER BY added")
        .map_err(db_err)?
        .query_map([account], |r| Ok(KeyCred { id: B64(r.get(0)?), rp_id: r.get(1)? }))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)
}

/// Checks a security key's answer to `challenge` for `account`, and moves its counter on.
fn check_key(db: &Connection, account: &[u8], a: &Assertion, challenge: &[u8], hosts: &[String]) -> R<()> {
    let denied = (StatusCode::UNAUTHORIZED, "that security key isn't set up for this account");
    let (rp, cose, count): (String, Vec<u8>, u32) = db
        .query_row("SELECT rp_id, public_key, sign_count FROM signin_keys WHERE account_id = ? AND cred_id = ?", params![account, a.id.0], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()
        .map_err(db_err)?
        .ok_or(denied)?;
    let n = webauthn::check(a, &cose, &rp, challenge, |o| origin_ok(hosts, o), count).map_err(|e| (StatusCode::UNAUTHORIZED, e))?;
    db.execute("UPDATE signin_keys SET sign_count = ? WHERE account_id = ? AND cred_id = ?", params![n, account, a.id.0]).map_err(db_err)?;
    Ok(())
}

/// Where a security key's answer may come from: one of the server's own hosts
/// over https, or over http where clients allow it (this machine, a private
/// network: `insecure_url`), or a browser extension, which the browser lets name
/// this RP ID only if it may reach the host (DESIGN "Signing in with a security key").
fn origin_ok(hosts: &[String], origin: &str) -> bool {
    if origin.starts_with("chrome-extension://") || origin.starts_with("moz-extension://") {
        return true;
    }
    let Some((scheme, rest)) = origin.split_once("://") else { return false };
    (scheme == "https" || (scheme == "http" && !insecure_url(origin))) && hosts.iter().any(|h| *h == server_host(rest))
}

/// Recovery codes are shown as `xxxxx-xxxxx-xxxxx-xxxxx`; typed in any case, with or without the dashes.
fn code_hash(code: &str) -> [u8; 32] {
    sha256(code.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase().as_bytes())
}

/// Finishes a login that needs a security key: with its answer (`assertion`), a
/// recovery code, or neither once the approval page has taken the key's answer.
/// The device gets a token that spares it the key at its next logins, unless the page approved it.
async fn finish_login(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Json(req): Json<LoginFinish>) -> R<Json<LoginResponse>> {
    let hosts = own_hosts(&cfg, &h)?;
    let mut db = lock(&db);
    let tx = db.transaction().map_err(db_err)?;
    let ph = sha256(req.pending.as_bytes());
    let (account, challenge, device, ttl, approved, direct): (Vec<u8>, Vec<u8>, String, u64, bool, bool) = tx
        .query_row(
            "SELECT p.account_id, p.challenge, p.device, p.ttl, p.approved, a.direct_keys FROM pending_logins p JOIN accounts a ON a.id = p.account_id
             WHERE p.pending_hash = ? AND p.expires > ? AND a.disabled = 0",
            params![&ph[..], now()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .optional()
        .map_err(db_err)?
        .ok_or((StatusCode::UNAUTHORIZED, "this sign-in took too long: sign in again"))?;
    match (&req.assertion, &req.recovery) {
        (Some(a), None) => check_key(&tx, &account, a, &challenge, &hosts)?,
        (None, Some(code)) => {
            let used = tx.execute("DELETE FROM recovery_codes WHERE account_id = ? AND code_hash = ?", params![account, &code_hash(code)[..]]).map_err(db_err)?;
            if used == 0 {
                return Err((StatusCode::UNAUTHORIZED, "that recovery code is wrong or used"));
            }
        }
        (None, None) if direct => {
            return Err((StatusCode::FORBIDDEN, "this account doesn't take approvals on the page: use a recovery code, or sign in where the device asks your security key itself"));
        }
        (None, None) if approved => {}
        (None, None) => return Err((StatusCode::CONFLICT, "the security key hasn't approved this sign-in yet")),
        _ => return Err((BAD, "a security key or a recovery code, not both")),
    }
    tx.execute("DELETE FROM pending_logins WHERE pending_hash = ?", [&ph[..]]).map_err(db_err)?;
    // An approval on the page can be phished, so it earns this session only: no trust token,
    // and a session without one can't change the keys (DESIGN "Approving someone else's sign-in").
    let trust = if req.assertion.is_some() || req.recovery.is_some() { Some(new_trust(&tx, &account)?) } else { None };
    let token = new_session(&tx, &account, &device, ttl, trust.as_ref().map(|t| &t.1))?;
    tx.commit().map_err(db_err)?;
    Ok(Json(LoginResponse { token, key: None, trust: trust.map(|t| t.0) }))
}

/// For an account with security keys, only a session the key itself (or a recovery code) let in
/// may change the keys, the password or delete the account: not one approved on the page, which
/// can be phished, nor one from before the account had keys, nor one whose device's trust has
/// ended since (DESIGN "Approving someone else's sign-in").
fn key_let_in(db: &Connection, c: &Caller) -> R<()> {
    let ok: bool = db
        .query_row(
            &format!("SELECT NOT EXISTS (SELECT 1 FROM signin_keys WHERE account_id = ?1) OR EXISTS (SELECT 1 FROM sessions WHERE token_hash = ?2 AND {LET_IN})"),
            params![c.id, c.token_hash],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    match ok {
        true => Ok(()),
        false => Err((StatusCode::FORBIDDEN, "this session didn't sign in with your security key itself (it was approved on the page, started before your keys were added, or its device's trust has ended): sign in again on a device that asks the key itself, or with a recovery code")),
    }
}

/// A `sessions` row whose trust token is still one of its account's trusted devices
/// (NULL trust never is).
const LET_IN: &str = "EXISTS (SELECT 1 FROM trusted_devices t WHERE t.account_id = sessions.account_id AND t.token_hash = sessions.trust)";

/// A trusted-device token for `account`, and its hash.
fn new_trust(db: &Connection, account: &[u8]) -> R<(String, [u8; 32])> {
    let t = hex::encode(random::<32>()?);
    let th = sha256(t.as_bytes());
    db.execute("INSERT INTO trusted_devices(token_hash, account_id, created, used) VALUES(?1,?2,?3,?3)", params![&th[..], account, now()])
        .map_err(db_err)?;
    Ok((t, th))
}

/// A sign-in waiting for its security key, as the approval page sees it.
struct PendingLogin {
    account: Vec<u8>,
    challenge: Vec<u8>,
    device: String,
    /// The address it was started from.
    ip: String,
    expires: u64,
}

/// The pending login the approval page names by its challenge.
fn pending_by_challenge(db: &Connection, challenge: &str) -> R<PendingLogin> {
    let c = hex::decode(challenge).map_err(|_| (BAD, "bad id"))?;
    let (p, direct) = db
        .query_row(
            "SELECT p.account_id, p.challenge, p.device, p.ip, p.expires, a.direct_keys FROM pending_logins p JOIN accounts a ON a.id = p.account_id
             WHERE p.challenge = ? AND p.expires > ? AND p.approved = 0",
            params![c, now()],
            |r| Ok((PendingLogin { account: r.get(0)?, challenge: r.get(1)?, device: r.get(2)?, ip: r.get(3)?, expires: r.get(4)? }, r.get::<_, bool>(5)?)),
        )
        .optional()
        .map_err(db_err)?
        .ok_or((StatusCode::NOT_FOUND, "this sign-in is finished or took too long: sign in again"))?;
    match direct {
        true => Err(DIRECT_ONLY),
        false => Ok(p),
    }
}

/// An account that takes only a key asked directly refuses the approval page.
const DIRECT_ONLY: (StatusCode, &str) = (
    StatusCode::FORBIDDEN,
    "this account takes a security key only when the device signing in asks it itself, not on this page: use a recovery code instead, or sign in from the CLI or the browser extension",
);

/// What the approval page shows: who, on which device, from where and when. The
/// page's own address is added when it's another network, as a phished owner's would be.
async fn approval(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path(challenge): Path<String>,
) -> R<Json<Approval>> {
    let db = lock(&db);
    let p = pending_by_challenge(&db, &challenge)?;
    let username = db.query_row("SELECT username FROM accounts WHERE id = ?", [&p.account], |r| r.get(0)).map_err(db_err)?;
    let page = peer_ip(&cfg, &h, peer.ip());
    // No warning for a sign-in started before the server kept its address (`ip` empty).
    let yours = p.ip.parse::<IpAddr>().is_ok_and(|ip| net(ip) != net(page)).then(|| page.to_string());
    let keys = key_creds(&db, &p.account)?;
    Ok(Json(Approval { username, device: p.device, keys, ip: p.ip, started: p.expires - PENDING_TTL, yours }))
}

/// The approval page hands over the key's answer; the app then finishes the login.
async fn approve(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Path(challenge): Path<String>, Json(a): Json<Assertion>) -> R<StatusCode> {
    let hosts = own_hosts(&cfg, &h)?;
    let db = lock(&db);
    let p = pending_by_challenge(&db, &challenge)?;
    check_key(&db, &p.account, &a, &p.challenge, &hosts)?;
    db.execute("UPDATE pending_logins SET approved = 1 WHERE challenge = ?", [&p.challenge]).map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// The page at `/`: how to connect, with the addresses logins are accepted for.
fn home_page(cfg: &Config) -> String {
    let escape = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let address = if cfg.urls.is_empty() {
        "this server's address. It doesn't know that address yet, so for now only apps on this machine can sign in: set <code>PLAINTEXT_URL</code> to the address your devices use.".to_string()
    } else {
        let list: String = cfg.urls.iter().map(|u| format!("<li><code>{}</code></li>", escape(u))).collect();
        format!("one of the addresses it accepts sign-ins for:</p>\n  <ul>{list}</ul>\n  <p>Connecting by any other address, such as its IP address, needs that address added to <code>PLAINTEXT_URL</code> first.")
    };
    let join = if cfg.open_signup {
        "Anyone can create an account here."
    } else {
        "The first account created here becomes the server's admin, so if nobody has one yet, create yours now. Everyone after that joins with an invite from an admin."
    };
    // JOIN first, so an address that happens to contain the word can't pull the sentence into the list
    include_str!("home.html").replace("JOIN", join).replace("ADDRESS", &address)
}

/// The approval page: static, it asks the security key for this server's own
/// relying party and touches nothing else (DESIGN "Signing in with a security key").
fn page(body: impl IntoResponse, kind: &'static str) -> Response {
    let csp = "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
    ([(header::CONTENT_TYPE, kind), (header::CONTENT_SECURITY_POLICY, csp), (header::X_FRAME_OPTIONS, "DENY"), (header::REFERRER_POLICY, "no-referrer")], body).into_response()
}

async fn signin_keys(State(db): State<Db>, h: HeaderMap) -> R<Json<SigninKeys>> {
    let db = lock(&db);
    let c = caller(&db, &h)?;
    let keys = db
        .prepare("SELECT cred_id, name, rp_id, added FROM signin_keys WHERE account_id = ? ORDER BY added")
        .map_err(db_err)?
        .query_map([&c.id], |r| Ok(SigninKey { id: B64(r.get(0)?), name: r.get(1)?, rp_id: r.get(2)?, added: r.get(3)? }))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    let codes_left = db.query_row("SELECT COUNT(*) FROM recovery_codes WHERE account_id = ?", [&c.id], |r| r.get(0)).map_err(db_err)?;
    let direct_only = db.query_row("SELECT direct_keys FROM accounts WHERE id = ?", [&c.id], |r| r.get(0)).map_err(db_err)?;
    let let_in = key_let_in(&db, &c).is_ok();
    Ok(Json(SigninKeys { keys, codes_left, direct_only, let_in }))
}

const MAX_SIGNIN_KEYS: i64 = 10;

/// Adds or removes a security key for sign-in, or replaces the recovery codes.
/// Signed by the login key, so neither a stolen session nor an admin can.
async fn change_signin_keys(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    h: HeaderMap,
    Json(req): Json<SigninKeysChange>,
) -> R<Json<RecoveryCodes>> {
    let hosts = own_hosts(&cfg, &h)?;
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    if !c.human {
        return Err(DENIED);
    }
    let (auth, last): (Vec<u8>, u64) =
        db.query_row("SELECT auth_key, last_signin_change FROM accounts WHERE id = ?", [&c.id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db_err)?;
    let id: [u8; 16] = c.id.as_slice().try_into().map_err(db_err)?;
    // Strictly newer timestamps only, as for logins: a captured change can't be replayed.
    if req.ts.abs_diff(now_ms()) > LOGIN_SKEW_MS
        || req.ts <= last
        || !hosts.iter().any(|host| verify_raw(&auth, &signin_keys_message(&id, req.ts, host, &req.action.0), &req.sig.0).is_ok())
    {
        return Err((StatusCode::UNAUTHORIZED, "re-enter your password"));
    }
    // Before the timestamp is spent: a session that may not change the keys (say, a phished page
    // approval) mustn't block the owner's changes by spending timestamps ahead of theirs.
    key_let_in(&db, &c)?;
    // Spent even if the change fails below, so a refused one can't be replayed once it would go through.
    db.execute("UPDATE accounts SET last_signin_change = ? WHERE id = ?", params![req.ts, c.id]).map_err(db_err)?;
    let action: SigninKeyAction = serde_json::from_slice(&req.action.0).map_err(|_| (BAD, "malformed request"))?;
    let tx = db.transaction().map_err(db_err)?;
    let had = tx.query_row("SELECT COUNT(*) FROM signin_keys WHERE account_id = ?", [&c.id], |r| r.get::<_, i64>(0)).map_err(db_err)?;
    let mut trust = None;
    let new_codes = match action {
        SigninKeyAction::Add { name, rp_id: rp, registration, proof, trust: held } => {
            if name.trim().is_empty() || name.len() > 64 {
                return Err((BAD, "name the key in 1 to 64 characters"));
            }
            if !hosts.iter().any(|h| rp_id(h) == rp) {
                return Err((BAD, "add the key for this server's own address"));
            }
            let taken: i64 = tx
                .query_row("SELECT COUNT(*) FROM signin_keys WHERE account_id = ? AND name = ?", params![c.id, name.trim()], |r| r.get(0))
                .map_err(db_err)?;
            if taken > 0 {
                return Err((StatusCode::CONFLICT, "you already have a security key with that name"));
            }
            if had >= MAX_SIGNIN_KEYS {
                return Err((StatusCode::CONFLICT, "an account can have at most 10 security keys"));
            }
            let (cred, cose) = webauthn::registration(&registration.0, &rp).map_err(|e| (BAD, e))?;
            if proof.id.0 != cred {
                return Err((BAD, "the proof is by another security key"));
            }
            let count = webauthn::check(&proof, &cose, &rp, &signin_key_add_challenge(&id, req.ts), |o| origin_ok(&hosts, o), 0).map_err(|e| (BAD, e))?;
            let n = tx
                .execute(
                    "INSERT OR IGNORE INTO signin_keys(account_id, cred_id, name, rp_id, public_key, sign_count, added) VALUES(?,?,?,?,?,?,?)",
                    params![c.id, cred, name.trim(), rp, cose, count, now()],
                )
                .map_err(db_err)?;
            if n == 0 {
                return Err((StatusCode::CONFLICT, "that security key is already added"));
            }
            // The password and the key just proved themselves here, as a sign-in with the key would.
            // The device's old tokens are replaced, with every session that came with them, so
            // ending any of them still revokes this device's trust: the one it holds, and the one
            // this session came with (older, if the device signed in with the key since).
            let (t, th) = new_trust(&tx, &c.id)?;
            let mine: Option<Vec<u8>> = tx.query_row("SELECT trust FROM sessions WHERE token_hash = ?", [&c.token_hash], |r| r.get(0)).map_err(db_err)?;
            // A token that has ended already (revoked, or under keys since removed) brings no session back.
            for old in mine.into_iter().chain(held.map(|t| sha256(t.as_bytes()).to_vec())) {
                tx.execute(
                    "UPDATE sessions SET trust = ?1 WHERE account_id = ?2 AND trust = ?3 AND EXISTS (SELECT 1 FROM trusted_devices WHERE account_id = ?2 AND token_hash = ?3)",
                    params![&th[..], c.id, old],
                )
                .map_err(db_err)?;
                tx.execute("DELETE FROM trusted_devices WHERE account_id = ? AND token_hash = ?", params![c.id, old]).map_err(db_err)?;
            }
            tx.execute("UPDATE sessions SET trust = ? WHERE token_hash = ?", params![&th[..], c.token_hash]).map_err(db_err)?;
            trust = Some(t);
            had == 0
        }
        SigninKeyAction::Remove { id: cred } => {
            if tx.execute("DELETE FROM signin_keys WHERE account_id = ? AND cred_id = ?", params![c.id, cred.0]).map_err(db_err)? == 0 {
                return Err((StatusCode::NOT_FOUND, "no such security key"));
            }
            // The last one: signing in needs no key any more, so nothing it left behind lingers.
            if had == 1 {
                tx.execute("DELETE FROM recovery_codes WHERE account_id = ?", [&c.id]).map_err(db_err)?;
                tx.execute("DELETE FROM trusted_devices WHERE account_id = ?", [&c.id]).map_err(db_err)?;
                tx.execute("DELETE FROM pending_logins WHERE account_id = ?", [&c.id]).map_err(db_err)?;
                tx.execute("UPDATE accounts SET direct_keys = 0 WHERE id = ?", [&c.id]).map_err(db_err)?;
            }
            false
        }
        SigninKeyAction::Codes | SigninKeyAction::DirectOnly { .. } if had == 0 => return Err((StatusCode::CONFLICT, "add a security key first")),
        SigninKeyAction::Codes => true,
        SigninKeyAction::DirectOnly { on } => {
            tx.execute("UPDATE accounts SET direct_keys = ? WHERE id = ?", params![on, c.id]).map_err(db_err)?;
            // Sessions the key didn't let in (approved on the page, from before the keys, or whose trust ended) end too.
            if on {
                tx.execute(&format!("DELETE FROM sessions WHERE account_id = ? AND NOT {LET_IN}"), [&c.id]).map_err(db_err)?;
            }
            false
        }
    };
    let mut codes = vec![];
    if new_codes {
        tx.execute("DELETE FROM recovery_codes WHERE account_id = ?", [&c.id]).map_err(db_err)?;
        for _ in 0..RECOVERY_CODES {
            let hx = hex::encode(random::<10>()?);
            let code = (0..4).map(|i| &hx[i * 5..i * 5 + 5]).collect::<Vec<_>>().join("-");
            tx.execute("INSERT INTO recovery_codes(account_id, code_hash) VALUES(?,?)", params![c.id, &code_hash(&code)[..]]).map_err(db_err)?;
            codes.push(code);
        }
    }
    tx.commit().map_err(db_err)?;
    Ok(Json(RecoveryCodes { codes, trust }))
}

const RECOVERY_CODES: usize = 10;

async fn logout(State(db): State<Db>, h: HeaderMap) -> R<StatusCode> {
    let db = lock(&db);
    let c = caller(&db, &h)?;
    db.execute("DELETE FROM sessions WHERE token_hash = ?", [&c.token_hash]).map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn account(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap) -> R<Json<AccountResponse>> {
    let (mut res, session) = account_now(&lock(&db), &cfg, &h)?;
    // Stripe is called with the database let go.
    if let Some((account, trial_end)) = session {
        res.checkout = tokio::task::spawn_blocking(move || checkout_session(&cfg, &account, trial_end, None)).await.ok().flatten();
    }
    Ok(Json(res))
}

/// `GET /v1/account`, and the account and Stripe trial end to make a Checkout Session for
/// in its `checkout` (`checkout_session`).
fn account_now(db: &Connection, cfg: &Config, h: &HeaderMap) -> R<(AccountResponse, Option<CheckoutFor>)> {
    let c = caller(db, h)?;
    let (account_key, keyring, keyring_counter, notice_seen) = db
        .query_row("SELECT account_key, keyring, keyring_counter, notice_seen FROM accounts WHERE id = ?", [&c.id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, Option<String>>(3)?))
        })
        .map_err(db_err)?;
    // A child agent's vault is listed as a vault only to the child: its parent and the person get it apart, so no
    // app, the ones that don't know about children included, lists it among theirs (DESIGN "Agents").
    let mut q = db
        .prepare(
            "SELECT m.vault_id, COALESCE(v.child != m.username, 0) FROM members m JOIN vaults v ON v.id = m.vault_id
             WHERE m.username = ? AND (m.expires IS NULL OR m.expires > ?)",
        )
        .map_err(db_err)?;
    let (child_vaults, vaults): (Vec<_>, Vec<_>) = q
        .query_map(params![c.username, now()], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, bool>(1)?)))
        .map_err(db_err)?
        .filter_map(|v| v.ok().and_then(|(v, child)| Some((Hex(v.try_into().ok()?), child))))
        .partition(|(_, child)| *child);
    let (child_vaults, vaults) = (child_vaults.into_iter().map(|(v, _)| v).collect(), vaults.into_iter().map(|(v, _)| v).collect());
    let usage = usage(db, Some(&c.username))?;
    let plan_of = |view: &str| {
        db.query_row(&format!("SELECT name, quota, until FROM {view} WHERE account_id = ?"), [&c.id], |r| Ok(Plan { name: r.get(0)?, quota: r.get(1)?, until: r.get(2)? }))
            .optional()
            .map_err(db_err)
    };
    // Its own, and the one that counts: a team's when that lasts longer (DESIGN "Teams").
    let (own, plan) = (plan_of("plans")?, plan_of("plan_now")?);
    // `client_reference_id` (`stripe_ref`) is what the Stripe webhook ties the payment to, and only to a person.
    // A trial whose checkout already tied a customer to it is waiting on that payment, not a second one.
    let (billed, manage, retrying) = if c.human { store::billed(db, cfg, &c.id)? } else { (None, None, false) };
    let subscribed = billed.is_some();
    // Sent so clients don't judge it by their own clock.
    let lapsed = plan.as_ref().is_some_and(|p| p.lapsed(now()));
    // A lapsed plan's subscription may still be retrying its renewal: the checkout
    // that ties the account anew cancels it (`stripe`). A store's can't be cancelled
    // here, so while one may yet bill it (retrying, or in its free trial) the person
    // renews it there (`manage`).
    // Nor is one a team pays for now; one leaving a team is, as its own plan says.
    let offer = c.human && !retrying && !team::pays_for(db, &c.id)? && own.as_ref().is_some_and(|p| (p.name == "trial" && !subscribed) || p.lapsed(now()));
    let reference = if offer && (cfg.checkout.is_some() || cfg.stripe_success.is_some()) { stripe_ref(db, &c.id) } else { None };
    let checkout = cfg.checkout.as_ref().zip(reference.as_ref()).map(|(url, r)| format!("{url}{}client_reference_id={r}", if url.contains('?') { '&' } else { '?' }));
    // Stripe's trial ends a little before the plan does, so its first invoice is paid before the
    // plan lapses, and only when Stripe allows one (2 days out at least); otherwise it charges now.
    let session = reference.filter(|_| cfg.stripe_success.is_some()).map(|r| {
        let trial_end = own.as_ref().filter(|p| p.name == "trial" && !p.lapsed(now())).and_then(|p| p.until).map(|u| u.saturating_sub(STRIPE_TRIAL_EARLY));
        (r, trial_end.filter(|&t| t >= now() + STRIPE_TRIAL_MIN))
    });
    let paid = db
        // Child vaults count against the person too, but no sync offers to leave one (DESIGN "Agents").
        .prepare("SELECT id FROM vaults WHERE creator = ? AND parent IS NULL")
        .map_err(db_err)?
        .query_map([&c.username], |r| r.get::<_, Vec<u8>>(0))
        .map_err(db_err)?
        .filter_map(|v| v.ok()?.try_into().ok().map(Hex))
        .collect();
    let res = AccountResponse {
        username: c.username,
        admin: c.admin,
        account_key: B64(account_key),
        keyring: B64(keyring),
        keyring_counter,
        vaults,
        child_vaults,
        parents_ask: true,
        quota: plan.as_ref().and_then(|p| p.quota).or(cfg.quota),
        plan,
        plans: db.query_row("SELECT EXISTS(SELECT 1 FROM plans)", [], |r| r.get(0)).map_err(db_err)?,
        checkout,
        lapsed,
        billed,
        manage,
        play: cfg.play.as_ref().filter(|_| offer).map(|p| p.products.clone()).unwrap_or_default(),
        apple: cfg.apple.as_ref().filter(|_| offer).map(|a| a.products.clone()).unwrap_or_default(),
        usage,
        paid,
        // The terms are the people's: an agent's notices go to its owner.
        notice: cfg.notice.clone().filter(|n| c.human && notice_seen.as_ref() != Some(&n.id)),
        team_invites: if cfg.teams && c.human { team::invites_for(db, &c.id)? } else { vec![] },
    };
    Ok((res, session))
}

/// `POST /v1/account/notice`: the person read the notice, so `GET /v1/account` stops sending it.
async fn dismiss_notice(State(db): State<Db>, h: HeaderMap, Json(req): Json<NoticeSeen>) -> R<StatusCode> {
    if req.id.len() > 64 {
        return Err((BAD, "not a notice id"));
    }
    let db = lock(&db);
    let c = caller(&db, &h)?;
    db.execute("UPDATE accounts SET notice_seen = ? WHERE id = ?", params![req.id, c.id]).map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// How long before the plan's trial ends a Stripe trial does, so its first invoice is paid in time.
const STRIPE_TRIAL_EARLY: u64 = 2 * 3600;
/// How far out a Checkout Session's trial must end: Stripe asks for 2 days, and an hour's margin.
const STRIPE_TRIAL_MIN: u64 = 2 * 86400 + 3600;

/// How long after Stripe failed to make a Checkout Session for someone it's asked again, in seconds.
const CHECKOUT_RETRY: u64 = 300;

/// What Stripe knows account `id` by, in hex: a random number kept with the account, which says
/// nothing to anyone but this server. The id itself would let a quantum computer search for the
/// Secret Key it's derived from (DESIGN "Post-quantum"). `None` (logged) if it can't be kept (a full
/// disk): then no checkout is offered, as one naming a number nobody has would pay for no account.
fn stripe_ref(db: &Connection, id: &[u8]) -> Option<String> {
    let kept = || db.query_row("SELECT lower(hex(stripe_ref)) FROM accounts WHERE id = ? AND stripe_ref IS NOT NULL", [id], |r| r.get(0)).optional();
    let made = || -> rusqlite::Result<Option<String>> {
        if let Some(r) = kept()? {
            return Ok(Some(r));
        }
        // Written and then read, not RETURNING, which answers before the write is committed.
        db.execute("UPDATE accounts SET stripe_ref = ? WHERE id = ? AND stripe_ref IS NULL", params![plaintext_core::crypto::random::<16>(), id])?;
        kept()
    };
    made().unwrap_or_else(|e| {
        eprintln!("stripe: couldn't keep a reference for account {} ({e}), so it's offered no checkout", hex::encode(id));
        None
    })
}

/// Names the accounts in a Stripe event's object by their ids where it has their `stripe_ref`.
/// What names none stays: servers up to 0.1.36 gave Stripe the id itself, and a team's
/// subscription keeps its `buyer` for as long as it renews.
fn stripe_accounts(db: &Connection, o: &mut serde_json::Value) -> R<()> {
    for at in ["/client_reference_id", "/metadata/account", "/metadata/buyer", "/parent/subscription_details/metadata/buyer", "/subscription_details/metadata/buyer"] {
        let Some(v) = o.pointer_mut(at) else { continue };
        let Some(r) = v.as_str().and_then(|s| hex::decode(s).ok()) else { continue };
        if let Some(id) = db.query_row("SELECT lower(hex(id)) FROM accounts WHERE stripe_ref = ?", [r], |r| r.get::<_, String>(0)).optional().map_err(db_err)? {
            *v = id.into();
        }
    }
    Ok(())
}

/// Whom a Checkout Session is for: the account (its `stripe_ref`) and its Stripe trial's end, if any.
type CheckoutFor = (String, Option<u64>);

/// Team Checkout Sessions one owner may have made in the last 23 hours (those `SESSIONS` keeps, in this process): one per
/// team and seat count, so plenty for a person settling on the seats, but not a loop eating
/// the Stripe account's rate limit, which cancellations and seat changes need too.
const TEAM_CHECKOUTS: usize = 20;

/// Checkout Sessions made so far: their address and when they expire.
// ponytail: in memory, so a restart makes new ones; shared by every server in the process (tests), whose references differ.
static SESSIONS: Mutex<std::collections::BTreeMap<CheckoutFor, (String, u64)>> = Mutex::new(std::collections::BTreeMap::new());

/// A Stripe Checkout Session selling the plan's first price (`stripe_prices`; Stripe's
/// upsell on it offers the others) to `account`, its trial ending at `trial_end` if any,
/// made with `stripe_key` and reused until an hour before it expires. `None` (logged) if
/// Stripe fails: never a link that would charge at once instead of after the trial.
/// `account` is its `stripe_ref`, never its id. With `team`, it's `team_<team id>` and the session
/// sells that many seats to its owner (their `stripe_ref`), naming both in its metadata (DESIGN "Teams").
fn checkout_session(cfg: &Config, account: &str, trial_end: Option<u64>, team: Option<(u32, String)>) -> Option<String> {
    let key = (team.as_ref().map_or_else(|| account.to_owned(), |(n, buyer)| format!("{account}x{n}b{buyer}")), trial_end);
    // Stripe allows 24 hours at most, by its clock.
    let expires = now() + 23 * 3600;
    let (Some(api_key), Some(price), Some(success)) = (&cfg.stripe_key, cfg.stripe_prices.first(), &cfg.stripe_success) else { return None };
    {
        let mut sessions = lock(&SESSIONS);
        match sessions.get(&key) {
            // A team's being made, or Stripe failed a few minutes ago (below).
            Some((url, exp)) if url.is_empty() && *exp > now() => return None,
            Some((url, exp)) if !url.is_empty() && *exp > now() + 3600 => return Some(url.clone()),
            _ => {}
        }
        if let Some((_, buyer)) = &team {
            sessions.retain(|_, (_, exp)| *exp > now());
            let buyer = format!("b{buyer}");
            // Not counting this one, which may only be due for renewal.
            if sessions.keys().filter(|(k, _)| *k != key.0 && k.starts_with("team_") && k.ends_with(&buyer)).count() >= TEAM_CHECKOUTS {
                return None;
            }
            // Taken before Stripe is asked, so requests at once can't each make one past the limit.
            sessions.insert(key.clone(), (String::new(), expires));
        }
    }
    let mut form = vec![
        ("mode", "subscription".to_owned()),
        ("line_items[0][price]", price.clone()),
        ("line_items[0][quantity]", team.as_ref().map_or(1, |t| t.0).to_string()),
        ("client_reference_id", account.to_owned()),
        ("success_url", success.clone()),
        ("expires_at", expires.to_string()),
    ];
    if let Some(t) = trial_end {
        form.push(("subscription_data[trial_end]", t.to_string()));
    }
    // Who it's for, where nobody paying can set it (`stripe` checks it against `client_reference_id`).
    if team.is_none() {
        form.push(("metadata[account]", account.to_owned()));
    }
    if let (Some((n, buyer)), Some(id)) = (&team, account.strip_prefix("team_")) {
        let made = now().to_string();
        form.extend([
            ("metadata[seats]", n.to_string()),
            ("metadata[buyer]", buyer.clone()),
            ("metadata[made]", made.clone()),
            ("subscription_data[metadata][team]", id.to_owned()),
            ("subscription_data[metadata][buyer]", buyer.clone()),
            ("subscription_data[metadata][made]", made),
        ]);
    }
    if cfg.stripe_managed {
        form.push(("managed_payments[enabled]", "true".into()));
    }
    let web: ureq::Agent = ureq::Agent::config_builder().tls_config(crate::tls()).timeout_global(Some(std::time::Duration::from_secs(5))).http_status_as_error(false).build().into();
    let url = format!("{}/v1/checkout/sessions", cfg.stripe_api.as_deref().unwrap_or("https://api.stripe.com"));
    let err = match web.post(&url).header("authorization", format!("Bearer {api_key}")).send_form(form) {
        Ok(mut r) => {
            let ok = r.status().is_success();
            let body: serde_json::Value = serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or_default();
            match body["url"].as_str() {
                Some(url) if ok => {
                    let mut sessions = lock(&SESSIONS);
                    sessions.retain(|_, (_, exp)| *exp > now());
                    // Not a team's whose subscription changed meanwhile: `forget_sessions` took its reservation (and another may have taken its place).
                    if team.is_none() || sessions.get(&key) == Some(&(String::new(), expires)) {
                        sessions.insert(key, (url.to_owned(), expires));
                    }
                    return Some(url.to_owned());
                }
                _ => format!("Stripe answered {}: {}", r.status().as_u16(), body["error"]["message"].as_str().unwrap_or_default()),
            }
        }
        Err(e) => e.to_string(),
    };
    eprintln!("stripe: couldn't make a checkout for reference {account} ({err}), so it's offered none");
    // For a few minutes, so a Stripe outage (or its rate limit) costs a call and a log line per account, not one per
    // account fetch; a team's counts towards its owner's limit until then. Unless a request that raced this one got a link meanwhile.
    let mut sessions = lock(&SESSIONS);
    if !sessions.get(&key).is_some_and(|(url, exp)| !url.is_empty() && *exp > now() + 3600) {
        sessions.insert(key, (String::new(), now() + CHECKOUT_RETRY));
    }
    None
}

async fn put_keyring(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Json(req): Json<KeyringPut>) -> R<StatusCode> {
    check_size(&req.keyring, MAX_KEYRING)?;
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    let tx = db.transaction().map_err(db_err)?;
    let write = || {
        let n = tx
            .execute(
                // The first write of each session keeps what it replaces (`previous_keyring`), so a stolen session
                // writing bytes that don't open can't take the last copy another session wrote. Only one within
                // FREE_KEYRING (a person's copy counts against no quota): past that, the one kept before stays (it still
                // holds the keys). Nor what a device replaces because it didn't open (`keep_previous`), so a repair keeps
                // no junk. But always when none is kept yet (a row an older server made, signup stores one): a junk
                // first write must leave the keyring it replaces kept, whatever the writer claims.
                "UPDATE accounts SET keyring_prev = IIF(keyring_prev IS NOT NULL AND (keyring_by IS ?4 OR ?6 OR length(keyring) > ?5), keyring_prev, keyring), keyring_by = ?4,
                   keyring = ?1, keyring_counter = keyring_counter + 1 WHERE id = ?2 AND keyring_counter = ?3",
                params![req.keyring.0, c.id, req.expected_counter, &c.token_hash[..], FREE_KEYRING, req.keep_previous],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err((StatusCode::CONFLICT, "keyring changed, pull first"));
        }
        Ok(())
    };
    // What a person's keyring holds past FREE_KEYRING counts against their quota, and an agent's in full (with the copy
    // kept) against its person's. Not an agent's keyring no bigger than the two it has: keeping a copy may grow what
    // counts, but only up to twice its largest keyring, and a full or lapsed account's agent still repairs a stolen
    // session's junk (`keep_previous`).
    let grows = || -> R<bool> {
        tx.query_row("SELECT MAX(length(keyring), COALESCE(length(keyring_prev), 0)) < ? FROM accounts WHERE id = ?", params![req.keyring.0.len(), c.id], |r| r.get(0))
            .map_err(db_err)
    };
    if req.keyring.0.len() > FREE_KEYRING || (!c.human && grows()?) { within_quota(&tx, &cfg, Some(&c.payer), write)? } else { write()? }
    tx.commit().map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// The keyring as it stood before the session that last wrote it first did, for a device the current one doesn't
/// open for: a stolen session's bytes (DESIGN "Known limits"). 404 when none is kept (an older server's row).
async fn previous_keyring(State(db): State<Db>, h: HeaderMap) -> R<Json<B64>> {
    let db = lock(&db);
    let c = caller(&db, &h)?;
    db.query_row("SELECT keyring_prev FROM accounts WHERE id = ? AND keyring_prev IS NOT NULL", [&c.id], |r| r.get(0))
        .optional()
        .map_err(db_err)?
        .map(|k| Json(B64(k)))
        .ok_or((StatusCode::NOT_FOUND, "no earlier keyring"))
}

async fn change_password(State(db): State<Db>, h: HeaderMap, Json(req): Json<PasswordChange>) -> R<StatusCode> {
    check_size(&req.account_key, MAX_ACCOUNT_KEY)?;
    let db = lock(&db);
    let c = caller(&db, &h)?;
    let auth: Vec<u8> = db.query_row("SELECT auth_key FROM accounts WHERE id = ?", [&c.id], |r| r.get(0)).map_err(db_err)?;
    let id: [u8; 16] = c.id.as_slice().try_into().map_err(db_err)?;
    let msg = password_change_message(&id, req.ts, &req.auth_key.0, &req.account_key.0);
    if !valid_sign_pk(&req.auth_key.0) {
        return Err((BAD, "auth key"));
    }
    if req.ts.abs_diff(now_ms()) > LOGIN_SKEW_MS || verify_raw(&auth, &msg, &req.sig.0).is_err() {
        return Err((StatusCode::UNAUTHORIZED, "re-enter your current password"));
    }
    // Otherwise a phished approval could change it first and lock the owner out for good.
    key_let_in(&db, &c)?;
    db.execute("UPDATE accounts SET auth_key = ?, account_key = ? WHERE id = ?", params![&req.auth_key.0[..], req.account_key.0, c.id])
        .map_err(db_err)?;
    // Every other device signs in again with the new password, and with a security key if the account needs one.
    // This one keeps its trust, which the key just vouched for (`key_let_in`).
    db.execute("DELETE FROM sessions WHERE account_id = ? AND token_hash != ?", params![c.id, c.token_hash]).map_err(db_err)?;
    db.execute("DELETE FROM trusted_devices WHERE account_id = ?1 AND token_hash IS NOT (SELECT trust FROM sessions WHERE token_hash = ?2)", params![c.id, c.token_hash])
        .map_err(db_err)?;
    db.execute("DELETE FROM pending_logins WHERE account_id = ?", [&c.id]).map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `col` names the account being deleted or one of its agents (`?1` is its username).
fn in_set(col: &str) -> String {
    format!("({col} = ?1 OR {col} IN (SELECT username FROM accounts WHERE owner = ?1))")
}

/// Takes `username` and their agents out of `vault`, which the remaining members'
/// owners then rekey (`gone` in the vault response). The vault is deleted if
/// nobody else uses it. With `keep_an_owner`, refused while `username` is its only
/// owner and others use it. With `held`, refused rather than deleted for the others
/// when none of them has room for it (`hand_off`): `held_to`, unless they'd rather it
/// were deleted (their device can't open it).
fn leave_vault(tx: &Transaction, cfg: &Config, vault: &[u8], username: &str, why: &str, keep_an_owner: bool, held: bool) -> R<()> {
    // Members who keep the vault: current, not disabled, not leaving.
    let rest: Vec<(String, String)> = tx
        .prepare(&format!(
            "SELECT m.username, m.role FROM members m JOIN accounts a ON a.username = m.username
             WHERE m.vault_id = ?2 AND (m.expires IS NULL OR m.expires > ?3) AND a.disabled = 0 AND NOT {}
             ORDER BY m.username",
            in_set("m.username")
        ))
        .map_err(db_err)?
        .query_map(params![username, vault, now()], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    if rest.is_empty() {
        tx.execute("DELETE FROM vaults WHERE id = ?", [vault]).map_err(db_err)?;
        return Ok(());
    }
    let owns: bool = keep_an_owner
        && tx
        .query_row(
            &format!("SELECT COUNT(*) FROM members WHERE vault_id = ?2 AND role = 'owner' AND (expires IS NULL OR expires > ?3) AND {}", in_set("username")),
            params![username, vault, now()],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    if owns && !rest.iter().any(|(_, role)| role == "owner") {
        return Err((StatusCode::CONFLICT, "you're the only owner of a vault others use: make one of them an owner, remove them, or leave it, first"));
    }
    for table in ["members", "vault_keys", "staged"] {
        tx.execute(&format!("DELETE FROM {table} WHERE vault_id = ?2 AND {}", in_set("username")), params![username, vault]).map_err(db_err)?;
    }
    tx.execute("UPDATE vaults SET someone_left = 1 WHERE id = ?", [vault]).map_err(db_err)?;
    if hand_off(tx, cfg, username, Some(vault), held)? {
        return Ok(());
    }
    audit_log(tx, vault, username, why)
}

/// Vaults that live on without whoever they count against move to a remaining
/// member, owners first, who has room for them: every vault `username` pays for,
/// or just `vault` if neither its payer nor any agent of theirs is a member any
/// more. So nobody stores more than the quota by handing vaults to a second account.
/// One nobody has room for is deleted, unless `held` (`username` is `held_to` the
/// `vault` they leave, or `purge` deletes them): then they can't walk away from it (409). Returns whether
/// `vault` was deleted.
fn hand_off(tx: &Transaction, cfg: &Config, username: &str, vault: Option<&[u8]>, held: bool) -> R<bool> {
    let whose = match vault {
        Some(_) => "id = ?2 AND creator NOT IN (SELECT COALESCE(a.owner, m.username) FROM members m JOIN accounts a ON a.username = m.username
                    WHERE m.vault_id = ?2)"
            .to_string(),
        // ?2 (NULL here) keeps both forms' parameters the same.
        None => format!("{} AND ?2 IS NULL", in_set("creator")),
    };
    let moving: Vec<Vec<u8>> = tx
        .prepare(&format!("SELECT id FROM vaults WHERE {whose}"))
        .map_err(db_err)?
        .query_map(params![username, vault], |r| r.get(0))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    let mut deleted = false;
    for v in moving {
        let takers: Vec<Option<String>> = tx
            .prepare(
                "SELECT COALESCE(a.owner, m.username) FROM members m JOIN accounts a ON a.username = m.username
                 WHERE m.vault_id = ?1 AND (m.expires IS NULL OR m.expires > ?2) AND a.disabled = 0
                 ORDER BY COALESCE((SELECT p.until <= ?2 FROM plan_now p JOIN accounts o ON o.id = p.account_id
                                    WHERE o.username = COALESCE(a.owner, m.username)), 0),
                          m.role = 'owner' DESC, a.owner IS NOT NULL, m.username",
            )
            .map_err(db_err)?
            .query_map(params![&v, now()], |r| r.get(0))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?;
        // With nobody left who can use it, nobody pays for it.
        let mut placed = takers.is_empty();
        tx.execute("UPDATE vaults SET creator = NULL WHERE id = ?", [&v]).map_err(db_err)?;
        for t in &takers {
            tx.execute("UPDATE vaults SET creator = ? WHERE id = ?", params![t, &v]).map_err(db_err)?;
            // A lapsed plan still takes a vault on (read-only, as all it pays for), after
            // everyone whose plan hasn't lapsed, so leaving never deletes a vault its
            // other members can still read.
            let fits = match quota(tx, cfg, t.as_deref())?.0 {
                Some(quota) => usage(tx, t.as_deref())? <= quota,
                None => true,
            };
            if fits {
                placed = true;
                break;
            }
        }
        if placed {
            continue;
        }
        if held {
            return Err((
                StatusCode::CONFLICT,
                "nobody else in a vault you created has room for it in their storage: delete items from it until someone does (or they make room), or remove the others first, so that leaving deletes it",
            ));
        }
        tx.execute("DELETE FROM vaults WHERE id = ?", [&v]).map_err(db_err)?;
        deleted |= vault == Some(v.as_slice());
    }
    Ok(deleted)
}

/// Whether `username` can't walk away from `vault` when none of the others has
/// room for it (DESIGN "Leaving"): it counts against them, they signed its first
/// roster with their identity key (not someone who signed up again under a deleted
/// creator's username), and they themselves (not an agent) are a current owner who
/// holds its current key. A creator a co-owner shut out of the key couldn't make
/// room in it or remove the others, so isn't held to it.
fn held_to(tx: &Transaction, vault: &[u8], username: &str) -> R<bool> {
    let owner: bool = tx
        .query_row(
            "SELECT COUNT(*) FROM members m JOIN vaults v ON v.id = m.vault_id
             JOIN vault_keys k ON k.vault_id = m.vault_id AND k.username = m.username AND k.epoch = v.epoch
             WHERE m.vault_id = ?1 AND m.username = ?2 AND m.role = 'owner' AND (m.expires IS NULL OR m.expires > ?3) AND v.creator = ?2",
            params![vault, username, now()],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    if !owner {
        return Ok(false);
    }
    let s: String = tx.query_row("SELECT signed FROM rosters WHERE vault_id = ? AND version = 0", [vault], |r| r.get(0)).map_err(db_err)?;
    let first: Signed = serde_json::from_str(&s).map_err(db_err)?;
    Ok(first.signer == username && verify(&sign_pk(tx, username)?, "roster", &first.body.0, &first.sig.0).is_ok())
}

/// Deletes the caller's account and its agents. Their vaults that nobody else
/// uses go too; shared vaults stop serving them, and the remaining owners'
/// devices replace the key (`gone` in the vault response). Refused while they
/// are the only owner of a vault others use, the creator (while an owner) of one
/// nobody else has room for (`hand_off`), or the admin of a server others use.
/// Its Stripe subscription is cancelled (`cancel_subscription`).
async fn delete_account(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    h: HeaderMap,
    Json(req): Json<AccountDelete>,
) -> R<StatusCode> {
    let hosts = own_hosts(&cfg, &h)?;
    // The connection is let go before Stripe is called.
    let customers = {
        let mut db = lock(&db);
        let c = caller(&db, &h)?;
        password_signed(&db, &c, &hosts, &req, |id, host| account_delete_message(id, req.ts, host))?;
        let tx = db.transaction().map_err(db_err)?;
        key_let_in(&tx, &c)?;
        let others = format!("SELECT COUNT(*) FROM accounts WHERE NOT {}", in_set("username"));
        if c.admin && tx.query_row(&format!("{others} AND admin = 0"), [&c.username], |r| r.get::<_, i64>(0)).map_err(db_err)? > 0
            && tx.query_row(&format!("{others} AND admin = 1"), [&c.username], |r| r.get::<_, i64>(0)).map_err(db_err)? == 0
        {
            return Err((StatusCode::CONFLICT, "you're this server's admin, and others still use it"));
        }
        let give_up = |v: &[u8]| req.delete.iter().any(|d| d.0[..] == *v);
        let customers = erase_account(&tx, &cfg, &c.id, &c.username, &give_up, false)?;
        tx.commit().map_err(db_err)?;
        customers
    };
    // On a blocking thread of its own, so it finishes (or logs) even if the app hangs up.
    let _ = tokio::task::spawn_blocking(move || cancel_subscriptions(&cfg, customers, "its account was deleted")).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether the caller's password signed `req`, over `message` for one of this server's `hosts`.
fn password_signed(db: &Connection, c: &Caller, hosts: &[String], req: &AccountDelete, message: impl Fn(&[u8; 16], &str) -> Vec<u8>) -> R<()> {
    let auth: Vec<u8> = db.query_row("SELECT auth_key FROM accounts WHERE id = ?", [&c.id], |r| r.get(0)).map_err(db_err)?;
    let id: [u8; 16] = c.id.as_slice().try_into().map_err(db_err)?;
    if req.ts.abs_diff(now_ms()) > LOGIN_SKEW_MS || !hosts.iter().any(|host| verify_raw(&auth, &message(&id, host), &req.sig.0).is_ok()) {
        return Err((StatusCode::UNAUTHORIZED, "re-enter your password"));
    }
    Ok(())
}

/// The admin deletes someone's account for good, one invited by mistake say (DESIGN "Deleting an account"). Only a
/// disabled one, so it always takes two steps, and signed with the admin's password: a stolen session token can disable
/// accounts, which can be undone, never delete them. Refused like `purge` rather than taking a vault from others.
async fn delete_user(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    h: HeaderMap,
    Path(name): Path<String>,
    Json(req): Json<AccountDelete>,
) -> R<StatusCode> {
    let hosts = own_hosts(&cfg, &h)?;
    // The connection is let go before Stripe is called.
    let customers = {
        let mut db = lock(&db);
        let c = caller(&db, &h)?;
        if !c.admin || name == c.username {
            return Err(DENIED);
        }
        password_signed(&db, &c, &hosts, &req, |id, host| user_delete_message(id, &name, req.ts, host))?;
        let tx = db.transaction().map_err(db_err)?;
        key_let_in(&tx, &c)?;
        let row: Option<(Vec<u8>, bool)> = tx.query_row("SELECT id, disabled FROM accounts WHERE username = ?", [&name], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(db_err)?;
        let Some((id, disabled)) = row else { return Err((StatusCode::NOT_FOUND, "no such user")) };
        if !disabled {
            return Err((StatusCode::CONFLICT, "disable this account before deleting it"));
        }
        let customers = erase_account(&tx, &cfg, &id, &name, &|_| false, true).map_err(|e| match e.0 {
            // Its own words speak to whoever leaves the vault.
            StatusCode::CONFLICT => (StatusCode::CONFLICT, "others use a vault that only this account owns, or that none of them has room for"),
            _ => e,
        })?;
        tx.commit().map_err(db_err)?;
        customers
    };
    let _ = tokio::task::spawn_blocking(move || cancel_subscriptions(&cfg, customers, "the admin deleted its account")).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes account `id` (`username`) and its agents for `delete_account`, or for
/// `purge` and `delete_user`: then refused (409) rather than deleting a vault others use when none
/// of them has room for it, so only the vaults nobody else uses go. `give_up`: the
/// vaults they'd rather were deleted than be held to (`held_to`). Returns the
/// Stripe customers to cancel once it's committed.
fn erase_account(tx: &Transaction, cfg: &Config, id: &[u8], username: &str, give_up: &dyn Fn(&[u8]) -> bool, purge: bool) -> R<Vec<(String, Option<String>)>> {
    let vaults: Vec<Vec<u8>> = tx
        .prepare(&format!("SELECT DISTINCT vault_id FROM members WHERE {}", in_set("username")))
        .map_err(db_err)?
        .query_map([username], |r| r.get(0))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    // An agent deleting itself takes its children; a child vault any of them is in goes whole, with its child (DESIGN "Agents").
    tx.execute("DELETE FROM sessions WHERE account_id IN (SELECT id FROM accounts WHERE parent = ?)", [username]).map_err(db_err)?;
    tx.execute("UPDATE accounts SET disabled = 1 WHERE parent = ?", [username]).map_err(db_err)?;
    let mut rest = vec![];
    for v in vaults {
        if tx.query_row("SELECT child IS NOT NULL FROM vaults WHERE id = ?", [&v], |r| r.get(0)).map_err(db_err)? {
            drop_child_vaults(tx, Some(&v)).map_err(db_err)?;
        } else {
            rest.push(v);
        }
    }
    // The vaults they're held to go first, so ones they were only handed don't take
    // the room those need and get the deletion refused.
    let mut vaults = rest.into_iter().map(|v| Ok((!purge && (give_up(&v) || !held_to(tx, &v, username)?), v))).collect::<R<Vec<_>>>()?;
    vaults.sort();
    for (free, v) in vaults {
        leave_vault(tx, cfg, &v, username, "account deleted", true, !free)?;
    }
    // Including keys from vaults they were removed from earlier.
    tx.execute(&format!("DELETE FROM vault_keys WHERE {}", in_set("username")), [username]).map_err(db_err)?;
    hand_off(tx, cfg, username, None, purge)?;
    // Messages they sent stay with the recipients, but no longer count against the username.
    tx.execute(&format!("UPDATE messages SET sender = NULL WHERE {}", in_set("sender")), [username]).map_err(db_err)?;
    for (table, col) in [("messages", "to_user"), ("links", "creator"), ("invites", "created_by")] {
        tx.execute(&format!("DELETE FROM {table} WHERE {}", in_set(col)), [username]).map_err(db_err)?;
    }
    tx.execute(&format!("DELETE FROM sessions WHERE account_id IN (SELECT id FROM accounts WHERE {})", in_set("username")), [username])
        .map_err(db_err)?;
    // Its plan goes, and its Stripe customer pays for nothing any more: its
    // subscription is cancelled once this is committed. So is its team's.
    tx.execute("DELETE FROM plans WHERE account_id = ?", [id]).map_err(db_err)?;
    let team = team::erase(tx, id)?;
    let mut customers: Vec<(String, Option<String>)> = tx
        .prepare("UPDATE billing SET account_id = NULL, until = 0 WHERE account_id = ? RETURNING customer, subscription")
        .map_err(db_err)?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    // The server can't cancel a store's subscription: the person does, in the store.
    // Forgotten, so the same subscription can pay for an account they make later, but
    // only by what the store says after this (`store_gone`), not a transaction kept from before a refund.
    tx.execute(
        "INSERT INTO store_gone(store, id, signed) SELECT store, id, signed FROM store_subs WHERE account_id = ?
           ON CONFLICT(store, id) DO UPDATE SET signed = MAX(signed, excluded.signed)",
        [id],
    )
    .map_err(db_err)?;
    tx.execute("DELETE FROM store_subs WHERE account_id = ?", [id]).map_err(db_err)?;
    tx.execute("DELETE FROM accounts WHERE owner = ?1 OR username = ?1 OR parent = ?1", [username]).map_err(db_err)?;
    customers.extend(team);
    Ok(customers)
}

/// Cancels the Stripe subscriptions of customers that pay for nothing any more
/// (`why`), with `stripe_key`. What it can't (no key, no subscription id, Stripe
/// failed) is logged for the operator; what led here stands either way.
// ponytail: one subscription per customer (its latest checkout's); renewals of
// another one are logged as paying for no account.
/// Returns the subscriptions Stripe has cancelled (or had already).
fn cancel_subscriptions(cfg: &Config, customers: Vec<(String, Option<String>)>, why: &str) -> Vec<(String, String)> {
    let mut settled = vec![];
    // Well inside the apps' own wait for the deletion's answer.
    let web: ureq::Agent = ureq::Agent::config_builder().tls_config(crate::tls()).timeout_global(Some(std::time::Duration::from_secs(10))).http_status_as_error(false).build().into();
    for (customer, sub) in customers {
        let (Some(key), Some(sub)) = (&cfg.stripe_key, &sub) else {
            eprintln!("stripe: customer {customer} pays for nothing now ({why}): cancel its subscription in Stripe");
            // No key: the operator cancels it by hand, told once.
            if let Some(sub) = sub {
                settled.push((customer, sub));
            }
            continue;
        };
        let sub = sub.clone();
        let url = format!("{}/v1/subscriptions/{sub}", cfg.stripe_api.as_deref().unwrap_or("https://api.stripe.com"));
        let err = match web.delete(&url).header("authorization", format!("Bearer {key}")).call() {
            Ok(r) if r.status().is_success() => {
                eprintln!("stripe: cancelled subscription {sub} of customer {customer} ({why})");
                settled.push((customer, sub));
                continue;
            }
            Ok(mut r) => {
                let body = r.body_mut().read_to_string().unwrap_or_default();
                if stripe_gone(r.status().as_u16(), &body) {
                    eprintln!("stripe: subscription {sub} of customer {customer} was cancelled already ({why}); if it's still live in Stripe, PLAINTEXT_STRIPE_API_KEY is for another Stripe account");
                    settled.push((customer, sub));
                    continue;
                }
                let msg = serde_json::from_str::<serde_json::Value>(&body).ok().and_then(|v| v["error"]["message"].as_str().map(str::to_owned));
                format!("Stripe answered {}: {}", r.status().as_u16(), msg.unwrap_or_default())
            }
            Err(e) => e.to_string(),
        };
        eprintln!("stripe: couldn't cancel subscription {sub} of customer {customer}, though {why} ({err}): check in Stripe that it's cancelled");
    }
    settled
}

/// Whether Stripe's answer to cancelling a subscription says there's no live one by that id: it
/// answers 404 `resource_missing` ("No such subscription") for one cancelled already (tried in test
/// mode), as for an id it never had, but names the mode when the key's is the wrong one.
fn stripe_gone(status: u16, body: &str) -> bool {
    let e = serde_json::from_str::<serde_json::Value>(body).unwrap_or_default();
    status == 404 && e["error"]["code"] == "resource_missing" && !e["error"]["message"].as_str().unwrap_or_default().contains(" mode")
}

async fn sessions(State(db): State<Db>, h: HeaderMap) -> R<Json<Vec<DeviceSession>>> {
    let db = lock(&db);
    let c = caller(&db, &h)?;
    let mut q = db.prepare("SELECT token_hash, device, created FROM sessions WHERE account_id = ? ORDER BY created").map_err(db_err)?;
    let list = q
        .query_map([&c.id], |r| {
            let th: Vec<u8> = r.get(0)?;
            Ok(DeviceSession { id: hex::encode(&th[..8]), device: r.get(1)?, created: r.get(2)?, current: th == c.token_hash })
        })
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    Ok(Json(list))
}

/// `?keep_trust=1`: a device ending its own other session (the CLI and the extension
/// do, for their security keys' sessions) keeps the trust that session came with, if its own has the same.
#[derive(Deserialize)]
struct EndSession {
    #[serde(default)]
    keep_trust: u8,
}

async fn end_session(State(db): State<Db>, h: HeaderMap, Path(id): Path<String>, Query(q): Query<EndSession>) -> R<StatusCode> {
    let db = lock(&db);
    let c = caller(&db, &h)?;
    let prefix = hex::decode(&id).map_err(|_| (BAD, "bad id"))?;
    if prefix.len() != 8 {
        return Err((BAD, "bad id"));
    }
    // Ending a session also stops trusting the device it came from, so a stolen one needs the
    // key again; whoever has a copy of its token has the same trust, so a user ending one always
    // revokes it. Not logging out: the CLI and the extension log out on every lock.
    db.execute(
        "DELETE FROM trusted_devices WHERE account_id = ?1
           AND token_hash IN (SELECT trust FROM sessions WHERE account_id = ?1 AND substr(token_hash, 1, 8) = ?2)
           AND NOT (?4 AND token_hash IS (SELECT trust FROM sessions WHERE token_hash = ?3))",
        params![c.id, prefix, c.token_hash, q.keep_trust == 1],
    )
    .map_err(db_err)?;
    db.execute("DELETE FROM sessions WHERE account_id = ? AND substr(token_hash, 1, 8) = ?", params![c.id, prefix]).map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// A trusted-device token, revoked by value: a device forgetting an account
/// (`plaintext account remove`, signing out in the apps or the extension), whose
/// session may not carry it or may be gone already.
#[derive(Deserialize)]
struct RevokeTrust {
    trust: String,
}

/// No session needed (any `Authorization` is ignored): holding the token, 256 random
/// bits, is the proof, and the answer is the same whether it was trusted or not.
async fn revoke_trust(State(db): State<Db>, Json(req): Json<RevokeTrust>) -> R<StatusCode> {
    let db = lock(&db);
    let th = sha256(req.trust.as_bytes());
    // The sessions that came with it lose their say over the keys with it (`key_let_in` needs live trust).
    db.execute("DELETE FROM trusted_devices WHERE token_hash = ?", [&th[..]]).map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

const USER_COLS: &str = "SELECT identity, admin, disabled, invite_id, invite_proof FROM accounts";

/// The directory. On an open (hosted) server only admins see everyone; others
/// see the people who joined with their invites, so their devices can verify them,
/// and their own agents.
async fn users(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap) -> R<Json<Vec<UserInfo>>> {
    let db = lock(&db);
    let c = caller(&db, &h)?;
    // A child agent is listed only to its parent, so no app offers it as someone to share with (DESIGN "Agents").
    let filter = if cfg.open_signup && !c.admin {
        " WHERE parent = ?1 OR (parent IS NULL AND (owner = ?1 OR invite_id IN (SELECT id FROM invites WHERE created_by = ?1)))"
    } else {
        " WHERE parent IS NULL OR parent = ?1"
    };
    Ok(Json(user_rows(&db, &format!("{USER_COLS}{filter} ORDER BY username"), &c.username)?))
}

/// One person by exact username, on any server.
async fn user(State(db): State<Db>, h: HeaderMap, Path(name): Path<String>) -> R<Json<UserInfo>> {
    let db = lock(&db);
    caller(&db, &h)?;
    user_rows(&db, &format!("{USER_COLS} WHERE username = ?1"), &name)?.pop().map(Json).ok_or((StatusCode::NOT_FOUND, "no such user"))
}

fn user_rows(db: &Connection, sql: &str, arg: &str) -> R<Vec<UserInfo>> {
    let mut q = db.prepare(sql).map_err(db_err)?;
    let list = q
        .query_map([arg], |r| {
            let id: String = r.get(0)?;
            let inv: Option<Vec<u8>> = r.get(3)?;
            let proof: Option<Vec<u8>> = r.get(4)?;
            Ok((id, r.get(1)?, r.get(2)?, inv.zip(proof)))
        })
        .map_err(db_err)?
        .filter_map(|row| {
            let (id, admin, disabled, inv) = row.ok()?;
            let invite = inv.and_then(|(i, p)| Some(InviteProof { id: Hex(i.try_into().ok()?), proof: B64(p) }));
            Some(UserInfo { identity: serde_json::from_str(&id).ok()?, admin, disabled, invite })
        })
        .collect();
    Ok(list)
}

/// Their Stripe subscriptions are cancelled (`cancel_subscriptions`): they can't sign
/// in to cancel them, and the terms refund the time paid for and not yet used.
async fn disable_user(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Path(name): Path<String>) -> R<StatusCode> {
    let customers = disable(&lock(&db), &h, &name)?;
    if !customers.is_empty() {
        let _ = tokio::task::spawn_blocking(move || cancel_subscriptions(&cfg, customers, "its account was disabled, so refund the time it paid for and hadn't used")).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

fn disable(conn: &Connection, h: &HeaderMap, name: &str) -> R<Vec<(String, Option<String>)>> {
    let c = caller(conn, h)?;
    // Admins disable anyone but themselves; humans disable the agents they own, and agents their children.
    let owner: Option<(Option<String>, Option<String>)> =
        conn.query_row("SELECT owner, parent FROM accounts WHERE username = ?", [name], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(db_err)?;
    let Some((owner, parent)) = owner else { return Err((StatusCode::NOT_FOUND, "no such user")) };
    let mine = owner.as_deref() == Some(c.username.as_str()) || parent.as_deref() == Some(c.username.as_str());
    if name == c.username || !(c.admin || mine) {
        return Err(DENIED);
    }
    // Only the admin flag lets this one in: as with changing the keys, not a session a phished approval made.
    if !mine {
        key_let_in(conn, &c)?;
    }
    let db = conn.unchecked_transaction().map_err(db_err)?;
    // Their agents go with them: the person still holds the agents' keys. So do an agent's children, and their vaults.
    let gone = format!("({} OR parent = ?1)", in_set("username"));
    db.execute(&format!("UPDATE accounts SET disabled = 1 WHERE {gone}"), [name]).map_err(db_err)?;
    db.execute(&format!("DELETE FROM sessions WHERE account_id IN (SELECT id FROM accounts WHERE {gone})"), [name]).map_err(db_err)?;
    drop_child_vaults(&db, None).map_err(db_err)?;
    let mut customers: Vec<(String, Option<String>)> = db
        .prepare("SELECT customer, subscription FROM billing WHERE account_id = (SELECT id FROM accounts WHERE username = ?)")
        .and_then(|mut st| st.query_map([name], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .map_err(db_err)?;
    // They leave their team, and the team they own goes, as when they're deleted (DESIGN "Teams").
    let id: Vec<u8> = db.query_row("SELECT id FROM accounts WHERE username = ?", [name], |r| r.get(0)).map_err(db_err)?;
    customers.extend(team::erase(&db, &id)?);
    db.commit().map_err(db_err)?;
    Ok(customers)
}

/// The admin turns a disabled account back on (DESIGN "Servers and accounts"): only that one, since a disabled
/// person's agents can't be told from those they had turned off themselves. Not a child agent (its vault is gone)
/// nor an agent of a disabled person, which `open_db` would turn off again.
async fn enable_user(State(db): State<Db>, h: HeaderMap, Path(name): Path<String>) -> R<StatusCode> {
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    if !c.admin {
        return Err(DENIED);
    }
    key_let_in(&db, &c)?;
    let tx = db.transaction().map_err(db_err)?;
    let row: Option<(Option<String>, Option<String>, bool)> =
        tx.query_row("SELECT owner, parent, disabled FROM accounts WHERE username = ?", [&name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(db_err)?;
    let Some((owner, parent, disabled)) = row else { return Err((StatusCode::NOT_FOUND, "no such user")) };
    // Not one that's on: that would only push back `purge`'s year for an account nobody signs in to.
    if !disabled {
        return Err((StatusCode::CONFLICT, "this account isn't disabled"));
    }
    if parent.is_some() {
        return Err((StatusCode::CONFLICT, "a child agent is off for good: its vault was deleted with it"));
    }
    if let Some(owner) = owner {
        let (off, on): (bool, i64) = tx
            .query_row(
                "SELECT disabled, (SELECT COUNT(*) FROM accounts WHERE owner = ?1 AND parent IS NULL AND disabled = 0) FROM accounts WHERE username = ?1",
                [&owner],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(db_err)?;
        if off {
            return Err((StatusCode::CONFLICT, "its owner is disabled: enable them first"));
        }
        if on >= MAX_AGENTS {
            return Err((StatusCode::CONFLICT, "its owner has 100 agents already"));
        }
    }
    // As a sign-in for `purge`'s year, so an account disabled long ago isn't deleted before they can sign in (minus the
    // skew a login may lag by, which this also guards against replays).
    tx.execute("UPDATE accounts SET disabled = 0, last_login = MAX(last_login, ?) WHERE username = ?", params![now_ms() - LOGIN_SKEW_MS, name]).map_err(db_err)?;
    tx.commit().map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- Plans ----------

/// The admin sets a person's plan, or with `null` removes it (DESIGN "Plans").
async fn set_plan(State(db): State<Db>, h: HeaderMap, Path(name): Path<String>, Json(plan): Json<Option<Plan>>) -> R<StatusCode> {
    let db = lock(&db);
    if !caller(&db, &h)?.admin {
        return Err(DENIED);
    }
    // Agents have no plan: they use their owner's.
    let id: Vec<u8> = db
        .query_row("SELECT id FROM accounts WHERE username = ? AND kind = 'human'", [&name], |r| r.get(0))
        .optional()
        .map_err(db_err)?
        .ok_or((StatusCode::NOT_FOUND, "no such person"))?;
    match plan {
        Some(p) if [p.quota, p.until].into_iter().flatten().any(|n| n > i64::MAX as u64) => return Err((BAD, "bad plan")),
        // A plan ended in the past ends now, so `purge` counts its year from here.
        Some(p) => db.execute("INSERT OR REPLACE INTO plans(account_id, name, quota, until) VALUES(?,?,?,?)", params![id, p.name, p.quota, p.until.map(|u| u.max(now()))]),
        None => db.execute("DELETE FROM plans WHERE account_id = ?", [&id]),
    }
    .map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Stripe's events (DESIGN "Plans"). A checkout names the account it pays for in
/// `client_reference_id` (its `stripe_ref`); a paid invoice for one of the plan's
/// prices keeps that account's plan going until its period ends, plus
/// `BILLING_GRACE`. Either may arrive first. A customer stays tied to the first
/// account a checkout named until a later checkout with a subscription replaces
/// it (whose old subscriptions are cancelled; "later" by when the checkout was
/// made, not when its event arrives), and a checkout counts once paid (a slow
/// payment method's on `async_payment_succeeded`). Events only ever extend a plan: to end one
/// early, cancel it in Stripe and then set it here. What needs the operator
/// (money that reaches no account) is logged.
async fn stripe(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, body: Bytes) -> R<StatusCode> {
    let secret = cfg.stripe_secret.as_deref().ok_or((StatusCode::NOT_FOUND, "no billing on this server"))?;
    let sig = h.get("stripe-signature").and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !stripe_signed(secret, sig, &body, now()) {
        return Err((StatusCode::BAD_REQUEST, "bad signature"));
    }
    let mut ev: serde_json::Value = serde_json::from_slice(&body).map_err(|_| (BAD, "bad event"))?;
    if let Some(o) = ev.pointer_mut("/data/object") {
        stripe_accounts(&lock(&db), o)?;
    }
    let o = &ev["data"]["object"];
    let id = o["id"].as_str().unwrap_or("?");
    // Events this can't use still get 200, or Stripe would send them again.
    let kind = ev["type"].as_str().unwrap_or_default();
    // A checkout made with a payment method that takes days (SEPA, say) completes unpaid, and
    // counts only once paid (`async_payment_succeeded`, the same session).
    let checkout = matches!(kind, "checkout.session.completed" | "checkout.session.async_payment_succeeded");
    // A Stripe id from the event, for the log.
    let sid = |v: &serde_json::Value| v.as_str().filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).unwrap_or("?").to_owned();
    // Only subscriptions buy a plan: other products' checkouts aren't the operator's concern here.
    if checkout && o["mode"] != "subscription" {
        return Ok(StatusCode::OK);
    }
    // A slow payment that failed: nothing counted it, but Stripe may still collect its subscription's
    // first invoice later (a retry, the hosted invoice page), and that money would reach no account.
    if kind == "checkout.session.async_payment_failed" && o["mode"] == "subscription" {
        eprintln!("stripe: checkout {id} of customer {}: its payment failed, so it pays for no account; cancel subscription {} in Stripe unless it is paid after all, then refund it", sid(&o["customer"]), sid(&o["subscription"]));
        return Ok(StatusCode::OK);
    }
    // Until then nothing changes, so the account is still offered the checkout link; one it pays
    // through meanwhile is the later checkout, and this one's subscription is replaced once paid.
    if checkout && !matches!(o["payment_status"].as_str(), Some("paid" | "no_payment_required")) {
        let account = o["client_reference_id"].as_str().and_then(|s| hex::decode(s).ok()).map(hex::encode).unwrap_or_default();
        let customer = sid(&o["customer"]);
        eprintln!("stripe: checkout {id} of customer {customer} for account {account} waits for its payment: it counts once checkout.session.async_payment_succeeded comes (the Stripe endpoint must send it)");
        return Ok(StatusCode::OK);
    }
    // A team's money is kept apart from its owner's own (DESIGN "Teams").
    if let Some(cancel) = team::stripe(&db, &cfg, kind, checkout, o)? {
        if !cancel.is_empty() {
            tokio::task::spawn_blocking(move || cancel_subscriptions(&cfg, cancel, "its team doesn't use it any more"));
        }
        return Ok(StatusCode::OK);
    }
    let unused = |why: &str| -> R<StatusCode> {
        if checkout {
            eprintln!("stripe: checkout {id} paid for no account ({why}): cancel subscription {} of customer {} in Stripe and refund it", sid(&o["subscription"]), sid(&o["customer"]));
        }
        Ok(StatusCode::OK)
    };
    let Some(customer) = o["customer"].as_str() else { return unused("no customer") };
    let mut replaced = vec![];
    let mut conn = lock(&db);
    // One transaction, so a failure part way leaves nothing untied whose cancellation a retry would miss.
    let db = conn.transaction().map_err(db_err)?;
    match kind {
        _ if checkout => {
            let Some(account) = o["client_reference_id"].as_str().and_then(|s| hex::decode(s).ok()) else { return unused("no client_reference_id") };
            // The server makes the checkouts (`checkout_session`), so only one it made counts: it
            // wrote the account into the metadata too, which a Payment Link's payer can't set
            // (only `client_reference_id`, and anyone may learn an account's id). Ones made before
            // it did are taken until they've all expired (`rules_since`).
            let created = o["created"].as_i64().unwrap_or(0);
            let since: i64 = db.query_row("SELECT since FROM rules_since WHERE rule = 'checkout_metadata'", [], |r| r.get(0)).map_err(db_err)?;
            if cfg.stripe_success.is_some() && created >= since && o["metadata"]["account"].as_str().and_then(|s| hex::decode(s).ok()).as_ref() != Some(&account) {
                return unused("not a checkout this server made for that account");
            }
            // Its subscription, to cancel if the account is deleted: kept only for the account it's tied to.
            let sub = o["subscription"].as_str().filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
            // When the checkout was made (`created`): of an account's subscriptions, the latest checkout's
            // survives, whatever order their events arrive in (Stripe retries a failed delivery
            // for days). Two in the same second go by subscription id.
            // A redelivered checkout whose subscription a later one already replaced (its
            // customer untied, the subscription kept) changes nothing.
            if let Some(sub) = sub
                && db.query_row("SELECT 1 FROM billing WHERE customer = ? AND account_id IS NULL AND subscription = ?", [customer, sub], |_| Ok(())).optional().map_err(db_err)?.is_some()
            {
                eprintln!("stripe: checkout {id} is for subscription {sub}, which a later checkout replaced or whose account was deleted: ignored");
                return Ok(StatusCode::OK);
            }
            let newer = |db: &rusqlite::Transaction| {
                db.query_row(
                    "SELECT 1 FROM billing WHERE account_id = ?1 AND subscription IS NOT NULL AND (customer != ?2 OR subscription != ?3) AND (COALESCE(created, 0), subscription) > (?4, ?3)",
                    params![account, customer, sub, created],
                    |_| Ok(()),
                )
                .optional()
                .map(|r| r.is_some())
            };
            // A later checkout already pays for the account: this one's subscription is the one
            // replaced, and its customer is kept untied (unless it's the later one's too). So is it
            // when a store subscription pays for the account, or may yet bill it (this checkout's
            // link was handed out before): one subscription at a time.
            // ponytail: a same-customer redelivery of it cancels (and logs) it again; Payment
            // Links make a new customer each time.
            let store = sub.is_some() && store::store_holds(&db, &account)?;
            if let Some(sub) = sub
                && (store || newer(&db).map_err(db_err)?)
            {
                let tied: Option<Option<Vec<u8>>> = db.query_row("SELECT account_id FROM billing WHERE customer = ?", [customer], |r| r.get(0)).optional().map_err(db_err)?;
                match tied {
                    Some(Some(b)) if b != account => {
                        eprintln!("stripe: checkout {id} paid for account {}, but customer {customer} already pays for account {}: sort it out by hand", hex::encode(&account), hex::encode(&b));
                        return Ok(StatusCode::OK);
                    }
                    Some(Some(_)) => {}
                    _ => {
                        db.execute(
                            "INSERT INTO billing(customer, subscription, created) VALUES(?1, ?2, ?3) ON CONFLICT(customer) DO UPDATE SET subscription = excluded.subscription, created = excluded.created",
                            params![customer, sub, created],
                        )
                        .map_err(db_err)?;
                    }
                }
                if store {
                    let refund = if o["payment_status"] == "no_payment_required" { "" } else { ": refund what it charged in Stripe" };
                    eprintln!("stripe: checkout {id} completed while a store subscription pays for account {}, so its subscription {sub} of customer {customer} is cancelled{refund}", hex::encode(&account));
                } else {
                    eprintln!("stripe: checkout {id} is older than the one that pays for account {} now, so its subscription {sub} of customer {customer} is replaced: check in Stripe whether it had paid for time still to come, and refund the overlap", hex::encode(&account));
                }
                replaced.push((customer.to_owned(), Some(sub.to_owned())));
            } else {
                // The account's subscriptions from before, which this one replaces: a lapsed plan's
                // may still be retrying its renewal, and would charge a second time. A Payment Link
                // makes a new customer each time, so they're found by account. Read before the upsert
                // below replaces this customer's own.
                let old: Vec<(String, Option<String>, u64)> = if sub.is_none() {
                    vec![]
                } else {
                    db.prepare("SELECT customer, subscription, until FROM billing WHERE account_id = ?1 AND (customer != ?2 OR subscription != ?3)")
                        .map_err(db_err)?
                        .query_map(params![account, customer, sub], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                        .map_err(db_err)?
                        .collect::<Result<_, _>>()
                        .map_err(db_err)?
                };
                let bound: Option<Vec<u8>> = db
                    .query_row(
                        "INSERT INTO billing(customer, account_id, subscription, created) SELECT ?1, id, ?3, ?4 FROM accounts WHERE id = ?2 AND kind = 'human'
                         ON CONFLICT(customer) DO UPDATE SET account_id = COALESCE(account_id, excluded.account_id),
                           subscription = CASE WHEN account_id IS NULL THEN excluded.subscription
                             WHEN account_id = excluded.account_id THEN COALESCE(excluded.subscription, subscription) ELSE subscription END,
                           created = CASE WHEN account_id IS NULL OR (account_id = excluded.account_id AND excluded.subscription IS NOT NULL) THEN excluded.created ELSE created END
                         RETURNING account_id",
                        params![customer, account, sub, created],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(db_err)?;
                match bound {
                    None => return unused("no such account"),
                    Some(b) if b != account => {
                        eprintln!("stripe: checkout {id} paid for account {}, but customer {customer} already pays for account {}: sort it out by hand", hex::encode(&account), hex::encode(&b));
                        return Ok(StatusCode::OK);
                    }
                    Some(_) => {}
                }
                // Its other customers pay for nothing now: a renewal one of them still makes is logged.
                if sub.is_some() {
                    db.execute("UPDATE billing SET account_id = NULL, until = 0 WHERE account_id = ?1 AND customer != ?2", params![account, customer]).map_err(db_err)?;
                    // Logged before the commit, so a crash before the cancel below still leaves a trace.
                    for (c, s, until) in old {
                        // A customer's `until` is all its subscriptions': for this checkout's own, it
                        // may be the new one that paid (its invoice often comes first).
                        let refund = if c == customer {
                            ": check in Stripe whether it had paid for time still to come, and refund the overlap"
                        } else if until.saturating_sub(BILLING_GRACE) > now() {
                            ", which had paid for time still to come: check whether to refund the overlap in Stripe"
                        } else {
                            ""
                        };
                        eprintln!("stripe: checkout {id} is replacing subscription {} of customer {c}{refund}", s.as_deref().unwrap_or("(unknown)"));
                        replaced.push((c, s));
                    }
                }
            }
        }
        "invoice.paid" => {
            let bound = db
                .query_row("SELECT 1 FROM billing WHERE customer = ? AND account_id IS NOT NULL", [customer], |_| Ok(()))
                .optional()
                .map_err(db_err)?
                .is_some();
            let (end, note) = invoice_pays(o, &cfg.stripe_prices, bound);
            if let Some(note) = note {
                eprintln!("stripe: invoice {id} of customer {customer} {note}: check it by hand");
            }
            let Some(end) = end else { return Ok(StatusCode::OK) };
            let bound: Option<Vec<u8>> = db
                .query_row(
                    "INSERT INTO billing(customer, until) VALUES(?1, ?2) ON CONFLICT(customer) DO UPDATE SET until = MAX(until, excluded.until) RETURNING account_id",
                    params![customer, end.saturating_add(BILLING_GRACE).min(i64::MAX as u64)],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            // A subscription's first invoice may come before its checkout; a later one
            // with nobody to pay for (the account was deleted) is the operator's to refund.
            if bound.is_none() && o["billing_reason"].as_str() != Some("subscription_create") {
                eprintln!("stripe: invoice {id} paid by customer {customer}, who pays for no account (deleted, or replaced by a later checkout?): cancel and refund it in Stripe");
            } else if let Some(a) = &bound
                && db.query_row("SELECT disabled FROM accounts WHERE id = ?", [a], |r| r.get(0)).unwrap_or(false)
            {
                eprintln!("stripe: invoice {id} paid by customer {customer}, whose account is disabled: cancel and refund it in Stripe");
            }
        }
        _ => return Ok(StatusCode::OK),
    }
    // ponytail: one paid plan ("personal") until there are more to tell apart; it
    // replaces only a trial (and the trial's quota with the server's), so a plan the
    // admin set keeps its name and quota. An account without a plan has the server's
    // quota for good, and one that never lapses (NULL) stays that way (MAX of a NULL
    // is NULL): paying changes neither. Only money counts: a checkout during a Stripe
    // trial (its first invoice free) ties the customer but leaves the trial and its
    // quota until the first paid invoice.
    let n = db
        .execute(
            "UPDATE plans SET name = CASE name WHEN 'trial' THEN 'personal' ELSE name END, quota = CASE name WHEN 'trial' THEN NULL ELSE quota END,
               until = MAX(until, (SELECT until FROM billing WHERE customer = ?1))
             WHERE account_id = (SELECT account_id FROM billing WHERE customer = ?1 AND until > 0)",
            [customer],
        )
        .map_err(db_err)?;
    // Harmless, but a sign the server was meant to start accounts on a trial (PLAINTEXT_TRIAL_DAYS).
    let planless = || db.query_row("SELECT lower(hex(account_id)) FROM billing WHERE customer = ? AND until > 0 AND account_id IS NOT NULL", [customer], |r| r.get::<_, String>(0));
    if let Some(account) = if n == 0 { planless().optional().map_err(db_err)? } else { None } {
        eprintln!("stripe: customer {customer} pays for account {account}, which has no plan (the server's quota for good)");
    }
    db.commit().map_err(db_err)?;
    drop(conn);
    // Not waited for: Stripe gets its answer now, and failures are logged.
    if !replaced.is_empty() {
        tokio::task::spawn_blocking(move || cancel_subscriptions(&cfg, replaced, "a later checkout for its account replaced it"));
    }
    Ok(StatusCode::OK)
}

/// What an `invoice.paid` (its `data.object`) pays for: the end of the latest
/// period of a line for one of `prices`, if the invoice costs something, and what
/// the operator should check, if anything. On an invoice that sells something
/// else too, the line must cost something itself: a coupon for the plan alone
/// pays for nothing. `bound`: its customer is tied to an account.
fn invoice_pays(o: &serde_json::Value, prices: &[String], bound: bool) -> (Option<u64>, Option<String>) {
    // `price.id` before Stripe's 2025-03-31 API version, `pricing.price_details.price` since.
    let price = |l: &serde_json::Value| l["price"]["id"].as_str().or(l["pricing"]["price_details"]["price"].as_str()).map(str::to_owned);
    let lines: Vec<_> = o["lines"]["data"].as_array().into_iter().flatten().collect();
    let ours: Vec<_> = lines.iter().filter(|l| price(l).is_some_and(|p| prices.contains(&p))).collect();
    let more = o["lines"]["has_more"].as_bool() == Some(true);
    // Before discounts: `subtotal` since Stripe's 2025-12-15 API version, `amount` before
    // (which the docs don't pin down, hence only on mixed invoices).
    let gross = |l: &serde_json::Value| l["subtotal"].as_i64().or(l["amount"].as_i64()).unwrap_or(0);
    let net = |l: &serde_json::Value| {
        let off = l["discount_amounts"].as_array().into_iter().flatten().filter_map(|d| d["amount"].as_i64()).fold(0, i64::saturating_add);
        gross(l).saturating_sub(off)
    };
    // ponytail: an invoice of the plan's prices alone goes by its total, so a free line
    // next to a paid one of ours (a coupon on one of two plans) still pays; per-line
    // there too once `amount` vs `subtotal` is pinned down for every API version.
    let mixed = more || ours.len() < lines.len();
    let total = o["total"].as_i64().unwrap_or(0);
    let end = ours.iter().filter(|l| !mixed || net(l) > 0).filter_map(|l| l["period"]["end"].as_u64()).max().filter(|_| total > 0);
    // Money that pays for none of the plan's prices: worth a look when a line of
    // ours cost something before discounts (a coupon for the plan alone, or a field
    // this misreads), when the customer is tied to an account (a price missing from
    // PLAINTEXT_STRIPE_PRICES), or when the plan's line may be past the first 10,
    // which is all the event carries. A line of ours that was free anyway (a Stripe
    // trial's, next to a setup fee) is nothing to check.
    // ponytail: the server doesn't page through the rest of the lines.
    let note = if end.is_some() || total <= 0 {
        None
    } else if ours.iter().any(|l| gross(l) > 0) {
        Some("costs something, but its lines for PLAINTEXT_STRIPE_PRICES pay for no period (a coupon for the plan alone?)".into())
    } else if (ours.is_empty() && bound) || more {
        let seen: Vec<_> = lines.iter().map(|l| price(l).unwrap_or_else(|| "?".into())).collect();
        Some(format!("pays for none of PLAINTEXT_STRIPE_PRICES (its prices: {}{})", seen.join(", "), if more { ", and more lines than the event carries" } else { "" }))
    } else {
        None
    };
    (end, note)
}

/// Whether `sig` (a `Stripe-Signature` header) signs `body` with `secret`, at most
/// five minutes from `now`.
fn stripe_signed(secret: &str, sig: &str, body: &[u8], now: u64) -> bool {
    let parts: Vec<(&str, &str)> = sig.split(',').filter_map(|p| p.split_once('=')).collect();
    let Some(ts) = parts.iter().find(|(k, _)| *k == "t").and_then(|(_, v)| v.parse::<u64>().ok()) else { return false };
    let want = plaintext_core::crypto::hmac(secret.as_bytes(), &[format!("{ts}.").as_bytes(), body].concat());
    ts.abs_diff(now) <= 300
        && parts.iter().any(|(k, v)| *k == "v1" && hex::decode(v).is_ok_and(|v| bool::from(subtle::ConstantTimeEq::ct_eq(&v[..], &want[..]))))
}

/// Unused, unexpired invites one person may have.
const MAX_OPEN_INVITES: i64 = 100;

async fn create_invite(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Json(req): Json<NewInvite>) -> R<StatusCode> {
    let db = lock(&db);
    let c = caller(&db, &h)?;
    // Anyone may invite on an open server: signup needs no invite there, and an
    // invite still verifies both people.
    if !(c.admin || cfg.open_signup && c.human) {
        return Err(DENIED);
    }
    let open: i64 = db
        .query_row("SELECT COUNT(*) FROM invites WHERE created_by = ? AND used = 0 AND expires > ?", params![c.username, now()], |r| r.get(0))
        .map_err(db_err)?;
    if open >= MAX_OPEN_INVITES {
        return Err((StatusCode::CONFLICT, "you have 100 unused invites already: take some back, or wait for them to be used or to expire (a week after they're made)"));
    }
    let team = if req.team { Some(team::for_invite(&db, &cfg, &c)?) } else { None };
    db.execute(
        "INSERT INTO invites(id, created_by, expires, team) VALUES(?,?,?,?)",
        params![&req.id.0[..], c.username, now() + 7 * 86400, team],
    )
    .map_err(|_| (StatusCode::CONFLICT, "invite exists"))?;
    Ok(StatusCode::CREATED)
}

/// The invites `username` made that nobody has used and that haven't expired, the oldest first. One made for a team they
/// no longer own invites to no team (`team::invite_on_signup`).
fn open_invites(db: &Connection, username: &str) -> R<Vec<OpenInvite>> {
    Ok(db
        .prepare(
            "SELECT i.id, i.expires, EXISTS(SELECT 1 FROM teams t JOIN accounts o ON o.id = t.owner WHERE t.id = i.team AND o.username = i.created_by)
             FROM invites i WHERE i.created_by = ? AND i.used = 0 AND i.expires > ? ORDER BY i.expires, i.id",
        )
        .map_err(db_err)?
        .query_map(params![username, now()], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get(1)?, r.get(2)?)))
        .map_err(db_err)?
        .filter_map(|r| {
            let (id, expires, team) = r.ok()?;
            Some(OpenInvite { id: Hex(id.try_into().ok()?), expires, team })
        })
        .collect())
}

/// `GET /v1/invites`.
async fn list_invites(State(db): State<Db>, h: HeaderMap) -> R<Json<Vec<OpenInvite>>> {
    let db = lock(&db);
    let c = caller(&db, &h)?;
    Ok(Json(open_invites(&db, &c.username)?))
}

/// `DELETE /v1/invites/{id}`: whoever made an invite takes it back, unless it's used (or expired) by now.
async fn take_back_invite(State(db): State<Db>, h: HeaderMap, Path(id): Path<Hex>) -> R<StatusCode> {
    let db = lock(&db);
    let c = caller(&db, &h)?;
    let n = db.execute("DELETE FROM invites WHERE id = ? AND created_by = ? AND used = 0 AND expires > ?", params![&id.0[..], c.username, now()]).map_err(db_err)?;
    if n == 0 {
        return Err((StatusCode::NOT_FOUND, "that invite is used or expired"));
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---------- Vaults ----------

/// Bytes `account` stores: items, files, staged items, every roster version and
/// manifest (with the latest one's sealed part) of the vaults it pays for, the
/// share links and messages it and its agents sent, what its keyring holds past
/// `FREE_KEYRING`, and its agents' accounts in full (keyring and the copy kept of it, identity
/// and sealed Account Key: agents are only ever disabled, never deleted). Rosters and manifests stored
/// before history counted (`rosters.counted`, `manifests.sealed` NULL) count only
/// while they're the latest: nobody can delete them.
// ponytail: sums the whole history on most writes; keep a running total per vault if that gets slow.
fn usage(db: &Connection, account: Option<&str>) -> R<u64> {
    db.query_row(&usage_sql(), [account], |r| r.get(0)).map_err(db_err)
}

/// `usage`'s query, of `?1`.
fn usage_sql() -> String {
    format!(
            "SELECT (SELECT COALESCE(SUM(length(blob)), 0) FROM items WHERE vault_id IN (SELECT id FROM vaults WHERE creator = ?1))
                  + (SELECT COALESCE(SUM({FILE_SIZE}), 0) FROM files WHERE vault_id IN (SELECT id FROM vaults WHERE creator = ?1))
                  + (SELECT COALESCE(SUM({FILE_SIZE}), 0) FROM held_files WHERE vault_id IN (SELECT id FROM vaults WHERE creator = ?1))
                  + (SELECT COALESCE(SUM(length(blob)), 0) FROM staged WHERE vault_id IN (SELECT id FROM vaults WHERE creator = ?1))
                  + (SELECT COALESCE(SUM(octet_length(r.signed)), 0) FROM rosters r JOIN vaults v ON v.id = r.vault_id
                     WHERE v.creator = ?1 AND (r.counted OR r.version = v.roster_version))
                  + (SELECT COALESCE(SUM(octet_length(m.signed) + COALESCE(length(m.sealed), 0)), 0) FROM manifests m JOIN vaults v ON v.id = m.vault_id
                     WHERE v.creator = ?1 AND (m.sealed IS NOT NULL OR m.counter = v.counter))
                  + (SELECT COALESCE(SUM(length(blob) + COALESCE(length(note), 0)), 0) FROM links WHERE {})
                  + (SELECT COALESCE(SUM(octet_length(signed)), 0) FROM messages WHERE {})
                  + (SELECT COALESCE(SUM(IIF(kind = 'agent', length(keyring) + COALESCE(length(keyring_prev), 0) + octet_length(identity) + length(account_key), MAX(length(keyring) - {FREE_KEYRING}, 0))), 0)
                     FROM accounts WHERE {})",
        in_set("creator"),
        in_set("sender"),
        in_set("username")
    )
}

/// Who a vault's storage counts against.
fn creator(db: &Connection, vault: &[u8]) -> R<Option<String>> {
    db.query_row("SELECT creator FROM vaults WHERE id = ?", [vault], |r| r.get(0)).map_err(db_err)
}

/// What `account` may store and the refusal past it (`None`: unlimited): its
/// plan's quota or the server's, or once its plan has lapsed nothing more than it
/// has, which makes it read-only while deleting and re-sealing still work.
fn limit(db: &Connection, cfg: &Config, account: Option<&str>) -> R<Option<(u64, (StatusCode, &'static str))>> {
    let (quota, lapsed) = quota(db, cfg, account)?;
    Ok(if lapsed { Some((0, LAPSED)) } else { quota.map(|q| (q, FULL)) })
}

/// `account`'s plan's quota or the server's (`None`: unlimited), and whether its plan has lapsed.
fn quota(db: &Connection, cfg: &Config, account: Option<&str>) -> R<(Option<u64>, bool)> {
    let (quota, until): (Option<u64>, Option<u64>) = db
        .query_row("SELECT p.quota, p.until FROM plan_now p JOIN accounts a ON a.id = p.account_id WHERE a.username = ?", [account], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()
        .map_err(db_err)?
        .unwrap_or_default();
    Ok((quota.or(cfg.quota), until.is_some_and(|u| u <= now())))
}

/// Runs a write and keeps it only if `account` stays within the quota or the
/// write doesn't add anything, so deleting and re-sealing always work.
// ponytail: sums the account's storage on every write; keep a running total if accounts get big.
fn within_quota<T>(tx: &Connection, cfg: &Config, account: Option<&str>, write: impl FnOnce() -> R<T>) -> R<T> {
    let Some((quota, full)) = limit(tx, cfg, account)? else { return write() };
    let before = usage(tx, account)?;
    let out = write()?;
    let after = usage(tx, account)?;
    if after > quota && after > before {
        return Err(full);
    }
    Ok(out)
}

/// `within_quota` for a roster change into `vault` signed by `signer`, checked
/// against whoever pays once it's stored: removing the creator moves the vault to
/// the signer's account (its owner's, for an agent), which then mustn't end up over
/// the quota with more than it had. The signer's staged items for the vault don't
/// count as room the change frees: a new key's re-seal (in `write`) uses them up.
fn roster_within_quota<T>(tx: &Transaction, cfg: &Config, vault: &[u8], signer: &str, write: impl FnOnce() -> R<T>) -> R<T> {
    // Who pays is known only afterwards, so this measures unless nobody has a limit.
    if cfg.quota.is_none() && !tx.query_row("SELECT EXISTS(SELECT 1 FROM plans)", [], |r| r.get(0)).map_err(db_err)? {
        return write();
    }
    let staged: u64 = tx
        .query_row("SELECT COALESCE(SUM(length(blob)), 0) FROM staged WHERE vault_id = ? AND username = ?", params![vault, signer], |r| r.get(0))
        .map_err(db_err)?;
    let signer: Option<String> =
        tx.query_row("SELECT COALESCE(owner, username) FROM accounts WHERE username = ?", [signer], |r| r.get(0)).map_err(db_err)?;
    let old = creator(tx, vault)?;
    let before = [(old.clone(), usage(tx, old.as_deref())?.saturating_sub(staged)), (signer.clone(), usage(tx, signer.as_deref())?)];
    let out = write()?;
    let payer = creator(tx, vault)?;
    let Some((quota, full)) = limit(tx, cfg, payer.as_deref())? else { return Ok(out) };
    let after = usage(tx, payer.as_deref())?;
    let before = before.iter().find(|(a, _)| *a == payer).map_or(0, |(_, u)| *u);
    if after > quota && after > before {
        return Err(if payer == old || full == LAPSED { full } else { TAKES_ON });
    }
    Ok(out)
}

/// Runs a push (or a key rotation's re-seal, `rekey`) into `vault` and keeps it if
/// the account it counts against stays within the quota or, over it, if the push
/// removes items, their bytes don't grow, and the sealed manifest and the bytes
/// in its envelope beyond the known fields don't either. A new key's re-seal
/// needn't remove anything. Each push adds an envelope to the counted history, so
/// over the quota that history grows by at most one envelope per item removed.
fn push_within_quota<T>(tx: &Transaction, cfg: &Config, vault: &[u8], rekey: bool, write: impl FnOnce() -> R<T>) -> R<T> {
    let payer = creator(tx, vault)?;
    let Some((quota, full)) = limit(tx, cfg, payer.as_deref())? else { return write() };
    // Items (how many, bytes), sealed manifest, and envelope bytes beyond its known fields.
    let sizes = || -> R<(u64, u64, usize, usize)> {
        let (n, items): (u64, u64) = tx
            .query_row("SELECT COUNT(*), COALESCE(SUM(length(blob)), 0) FROM items WHERE vault_id = ?", [vault], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_err)?;
        let (manifest, sealed): (String, Option<Vec<u8>>) = tx
            .query_row("SELECT m.signed, m.sealed FROM manifests m JOIN vaults v ON v.id = m.vault_id AND v.counter = m.counter WHERE v.id = ?", [vault], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map_err(db_err)?;
        let s: Signed = serde_json::from_str(&manifest).map_err(db_err)?;
        let env: ManifestEnvelope = parse(&s)?;
        let sealed = sealed.map_or(env.sealed.as_ref().map_or(0, |b| b.0.len()), |b| b.len());
        Ok((n, items, sealed, padding(&s, &env)))
    };
    let before = sizes()?;
    let out = write()?;
    let after = sizes()?;
    let shrinks = (rekey || after.0 < before.0) && after.1 <= before.1 && after.2 <= before.2 && after.3 <= before.3;
    if !shrinks && usage(tx, payer.as_deref())? > quota {
        return Err(full);
    }
    Ok(out)
}

/// Bytes of a signed document's body beyond what its known fields take (unknown
/// fields or whitespace): over the quota, nobody may grow a counted document that way.
fn padding<T: serde::Serialize>(s: &Signed, doc: &T) -> usize {
    s.body.0.len().saturating_sub(serde_json::to_vec(doc).map_or(0, |b| b.len()))
}

/// Whether roster `next` only takes access away from `prev`: it removes or demotes
/// someone, and adds, promotes or extends nobody. Over the quota only these go
/// through, and a vault has only so many of them before it's empty.
fn narrows(prev: &Roster, next: &Roster) -> bool {
    let was = |m: &Member| prev.members.iter().find(|p| p.username == m.username);
    let no_later = |m: &Member, p: &Member| p.expires.is_none_or(|pe| m.expires.is_some_and(|e| e <= pe));
    next.members.iter().all(|m| was(m).is_some_and(|p| m.role <= p.role && no_later(m, p)))
        && (next.members.len() < prev.members.len() || next.members.iter().any(|m| was(m).is_some_and(|p| m.role < p.role)))
}

/// Store a roster version and refresh the members table from it.
fn store_roster(tx: &Transaction, vault: &[u8], s: &Signed, r: &Roster) -> R<()> {
    let names: std::collections::HashSet<&str> = r.members.iter().map(|m| m.username.as_str()).collect();
    if r.members.len() > MAX_MEMBERS || names.len() != r.members.len() {
        return Err((BAD, "a roster lists up to 1000 different members"));
    }
    if r.key_check.0.len() != 32 {
        return Err((BAD, "key check size"));
    }
    // A child agent is only ever in its own vault (DESIGN "Agents").
    let child: Option<String> = tx.query_row("SELECT child FROM vaults WHERE id = ?", [vault], |row| row.get(0)).map_err(db_err)?;
    for m in &r.members {
        // An owner has no policy and is never asked about, so an agent that asks first can't be one (DESIGN "Agents").
        if m.role == Role::Owner && m.policy.as_ref().is_some_and(|p| p.ask) {
            return Err((BAD, "an agent that asks first can't be the vault's owner: turn Ask me first off first"));
        }
        // Disabled accounts may stay listed (they can't sign in); revoke them to change the key.
        let (id, is_child): (String, bool) = tx
            .query_row("SELECT identity, parent IS NOT NULL FROM accounts WHERE username = ?", [&m.username], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()
            .map_err(db_err)?
            .ok_or((BAD, "a member doesn't exist"))?;
        let id: Identity = parse(&serde_json::from_str::<Signed>(&id).map_err(db_err)?)?;
        if id.sign_pk != m.sign_pk || id.enc_pk != m.enc_pk || id.kem_pk != m.kem_pk {
            return Err((BAD, "a member's keys don't match their identity"));
        }
        if is_child && child.as_deref() != Some(m.username.as_str()) {
            return Err((StatusCode::FORBIDDEN, "a child agent reads only its own vault"));
        }
    }
    tx.execute("INSERT INTO rosters(vault_id, version, signed, counted) VALUES(?,?,?,1)", params![vault, r.version, json(s)])
        .map_err(|_| (StatusCode::CONFLICT, "roster changed, pull first"))?;
    // Whether this change takes the creator's own account out (below).
    let payer = creator(tx, vault)?;
    let listed: bool = tx
        .query_row("SELECT COUNT(*) FROM members WHERE vault_id = ? AND username = ?", params![vault, payer], |r| r.get(0))
        .map_err(db_err)?;
    let removed = listed && !r.members.iter().any(|m| Some(&m.username) == payer.as_ref());
    // What the server enforces for each member (role, add-only, Ask me first), so an agent whose enforced access here
    // changes asks again (`need_approval`): an Allow given for the old one doesn't carry over. What it may see and its
    // tags are its own tools' to keep (DESIGN "Agents"), so they leave an Allow as it is.
    let was: std::collections::HashMap<String, (String, bool, bool)> = tx
        .prepare("SELECT username, role, add_only, ask FROM members WHERE vault_id = ?1 AND (expires IS NULL OR expires > ?2)")
        .map_err(db_err)?
        .query_map(params![vault, now()], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    tx.execute("DELETE FROM members WHERE vault_id = ?", [vault]).map_err(db_err)?;
    for m in &r.members {
        let role = serde_json::to_value(m.role).expect("serializable");
        let add_only = m.policy.as_ref().is_some_and(|p| p.changes == plaintext_core::api::Changes::Add);
        let ask = m.policy.as_ref().is_some_and(|p| p.ask);
        if was.get(&m.username) != Some(&(role.as_str().unwrap_or_default().to_string(), add_only, ask)) {
            tx.execute("DELETE FROM approvals WHERE vault_id = ? AND agent = ?", params![vault, m.username]).map_err(db_err)?;
        }
        tx.execute(
            "INSERT INTO members(vault_id, username, role, expires, add_only, ask, contents) VALUES(?,?,?,?,?,?,?)",
            params![vault, m.username, role.as_str(), m.expires, add_only, ask, contents(m)],
        )
        .map_err(db_err)?;
    }
    // Only current writers can commit what they staged.
    tx.execute(
        "DELETE FROM staged WHERE vault_id = ?1 AND username NOT IN
           (SELECT username FROM members WHERE vault_id = ?1 AND role != 'reader' AND (expires IS NULL OR expires > ?2))",
        params![vault, now()],
    )
    .map_err(db_err)?;
    tx.execute(
        "UPDATE vaults SET roster_version = ?, roster_hash = ?, epoch = ?, someone_left = 0 WHERE id = ?",
        params![r.version, &sha256(&s.body.0)[..], r.epoch, vault],
    )
    .map_err(db_err)?;
    // A creator this change removes stops paying for the vault, even if an agent of
    // theirs stays (their device can't see the vault any more): the owner who
    // removed them does (an agent's owner, if an agent signed). A creator who pays
    // only through an agent of theirs (handed the vault that way) keeps paying until
    // none is left.
    tx.execute(
        "UPDATE vaults SET creator = (SELECT COALESCE(owner, username) FROM accounts WHERE username = ?1)
         WHERE id = ?2 AND (?3 OR creator NOT IN (SELECT COALESCE(a.owner, m.username) FROM members m JOIN accounts a ON a.username = m.username
                                                  WHERE m.vault_id = ?2))",
        params![s.signer, vault, removed],
    )
    .map_err(db_err)?;
    Ok(())
}

/// Wrapped keys for members of the roster just stored, at its epoch. Keys of
/// other epochs (pulls serve only the current one) and of anyone no longer listed
/// go, so they never pile up.
fn store_keys(tx: &Transaction, vault: &[u8], keys: &[WrappedKey]) -> R<()> {
    if keys.len() > MAX_MEMBERS {
        return Err((BAD, "too many keys"));
    }
    let epoch: u64 = tx.query_row("SELECT epoch FROM vaults WHERE id = ?", [vault], |r| r.get(0)).map_err(db_err)?;
    tx.execute(
        "DELETE FROM vault_keys WHERE vault_id = ?1 AND (epoch != ?2 OR username NOT IN (SELECT username FROM members WHERE vault_id = ?1))",
        params![vault, epoch],
    )
    .map_err(db_err)?;
    for k in keys {
        // A wrapped vault key is 1193 bytes (`crypto::seal_to`).
        if k.key.0.is_empty() || k.key.0.len() > 1536 {
            return Err((BAD, "key size"));
        }
        let member: bool = tx
            .query_row("SELECT COUNT(*) FROM members WHERE vault_id = ? AND username = ?", params![vault, k.username], |r| r.get(0))
            .map_err(db_err)?;
        if k.epoch != epoch || !member {
            return Err((BAD, "a key is for someone outside the roster or for another key epoch"));
        }
        tx.execute(
            "INSERT OR REPLACE INTO vault_keys(vault_id, username, epoch, key) VALUES(?,?,?,?)",
            params![vault, k.username, k.epoch, k.key.0],
        )
        .map_err(db_err)?;
    }
    // A child vault's key opens for all three of its members, so the person can always refresh and remove it.
    let short: bool = tx
        .query_row(
            "SELECT child IS NOT NULL AND (SELECT COUNT(*) FROM members WHERE vault_id = ?1)
                 != (SELECT COUNT(*) FROM vault_keys WHERE vault_id = ?1 AND epoch = ?2) FROM vaults WHERE id = ?1",
            params![vault, epoch],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    if short {
        return Err((BAD, "a child vault's key is for each of its members"));
    }
    Ok(())
}

/// Check a manifest against the vault's chain and append it with its items.
fn store_put(tx: &Transaction, vault: &[u8], put: &VaultPut, username: &str) -> R<()> {
    // Old clients' envelopes held the sealed part itself, and the history keeps them for good.
    const OLD: (StatusCode, &str) = (BAD, "a manifest's envelope signs the hash of its sealed part, sent beside it (update the app)");
    if put.sealed.0.is_empty() {
        return Err(OLD);
    }
    verify_signed(tx, &put.manifest, "manifest", username)?;
    let env: ManifestEnvelope = parse(&put.manifest)?;
    let (counter, epoch, last, roster): (u64, u64, Option<Vec<u8>>, u64) = tx
        .query_row("SELECT counter, epoch, manifest_hash, roster_version FROM vaults WHERE id = ?", [vault], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .map_err(db_err)?;
    if counter != put.expected_counter {
        return Err((StatusCode::CONFLICT, "vault changed, pull first"));
    }
    if env.vault_id.0[..] != *vault || env.counter != counter + 1 || env.epoch != epoch || env.roster > roster || env.prev.0 != last.unwrap_or_default() {
        return Err((BAD, "manifest doesn't extend the chain"));
    }
    if env.sealed.is_some() || env.sealed_hash.as_ref().is_none_or(|h| h.0[..] != sha256(&put.sealed.0)[..]) {
        return Err(OLD);
    }
    if put.sealed.0.len() > MAX_MANIFEST {
        return Err((BAD, "manifest size"));
    }
    if add_only(tx, vault, username)? {
        let exists = |id: &[u8]| -> R<bool> { tx.query_row("SELECT COUNT(*) FROM items WHERE vault_id = ? AND id = ?", params![vault, id], |r| r.get(0)).map_err(db_err) };
        // Deletes of items the server never had (a client taking back an add that didn't go out) change nothing.
        for id in put.upserts.iter().map(|u| &u.id).chain(&put.deletes) {
            if exists(&id.0[..])? {
                return Err(ADD_ONLY);
            }
        }
        if let Some(st) = &put.staged {
            let over: bool = tx
                .query_row(
                    "SELECT COUNT(*) FROM staged s JOIN items i ON i.vault_id = s.vault_id AND i.id = s.id WHERE s.vault_id = ? AND s.username = ? AND s.stage = ?",
                    params![vault, username, &st.id.0[..]],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if over {
                return Err(ADD_ONLY);
            }
        }
    }
    for u in &put.upserts {
        check_blob(&u.blob)?;
        tx.execute(
            "INSERT OR REPLACE INTO items(vault_id, id, blob, counter) VALUES(?,?,?,?)",
            params![vault, &u.id.0[..], u.blob.0, env.counter],
        )
        .map_err(db_err)?;
    }
    if let Some(st) = &put.staged {
        let n = tx
            .execute(
                "INSERT OR REPLACE INTO items(vault_id, id, blob, counter)
                 SELECT vault_id, id, blob, ?1 FROM staged WHERE vault_id = ?2 AND username = ?3 AND stage = ?4 AND created > ?5",
                params![env.counter, vault, username, &st.id.0[..], now() - STAGE_TTL],
            )
            .map_err(db_err)?;
        if n as u64 != st.count {
            return Err((StatusCode::CONFLICT, "the staged items are gone (another push from this account replaced them, or they expired): push again"));
        }
    }
    // Whatever this member staged is either in now or left over from a push that won't come.
    tx.execute("DELETE FROM staged WHERE vault_id = ? AND username = ?", params![vault, username]).map_err(db_err)?;
    for d in &put.deletes {
        tx.execute("DELETE FROM items WHERE vault_id = ? AND id = ?", params![vault, &d.0[..]]).map_err(db_err)?;
    }
    // Only the latest manifest's sealed part is ever served.
    tx.execute("UPDATE manifests SET sealed = x'' WHERE vault_id = ? AND counter = ? AND sealed IS NOT NULL", params![vault, counter]).map_err(db_err)?;
    tx.execute("INSERT INTO manifests(vault_id, counter, signed, sealed) VALUES(?,?,?,?)", params![vault, env.counter, json(&put.manifest), put.sealed.0])
        .map_err(db_err)?;
    tx.execute(
        "UPDATE vaults SET counter = ?, manifest_hash = ? WHERE id = ?",
        params![env.counter, &sha256(&put.manifest.body.0)[..], vault],
    )
    .map_err(db_err)?;
    Ok(())
}

/// `child`: for a child agent's vault (DESIGN "Agents"), the person it counts against and the child.
/// `username` signs its roster; `creator` pays for it (an agent's owner, for a vault an agent makes); a child vault
/// names its `child`, and `username` as its parent.
fn insert_vault(tx: &Transaction, nv: &NewVault, username: &str, creator: &str, child: Option<&str>) -> R<()> {
    verify_signed(tx, &nv.roster, "roster", username)?;
    let r: Roster = parse(&nv.roster)?;
    if r.version != 0 || !r.prev.0.is_empty() || r.epoch != 0 || !r.members.iter().any(|m| m.username == username && m.role == Role::Owner) {
        return Err((BAD, "bad roster"));
    }
    let vault = r.vault_id.0;
    let parent = child.map(|_| username);
    tx.execute("INSERT INTO vaults(id, counter, epoch, roster_version, creator, parent, child) VALUES(?,0,0,0,?,?,?)", params![&vault[..], creator, parent, child])
        .map_err(|_| (StatusCode::CONFLICT, "vault exists"))?;
    store_roster(tx, &vault, &nv.roster, &r)?;
    store_keys(tx, &vault, &nv.keys)?;
    let put = VaultPut { expected_counter: 0, manifest: nv.manifest.clone(), sealed: nv.sealed.clone(), upserts: vec![], deletes: vec![], staged: None };
    store_put(tx, &vault, &put, username)
}

async fn create_vault(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Json(nv): Json<NewVault>) -> R<StatusCode> {
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    if c.child {
        return Err((StatusCode::FORBIDDEN, "a child agent can't make vaults"));
    }
    // A child vault's parent goes in only let in everywhere it asks first, and into each vault its copies come from
    // that asks first; out of the transaction, so a refusal still asks the owner (`need_approval`), for each of them.
    // A vault an agent makes for its owner starts empty, so it asks nobody.
    if !c.human && !nv.sources.is_empty() {
        if nv.sources.len() > MAX_MEMBERS {
            return Err((StatusCode::FORBIDDEN, "a child vault's copies come from at most 1000 vaults"));
        }
        let mut first = let_in_everywhere(&db, &c);
        for src in sources(&nv) {
            // Not a child vault, which `check_child_vault` refuses as a source anyway.
            let child_vault: bool = db.query_row("SELECT parent IS NOT NULL FROM vaults WHERE id = ?", [&src.0[..]], |r| r.get(0)).optional().map_err(db_err)?.unwrap_or(false);
            if !child_vault && role(&db, &src.0, &c.username)?.is_some() {
                first = first.and(need_approval(&db, &src.0, &c));
            }
        }
        first?;
    }
    let tx = db.transaction().map_err(db_err)?;
    if c.human {
        within_quota(&tx, &cfg, Some(&c.username), || insert_vault(&tx, &nv, &c.username, &c.username, None))?;
    } else if nv.sources.is_empty() {
        // A vault an agent makes is its owner's too, and counts against them (DESIGN "Agents").
        check_agent_vault(&c, &nv)?;
        within_quota(&tx, &cfg, Some(&c.payer), || insert_vault(&tx, &nv, &c.username, &c.payer, None))?;
    } else {
        // Or a child vault, which counts against its owner too.
        let child = check_child_vault(&tx, &c, &nv)?;
        within_quota(&tx, &cfg, Some(&c.payer), || insert_vault(&tx, &nv, &c.username, &c.payer, Some(&child)))?;
    }
    tx.commit().map_err(db_err)?;
    Ok(StatusCode::CREATED)
}

/// The rules for a vault an agent makes for its owner (DESIGN "Agents"): exactly the agent and its owner, both owners
/// for good, the owner with no limits. The agent's own entry may limit it; it never widens later (`update_roster`).
fn check_agent_vault(c: &Caller, nv: &NewVault) -> R<()> {
    let r: Roster = parse(&nv.roster)?;
    let owner = |name: &str| r.members.iter().any(|m| m.username == name && m.role == Role::Owner && m.expires.is_none());
    let person = r.members.iter().any(|m| m.username == c.payer && m.policy.is_none());
    if c.child || c.payer == c.username || r.members.len() != 2 || !owner(&c.username) || !owner(&c.payer) || !person {
        return Err((StatusCode::FORBIDDEN, "a vault you make lists you and your owner as its owners, and nobody else"));
    }
    Ok(())
}

/// The rules for a child vault an agent makes (DESIGN "Agents"): exactly the agent and its owner as owners, and one
/// child of the agent's with no vault yet as a reader, reading no more, and for no longer, than the agent may in each
/// vault its copies come from.
/// Gives the child.
fn check_child_vault(tx: &Transaction, c: &Caller, nv: &NewVault) -> R<String> {
    let refuse = |m| Err((StatusCode::FORBIDDEN, m));
    let r: Roster = parse(&nv.roster)?;
    if nv.sources.is_empty() || nv.sources.len() > MAX_MEMBERS {
        return refuse("an agent makes only its child agents' vaults, which name the vaults their copies come from");
    }
    let owner = |name: &str| r.members.iter().any(|m| m.username == name && m.role == Role::Owner && m.expires.is_none());
    let others: Vec<&Member> = r.members.iter().filter(|m| m.username != c.username && m.username != c.payer).collect();
    if r.members.len() != 3 || !owner(&c.username) || !owner(&c.payer) || others.len() != 1 {
        return refuse("a child vault lists you and your owner as its owners, and your child as its reader, and nobody else");
    }
    let child = others[0];
    let parent: Option<(Option<String>, u64)> = tx
        .query_row("SELECT parent, created FROM accounts WHERE username = ? AND disabled = 0", [&child.username], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(db_err)?;
    let Some((parent, created)) = parent else { return refuse("that isn't a child agent of yours, or it's been removed") };
    if parent.as_deref() != Some(c.username.as_str()) {
        return refuse("that isn't a child agent of yours, or it's been removed");
    }
    if child.role != Role::Reader || child.policy.as_ref().is_some_and(|p| p.changes != plaintext_core::api::Changes::None) {
        return refuse("a child agent only reads");
    }
    // One vault, made with the child: one it lost (or never got in time) isn't replaced.
    let had: bool = tx
        .query_row("SELECT EXISTS(SELECT 1 FROM members WHERE username = ?1) OR EXISTS(SELECT 1 FROM vaults WHERE child = ?1)", [&child.username], |r| r.get(0))
        .map_err(db_err)?;
    if had {
        return Err((StatusCode::CONFLICT, "that child agent has its vault already"));
    }
    if created + CHILD_GRACE <= now() {
        return Err((StatusCode::CONFLICT, "that child agent was made over an hour ago without its vault: make a new one"));
    }
    let level = |p: &Option<plaintext_core::api::Policy>| p.as_ref().map_or(plaintext_core::api::Contents::See, |p| p.contents);
    // Its copies show the caller no more than the originals do.
    if r.members.iter().any(|m| m.username == c.username && level(&m.policy) > level(&child.policy)) {
        return refuse("your own entry in a child vault carries your child's level");
    }
    for src in sources(nv) {
        // Copies come from the originals, never from another child vault (where the caller is an owner for good).
        let child_vault: bool = tx.query_row("SELECT parent IS NOT NULL FROM vaults WHERE id = ?", [&src.0[..]], |r| r.get(0)).optional().map_err(db_err)?.unwrap_or(false);
        if child_vault {
            return refuse("you can only copy items from vaults you can read");
        }
        // The caller's entry in the source vault's current roster, while it's still a current member there: kept
        // with its membership (`store_roster`), so no roster is parsed under the lock.
        let entry: Option<(Option<u64>, bool, Option<String>)> = tx
            .query_row(
                "SELECT expires, ask, contents FROM members WHERE vault_id = ? AND username = ? AND (expires IS NULL OR expires > ?)",
                params![&src.0[..], c.username, now()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(db_err)?;
        let Some((expires, ask, contents)) = entry else { return refuse("you can only copy items from vaults you can read") };
        // Only from a vault this session was let into, where it asks first (DESIGN "Agents"); asked in `create_vault`.
        need_approval(tx, &src.0, c)?;
        if expires.is_some_and(|pe| child.expires.is_none_or(|e| e > pe)) {
            return refuse("a child agent's access can't last longer than yours");
        }
        // None (an older server's row) or unknown: the least.
        if level(&child.policy) > contents.map_or(plaintext_core::api::Contents::Names, plaintext_core::api::Contents::from) {
            return refuse("a child agent can't see more than you do");
        }
        // Its copies ask the person first as the originals do, with each new session of the child.
        if ask && !child.policy.as_ref().is_some_and(|p| p.ask) {
            return refuse("a vault you copy from asks your owner first, so your child agent must ask too: update plaintext");
        }
    }
    Ok(child.username.clone())
}

/// The vaults a child vault's copies come from, each once.
fn sources(nv: &NewVault) -> std::collections::BTreeSet<&Hex> {
    nv.sources.iter().collect()
}

#[derive(Deserialize)]
struct Since {
    #[serde(default)]
    since: u64,
    roster: Option<u64>,
    /// Only the latest manifest (for a device with no state yet).
    #[serde(default)]
    latest: bool,
    /// A later page: manifests after `from` (instead of `since`), items after
    /// `after` by id, and only while the vault is still at counter `at`.
    from: Option<u64>,
    after: Option<String>,
    at: Option<u64>,
}

/// How much of a pull response is used up.
struct Page {
    budget: usize,
    used: usize,
    /// An entry didn't fit: the rest comes in the next page.
    full: bool,
}

impl Page {
    /// Whether an entry of `n` bytes still goes in (the first one always does).
    fn fits(&mut self, n: usize) -> bool {
        self.full = self.used > 0 && self.used.saturating_add(n) > self.budget;
        self.used = self.used.saturating_add(n);
        !self.full
    }
}

/// A pull, in pages: rosters after `roster`, then manifests, then items written
/// after `since`, each in order, until `Config::pull_page` bytes are in (always at
/// least one entry). `more` tells the client to ask for the rest; see DESIGN "Sync".
async fn get_vault(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<Since>,
) -> R<Json<VaultResponse>> {
    let vault = hex_id(&id)?;
    let after = q.after.as_deref().map(hex_id).transpose()?;
    // SQLite stores i64: a larger cursor would wrap (and return everything) or fail.
    if [Some(q.since), q.roster, q.from, q.at].into_iter().flatten().any(|n| i64::try_from(n).is_err()) {
        return Err((StatusCode::BAD_REQUEST, "bad cursor"));
    }
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    need_role(&db, &vault, &c, Role::Reader)?;
    let keep = unaffordable(&mut db, &cfg, &vault, &c.username)?;
    let (counter, epoch): (u64, u64) =
        db.query_row("SELECT counter, epoch FROM vaults WHERE id = ?", [&vault[..]], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db_err)?;
    // The pages of one pull must show one state of the vault: every change to its
    // items or key moves the counter, and then the client starts over.
    if q.at.is_some_and(|at| at != counter) {
        return Err((StatusCode::CONFLICT, "vault changed, pull again"));
    }
    // Every agent read is audited: once per pull, since its pages follow within a
    // minute of each other (any page may be the first, as far as the server can tell).
    if !c.human && !read_logged(&db, &vault, &c.username)? {
        audit_log(&db, &vault, &c.username, "read")?;
    }
    let mut page = Page { budget: cfg.pull_page.unwrap_or(PULL_PAGE), used: 0, full: false };
    let mut rosters = Vec::new();
    let mut st = db.prepare("SELECT signed FROM rosters WHERE vault_id = ? AND version > ? ORDER BY version").map_err(db_err)?;
    let mut rows = st.query(params![&vault[..], q.roster.map_or(-1, |v| v as i64)]).map_err(db_err)?;
    while let Some(row) = rows.next().map_err(db_err)? {
        let s: String = row.get(0).map_err(db_err)?;
        if !page.fits(s.len()) {
            break;
        }
        rosters.push(serde_json::from_str(&s).map_err(db_err)?);
    }
    drop(rows);
    let (mut manifests, mut sealed) = (Vec::new(), None);
    if !page.full {
        let from = q.from.unwrap_or(q.since).max(q.since) as i64;
        let sql = if q.latest {
            "SELECT signed, sealed FROM manifests WHERE vault_id = ?1 AND counter > ?2 AND counter = (SELECT counter FROM vaults WHERE id = ?1)"
        } else {
            "SELECT signed, sealed FROM manifests WHERE vault_id = ? AND counter > ? ORDER BY counter"
        };
        let mut st = db.prepare(sql).map_err(db_err)?;
        let mut rows = st.query(params![&vault[..], from]).map_err(db_err)?;
        while let Some(row) = rows.next().map_err(db_err)? {
            let s: String = row.get(0).map_err(db_err)?;
            // Non-empty only for the latest manifest, and then in the same page.
            let part = row.get::<_, Option<Vec<u8>>>(1).map_err(db_err)?.filter(|b| !b.is_empty());
            if !page.fits(s.len() + part.as_ref().map_or(0, Vec::len)) {
                break;
            }
            manifests.push(serde_json::from_str(&s).map_err(db_err)?);
            sealed = part.map(B64).or(sealed);
        }
    }
    let mut items = Vec::new();
    if !page.full {
        // ponytail: an incremental pull scans the vault's index entries (~70 bytes an
        // item) for changed ones; a (vault_id, counter, id) index if that ever shows.
        let mut st = db.prepare(ITEM_PAGE).map_err(db_err)?;
        let mut blob = db.prepare(ITEM_BLOB).map_err(db_err)?;
        let mut rows = st.query(params![&vault[..], q.since, after.as_ref().map_or(&[][..], |a| &a[..])]).map_err(db_err)?;
        while let Some(row) = rows.next().map_err(db_err)? {
            let id = Hex(row.get(0).map_err(db_err)?);
            let b: Vec<u8> = blob.query_row(params![&vault[..], &id.0[..]], |r| r.get(0)).map_err(db_err)?;
            if !page.fits(b.len()) {
                break;
            }
            items.push(ItemBlob { id, blob: B64(b) });
        }
    }
    let key = db
        .query_row(
            "SELECT key FROM vault_keys WHERE vault_id = ? AND username = ? AND epoch = ?",
            params![&vault[..], c.username, epoch],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_err)?
        .map(B64);
    // Roster members the server no longer serves: they left, or their accounts were deleted. Only once someone has
    // (`someone_left`), so a pull parses no roster under the lock otherwise; only its names, then.
    let mut gone = Vec::new();
    let roster: Option<String> = db
        .query_row(
            "SELECT r.signed FROM vaults v JOIN rosters r ON r.vault_id = v.id AND r.version = v.roster_version WHERE v.id = ? AND v.someone_left",
            [&vault[..]],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_err)?;
    if let Some(roster) = roster {
        #[derive(Deserialize)]
        struct Names {
            members: Vec<Named>,
        }
        #[derive(Deserialize)]
        struct Named {
            username: String,
        }
        let roster: Names = parse(&serde_json::from_str::<Signed>(&roster).map_err(db_err)?)?;
        let kept: std::collections::HashSet<String> = db
            .prepare("SELECT username FROM members WHERE vault_id = ?")
            .map_err(db_err)?
            .query_map([&vault[..]], |r| r.get(0))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?;
        gone = roster.members.into_iter().map(|m| m.username).filter(|u| !kept.contains(u)).collect();
        if gone.is_empty() {
            db.execute("UPDATE vaults SET someone_left = 0 WHERE id = ?", [&vault[..]]).map_err(db_err)?;
        }
    }
    Ok(Json(VaultResponse { counter, manifests, rosters, key, items, gone, keep, more: page.full, sealed }))
}

/// Expired members whose removal by `username` would move `vault` onto their
/// account (`store_roster`), which has no room for it: the payer, if listed and
/// expired, or else one of the payer's agents if all of theirs listed are expired.
/// Removing the others leaves the payer paying.
fn unaffordable(db: &mut Connection, cfg: &Config, vault: &[u8], username: &str) -> R<Vec<String>> {
    if cfg.quota.is_none() && !db.query_row("SELECT EXISTS(SELECT 1 FROM plans)", [], |r| r.get(0)).map_err(db_err)? {
        return Ok(vec![]);
    }
    // The payer's own row and their agents': (name, the payer's own, expired).
    let rows: Vec<(String, bool, bool)> = db
        .prepare(
            "SELECT m.username, m.username = v.creator, COALESCE(m.expires <= ?2, 0) FROM members m
             JOIN accounts a ON a.username = m.username JOIN vaults v ON v.id = m.vault_id
             WHERE m.vault_id = ?1 AND COALESCE(a.owner, m.username) = v.creator ORDER BY m.username",
        )
        .map_err(db_err)?
        .query_map(params![vault, now()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    let keep: Vec<String> = match rows.iter().find(|r| r.1) {
        Some(r) => r.2.then(|| r.0.clone()).into_iter().collect(),
        None if rows.iter().all(|r| r.2) => rows.first().map(|r| r.0.clone()).into_iter().collect(),
        None => vec![],
    };
    if keep.is_empty() {
        return Ok(keep);
    }
    let me: Option<String> = db.query_row("SELECT COALESCE(owner, username) FROM accounts WHERE username = ?", [username], |r| r.get(0)).map_err(db_err)?;
    let Some((quota, _)) = limit(db, cfg, me.as_deref())? else { return Ok(vec![]) };
    // The removal also stores a roster version and a manifest envelope.
    let margin: u64 = db
        .query_row(
            "SELECT octet_length(signed) + 1024 FROM rosters WHERE vault_id = ?1 AND version = (SELECT roster_version FROM vaults WHERE id = ?1)",
            [vault],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    // Measured as if it had moved; dropping the savepoint undoes that.
    let sp = db.savepoint().map_err(db_err)?;
    sp.execute("UPDATE vaults SET creator = ?1 WHERE id = ?2 AND creator != ?1", params![me, vault]).map_err(db_err)?;
    let moved = sp.changes() > 0;
    Ok(if moved && usage(&sp, me.as_deref())? + margin > quota { keep } else { vec![] })
}

async fn put_vault(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(put): Json<VaultPut>,
) -> R<StatusCode> {
    let vault = hex_id(&id)?;
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    // Out of the transaction, so a refused write still asks the owner (`need_approval`); its role first, so a reader
    // isn't let in only to be refused. A refusal here drops its stage too (below).
    let res = need_role(&db, &vault, &c, Role::Writer).and_then(|()| {
        let tx = db.transaction().map_err(db_err)?;
        need_role(&tx, &vault, &c, Role::Writer)?;
        push_within_quota(&tx, &cfg, &vault, false, || store_put(&tx, &vault, &put, &c.username))?;
        let written = put.upserts.len() as u64 + put.staged.as_ref().map_or(0, |s| s.count);
        let saved: Vec<Hex> = put.upserts.iter().map(|u| u.id).collect();
        audit_log_ids(&tx, &vault, &c.username, &format!("write {written} items, delete {}", put.deletes.len()), &saved, &put.deletes)?;
        tx.commit().map_err(db_err)
    });
    // A failed push is never retried with the same stage (the client stages
    // anew), so its staged items would only take up room.
    if let (Err(_), Some(st)) = (&res, put.staged.as_ref()) {
        let _ = db.execute("DELETE FROM staged WHERE vault_id = ? AND username = ? AND stage = ?", params![&vault[..], c.username, &st.id.0[..]]);
    }
    res.map(|()| StatusCode::NO_CONTENT)
}

/// The caller (and their agents) stop using a vault; see `leave_vault`. Anyone
/// listed can leave, expired or not, through an agent, and even as its only owner
/// (the others keep the vault, though its members and key can't change any more):
/// nobody is asked before being added, so nobody may be stuck paying for a vault.
/// Only its creator, while an owner, can't leave it to nobody (see `hand_off`),
/// unless they ask for it to be deleted (`delete`: their device can't open it).
/// Signed by the caller's identity key, so a stolen session token alone can't
/// delete a vault nobody else uses.
async fn leave(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Path(id): Path<String>, Json(s): Json<Signed>) -> R<StatusCode> {
    let vault = hex_id(&id)?;
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    // A parent session waiting for its owner (or turned down) doesn't leave a vault where it asks first and that holds
    // it out of its child vaults, which would let it in; any other agent may. Out of the transaction, so the refusal
    // still asks the owner.
    let parent: bool = !c.human && db.query_row("SELECT EXISTS(SELECT 1 FROM vaults WHERE parent = ?)", [&c.username], |r| r.get(0)).map_err(db_err)?;
    if parent && asks_owner(&db, &c)?.iter().any(|v| v[..] == vault[..]) {
        need_approval(&db, &vault, &c)?;
    }
    let tx = db.transaction().map_err(db_err)?;
    let listed: bool = tx
        .query_row(&format!("SELECT COUNT(*) FROM members WHERE vault_id = ?2 AND {}", in_set("username")), params![c.username, &vault[..]], |r| r.get(0))
        .map_err(db_err)?;
    if !listed {
        return Err((StatusCode::NOT_FOUND, "no such vault"));
    }
    verify_signed(&tx, &s, "leave", &c.username)?;
    let req: LeaveVault = parse(&s)?;
    if req.vault_id.0 != vault || req.ts.abs_diff(now_ms()) > LOGIN_SKEW_MS {
        return Err((BAD, "the request names another vault or time"));
    }
    // Any of its three leaving a child vault removes it, and its child (DESIGN "Agents").
    let child_vault: bool = tx.query_row("SELECT child IS NOT NULL FROM vaults WHERE id = ?", [&vault[..]], |r| r.get(0)).map_err(db_err)?;
    if child_vault {
        drop_child_vaults(&tx, Some(&vault)).map_err(db_err)?;
    } else {
        let held = !req.delete && held_to(&tx, &vault, &c.username)?;
        leave_vault(&tx, &cfg, &vault, &c.username, "left", false, held)?;
    }
    tx.commit().map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Holds part of a big push's items until the push commits them (`store_put`).
async fn stage(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<StageRequest>,
) -> R<StatusCode> {
    let vault = hex_id(&id)?;
    for u in &req.upserts {
        check_blob(&u.blob)?;
    }
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    // Out of the transaction, so a refused write still asks the owner (`need_approval`); its role first, so a reader
    // isn't let in only to be refused.
    need_role(&db, &vault, &c, Role::Writer)?;
    let tx = db.transaction().map_err(db_err)?;
    need_role(&tx, &vault, &c, Role::Writer)?;
    tx.execute("DELETE FROM staged WHERE vault_id = ? AND username = ? AND stage != ?", params![&vault[..], c.username, &req.stage.0[..]])
        .map_err(db_err)?;
    // The stage expires a day after its first part (`store_put` and `cleanup`).
    let first: Option<u64> = tx
        .query_row("SELECT MIN(created) FROM staged WHERE vault_id = ? AND username = ?", params![&vault[..], c.username], |r| r.get(0))
        .map_err(db_err)?;
    if first.is_none() && !req.upserts.is_empty() {
        audit_log(&tx, &vault, &c.username, "staging a big push")?;
    }
    for u in &req.upserts {
        tx.execute(
            "INSERT OR REPLACE INTO staged(vault_id, username, stage, id, blob, created) VALUES(?,?,?,?,?,?)",
            params![&vault[..], c.username, &req.stage.0[..], &u.id.0[..], u.blob.0, first.unwrap_or_else(now)],
        )
        .map_err(db_err)?;
    }
    // Staged items count against the vault's creator. Over the quota, an owner may
    // still stage up to the size of the vault's items, which is what re-sealing
    // them all for a new key takes: once per vault, whichever owner it is.
    let sum = |sql: &str, p: &[&dyn rusqlite::ToSql]| -> R<u64> { tx.query_row(sql, p, |r| r.get(0)).map_err(db_err) };
    let items = sum("SELECT COALESCE(SUM(length(blob)), 0) FROM items WHERE vault_id = ?", &[&&vault[..]])?;
    let refused = if let Some((quota, full)) = limit(&tx, &cfg, creator(&tx, &vault)?.as_deref())? {
        // Owners' stages only: a writer's stage stays within the quota anyway, and mustn't use up the allowance.
        let all = sum(
            "SELECT COALESCE(SUM(length(blob)), 0) FROM staged WHERE vault_id = ?1 AND username IN (SELECT username FROM members WHERE vault_id = ?1 AND role = 'owner')",
            &[&&vault[..]],
        )?;
        let rekey = role(&tx, &vault, &c.username)? == Some(Role::Owner) && all <= items;
        (!rekey && usage(&tx, creator(&tx, &vault)?.as_deref())? > quota).then_some(full)
    } else {
        let mine = sum("SELECT COALESCE(SUM(length(blob)), 0) FROM staged WHERE vault_id = ? AND username = ?", &[&&vault[..], &c.username])?;
        (mine > items.saturating_add(cfg.stage_slack.unwrap_or(STAGE_SLACK))).then_some(TOO_BIG)
    };
    if let Some(e) = refused {
        // The push this was part of can't go through: drop its earlier parts too.
        drop(tx);
        db.execute("DELETE FROM staged WHERE vault_id = ? AND username = ?", params![&vault[..], c.username]).map_err(db_err)?;
        return Err(e);
    }
    tx.commit().map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn update_roster(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(u): Json<RosterUpdate>,
) -> R<StatusCode> {
    let vault = hex_id(&id)?;
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    // Out of the transaction, so a refused change still asks the owner (`need_approval`).
    need_role(&db, &vault, &c, Role::Owner)?;
    let res = (|| -> R<()> {
        let tx = db.transaction().map_err(db_err)?;
        need_role(&tx, &vault, &c, Role::Owner)?;
        verify_signed(&tx, &u.roster, "roster", &c.username)?;
        let r: Roster = parse(&u.roster)?;
        let (version, epoch, hash): (u64, u64, Vec<u8>) = tx
            .query_row("SELECT roster_version, epoch, roster_hash FROM vaults WHERE id = ?", [&vault[..]], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(db_err)?;
        if r.vault_id.0 != vault || r.version != version + 1 || r.prev.0 != hash {
            return Err((StatusCode::CONFLICT, "roster changed, pull first"));
        }
        let rotating = r.epoch == epoch + 1;
        if !(r.epoch == epoch || rotating) || rotating != u.rotation.is_some() {
            return Err((BAD, "a key change needs a rotation and vice versa"));
        }
        let prev: String =
            tx.query_row("SELECT signed FROM rosters WHERE vault_id = ? AND version = ?", params![&vault[..], version], |row| row.get(0)).map_err(db_err)?;
        let prev_signed: Signed = serde_json::from_str(&prev).map_err(db_err)?;
        let prev: Roster = parse(&prev_signed)?;
        let had = |name: &str| prev.members.iter().any(|m| m.username == name);
        // A child vault keeps its three, the child reading and changing nothing (DESIGN "Agents"): removing one is
        // leaving it, or removing the child, which deletes it.
        let (parent, child): (Option<String>, Option<String>) =
            tx.query_row("SELECT parent, child FROM vaults WHERE id = ?", [&vault[..]], |row| Ok((row.get(0)?, row.get(1)?))).map_err(db_err)?;
        if let Some(child) = &child {
            let same = r.members.len() == prev.members.len() && r.members.iter().all(|m| had(&m.username));
            let reads = r.members.iter().any(|m| &m.username == child && m.role == Role::Reader && m.policy.as_ref().is_none_or(|p| p.changes == plaintext_core::api::Changes::None));
            if !same || !reads {
                return Err((StatusCode::FORBIDDEN, "a child vault's members don't change: remove the child agent instead"));
            }
        }
        // In its child vault, an agent only takes access away; the person may change levels and expiry.
        if parent.as_deref() == Some(c.username.as_str()) {
            let level = |p: &Option<plaintext_core::api::Policy>| p.as_ref().map_or(plaintext_core::api::Contents::See, |p| p.contents);
            let no_more = |m: &Member| {
                prev.members.iter().any(|p| {
                    p.username == m.username
                        && m.role <= p.role
                        && p.expires.is_none_or(|pe| m.expires.is_some_and(|e| e <= pe))
                        && level(&m.policy) <= level(&p.policy)
                        // Nor does it stop its child asking the person first.
                        && (m.policy.as_ref().is_some_and(|q| q.ask) || !p.policy.as_ref().is_some_and(|q| q.ask))
                })
            };
            // And it keeps itself and its owner as owners, so the person always sees and manages it.
            let owner = |name: &str| r.members.iter().any(|m| m.username == name && m.role == Role::Owner && m.expires.is_none());
            if !r.members.iter().all(no_more) || !owner(&c.username) || !owner(&c.payer) {
                return Err((StatusCode::FORBIDDEN, "in a child vault you can only take access away"));
            }
        }
        // Anywhere else an agent only takes access away too, its own included (DESIGN "Agents"): an agent that owns a
        // vault, say one it made, could otherwise raise its own level there after moving in items from a vault where
        // it sees less. Nor does it take the vault from its owner.
        if !c.human {
            let policy = |m: &Member| m.policy.clone().unwrap_or_default();
            let no_more = |m: &Member| {
                prev.members.iter().any(|p| {
                    p.username == m.username && m.role <= p.role && p.expires.is_none_or(|pe| m.expires.is_some_and(|e| e <= pe)) && policy(m).within(&policy(p))
                })
            };
            let owner = |ms: &[Member]| ms.iter().any(|m| m.username == c.payer && m.role == Role::Owner);
            if !r.members.iter().all(no_more) || (owner(&prev.members) && !owner(&r.members)) {
                return Err((StatusCode::FORBIDDEN, "an agent can only take access away, and never from its owner"));
            }
        }
        if !r.members.iter().any(|m| m.username == c.username) {
            return Err((BAD, "to stop using a vault, leave it"));
        }
        // Without an owner nobody could change its key or members again. Owners never
        // expire (clients refuse such a roster), and a disabled one can't sign in.
        if r.members.iter().any(|m| m.role == Role::Owner && m.expires.is_some()) {
            return Err((BAD, "owners don't expire"));
        }
        let mut owners = 0;
        for m in r.members.iter().filter(|m| m.role == Role::Owner) {
            owners += tx
                .query_row("SELECT COUNT(*) FROM accounts WHERE username = ? AND disabled = 0", [&m.username], |row| row.get::<_, i64>(0))
                .map_err(db_err)?;
        }
        if owners == 0 {
            return Err((BAD, "a vault needs an owner who can sign in"));
        }
        // Someone who left (or was deleted) stays out unless an owner adds them anew: a
        // roster built before they left, still listing them, mustn't bring them back.
        for m in r.members.iter().filter(|m| had(&m.username)) {
            let kept: bool = tx
                .query_row("SELECT COUNT(*) FROM members WHERE vault_id = ? AND username = ?", params![&vault[..], m.username], |row| row.get(0))
                .map_err(db_err)?;
            if !kept {
                return Err((StatusCode::CONFLICT, "someone left the vault: remove them with a new key first"));
            }
        }
        // An agent that stays keeps its policy: an app from before policies writes rosters without them (its sweep of
        // expired members does by itself), which would widen the agent to all its role allows.
        let had_policy = |name: &str| prev.members.iter().any(|p| p.username == name && p.policy.is_some());
        if r.members.iter().any(|m| m.role != Role::Owner && m.policy.is_none() && had_policy(&m.username)) {
            return Err((StatusCode::CONFLICT, "this vault has agents whose access was set in a newer app: update Plaintext to change its members"));
        }
        // Every roster version counts against the quota. One that removes or demotes
        // someone, and adds or promotes nobody, goes through, as long as the items
        // don't grow and it doesn't move the vault onto a signer without room for it
        // (by removing its creator): a vault has only so many of those before it's empty. Any
        // other needs room in the account that pays afterwards: for the new version, or
        // for the whole vault if it moves to the signer. Measured after any new key's
        // items are re-sealed, which uses up the staged copies.
        let store = || -> R<()> {
            store_roster(&tx, &vault, &u.roster, &r)?;
            store_keys(&tx, &vault, &u.keys)?;
            if let Some(put) = &u.rotation {
                push_within_quota(&tx, &cfg, &vault, true, || {
                    tx.execute("DELETE FROM items WHERE vault_id = ?", [&vault[..]]).map_err(db_err)?;
                    store_put(&tx, &vault, put, &c.username)
                })?;
            }
            Ok(())
        };
        if narrows(&prev, &r) {
            let payer = creator(&tx, &vault)?;
            store()?;
            // Except that removing the creator moves the vault onto the signer, who
            // takes it on and needs room for it.
            let now_pays = creator(&tx, &vault)?;
            if now_pays != payer
                && let Some((quota, full)) = limit(&tx, &cfg, now_pays.as_deref())?
                && usage(&tx, now_pays.as_deref())? > quota
            {
                return Err(if full == LAPSED { full } else { TAKES_ON });
            }
        } else {
            roster_within_quota(&tx, &cfg, &vault, &c.username, store)?;
        }
        // As with a manifest, fields the server doesn't know may grow only while the
        // account paying for the vault (from now on, if the creator was removed; with any
        // new key's items re-sealed) has room.
        if padding(&u.roster, &r) > padding(&prev_signed, &prev)
            && let Some((quota, full)) = limit(&tx, &cfg, creator(&tx, &vault)?.as_deref())?
            && usage(&tx, creator(&tx, &vault)?.as_deref())? > quota
        {
            return Err(full);
        }
        audit_log(&tx, &vault, &c.username, &format!("roster v{}", r.version))?;
        tx.commit().map_err(db_err)
    })();
    // A failed push is never retried with the same stage (the client stages
    // anew), so its staged items would only take up room.
    if let (Err(_), Some(st)) = (&res, u.rotation.as_ref().and_then(|p| p.staged.as_ref())) {
        let _ = db.execute("DELETE FROM staged WHERE vault_id = ? AND username = ? AND stage = ?", params![&vault[..], c.username, &st.id.0[..]]);
    }
    res.map(|()| StatusCode::NO_CONTENT)
}

async fn audit(State(db): State<Db>, h: HeaderMap, Path(id): Path<String>) -> R<Json<Vec<AuditEntry>>> {
    let vault = hex_id(&id)?;
    let db = lock(&db);
    let c = caller(&db, &h)?;
    need_role(&db, &vault, &c, Role::Owner)?;
    // The newest 1000: the log is kept for good, and an agent's own entries page through `agent_activity`.
    let mut st = db.prepare("SELECT ts, username, action, items, deleted FROM audit WHERE vault_id = ? ORDER BY ts DESC, rowid DESC LIMIT 1000").map_err(db_err)?;
    let list = st
        .query_map([&vault[..]], |r| Ok(AuditEntry { ts: r.get(0)?, username: r.get(1)?, action: r.get(2)?, items: ids_from(r.get(3)?), deleted: ids_from(r.get(4)?) }))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    Ok(Json(list))
}

/// An agent's word for what one of Plaintext's tools did with the vault it pulled (`AuditUse`). Its session must be let
/// in there like any vault request, so a session still asking its owner first logs nothing.
async fn report_use(State(db): State<Db>, h: HeaderMap, Path(id): Path<String>, Json(u): Json<AuditUse>) -> R<StatusCode> {
    let vault = hex_id(&id)?;
    if !AUDIT_TOOLS.contains(&u.tool.as_str()) || u.items.len() > AUDIT_IDS {
        return Err((BAD, "unknown tool or too many items"));
    }
    let db = lock(&db);
    let c = caller(&db, &h)?;
    if c.human {
        return Err((BAD, "only agents report what they used"));
    }
    need_role(&db, &vault, &c, Role::Reader)?;
    let action = format!("use {}", u.tool);
    if just_logged(&db, &vault, &c.username, &action, &u.items)? {
        return Ok(StatusCode::NO_CONTENT);
    }
    let recent: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM audit WHERE username = ? AND vault_id = ? AND action LIKE 'use %' AND ts > ?",
            params![c.username, &vault[..], now().saturating_sub(60)],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    if recent >= USES_A_MINUTE {
        return Err((StatusCode::TOO_MANY_REQUESTS, "too many reports: try again in a minute"));
    }
    audit_log_ids(&db, &vault, &c.username, &action, &u.items, &[])?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ActivityQuery {
    before: Option<u64>,
    limit: Option<u32>,
}

/// One user's entries in the vaults the caller currently owns, newest first, a page at a time (`ActivityPage`). An
/// owner sees each such vault's whole log anyway (`audit`); this pages through one agent's across them.
async fn agent_activity(State(db): State<Db>, h: HeaderMap, Path(name): Path<String>, Query(q): Query<ActivityQuery>) -> R<Json<ActivityPage>> {
    let db = lock(&db);
    let c = caller(&db, &h)?;
    if !c.human {
        return Err(DENIED);
    }
    let limit = q.limit.unwrap_or(50).clamp(1, 200) as usize;
    let before = i64::try_from(q.before.unwrap_or(i64::MAX as u64)).map_err(|_| (BAD, "bad cursor"))?;
    let mut st = db
        .prepare(
            "SELECT rowid, vault_id, ts, action, items, deleted FROM audit WHERE username = ?1 AND rowid < ?2 AND vault_id IN
               (SELECT vault_id FROM members WHERE username = ?3 AND role = 'owner' AND (expires IS NULL OR expires > ?4))
             ORDER BY rowid DESC LIMIT ?5",
        )
        .map_err(db_err)?;
    let mut entries: Vec<ActivityEntry> = st
        .query_map(params![name, before, c.username, now(), limit as i64 + 1], |r| {
            let v: Vec<u8> = r.get(1)?;
            Ok(ActivityEntry {
                seq: r.get(0)?,
                vault: Hex(v.try_into().unwrap_or_default()),
                ts: r.get(2)?,
                action: r.get(3)?,
                items: ids_from(r.get(4)?),
                deleted: ids_from(r.get(5)?),
            })
        })
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    let more = entries.len() > limit;
    entries.truncate(limit);
    Ok(Json(ActivityPage { entries, more }))
}

/// Clear Activity on an agent's page: its owner, from a person's session, deletes the agent's entries in the vaults
/// they own. Each vault that had some logs that it was cleared, so its other owners can tell.
async fn clear_activity(State(db): State<Db>, h: HeaderMap, Path(name): Path<String>) -> R<StatusCode> {
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    let theirs: bool = db
        .query_row("SELECT COUNT(*) FROM accounts WHERE username = ? AND kind = 'agent' AND owner = ?", params![name, c.username], |r| r.get(0))
        .map_err(db_err)?;
    if !c.human || !theirs {
        return Err(DENIED);
    }
    let tx = db.transaction().map_err(db_err)?;
    let vaults: Vec<Vec<u8>> = tx
        .prepare(
            "SELECT DISTINCT vault_id FROM audit WHERE username = ?1 AND vault_id IN
               (SELECT vault_id FROM members WHERE username = ?2 AND role = 'owner' AND (expires IS NULL OR expires > ?3))",
        )
        .map_err(db_err)?
        .query_map(params![name, c.username, now()], |r| r.get(0))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    for v in &vaults {
        tx.execute("DELETE FROM audit WHERE vault_id = ? AND username = ?", params![v, name]).map_err(db_err)?;
        audit_log(&tx, v, &c.username, &format!("clear {name}"))?;
    }
    tx.commit().map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn put_file(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    axum::Extension(held): axum::Extension<Held>,
    h: HeaderMap,
    Path((id, fid)): Path<(String, String)>,
    body: Bytes,
) -> R<StatusCode> {
    let (vault, file) = (hex_id(&id)?, hex_id(&fid)?);
    if body.is_empty() || body.len() > MAX_FILE {
        return Err((BAD, "file size"));
    }
    let store = |c: &Connection, object: Option<&str>| {
        file_new(c, &vault, &file)?;
        within_quota(c, &cfg, creator(c, &vault)?.as_deref(), || {
            c.execute(
                "INSERT INTO files(vault_id, id, blob, size, object) VALUES(?,?,?,?,?)",
                params![&vault[..], &file[..], if object.is_some() { &[][..] } else { &body[..] }, body.len(), object],
            )
            .map_err(db_err)
        })
    };
    let Some(s3) = cfg.s3.clone() else {
        let mut db = lock(&db);
        let c = caller(&db, &h)?;
        // Out of the transaction, so a refused write still asks the owner (`need_approval`); its role first, so a
        // reader isn't let in only to be refused.
        need_role(&db, &vault, &c, Role::Writer)?;
        let tx = db.transaction().map_err(db_err)?;
        need_role(&tx, &vault, &c, Role::Writer)?;
        store(&tx, None)?;
        tx.commit().map_err(db_err)?;
        return Ok(StatusCode::NO_CONTENT);
    };
    // A new object for every upload, so a refused or failed one never touches the
    // file it would replace. Checked (and rolled back) before uploading, so a
    // refusal costs no upload; noted as gone until its row is written.
    let object = new_object(&vault, &file)?;
    {
        let mut db = lock(&db);
        let c = caller(&db, &h)?;
        // Out of the transaction, so a refused write still asks the owner (`need_approval`); its role first, so a
        // reader isn't let in only to be refused.
        need_role(&db, &vault, &c, Role::Writer)?;
        let mut tx = db.transaction().map_err(db_err)?;
        need_role(&tx, &vault, &c, Role::Writer)?;
        let dry = tx.savepoint().map_err(db_err)?;
        store(&dry, Some(&object))?;
        drop(dry);
        tx.execute("INSERT INTO gone_objects(object, after) VALUES(?, ?)", params![object, now() + UPLOAD_TTL]).map_err(db_err)?;
        tx.commit().map_err(db_err)?;
    }
    let (o, b) = (object.clone(), body.clone());
    // Holds its room in the `Gate` while it runs, even after the client goes.
    let up = tokio::task::spawn_blocking(move || {
        let _held = held;
        s3.put(&o, &b)
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    let done = up
        .map_err(|e| {
            eprintln!("storing a file: {e}");
            STORE_DOWN
        })
        .and_then(|()| {
            let mut db = lock(&db);
            let c = caller(&db, &h)?;
            // Out of the transaction too, so an Allow that ran out during the upload still files its request.
            need_role(&db, &vault, &c, Role::Writer)?;
            let tx = db.transaction().map_err(db_err)?;
            need_role(&tx, &vault, &c, Role::Writer)?;
            store(&tx, Some(&object))?;
            // Already due: an upload this slow (over `UPLOAD_TTL`) may be swept as abandoned.
            if tx.execute("DELETE FROM gone_objects WHERE object = ? AND after > ?", params![object, now()]).map_err(db_err)? != 1 {
                return Err(STORE_DOWN);
            }
            tx.commit().map_err(db_err)
        });
    if done.is_err() {
        let _ = lock(&db).execute("UPDATE gone_objects SET after = 0 WHERE object = ?", [&object]);
    }
    done.map(|()| StatusCode::NO_CONTENT)
}

/// How long an upload to the bucket may take before `sweep` deletes what it left, in seconds.
const UPLOAD_TTL: u64 = 3600;
const STORE_DOWN: (StatusCode, &str) = (StatusCode::BAD_GATEWAY, "the server couldn't reach its file storage: try again later");

/// A fresh key for a file's object in the bucket.
fn new_object(vault: &[u8], file: &[u8]) -> R<String> {
    Ok(format!("{}/{}-{}", hex::encode(vault), hex::encode(file), hex::encode(random::<16>()?)))
}

#[derive(Deserialize)]
struct FilesAfter {
    after: Option<String>,
}

async fn list_files(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<FilesAfter>,
) -> R<Json<FileList>> {
    let vault = hex_id(&id)?;
    let after = q.after.as_deref().map(hex_id).transpose()?;
    let db = lock(&db);
    let c = caller(&db, &h)?;
    need_role(&db, &vault, &c, Role::Writer)?;
    // Pages of about a pull page's bytes (an entry is under 64 bytes of JSON), so
    // a vault of many tiny files doesn't hold the database for one huge answer.
    let page = (cfg.pull_page.unwrap_or(PULL_PAGE) / 64).max(1);
    let mut st = db.prepare(&format!("SELECT id, {FILE_SIZE} FROM files WHERE vault_id = ? AND id > ? ORDER BY id LIMIT ?")).map_err(db_err)?;
    let mut files: Vec<FileInfo> = st
        .query_map(params![&vault[..], after.as_ref().map_or(&[][..], |a| &a[..]), page as i64 + 1], |r| {
            Ok(FileInfo { id: Hex(r.get(0)?), size: r.get(1)? })
        })
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    let more = files.len() > page;
    files.truncate(page);
    Ok(Json(FileList { now: now(), files, more }))
}

async fn get_file(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Path((id, fid)): Path<(String, String)>) -> R<Vec<u8>> {
    let (vault, file) = (hex_id(&id)?, hex_id(&fid)?);
    let row = |audit: bool| -> R<(Vec<u8>, Option<String>)> {
        let db = lock(&db);
        let c = caller(&db, &h)?;
        need_role(&db, &vault, &c, Role::Reader)?;
        if audit && !c.human {
            audit_log_ids(&db, &vault, &c.username, "read file", &[Hex(file)], &[])?;
        }
        db.query_row("SELECT blob, object FROM files WHERE vault_id = ? AND id = ?", params![&vault[..], &file[..]], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(db_err)?
            .ok_or((StatusCode::NOT_FOUND, "no such file"))
    };
    let (mut blob, mut object) = row(true)?;
    // A replace between reading the row and fetching its object deletes that
    // object (`sweep`): a missing object whose row now names another is fetched again.
    for _ in 0..2 {
        let Some(o) = object else {
            return Ok(blob);
        };
        let s3 = cfg.s3.clone().ok_or(STORE_DOWN)?;
        let get = o.clone();
        match tokio::task::spawn_blocking(move || s3.get(&get)).await.unwrap_or_else(|e| Err(e.to_string())) {
            Ok(Some(b)) => return Ok(b),
            Ok(None) => match row(false)? {
                (b, now) if now.as_ref() != Some(&o) => (blob, object) = (b, now),
                _ => break,
            },
            Err(e) => {
                eprintln!("reading a file: {e}");
                return Err(STORE_DOWN);
            }
        }
    }
    Err((StatusCode::NOT_FOUND, "no such file"))
}

async fn delete_file(State(db): State<Db>, h: HeaderMap, Path((id, fid)): Path<(String, String)>) -> R<StatusCode> {
    let (vault, file) = (hex_id(&id)?, hex_id(&fid)?);
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    need_role(&db, &vault, &c, Role::Writer)?;
    if add_only(&db, &vault, &c.username)? {
        return Err(ADD_ONLY);
    }
    let tx = db.transaction().map_err(db_err)?;
    // Held for `FILE_HOLD` rather than deleted: a session token alone may delete, so a writer's device whose items
    // still list the file brings it back (`restore_file`). It counts against the quota meanwhile.
    tx.execute(
        "INSERT INTO held_files(vault_id, id, blob, size, object, until) SELECT vault_id, id, blob, size, object, ?3 FROM files WHERE vault_id = ?1 AND id = ?2",
        params![&vault[..], &file[..], now() + FILE_HOLD],
    )
    .map_err(db_err)?;
    tx.execute("DELETE FROM files WHERE vault_id = ? AND id = ?", params![&vault[..], &file[..]]).map_err(db_err)?;
    // `files_gone` queued its object; the held row keeps it, and `held_files_gone` queues it when that goes.
    tx.execute("DELETE FROM gone_objects WHERE object IN (SELECT object FROM held_files WHERE vault_id = ? AND id = ?)", params![&vault[..], &file[..]])
        .map_err(db_err)?;
    tx.commit().map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// How long a deleted file is held (seconds): the week a device waits before collecting one, so a file deleted
/// any other way gets as long to be brought back.
const FILE_HOLD: u64 = 7 * 86400;

/// Puts back a file held since its deletion (`delete_file`), for a writer's device whose items still list it. Its
/// bytes counted against the quota all along, so this needs no room.
async fn restore_file(State(db): State<Db>, h: HeaderMap, Path((id, fid)): Path<(String, String)>) -> R<StatusCode> {
    let (vault, file) = (hex_id(&id)?, hex_id(&fid)?);
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    need_role(&db, &vault, &c, Role::Writer)?;
    let tx = db.transaction().map_err(db_err)?;
    let back = tx
        .execute(
            "INSERT INTO files(vault_id, id, blob, size, object) SELECT vault_id, id, blob, size, object FROM held_files WHERE vault_id = ?1 AND id = ?2",
            params![&vault[..], &file[..]],
        )
        .map_err(db_err)?;
    if back == 0 {
        return Err((StatusCode::NOT_FOUND, "no such file held"));
    }
    tx.execute("DELETE FROM held_files WHERE vault_id = ? AND id = ?", params![&vault[..], &file[..]]).map_err(db_err)?;
    tx.execute("DELETE FROM gone_objects WHERE object IN (SELECT object FROM files WHERE vault_id = ? AND id = ?)", params![&vault[..], &file[..]])
        .map_err(db_err)?;
    tx.commit().map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- Messages and links ----------

async fn send_message(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    h: HeaderMap,
    Json(s): Json<Signed>,
) -> R<StatusCode> {
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    let tx = db.transaction().map_err(db_err)?;
    verify_signed(&tx, &s, "message", &c.username)?;
    let m: Message = parse(&s)?;
    check_blob(&m.sealed)?;
    sign_pk(&tx, &m.to)?;
    within_quota(&tx, &cfg, Some(&c.payer), || {
        tx.execute(
            "INSERT INTO messages(id, to_user, signed, expires, created, sender) VALUES(?,?,?,?,?,?)",
            params![&m.id.0[..], m.to, json(&s), m.expires, now(), c.username],
        )
        .map_err(|_| (StatusCode::CONFLICT, "message exists"))
    })?;
    tx.commit().map_err(db_err)?;
    Ok(StatusCode::CREATED)
}

async fn inbox(State(db): State<Db>, h: HeaderMap) -> R<Json<Vec<Signed>>> {
    let db = lock(&db);
    let c = caller(&db, &h)?;
    let mut st = db
        .prepare("SELECT signed FROM messages WHERE to_user = ? AND (expires IS NULL OR expires > ?) ORDER BY created")
        .map_err(db_err)?;
    let mut rows = st.query(params![c.username, now()]).map_err(db_err)?;
    // Oldest first, and at least one: once they're deleted, the next fetch gets the rest.
    let (mut list, mut size) = (Vec::new(), 0);
    while let Some(row) = rows.next().map_err(db_err)? {
        let s: String = row.get(0).map_err(db_err)?;
        size += s.len();
        if size > INBOX_BYTES && !list.is_empty() {
            break;
        }
        list.extend(serde_json::from_str::<Signed>(&s).ok());
    }
    Ok(Json(list))
}

async fn delete_message(State(db): State<Db>, h: HeaderMap, Path(id): Path<String>) -> R<StatusCode> {
    let id = hex_id(&id)?;
    let db = lock(&db);
    let c = caller(&db, &h)?;
    // The recipient, or the sender while it's waiting (it counts against their quota).
    db.execute(
        &format!("DELETE FROM messages WHERE id = ?2 AND (to_user = ?1 OR {})", in_set("sender")),
        params![c.username, &id[..]],
    )
    .map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn create_link(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    h: HeaderMap,
    Json(l): Json<NewLink>,
) -> R<StatusCode> {
    check_blob(&l.blob)?;
    if let Some(n) = &l.note {
        check_size(n, MAX_LINK_NOTE)?;
    }
    let mut db = lock(&db);
    let c = caller(&db, &h)?;
    if l.expires <= now() || l.expires > now() + 30 * 86400 {
        return Err((BAD, "links last up to 30 days"));
    }
    let tx = db.transaction().map_err(db_err)?;
    within_quota(&tx, &cfg, Some(&c.payer), || {
        tx.execute(
            "INSERT INTO links(id, creator, blob, expires, views_left, created, note) VALUES(?,?,?,?,?,?,?)",
            params![&l.id.0[..], c.username, l.blob.0, l.expires, l.max_views, now(), l.note.as_ref().map(|n| &n.0)],
        )
        .map_err(|_| (StatusCode::CONFLICT, "link exists"))
    })?;
    tx.commit().map_err(db_err)?;
    Ok(StatusCode::CREATED)
}

/// The creator's (`?1`) links that open at `?2`, newest first, those from before `created` last: read off `links_list`
/// alone, so an account full of links can't make the server sort them or read what they share.
const LIST_LINKS: &str = "SELECT id, created, expires, views_left, note FROM links WHERE creator = ?1 AND expires > ?2 AND views_left IS NOT 0
     ORDER BY created DESC, expires DESC, id";

/// The caller's own links that still open, newest first; nobody else's, not even an agent's of theirs.
async fn list_links(State(db): State<Db>, h: HeaderMap) -> R<Json<Vec<LinkInfo>>> {
    let db = lock(&db);
    let c = caller(&db, &h)?;
    let mut st = db.prepare(LIST_LINKS).map_err(db_err)?;
    let mut rows = st.query(params![c.username, now()]).map_err(db_err)?;
    // At most this much (thousands of links): once some are deleted or expire, the next fetch gets the rest.
    let (mut list, mut size) = (Vec::new(), 0);
    while let Some(r) = rows.next().map_err(db_err)? {
        let id: Vec<u8> = r.get(0).map_err(db_err)?;
        let note: Option<Vec<u8>> = r.get(4).map_err(db_err)?;
        size += 200 + note.as_ref().map_or(0, Vec::len);
        if size > LINKS_BYTES {
            break;
        }
        list.push(LinkInfo {
            id: Hex(id.try_into().map_err(|_| db_err("link id"))?),
            created: r.get(1).map_err(db_err)?,
            expires: r.get(2).map_err(db_err)?,
            views_left: r.get(3).map_err(db_err)?,
            note: note.map(B64),
        });
    }
    Ok(Json(list))
}

/// Public: anyone with the link may fetch the sealed blob (the key is in the
/// link's fragment, which never reaches us). CORS is open so the static viewer
/// page at getplaintext.org can fetch it.
async fn open_link(State(db): State<Db>, Path(id): Path<String>) -> Response {
    let res: R<Vec<u8>> = (|| {
        let id = hex_id(&id)?;
        let db = lock(&db);
        let (blob, views): (Vec<u8>, Option<u32>) = db
            // Not a disabled account's: they come back if it's enabled again, until they expire.
            .query_row(
                "SELECT blob, views_left FROM links WHERE id = ? AND expires > ? AND views_left IS NOT 0
                 AND NOT EXISTS (SELECT 1 FROM accounts WHERE username = links.creator AND disabled = 1)",
                params![&id[..], now()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(db_err)?
            .ok_or((StatusCode::NOT_FOUND, "this link has expired or doesn't exist"))?;
        match views {
            Some(1) => db.execute("DELETE FROM links WHERE id = ?", [&id[..]]),
            Some(_) => db.execute("UPDATE links SET views_left = views_left - 1 WHERE id = ?", [&id[..]]),
            None => Ok(0),
        }
        .map_err(db_err)?;
        Ok(blob)
    })();
    let mut resp = match res {
        Ok(b) => Json(B64(b)).into_response(),
        Err(e) => e.into_response(),
    };
    resp.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    resp
}

async fn delete_link(State(db): State<Db>, h: HeaderMap, Path(id): Path<String>) -> R<StatusCode> {
    let id = hex_id(&id)?;
    let db = lock(&db);
    let c = caller(&db, &h)?;
    db.execute("DELETE FROM links WHERE id = ? AND creator = ?", params![&id[..], c.username]).map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    #[test]
    fn checkout_url_ok() {
        assert!(super::checkout_url_ok("https://buy.stripe.com/x") && super::checkout_url_ok("https://pay.example/x?a=1"));
        for bad in ["http://pay.example/x", "pay.example/x", "https://pay.example/x#top", ""] {
            assert!(!super::checkout_url_ok(bad), "{bad}");
        }
    }

    #[test]
    fn stripe_gone() {
        let missing = r#"{"error":{"code":"resource_missing","message":"No such subscription: 'sub_1'","type":"invalid_request_error"}}"#;
        assert!(super::stripe_gone(404, missing));
        let mode = r#"{"error":{"code":"resource_missing","message":"No such subscription: 'sub_1'; a similar object exists in live mode, but a test mode key was used to make this request."}}"#;
        for (status, body) in [(404, mode), (500, missing), (404, r#"{"error":{"code":"other"}}"#), (404, "<html>"), (403, r#"{"error":{"code":"approval_required"}}"#)] {
            assert!(!super::stripe_gone(status, body), "{body}");
        }
    }

    /// Which lines of an `invoice.paid` extend a plan, and what's logged for the operator.
    #[test]
    fn invoice_pays() {
        let prices = ["price_plan".to_string()];
        let line = |price: &str, amount: i64, off: i64, end: u64| {
            serde_json::json!({ "price": { "id": price }, "amount": amount, "discount_amounts": [{ "amount": off }], "period": { "end": end } })
        };
        let inv = |total: i64, lines: Vec<serde_json::Value>, more: bool| serde_json::json!({ "total": total, "lines": { "data": lines, "has_more": more } });
        let pays = |o, bound| super::invoice_pays(&o, &prices, bound);
        assert_eq!(pays(inv(500, vec![line("price_x", 100, 0, 9), line("price_plan", 400, 0, 7)], false), false), (Some(7), None));
        assert_eq!(pays(inv(0, vec![line("price_plan", 400, 400, 7)], false), true), (None, None), "free: nothing to check");
        // A coupon for the plan alone, on an invoice that sells something else too.
        let (end, note) = pays(inv(100, vec![line("price_plan", 400, 400, 7), line("price_x", 100, 0, 9)], false), false);
        assert!(end.is_none() && note.unwrap().contains("coupon"));
        // Only part of it off: it pays.
        assert_eq!(pays(inv(400, vec![line("price_plan", 400, 100, 7), line("price_x", 100, 0, 9)], false), false), (Some(7), None));
        // Since 2025-12-15 `subtotal` is the line's price before discounts (`amount` may not be).
        let mut net = line("price_plan", 100, 300, 7);
        net["subtotal"] = 400.into();
        assert_eq!(pays(inv(200, vec![net, line("price_x", 100, 0, 9)], false), false), (Some(7), None));
        // An invoice of the plan alone: its total is what the plan cost, however its line reads.
        assert_eq!(pays(inv(200, vec![line("price_plan", 400, 400, 7)], false), true), (Some(7), None));
        // A Stripe trial's free line next to a setup fee: nothing paid for the plan, nothing to check.
        let trial = serde_json::json!({ "price": { "id": "price_plan" }, "amount": 0, "period": { "end": 7 } });
        assert_eq!(pays(inv(100, vec![trial.clone(), line("price_x", 100, 0, 9)], false), true), (None, None));
        assert!(pays(inv(100, vec![trial], true), false).1.unwrap().contains("more lines than the event carries"), "the plan's paid line may be past the first 10");
        // Another product's invoice: logged only for a tied customer, or when the plan's line may not be among the first 10.
        assert_eq!(pays(inv(100, vec![line("price_x", 100, 0, 9)], false), false), (None, None));
        assert!(pays(inv(100, vec![line("price_x", 100, 0, 9)], false), true).1.unwrap().contains("price_x"));
        let (end, note) = pays(inv(100, vec![line("price_x", 100, 0, 9)], true), false);
        assert!(end.is_none() && note.unwrap().contains("more lines than the event carries"));
    }

    /// The client and the extension tell a lapsed plan's 507 from the others by the word "plan".
    #[test]
    fn only_the_lapsed_507_says_plan() {
        assert!(super::LAPSED.1.contains("plan"));
        assert!(!super::FULL.1.contains("plan") && !super::TAKES_ON.1.contains("plan"));
    }

    /// Who `purge` deletes: lapsed a year ago with no sign-in since, theirs or their
    /// agents', once the apps have warned for a year; never the only owner of a vault
    /// others use, nor an account Stripe has paid for since; one Stripe has a customer
    /// for only 60 days after emailing the address it paid with.
    #[test]
    fn purge() {
        let db = super::open_db(":memory:").unwrap();
        let (now, old) = (super::now(), super::now() - 400 * 86400);
        let account = |id: u8, name: &str, owner: Option<&str>, login: u64, admin: bool| {
            db.execute(
                "INSERT INTO accounts(id, username, kind, owner, identity, auth_key, account_key, keyring, admin, last_login, created)
                 VALUES (?1, ?2, ?3, ?4, '', x'', x'', x'', ?5, ?6, ?7)",
                rusqlite::params![vec![id], name, if owner.is_some() { "agent" } else { "human" }, owner, admin, login * 1000, old],
            )
            .unwrap();
        };
        account(1, "root", None, old, true);
        for (id, name, login) in [(1, "root", old), (2, "gone", old), (3, "fresh", now), (4, "botty", old), (6, "solo", old), (7, "renewed", old), (8, "full", old), (9, "off", old), (10, "paid", old), (12, "trial", old)] {
            if id > 1 {
                account(id, name, None, login, false);
            }
            let until = if name == "renewed" { now + 1000 } else { old };
            db.execute("INSERT INTO plans(account_id, name, until) VALUES (?, 'personal', ?)", rusqlite::params![vec![id], until]).unwrap();
        }
        account(5, "botty-bot", Some("botty"), now, false);
        account(11, "gone-bot", Some("gone"), old, false);
        db.execute_batch(&format!(
            "INSERT INTO billing(customer, account_id, until, subscription) VALUES ('cus_gone', x'02', {old}, 'sub_gone'), ('cus_paid', x'0a', {}, NULL), ('cus_solo', x'06', {old}, NULL)",
            now + 1000
        ))
        .unwrap();
        db.execute_batch("UPDATE accounts SET disabled = 1 WHERE username = 'off'").unwrap();
        // gone's own vault, fresh's vault gone reads, solo's vault fresh reads, and full's
        // vault fresh co-owns but has no room for (with full's own vault, left first).
        for (vault, creator, members) in [
            (1u8, "gone", vec![("gone", "owner")]),
            (2, "fresh", vec![("fresh", "owner"), ("gone", "reader")]),
            (3, "solo", vec![("solo", "owner"), ("fresh", "reader")]),
            (0, "full", vec![("full", "owner")]),
            (4, "full", vec![("full", "owner"), ("fresh", "owner")]),
        ] {
            db.execute("INSERT INTO vaults(id, counter, epoch, roster_version, creator) VALUES (?, 0, 0, 0, ?)", rusqlite::params![vec![vault], creator]).unwrap();
            for (m, role) in members {
                db.execute("INSERT INTO members(vault_id, username, role) VALUES (?, ?, ?)", rusqlite::params![vec![vault], m, role]).unwrap();
            }
        }
        db.execute_batch("INSERT INTO items(vault_id, id, blob, counter) VALUES (x'04', x'01', zeroblob(10), 0)").unwrap();
        let names = |db: &rusqlite::Connection, sql: &str| -> Vec<String> {
            db.prepare(sql).unwrap().query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap).collect()
        };
        let all = names(&db, "SELECT username FROM accounts ORDER BY id");
        let db = std::sync::Mutex::new(db);
        for since in [None, Some(now - 300 * 86400)] {
            assert!(super::purge(&db, &super::Config { purge_since: since, quota: Some(0), ..Default::default() }).is_empty());
            assert_eq!(names(&db.lock().unwrap(), "SELECT username FROM accounts ORDER BY id"), all, "off, or the apps haven't warned for a year");
        }
        // Never paid: deleted. gone has a Stripe customer, but no way to email it.
        let cfg = super::Config { purge_since: Some(old), quota: Some(0), ..Default::default() };
        assert!(super::purge(&db, &cfg).is_empty());
        let left = ["root", "gone", "fresh", "botty", "botty-bot", "solo", "renewed", "full", "off", "paid", "gone-bot"];
        assert_eq!(names(&db.lock().unwrap(), "SELECT username FROM accounts ORDER BY id"), left);
        // Stripe hands the address its checkout took, and Mailgun sends the email; solo
        // paid too, but isn't told of a deletion that would be refused.
        let fail = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (api, calls) = {
            use std::io::{BufRead, Read, Write};
            let fail = fail.clone();
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let api = format!("http://{}", listener.local_addr().unwrap());
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                for mut conn in listener.incoming().flatten() {
                    let (mut head, mut r) = (String::new(), std::io::BufReader::new(&conn));
                    while r.read_line(&mut head).unwrap_or(0) > 2 && !head.ends_with("\r\n\r\n") {}
                    let len = head.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok()).unwrap_or(0);
                    let mut form = vec![0; len];
                    let _ = r.read_exact(&mut form);
                    head += &String::from_utf8_lossy(&form);
                    let (status, body) = if fail.load(std::sync::atomic::Ordering::Relaxed) {
                        ("500 Internal Server Error", r#"{"error":{"message":"down"}}"#)
                    } else if head.starts_with("GET /v1/checkout/sessions?customer=cus_") {
                        ("200 OK", r#"{"data":[{"customer_details":{"email":"gone@example.org"}}]}"#)
                    } else {
                        ("200 OK", "{}")
                    };
                    // Before answering, so the test sees it once `purge` returns.
                    let _ = tx.send(head);
                    let _ = write!(conn, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                }
            });
            (api, rx)
        };
        let cfg = super::Config {
            stripe_key: Some("rk_test".into()),
            stripe_api: Some(api.clone()),
            mailgun: Some(("key".into(), "mg.example".into())),
            mailgun_api: Some(api),
            ..cfg
        };
        let notice = |db: &std::sync::Mutex<rusqlite::Connection>| -> u64 { db.lock().unwrap().query_row("SELECT purge_notice FROM accounts WHERE username = 'gone'", [], |r| r.get(0)).unwrap() };
        let mailed = |calls: &std::sync::mpsc::Receiver<String>| {
            let (lookup, mail) = (calls.try_recv().unwrap(), calls.try_recv().unwrap());
            assert!(lookup.contains("status=complete") && lookup.contains("limit=1") && lookup.contains("authorization: Bearer rk_test"), "{lookup}");
            assert!(mail.starts_with("POST /v3/mg.example/messages ") && mail.contains("authorization: Basic ") && mail.contains("to=gone%40example.org") && mail.contains("+gone+will+be+deleted+on+"), "{mail}");
            assert!(calls.try_recv().is_err());
        };
        // A failed lookup sends nothing, and the account stays, untold, for the next run.
        fail.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(super::purge(&db, &cfg).is_empty());
        assert!(calls.try_recv().unwrap().starts_with("GET /v1/checkout/sessions?") && calls.try_recv().is_err());
        assert_eq!(notice(&db), 0);
        assert_eq!(names(&db.lock().unwrap(), "SELECT username FROM accounts ORDER BY id"), left);
        fail.store(false, std::sync::atomic::Ordering::Relaxed);
        for _ in 0..2 {
            assert!(super::purge(&db, &cfg).is_empty(), "emailed, not deleted");
            mailed(&calls);
            assert!(notice(&db) >= now);
            assert!(super::purge(&db, &cfg).is_empty() && calls.try_recv().is_err(), "emailed once, and kept for 60 days");
            assert_eq!(names(&db.lock().unwrap(), "SELECT username FROM accounts ORDER BY id"), left);
            // An email from before the year without a sign-in doesn't count.
            db.lock().unwrap().execute("UPDATE accounts SET purge_notice = ? WHERE username = 'gone'", [old - 1]).unwrap();
        }
        db.lock().unwrap().execute("UPDATE accounts SET purge_notice = ? WHERE username = 'gone'", [now - 59 * 86400]).unwrap();
        assert!(super::purge(&db, &cfg).is_empty() && calls.try_recv().is_err(), "kept until the email is 60 days old");
        assert_eq!(names(&db.lock().unwrap(), "SELECT username FROM accounts ORDER BY id"), left);
        db.lock().unwrap().execute("UPDATE accounts SET purge_notice = ? WHERE username = 'gone'", [now - 61 * 86400]).unwrap();
        let customers = super::purge(&db, &cfg);
        assert_eq!(customers, [("cus_gone".to_owned(), Some("sub_gone".to_owned()))]);
        assert!(calls.try_recv().is_err());
        let db = db.into_inner().unwrap();
        assert_eq!(names(&db, "SELECT username FROM accounts ORDER BY id"), ["root", "fresh", "botty", "botty-bot", "solo", "renewed", "full", "off", "paid"]);
        assert_eq!(names(&db, "SELECT customer FROM billing WHERE account_id IS NOT NULL ORDER BY customer"), ["cus_paid", "cus_solo"]);
        assert_eq!(names(&db, "SELECT hex(id) FROM vaults ORDER BY id"), ["00", "02", "03", "04"], "only the vault nobody else uses goes; a refusal rolls back");
        assert_eq!(names(&db, "SELECT username FROM members WHERE vault_id = x'02'"), ["fresh"]);
    }

    /// Over the quota, adding someone with a new key whose items were staged first:
    /// the staged copies the re-seal uses up aren't room the change frees.
    #[test]
    fn roster_room_leaves_out_the_signers_staged_items() {
        let mut db = super::open_db(":memory:").unwrap();
        db.execute_batch(
            "INSERT INTO accounts(id, username, kind, identity, auth_key, account_key, keyring, created) VALUES (x'01', 'alice', 'human', '', x'', x'', x'', 0);
             INSERT INTO vaults(id, counter, epoch, roster_version, creator) VALUES (x'01', 0, 0, 0, 'alice');
             INSERT INTO items(vault_id, id, blob, counter) VALUES (x'01', x'01', zeroblob(1000), 0);
             INSERT INTO staged(vault_id, username, stage, id, blob, created) VALUES (x'01', 'alice', x'01', x'01', zeroblob(1000), 0);",
        )
        .unwrap();
        let cfg = super::Config { quota: Some(500), ..Default::default() };
        // The re-seal, plus `extra` bytes for the longer roster.
        let run = |db: &mut rusqlite::Connection, extra: usize| {
            let tx = db.transaction().unwrap();
            super::roster_within_quota(&tx, &cfg, &[1], "alice", || {
                tx.execute_batch("DELETE FROM items; INSERT INTO items(vault_id, id, blob, counter) SELECT vault_id, id, blob, 1 FROM staged; DELETE FROM staged;")
                    .map_err(super::db_err)?;
                tx.execute("INSERT INTO items(vault_id, id, blob, counter) VALUES (x'01', x'02', zeroblob(?), 1)", [extra]).map_err(super::db_err)
            })
        };
        assert_eq!(run(&mut db, 10).unwrap_err(), super::FULL);
        assert!(run(&mut db, 0).is_ok(), "a re-seal that takes no more room");
    }

    /// A pull page's items come in id order without a sort, and from the index
    /// alone (no blob is read but the ones sent); a reviewer measured the sorting
    /// plan at half a second a page, under the lock every request takes.
    #[test]
    fn item_pages_neither_sort_nor_read_blobs() {
        let db = super::open_db(":memory:").unwrap();
        let plan = |sql: &str, p: &[&dyn rusqlite::ToSql]| -> String {
            let mut st = db.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            st.query_map(p, |r| r.get::<_, String>(3)).unwrap().map(Result::unwrap).collect::<Vec<_>>().join("; ")
        };
        let page = plan(super::ITEM_PAGE, &[&vec![1u8], &0, &Vec::<u8>::new()]);
        assert!(page.contains("COVERING INDEX items_page") && !page.contains("TEMP B-TREE"), "{page}");
        let blob = plan(super::ITEM_BLOB, &[&vec![1u8], &vec![1u8]]);
        assert!(blob.contains("(vault_id=? AND id=?)"), "{blob}");
    }

    /// A server on a free port with `cfg`, alice signed up and in on it (the first account), and a client that hands back any status.
    fn alice(cfg: super::Config) -> (String, String, plaintext_core::identity::Keyring, ureq::Agent, tokio::runtime::Runtime) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let l = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        rt.spawn(super::serve(l, super::open_db(":memory:").unwrap(), cfg));
        // No pooled connections (one the server has closed meanwhile would fail a request) and a timeout, so nothing hangs.
        let web: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_idle_connections(0)
            .timeout_global(Some(std::time::Duration::from_secs(30)))
            .build()
            .into();
        let (sk, s) = plaintext_core::signup("alice", "pw", None).unwrap();
        assert_eq!(web.post(format!("{url}/v1/signup")).header("content-type", "application/json").send(serde_json::to_vec(&s.request).unwrap().as_slice()).unwrap().status(), 201);
        let login = plaintext_core::login_request(&plaintext_core::crypto::derive("pw", &sk), super::now_ms(), "test", &plaintext_core::crypto::server_host(&url));
        let mut r = web.post(format!("{url}/v1/login")).header("content-type", "application/json").send(serde_json::to_vec(&login).unwrap().as_slice()).unwrap();
        let token = serde_json::from_str::<serde_json::Value>(&r.body_mut().read_to_string().unwrap()).unwrap()["token"].as_str().unwrap().to_owned();
        (url, token, s.keyring, web, rt)
    }

    fn call(web: &ureq::Agent, method: &str, url: &str, token: &str, body: serde_json::Value) -> (u16, serde_json::Value) {
        let req = ureq::http::Request::builder().method(method).uri(url).header("authorization", format!("Bearer {token}"));
        let mut r = match body {
            serde_json::Value::Null => web.run(req.body(()).unwrap()),
            body => web.run(req.header("content-type", "application/json").body(serde_json::to_vec(&body).unwrap()).unwrap()),
        }
        .unwrap();
        (r.status().as_u16(), serde_json::from_str(&r.body_mut().read_to_string().unwrap()).unwrap_or_default())
    }

    /// What a keyring holds past FREE_KEYRING counts against the quota, and growing it then needs
    /// room; up to it, it's stored on a full account, as before keyrings counted.
    #[test]
    fn big_keyrings_count_against_the_quota() {
        let (url, token, _, web, _rt) = alice(super::Config { quota: Some(100 << 10), ..Default::default() });
        let usage = || call(&web, "GET", &format!("{url}/v1/account"), &token, serde_json::Value::Null).1["usage"].as_u64().unwrap();
        let put = |n: usize, counter: u64| call(&web, "PUT", &format!("{url}/v1/account/keyring"), &token, serde_json::json!({ "expected_counter": counter, "keyring": plaintext_core::api::B64(vec![7; n]) })).0;
        let before = usage();
        assert_eq!(put(super::FREE_KEYRING, 0), 204);
        assert_eq!(usage(), before);
        assert_eq!(put(super::FREE_KEYRING + 50_000, 1), 204);
        assert_eq!(usage(), before + 50_000);
        assert_eq!(put(super::FREE_KEYRING + 150_000, 2), 507, "past the quota");
        assert_eq!(put(super::FREE_KEYRING + 10, 2), 204, "smaller");
        assert_eq!(usage(), before + 10);
    }

    /// Only a person's own keyring has the free allowance: their agents' accounts count in full, so making an agent
    /// or an agent's keyring growing needs room in the person's account.
    #[test]
    fn agents_count_against_their_owner() {
        let (url, token, mut keyring, web, _rt) = alice(super::Config { quota: Some(100 << 10), ..Default::default() });
        let usage = || call(&web, "GET", &format!("{url}/v1/account"), &token, serde_json::Value::Null).1["usage"].as_u64().unwrap();
        let put = |token: &str, n: usize, counter: u64| call(&web, "PUT", &format!("{url}/v1/account/keyring"), token, serde_json::json!({ "expected_counter": counter, "keyring": plaintext_core::api::B64(vec![7; n]) })).0;
        let agent = |keyring: &mut plaintext_core::identity::Keyring, name: &str| {
            let (key, a) = plaintext_core::create_agent(keyring, name).unwrap();
            (key, call(&web, "POST", &format!("{url}/v1/agents"), &token, serde_json::to_value(&a.request).unwrap()).0)
        };
        assert_eq!(put(&token, super::FREE_KEYRING, 0), 204, "hers is free up to the allowance");
        let before = usage();
        let (key, made) = agent(&mut keyring, "alice-a");
        assert_eq!(made, 201);
        let account = usage() - before;
        assert!(account > 1000, "its keyring, identity and sealed key count: {account}");
        let login = plaintext_core::login_request(&plaintext_core::crypto::derive_agent(&key), super::now_ms(), "t", &plaintext_core::crypto::server_host(&url));
        let (status, body) = call(&web, "POST", &format!("{url}/v1/login"), "", serde_json::to_value(&login).unwrap());
        assert_eq!(status, 200);
        let agent_token = body["token"].as_str().unwrap().to_owned();
        assert_eq!(put(&agent_token, 50_000, 0), 204, "within her quota");
        assert!(usage() > before + 50_000);
        assert_eq!(put(&agent_token, 150_000, 1), 507, "past her quota, an agent's keyring grows no more");
        assert_eq!(put(&agent_token, 40_000, 1), 204, "smaller");
        // Full, she makes no more agents.
        let room = (100 << 10) - usage() as usize;
        assert_eq!(put(&token, super::FREE_KEYRING + room - 100, 1), 204);
        assert_eq!(agent(&mut keyring, "alice-b").1, 507);
    }

    /// A request waits for room for its body: in the person's share first, so one person waiting holds up nobody
    /// else, then in the server's total.
    #[tokio::test]
    async fn large_bodies_wait_for_room() {
        let gate = super::Gate::new(4, 2);
        async fn pending(f: impl std::future::Future<Output = super::Held>) -> bool {
            tokio::time::timeout(std::time::Duration::from_millis(50), f).await.is_err()
        }
        let a = gate.admit("alice", 2048).await;
        assert!(pending(gate.admit("alice", 1)).await, "alice's share is taken");
        let b = gate.admit("bob", 100 << 20).await;
        assert!(pending(gate.admit("carol", 1)).await, "the total is taken; a body counts as at most a share");
        drop(a);
        let _c = gate.admit("carol", 1).await;
        let _a = gate.admit("alice", 1024).await;
        let held = b.clone();
        drop(b);
        assert!(pending(gate.admit("bob", 1)).await, "held until every copy goes");
        drop(held);
        let _b = gate.admit("bob", 1).await;
    }

    /// A body that falls behind, or stops coming, fails about half a minute after it does, which ends its request and
    /// gives its room back, even after it came fast at first.
    #[tokio::test(start_paused = true)]
    async fn a_stalled_body_fails() {
        struct Stalls(Option<axum::body::Bytes>);
        impl axum::body::HttpBody for Stalls {
            type Data = axum::body::Bytes;
            type Error = axum::Error;
            fn poll_frame(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
                match self.get_mut().0.take() {
                    Some(b) => std::task::Poll::Ready(Some(Ok(http_body::Frame::data(b)))),
                    None => std::task::Poll::Pending,
                }
            }
        }
        for first in [None, Some(axum::body::Bytes::from(vec![0; 8 << 20]))] {
            let start = tokio::time::Instant::now();
            let body = axum::body::Body::new(super::Timed::new(axum::body::Body::new(Stalls(first))));
            assert!(axum::body::to_bytes(body, 64 << 20).await.is_err());
            assert_eq!(start.elapsed().as_secs(), 30, "half a minute after it stops, not when 8 MiB would be due (8.5 min)");
        }
        let start = tokio::time::Instant::now();
        assert!(super::body_deadline(start, 64 << 20) < start + std::time::Duration::from_secs(70 * 60), "a 64 MiB file gets under 70 minutes");
    }


    /// A database from before `members.contents` gets each member's level from the vault's current roster.
    #[test]
    fn contents_migration() {
        use plaintext_core::api::{B64, Changes, Contents, Hex, Member, Policy, Role, Roster, Signed};
        let path = super::testdir::dir().join(format!("plaintext-contents-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let old = rusqlite::Connection::open(&path).unwrap();
        old.execute_batch(include_str!("schema.sql")).unwrap();
        let member = |name: &str, contents: Option<Contents>| Member {
            username: name.into(),
            sign_pk: B64(vec![]),
            enc_pk: B64(vec![]),
            kem_pk: B64(vec![]),
            role: Role::Reader,
            expires: None,
            policy: contents.map(|contents| Policy { contents, changes: Changes::None, tags: vec![], ask: false, compare: false }),
        };
        let roster = |version: u64, bot: Contents| {
            let r = Roster { vault_id: Hex([1; 16]), version, prev: B64(vec![]), epoch: 0, key_check: B64(vec![]), members: vec![member("alice", None), member("alice-bot", Some(bot))] };
            serde_json::to_string(&Signed { body: B64(serde_json::to_vec(&r).unwrap()), signer: "alice".into(), sig: B64(vec![]) }).unwrap()
        };
        old.execute("INSERT INTO vaults(id, counter, epoch, roster_version) VALUES (x'01', 0, 0, 1), (x'02', 0, 0, 0)", []).unwrap();
        for (v, version, signed) in [(1u8, 0, roster(0, Contents::See)), (1, 1, roster(1, Contents::Use)), (2, 0, r#"{"body":"","signer":"x","sig":""}"#.into())] {
            old.execute("INSERT INTO rosters(vault_id, version, signed) VALUES (?, ?, ?)", rusqlite::params![vec![v], version, signed]).unwrap();
        }
        old.execute_batch("INSERT INTO members(vault_id, username, role) VALUES (x'01', 'alice', 'owner'), (x'01', 'alice-bot', 'reader'), (x'02', 'x-bot', 'reader')")
            .unwrap();
        drop(old);
        for _ in 0..2 {
            let db = super::open_db(path.to_str().unwrap()).unwrap();
            let rows: Vec<(String, Option<String>)> =
                db.prepare("SELECT username, contents FROM members ORDER BY username").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
            let rows: Vec<_> = rows.iter().map(|(u, c)| (u.as_str(), c.as_deref())).collect();
            assert_eq!(rows, [("alice", Some("see")), ("alice-bot", Some("use")), ("x-bot", Some("names"))], "the current roster's; an unreadable one gives the least");
            let unknown: i64 = db.query_row("SELECT COUNT(*) FROM vaults WHERE someone_left = 1", [], |r| r.get(0)).unwrap();
            assert_eq!(unknown, 2, "until a pull finds nobody gone, whether anyone left is unknown");
        }
        let _ = std::fs::remove_file(&path);
    }

    /// Agents, open invites and failed purchase checks are limited per person or address.
    #[test]
    fn agents_invites_and_purchase_checks_have_limits() {
        let (url, token, mut keyring, web, _rt) = alice(super::Config { open_signup: true, ..Default::default() });
        for i in 0..super::MAX_AGENTS {
            let (_, a) = plaintext_core::create_agent(&mut keyring, &format!("alice-a{i}")).unwrap();
            assert_eq!(call(&web, "POST", &format!("{url}/v1/agents"), &token, serde_json::to_value(&a.request).unwrap()).0, 201);
        }
        let (_, more) = plaintext_core::create_agent(&mut keyring, "alice-more").unwrap();
        let more = serde_json::to_value(&more.request).unwrap();
        assert_eq!(call(&web, "POST", &format!("{url}/v1/agents"), &token, more.clone()).0, 409);
        let usage = || call(&web, "GET", &format!("{url}/v1/account"), &token, serde_json::Value::Null).1["usage"].as_u64().unwrap();
        assert!(usage() > 100 * 10_000, "agents' accounts count in full");
        assert_eq!(call(&web, "POST", &format!("{url}/v1/users/alice-a0/disable"), &token, serde_json::Value::Null).0, 204);
        assert_eq!(call(&web, "POST", &format!("{url}/v1/agents"), &token, more).0, 201, "a disabled agent frees its place");

        let invite = || call(&web, "POST", &format!("{url}/v1/invites"), &token, serde_json::json!({ "id": hex::encode(plaintext_core::crypto::random::<16>()) })).0;
        for _ in 0..super::MAX_OPEN_INVITES {
            assert_eq!(invite(), 201);
        }
        assert_eq!(invite(), 409);

        // Without Play billing every check fails (404), as a made-up purchase would.
        let play = || call(&web, "POST", &format!("{url}/v1/billing/play"), &token, serde_json::json!({ "token": "x" })).0;
        for _ in 0..super::store::FAILED_PURCHASES_PER_HOUR {
            assert_eq!(play(), 404);
        }
        assert_eq!(play(), 429);
        // A real purchase refused for another account (403, 409) or Google being down doesn't count.
        for (code, counts) in [(400, true), (404, true), (403, false), (409, false), (502, false)] {
            let e = Err((axum::http::StatusCode::from_u16(code).unwrap(), ""));
            assert_eq!(super::store::failed_check(&e), counts, "{code}");
        }
        assert!(!super::store::failed_check(&Ok(())));
        let r = web.get(format!("{url}/health")).call().unwrap();
        assert_eq!(r.headers()["x-content-type-options"], "nosniff");
    }

    /// A failed Checkout Session is remembered for a few minutes; a link is reused.
    #[test]
    fn a_failed_checkout_is_remembered_briefly() {
        let cfg = super::Config {
            stripe_key: Some("rk_test".into()),
            stripe_prices: vec!["price_x".into()],
            stripe_success: Some("https://example.org/thanks".into()),
            // Nothing listens there.
            stripe_api: Some("http://127.0.0.1:9".into()),
            ..Default::default()
        };
        let key = ("cache-test-a".to_string(), None);
        assert_eq!(super::checkout_session(&cfg, &key.0, None, None), None);
        let (url, exp) = super::lock(&super::SESSIONS)[&key].clone();
        assert!(url.is_empty() && exp > super::now() && exp <= super::now() + super::CHECKOUT_RETRY);
        let live = ("https://checkout.stripe.com/c/pay/x".to_string(), super::now() + 23 * 3600);
        let raced = ("cache-test-b".to_string(), None);
        super::lock(&super::SESSIONS).insert(raced.clone(), live.clone());
        assert_eq!(super::checkout_session(&cfg, &raced.0, None, None).as_deref(), Some(live.0.as_str()));
    }

    /// Unused invites go once they expire; used ones stay for the directory.
    #[test]
    fn cleanup_drops_expired_child_vaults_and_children_without_one() {
        use rusqlite::params;
        let db = super::open_db(":memory:").unwrap();
        let t = super::now();
        let account = |id: u8, name: &str, parent: Option<&str>, created: u64| {
            db.execute(
                "INSERT INTO accounts(id, username, kind, owner, identity, auth_key, account_key, keyring, created, parent) VALUES(?, ?, 'agent', 'alice', '', x'', x'', x'', ?, ?)",
                params![vec![id], name, created, parent],
            )
            .unwrap();
        };
        account(1, "t3", None, t);
        account(2, "t3.old", Some("t3"), t);
        account(3, "t3.live", Some("t3"), t);
        account(4, "t3.lost", Some("t3"), t - 2 * super::CHILD_GRACE);
        account(5, "t3.new", Some("t3"), t);
        db.execute("INSERT INTO sessions(token_hash, account_id, device, created, expires) VALUES(x'aa', x'02', 'ci', ?1, ?2)", params![t, t + 3600]).unwrap();
        for (id, child, until) in [(10u8, "t3.old", t - 1), (11, "t3.live", t + 3600)] {
            db.execute("INSERT INTO vaults(id, counter, epoch, roster_version, creator, parent, child) VALUES(?, 0, 0, 0, 'alice', 't3', ?)", params![vec![id], child]).unwrap();
            for (m, role, exp) in [("t3", "owner", None), ("alice", "owner", None), (child, "reader", Some(until))] {
                db.execute("INSERT INTO members(vault_id, username, role, expires) VALUES(?,?,?,?)", params![vec![id], m, role, exp]).unwrap();
            }
        }
        db.execute_batch(
            "INSERT INTO visit_counts VALUES(date('now', '-91 days'), 'view', 'kept', '/', '', 'desktop', '', 1);
             INSERT INTO visit_counts VALUES(date('now', '-92 days'), 'view', 'gone', '/', '', 'desktop', '', 1);",
        )
        .unwrap();
        super::cleanup(&db).unwrap();
        let names = |sql: &str| -> Vec<String> { db.prepare(sql).unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect() };
        assert_eq!(names("SELECT child FROM vaults"), ["t3.live"], "the expired child's vault is gone");
        assert_eq!(names("SELECT source FROM visit_counts"), ["kept"], "visits past the stats' 90 days go");
        assert_eq!(names("SELECT username FROM accounts WHERE disabled = 1 ORDER BY username"), ["t3.lost", "t3.old"], "and so is the child, as is one that never got a vault");
        assert!(names("SELECT hex(token_hash) FROM sessions").is_empty());
    }

    #[test]
    fn cleanup_drops_expired_unused_invites() {
        let db = super::open_db(":memory:").unwrap();
        db.execute_batch("INSERT INTO invites(id, created_by, expires, used) VALUES (x'01', 'a', 0, 0), (x'02', 'a', 0, 1), (x'03', 'a', 9999999999, 0)").unwrap();
        super::cleanup(&db).unwrap();
        let left: Vec<String> = db.prepare("SELECT hex(id) FROM invites ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(left, ["02", "03"]);
    }

    /// A deleted file's hold ends after its week; an object it kept is queued for the bucket then, not before.
    #[test]
    fn cleanup_ends_file_holds() {
        let db = super::open_db(":memory:").unwrap();
        db.execute_batch(
            "INSERT INTO vaults(id, counter, epoch, roster_version, creator) VALUES(x'01', 0, 0, 0, 'alice');
             INSERT INTO held_files(vault_id, id, blob, size, object, until) VALUES (x'01', x'01', x'', 5, 'o1', 0), (x'01', x'02', x'', 5, 'o2', 9999999999);",
        )
        .unwrap();
        assert_eq!(super::usage(&db, Some("alice")).unwrap(), 10, "held files count");
        super::cleanup(&db).unwrap();
        let left: Vec<String> = db.prepare("SELECT object FROM held_files UNION ALL SELECT object FROM gone_objects").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(left, ["o2", "o1"]);
    }

    /// Every storage sum looks an account's agents up by index: without it, each account
    /// fetch read the whole accounts table twice (a third of the sign-ins a second at 4k accounts).
    #[test]
    fn usage_never_scans_accounts() {
        let db = super::open_db(":memory:").unwrap();
        let mut st = db.prepare(&format!("EXPLAIN QUERY PLAN {}", super::usage_sql())).unwrap();
        let plan = st.query_map(["alice"], |r| r.get::<_, String>(3)).unwrap().map(Result::unwrap).collect::<Vec<_>>().join("; ");
        assert!(plan.contains("accounts_owner") && !plan.contains("SCAN accounts"), "{plan}");
    }

    /// Over the quota, a roster change goes through only if it takes access away.
    #[test]
    fn narrowing_roster_changes() {
        use plaintext_core::api::{B64, Hex, Member, Role, Roster};
        let m = |name: &str, role, expires| Member { username: name.into(), sign_pk: B64::default(), enc_pk: B64::default(), kem_pk: B64::default(), role, expires, policy: None };
        let r = |members| Roster { vault_id: Hex([0; 16]), version: 0, prev: B64::default(), epoch: 0, key_check: B64::default(), members };
        let prev = r(vec![m("alice", Role::Owner, None), m("bob", Role::Writer, Some(100)), m("carol", Role::Reader, None)]);
        let narrows = |members| super::narrows(&prev, &r(members));
        assert!(narrows(vec![m("alice", Role::Owner, None), m("bob", Role::Writer, Some(100))]), "a removal");
        assert!(narrows(vec![m("alice", Role::Owner, None), m("bob", Role::Reader, Some(50)), m("carol", Role::Reader, Some(9))]), "a demotion, expiries brought forward");
        assert!(!narrows(prev.members.clone()), "no change");
        assert!(!narrows(vec![m("alice", Role::Owner, None), m("bob", Role::Reader, None), m("carol", Role::Reader, None)]), "a demotion that drops an expiry");
        assert!(!narrows(vec![m("alice", Role::Owner, None), m("bob", Role::Reader, Some(101)), m("carol", Role::Reader, None)]), "or extends one");
        assert!(!narrows(vec![m("alice", Role::Owner, None), m("bob", Role::Writer, Some(100)), m("carol", Role::Writer, None)]), "a promotion");
        assert!(!narrows(vec![m("alice", Role::Owner, None), m("bob", Role::Reader, Some(100)), m("dave", Role::Reader, None)]), "someone new");
    }

    /// One account's sessions stop at `MAX_SESSIONS`: the next sign-in ends the oldest.
    #[test]
    fn sessions_are_capped_per_account() {
        let db = super::open_db(":memory:").unwrap();
        db.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        let first = super::new_session(&db, &[1], "laptop", 1000, None).unwrap();
        super::new_session(&db, &[2], "other", 1000, None).unwrap();
        for _ in 0..super::MAX_SESSIONS {
            super::new_session(&db, &[1], "laptop", 1000, None).unwrap();
        }
        let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM sessions WHERE account_id = x'01'"), super::MAX_SESSIONS);
        assert_eq!(count("SELECT COUNT(*) FROM sessions WHERE account_id = x'02'"), 1);
        let gone: i64 = db.query_row("SELECT COUNT(*) FROM sessions WHERE token_hash = ?", [&super::sha256(first.as_bytes())[..]], |r| r.get(0)).unwrap();
        assert_eq!(gone, 0);
    }

    /// A vault's audit log is kept for good, and an agent reading again and again adds a row a minute.
    #[test]
    fn audit_keeps_everything() {
        let db = super::open_db(":memory:").unwrap();
        db.execute("INSERT INTO vaults(id, counter, epoch, roster_version) VALUES (x'01', 0, 0, 0)", []).unwrap();
        for i in 0..1105 {
            super::audit_log(&db, &[1], "alice", &format!("write {i}")).unwrap();
        }
        let n: i64 = db.query_row("SELECT COUNT(*) FROM audit", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1105);
        assert!(!super::read_logged(&db, &[1], "bot").unwrap());
        super::audit_log(&db, &[1], "bot", "read").unwrap();
        assert!(super::read_logged(&db, &[1], "bot").unwrap());
        // Its own report doesn't break that, nor stand in for a read; someone else's entry does.
        super::audit_log(&db, &[1], "bot", "use cli:get").unwrap();
        assert!(super::read_logged(&db, &[1], "bot").unwrap());
        assert!(!super::read_logged(&db, &[1], "bot2").unwrap());
        super::audit_log(&db, &[1], "alice", "write 1 items, delete 0").unwrap();
        assert!(!super::read_logged(&db, &[1], "bot").unwrap());
    }

    /// A database from before `vaults.creator`, `sessions.expires`, `messages.sender`,
    /// `manifests.sealed`, `rosters.counted` and `billing.subscription` gets them; its manifests and rosters
    /// count only while they're the latest. The creator is filled from roster
    /// v0's signer while they're still a current member (else an enabled owner), and opening it again changes nothing.
    #[test]
    fn creator_migration() {
        let path = super::testdir::dir().join(format!("plaintext-migrate-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let old = rusqlite::Connection::open(&path).unwrap();
        old.execute_batch(include_str!("schema.sql")).unwrap();
        old.execute_batch(
            r#"INSERT INTO vaults(id, counter, epoch, roster_version) VALUES (x'01', 1, 0, 1), (x'02', 1, 0, 1);
               INSERT INTO rosters(vault_id, version, signed) VALUES (x'01', 0, '{"body":"","signer":"alice","sig":""}'),
                                                                    (x'01', 1, '{"body":"","signer":"bob","sig":""}'),
                                                                    (x'02', 0, '{"body":"","signer":"alice","sig":""}');
               INSERT INTO members(vault_id, username, role) VALUES (x'01', 'alice', 'writer'), (x'01', 'bob', 'owner'),
                                                                    (x'02', 'aaron', 'owner'), (x'02', 'bob', 'writer'), (x'02', 'carol', 'owner');
               INSERT INTO accounts(id, username, kind, identity, auth_key, account_key, keyring, disabled, created)
                 VALUES (x'a1', 'alice', 'human', '', x'', x'', x'', 0, 0), (x'a2', 'aaron', 'human', '', x'', x'', x'', 1, 0),
                        (x'b1', 'bob', 'human', '', x'', x'', x'', 0, 0), (x'c1', 'carol', 'human', '', x'', x'', x'', 0, 0);
               INSERT INTO accounts(id, username, kind, owner, identity, auth_key, account_key, keyring, created)
                 VALUES (x'a3', 'aaron-ci', 'agent', 'aaron', '', x'', x'', x'', 0);
               INSERT INTO sessions(token_hash, account_id, device, created) VALUES (x'01', x'b1', 'phone', 0);
               INSERT INTO messages(id, to_user, signed, created) VALUES (x'01', 'bob', '{"body":"","signer":"carol","sig":""}', 0);
               INSERT INTO manifests(vault_id, counter, signed) VALUES (x'01', 0, printf('%.1000c', 'x')), (x'01', 1, '0123456789');"#,
        )
        .unwrap();
        drop(old);
        for _ in 0..2 {
            let db = super::open_db(path.to_str().unwrap()).unwrap();
            let creators: Vec<String> =
                db.prepare("SELECT creator FROM vaults ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            assert_eq!(creators, ["alice", "carol"], "alice was removed from the second vault, aaron is disabled");
            let expires: u64 = db.query_row("SELECT expires FROM sessions", [], |r| r.get(0)).unwrap();
            assert!(expires > super::now() + super::SESSION_TTL - 60, "old sessions get a full term");
            let sender: String = db.query_row("SELECT sender FROM messages", [], |r| r.get(0)).unwrap();
            assert_eq!(sender, "carol");
            let disabled: bool = db.query_row("SELECT disabled FROM accounts WHERE username = 'aaron-ci'", [], |r| r.get(0)).unwrap();
            assert!(disabled, "a disabled person's agent");
            let (old, rosters): (i64, u64) = db
                .query_row("SELECT COUNT(*), (SELECT octet_length(signed) FROM rosters WHERE vault_id = x'01' AND version = 1) FROM manifests WHERE sealed IS NULL", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            assert_eq!(old, 2);
            assert_eq!(super::usage(&db, Some("alice")).unwrap(), rosters + 10, "the latest roster and manifest only");
            assert!(super::has_col(&db, "billing", "subscription").unwrap());
            assert!(super::has_col(&db, "billing", "created").unwrap());
        }
        let _ = std::fs::remove_file(&path);
    }

    /// A database from before `accounts.direct_keys` and `pending_logins.ip` gets them, with
    /// the page allowed and the address unknown.
    #[test]
    fn signin_key_columns_migration() {
        let path = super::testdir::dir().join(format!("plaintext-migrate-keys-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let old = super::open_db(path.to_str().unwrap()).unwrap();
        old.execute_batch(
            "INSERT INTO accounts(id, username, kind, identity, auth_key, account_key, keyring, created) VALUES (x'a1', 'alice', 'human', '', x'', x'', x'', 0);
             INSERT INTO pending_logins(pending_hash, challenge, account_id, device, ttl, expires) VALUES (x'01', x'02', x'a1', 'phone', 60, 0);
             ALTER TABLE accounts DROP COLUMN direct_keys;
             ALTER TABLE pending_logins DROP COLUMN ip;",
        )
        .unwrap();
        drop(old);
        for _ in 0..2 {
            let db = super::open_db(path.to_str().unwrap()).unwrap();
            let got: (bool, String) = db.query_row("SELECT direct_keys, (SELECT ip FROM pending_logins) FROM accounts", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            assert_eq!(got, (false, String::new()));
        }
        let _ = std::fs::remove_file(&path);
    }

    /// What Stripe knows an account by: kept (in databases from before it too), or none at all, and
    /// found in Stripe's events wherever they name an account.
    #[test]
    fn stripe_refs() {
        let path = super::testdir::dir().join(format!("plaintext-stripe-refs-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let old = super::open_db(path.to_str().unwrap()).unwrap();
        old.execute_batch(
            "INSERT INTO accounts(id, username, kind, identity, auth_key, account_key, keyring, created) VALUES (x'a1', 'alice', 'human', '', x'', x'', x'', 0), (x'b1', 'bob', 'human', '', x'', x'', x'', 0);
             DROP INDEX accounts_stripe_ref; ALTER TABLE accounts DROP COLUMN stripe_ref;",
        )
        .unwrap();
        drop(old);
        let db = super::open_db(path.to_str().unwrap()).unwrap();
        // The write itself goes through, and only its commit fails (as on a full disk).
        db.execute_batch(
            "PRAGMA foreign_keys = ON; CREATE TABLE no(id REFERENCES accounts(id) DEFERRABLE INITIALLY DEFERRED);
             CREATE TRIGGER no_commit AFTER UPDATE ON accounts BEGIN INSERT INTO no VALUES (x'00'); END;",
        )
        .unwrap();
        assert_eq!(super::stripe_ref(&db, &[0xa1]), None, "one that can't be kept isn't given out");
        db.execute_batch("DROP TRIGGER no_commit; DROP TABLE no;").unwrap();
        let (a, b) = (super::stripe_ref(&db, &[0xa1]).unwrap(), super::stripe_ref(&db, &[0xb1]).unwrap());
        assert!(a.len() == 32 && a != b);
        drop(db);
        let db = super::open_db(path.to_str().unwrap()).unwrap();
        assert_eq!(super::stripe_ref(&db, &[0xa1]), Some(a.clone()));
        assert_eq!(super::stripe_ref(&db, &[0xc1]), None, "no such account");
        let event = |alice: &str, bob: &str| {
            serde_json::json!({ "client_reference_id": alice, "metadata": { "account": alice, "buyer": bob }, "subscription_details": { "metadata": { "buyer": bob } },
                "parent": { "subscription_details": { "metadata": { "buyer": bob, "team": "cc" } } } })
        };
        let named = |mut o: serde_json::Value| {
            super::stripe_accounts(&db, &mut o).unwrap();
            o
        };
        assert_eq!(named(event(&a, &b)), event("a1", "b1"));
        assert_eq!(named(event("a1", "b1")), event("a1", "b1"), "the ids older servers gave Stripe");
        assert_eq!(named(event("team_cc", "?")), event("team_cc", "?"));
        db.execute("DELETE FROM accounts WHERE id = x'a1'", []).unwrap();
        assert_eq!(named(event(&a, &b)), event(&a, "b1"), "a deleted account's names nobody");
        let _ = std::fs::remove_file(&path);
    }

    /// Links from before the creators' lists get the columns and keep working.
    #[test]
    fn link_columns_migration() {
        let path = super::testdir::dir().join(format!("plaintext-migrate-links-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let old = super::open_db(path.to_str().unwrap()).unwrap();
        old.execute_batch(
            "DROP INDEX links_list; ALTER TABLE links DROP COLUMN created; ALTER TABLE links DROP COLUMN note;
             INSERT INTO links(id, creator, blob, expires, views_left) VALUES (x'01', 'alice', x'02', 9, 3);",
        )
        .unwrap();
        drop(old);
        for _ in 0..2 {
            let db = super::open_db(path.to_str().unwrap()).unwrap();
            let got: (i64, Option<i64>, Option<Vec<u8>>) = db.query_row("SELECT views_left, created, note FROM links", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
            assert_eq!(got, (3, None, None));
            // Listing them reads the index alone and sorts nothing.
            let plan: Vec<String> = db.prepare(&format!("EXPLAIN QUERY PLAN {}", super::LIST_LINKS)).unwrap().query_map(["alice", "0"], |r| r.get(3)).unwrap().map(|r| r.unwrap()).collect();
            assert!(plan.len() == 1 && plan[0].contains("COVERING INDEX links_list"), "{plan:?}");
        }
        let _ = std::fs::remove_file(&path);
    }

    /// An existing database gets `held_files` and every account's keyring kept as it was, once: a later open keeps
    /// what was kept since.
    #[test]
    fn keyring_prev_migration() {
        let path = super::testdir::dir().join(format!("plaintext-migrate-prev-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let old = super::open_db(path.to_str().unwrap()).unwrap();
        old.execute_batch(
            "INSERT INTO accounts(id, username, kind, identity, auth_key, account_key, keyring, created) VALUES (x'a1', 'alice', 'human', '', x'', x'', x'0102', 0);
             DROP TABLE held_files;
             ALTER TABLE accounts DROP COLUMN keyring_prev;
             ALTER TABLE accounts DROP COLUMN keyring_by;",
        )
        .unwrap();
        drop(old);
        let db = super::open_db(path.to_str().unwrap()).unwrap();
        let kept: Vec<u8> = db.query_row("SELECT keyring_prev FROM accounts", [], |r| r.get(0)).unwrap();
        assert_eq!(kept, [1, 2]);
        db.execute_batch("UPDATE accounts SET keyring_prev = x'03'; SELECT COUNT(*) FROM held_files;").unwrap();
        drop(db);
        let db = super::open_db(path.to_str().unwrap()).unwrap();
        let kept: Vec<u8> = db.query_row("SELECT keyring_prev FROM accounts", [], |r| r.get(0)).unwrap();
        assert_eq!(kept, [3]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn https_urls() {
        for u in ["https://a", "http://a, https://b", " HTTPS://a/"] {
            assert!(super::https_url(u), "{u}");
        }
        for u in ["http://a", "vault.example.com", "", "https:/a", "a,http://b"] {
            assert!(!super::https_url(u), "{u}");
        }
    }

    #[test]
    fn loopback_hosts() {
        for h in ["localhost", "localhost:8080", "127.0.0.1", "127.0.0.1:1", "[::1]", "[::1]:8080"] {
            assert!(super::loopback(h), "{h}");
        }
        let not = ["localhost.evil.example", "localhost:x@evil.example", "127.0.0.1@evil.example", "127.0.0.1:1@evil.example"];
        for h in not.into_iter().chain(["[::1]@evil.example", "[::1]:80x", "localhost:", "[::ffff:127.0.0.1]", "evil.example", "[::1"]) {
            assert!(!super::loopback(h), "{h}");
        }
    }

    #[test]
    fn key_answer_origins() {
        let hosts = ["vault.example.com".to_string(), "192.168.1.5:8080".to_string(), "localhost:8080".to_string()];
        let ok = ["https://vault.example.com", "https://vault.example.com:443", "http://192.168.1.5:8080", "http://localhost:8080", "chrome-extension://abc", "moz-extension://1-2"];
        for o in ok {
            assert!(super::origin_ok(&hosts, o), "{o}");
        }
        let not = ["http://vault.example.com", "ftp://vault.example.com", "https://192.168.1.5:8081", "https://evil.example", "vault.example.com", "wss://vault.example.com"];
        for o in not {
            assert!(!super::origin_ok(&hosts, o), "{o}");
        }
    }

    /// A full rate-limit table refuses new signups but never logins.
    #[test]
    fn full_limiter_still_lets_logins_through() {
        let l = super::Limiter::new(|| 0);
        for i in 0..super::LIMITER_KEYS as u32 {
            assert!(l.take((std::net::Ipv4Addr::from(i).into(), super::Limit::Signup), 1));
        }
        let new = std::net::IpAddr::from([255, 255, 255, 255]);
        assert!(!l.take((new, super::Limit::Signup), 1));
        assert!(!l.take((new, super::Limit::Pairing), 1));
        assert!(l.take((new, super::Limit::Login), 1));
        // Visit steps stop at half the table.
        let l = super::Limiter::new(|| 0);
        for i in 0..super::LIMITER_KEYS as u32 / 2 {
            assert!(l.take((std::net::Ipv4Addr::from(i).into(), super::Limit::Count), 1));
        }
        assert!(!l.take((new, super::Limit::Count), 1));
        assert!(l.take((new, super::Limit::Signup), 1));
    }

    /// The counts last until the limiter's clock reaches the next hour.
    #[test]
    fn limiter_resets_on_the_hour() {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        static NOW: AtomicU64 = AtomicU64::new(7199);
        let l = super::Limiter::new(|| NOW.load(Relaxed));
        let key = (std::net::IpAddr::from([192, 0, 2, 1]), super::Limit::Signup);
        assert!(l.take(key, 1));
        assert!(!l.take(key, 1));
        NOW.store(7200, Relaxed);
        assert!(l.take(key, 1));
    }

    #[test]
    fn backup_copy_has_the_same_rows() {
        let dir = super::testdir::dir().join(format!("plaintext-backup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("backup")).unwrap();
        let path = dir.join("plaintext.db");
        let path = path.to_str().unwrap();
        // The writer stays open, so the rows live only in the WAL, as on a running server.
        let db = super::open_db(path).unwrap();
        let rows = |c: &rusqlite::Connection| -> Vec<(Vec<u8>, String)> {
            let mut st = c.prepare("SELECT id, created_by FROM invites ORDER BY id").unwrap();
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
        };
        for i in 0..50u8 {
            db.execute("INSERT INTO invites(id, created_by, expires) VALUES (?1, ?2, 0)", rusqlite::params![vec![i; 16], format!("user{i}")])
                .unwrap();
        }
        assert!(std::fs::metadata(dir.join("plaintext.db-wal")).unwrap().len() > 0);
        // A copy interrupted mid-write leaves a junk temp file behind; the next run must cope.
        std::fs::write(dir.join("backup/plaintext.db.tmp"), b"junk").unwrap();
        let dest = super::backup_copy(path).unwrap();
        assert_eq!(dest, dir.join("backup/plaintext.db"));
        assert!(!dir.join("backup/plaintext.db.tmp").exists());
        let copy = rusqlite::Connection::open(&dest).unwrap();
        let ok: String = copy.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
        assert_eq!(ok, "ok");
        assert_eq!(rows(&copy).len(), 50);
        assert_eq!(rows(&copy), rows(&db));
        drop(copy);

        db.execute("DELETE FROM invites WHERE created_by = 'user7'", []).unwrap();
        super::backup_copy(path).unwrap();
        let copy = rusqlite::Connection::open(&dest).unwrap();
        assert_eq!(rows(&copy).len(), 49);
        assert_eq!(rows(&copy), rows(&db));
        drop((copy, db));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

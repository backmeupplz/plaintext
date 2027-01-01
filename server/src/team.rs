//! Teams (DESIGN "Teams"): one person pays for other people's plans, per seat
//! through Stripe, and chooses who's in it. A team changes who pays, never who can
//! read what. Its money is kept apart from its owner's own plan: team subscriptions
//! live in `teams`, never in `billing`.

use super::*;

/// How long a team's cover lasts after its payments run out, and at most after
/// someone leaves it.
pub(crate) const TEAM_GRACE: u64 = 30 * 86400;
/// Pending invites a team may have at once.
const MAX_INVITES: i64 = 100;
/// Seats one team may buy, far past any real one: Stripe's own limit is higher.
const MAX_SEATS: u32 = 100_000;

/// Stripe customers and their subscriptions, to cancel.
type Subs = Vec<(String, Option<String>)>;
/// A team Checkout Session to make: `team_<id>`, and the seats and buyer (`stripe_ref`) it sells to.
type Sale = (String, (u32, String));

const NO_TEAM: (StatusCode, &str) = (StatusCode::NOT_FOUND, "you're in no team");
const NOT_OWNER: (StatusCode, &str) = (StatusCode::FORBIDDEN, "only the team's owner can do that");

/// Until when team `t` covers member `m`: until its payments run out, then for as long
/// as it covered them, up to `TEAM_GRACE` (from `covered_since`; none if never). So a
/// seat bought just before the team lapses covers its people for about that long, not
/// 30 days each.
fn cover_until() -> String {
    format!("t.until + MIN({TEAM_GRACE}, MAX(t.until - COALESCE(m.covered_since, t.until), 0))")
}

/// The views plan resolution reads (made anew on every start, so changes apply):
/// `team_cover`, the members each team pays for (the owner first, then by when they
/// joined, up to its seats) and until when (`cover_until`); `team_ranked`, every
/// member with the same answer (`covered`, `until`); and `plan_now`/`plan_all`, each
/// account's plan as everything else sees it: its own, or the team's (`team`, the
/// server's quota) when that lasts longer, counting a former member's `team_grace`.
/// An account without a plan keeps none, and an own plan that never lapses wins. A
/// trial gives way to a team while the team covers it, even if the trial lasts
/// longer, and comes back after.
///
/// The same answer two ways: `team_cover` counts the members ahead of each one, cheap
/// for one account and quadratic for a whole team; `team_ranked` ranks a team once,
/// cheap for a whole team (`WHERE team_id = ?` reaches its partition) but ranking
/// every team for one account. So one account's plan is `plan_now`, every
/// account's `plan_all`, and a team's members `team_ranked`.
pub(crate) fn views(c: &Connection) -> rusqlite::Result<()> {
    let plan = |name: &str, cover: &str, join: &str| {
        format!(
            "CREATE VIEW {name} AS
               SELECT account_id,
                 CASE WHEN mine THEN name ELSE 'team' END AS name,
                 CASE WHEN mine THEN quota END AS quota,
                 CASE WHEN mine THEN own ELSE tu END AS until
               FROM (SELECT *, own IS NULL OR (own >= tu AND (name != 'trial' OR tu <= CAST(strftime('%s', 'now') AS INTEGER))) AS mine
                 FROM (SELECT p.account_id, p.name, p.quota, p.until AS own,
                         MAX(COALESCE((SELECT team_grace FROM accounts WHERE id = p.account_id), 0), COALESCE({cover}, 0)) AS tu
                       FROM plans p {join}));"
        )
    };
    // In one transaction, so a server already running on this database never finds them gone.
    let tx = c.unchecked_transaction()?;
    tx.execute_batch(&format!(
        "DROP VIEW IF EXISTS plan_now;
         DROP VIEW IF EXISTS plan_all;
         DROP VIEW IF EXISTS team_cover;
         DROP VIEW IF EXISTS team_ranked;
         CREATE VIEW team_cover AS
           SELECT m.account_id, m.team_id, m.joined, {cover} AS until FROM team_members m JOIN teams t ON t.id = m.team_id
           WHERE t.until > 0 AND (SELECT COUNT(*) FROM team_members o WHERE o.team_id = m.team_id AND o.account_id != m.account_id
             AND (o.account_id = t.owner OR (m.account_id != t.owner AND (o.joined, o.account_id) < (m.joined, m.account_id)))) < t.seats;
         CREATE VIEW team_ranked AS
           SELECT account_id, team_id, joined, covered_since, until, n, paid > 0 AND n <= seats AS covered
           FROM (SELECT m.account_id, m.team_id, m.joined, m.covered_since, t.seats, t.until AS paid, {cover} AS until,
                   ROW_NUMBER() OVER (PARTITION BY m.team_id ORDER BY m.account_id = t.owner DESC, m.joined, m.account_id) AS n
                 FROM team_members m JOIN teams t ON t.id = m.team_id);
         {plan_now}
         {plan_all}",
        cover = cover_until(),
        plan_now = plan("plan_now", "(SELECT until FROM team_cover WHERE account_id = p.account_id)", ""),
        plan_all = plan("plan_all", "c.until", "LEFT JOIN team_ranked c ON c.account_id = p.account_id AND c.covered"),
    ))?;
    tx.commit()
}

/// Whether a team pays for `account` now (not counting its grace once its payments
/// ran out): such an account isn't offered a subscription of its own.
pub(crate) fn pays_for(db: &Connection, account: &[u8]) -> R<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM team_cover c JOIN teams t ON t.id = c.team_id WHERE c.account_id = ? AND t.until > ?)",
        params![account, now()],
        |r| r.get(0),
    )
    .map_err(db_err)
}

struct Row {
    id: Vec<u8>,
    name: String,
    owner: Vec<u8>,
    seats: u32,
    asked: u32,
    until: u64,
    customer: Option<String>,
    subscription: Option<String>,
    buyer: Option<Vec<u8>>,
    sub_made: u64,
}

const ROW: &str = "SELECT t.id, t.name, t.owner, t.seats, t.asked, t.until, t.customer, t.subscription, t.buyer, COALESCE(t.sub_made, 0) FROM teams t";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    Ok(Row {
        id: r.get(0)?,
        name: r.get(1)?,
        owner: r.get(2)?,
        seats: r.get(3)?,
        asked: r.get(4)?,
        until: r.get(5)?,
        customer: r.get(6)?,
        subscription: r.get(7)?,
        buyer: r.get(8)?,
        sub_made: r.get(9)?,
    })
}

/// The team `account` is in.
fn team_of(db: &Connection, account: &[u8]) -> R<Option<Row>> {
    db.query_row(&format!("{ROW} JOIN team_members m ON m.team_id = t.id WHERE m.account_id = ?"), [account], row).optional().map_err(db_err)
}

/// The caller, who must be a person and enabled for teams.
fn person(db: &Connection, cfg: &Config, h: &HeaderMap) -> R<Caller> {
    if !cfg.teams {
        return Err((StatusCode::NOT_FOUND, "this server has no teams"));
    }
    let c = caller(db, h)?;
    if !c.human {
        return Err((StatusCode::FORBIDDEN, "agents use their owner's plan, and are in no team"));
    }
    Ok(c)
}

/// The caller's team, which they must own.
fn owned(db: &Connection, cfg: &Config, h: &HeaderMap) -> R<(Caller, Row)> {
    let c = person(db, cfg, h)?;
    let t = team_of(db, &c.id)?.ok_or(NO_TEAM)?;
    if t.owner != c.id {
        return Err(NOT_OWNER);
    }
    Ok((c, t))
}

/// A team invites people only once it has paid: otherwise anyone could send invites
/// under a name of their choosing for nothing.
fn unpaid(t: &Row) -> R<()> {
    if t.until == 0 {
        return Err((StatusCode::PAYMENT_REQUIRED, "a team invites people once it's paid for"));
    }
    Ok(())
}

fn account_id(db: &Connection, username: &str) -> R<Vec<u8>> {
    db.query_row("SELECT id FROM accounts WHERE username = ? AND kind = 'human' AND disabled = 0", [username], |r| r.get(0))
        .optional()
        .map_err(db_err)?
        .ok_or((StatusCode::NOT_FOUND, "no such person"))
}

/// Notes when each member of `team` got a seat it pays for, while it pays (`team_members.covered_since`),
/// or lost it: a member's grace counts from then. One who loses their seat while staying
/// in it (fewer seats, or a new owner who takes theirs) gets their grace as `grace` gives
/// it. Called after every change to who's in it, who owns it or what it pays for; a
/// seat noted late only shortens a grace.
fn refresh(tx: &Connection, team: &[u8]) -> R<()> {
    tx.execute(
        &format!(
            "UPDATE accounts SET team_grace = MAX(team_grace, (SELECT MIN({}, ?2 + MIN(MAX(?2 - m.covered_since, 0), ?3))
               FROM team_members m JOIN teams t ON t.id = m.team_id WHERE m.account_id = accounts.id))
             WHERE id IN (SELECT account_id FROM team_ranked WHERE team_id = ?1 AND covered_since IS NOT NULL AND NOT covered)",
            cover_until()
        ),
        params![team, now(), TEAM_GRACE],
    )
    .map_err(db_err)?;
    tx.execute(
        "UPDATE team_members SET covered_since = CASE WHEN account_id IN (SELECT account_id FROM team_ranked WHERE team_id = ?1 AND covered) THEN COALESCE(covered_since, CASE WHEN (SELECT until FROM teams WHERE id = ?1) > ?2 THEN ?2 END) END
         WHERE team_id = ?1",
        params![team, now()],
    )
    .map_err(db_err)?;
    Ok(())
}

/// Members of `team` (all of them, or just `who`) keep its cover for as long as it
/// covered them, up to `TEAM_GRACE`, and never past what it would have given them
/// anyway; only members it covers. So people rotated through one seat get no more
/// than twice the time that seat paid for (each one's cover, then as long again).
fn grace(tx: &Connection, team: &[u8], who: Option<&[u8]>) -> R<()> {
    refresh(tx, team)?;
    tx.execute(
        "UPDATE accounts SET team_grace = MAX(team_grace, c.grace)
         FROM (SELECT account_id, MIN(until, ?3 + MIN(MAX(?3 - covered_since, 0), ?4)) AS grace FROM team_ranked
               WHERE team_id = ?1 AND covered AND covered_since IS NOT NULL AND (?2 IS NULL OR account_id = ?2)) c
         WHERE accounts.id = c.account_id",
        params![team, who, now(), TEAM_GRACE],
    )
    .map_err(db_err)?;
    Ok(())
}

/// Stops the subscriptions account `id` bought for teams (`teams.buyer`): it was
/// deleted or disabled, or left the team it pays for. The teams run out with their
/// paid time unless their owners subscribe. Returns them to cancel.
fn unbuy(tx: &Connection, id: &[u8]) -> R<Subs> {
    let bought: Vec<(String, Option<String>)> = tx
        .prepare("SELECT customer, subscription FROM teams WHERE buyer = ? AND customer IS NOT NULL")
        .map_err(db_err)?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    for (_, s) in &bought {
        if let Some(s) = s {
            tx.execute("INSERT OR IGNORE INTO team_gone(subscription) VALUES(?)", [s]).map_err(db_err)?;
        }
    }
    tx.execute("UPDATE teams SET customer = NULL, subscription = NULL, buyer = NULL, sub_made = NULL WHERE buyer = ?", [id]).map_err(db_err)?;
    Ok(bought)
}

/// Deletes `team` (its members get their grace) and returns its Stripe subscription to cancel.
pub(crate) fn delete(tx: &Connection, team: &[u8]) -> R<Option<(String, Option<String>)>> {
    grace(tx, team, None)?;
    let sub: Option<(Option<String>, Option<String>)> =
        tx.query_row("SELECT customer, subscription FROM teams WHERE id = ?", [team], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(db_err)?;
    for sql in [
        "DELETE FROM team_members WHERE team_id = ?",
        "DELETE FROM team_invites WHERE team_id = ?",
        "UPDATE invites SET team = NULL WHERE team = ?",
        "DELETE FROM teams WHERE id = ?",
    ] {
        tx.execute(sql, [team]).map_err(db_err)?;
    }
    let sub = sub.and_then(|(c, s)| Some((c?, s)));
    if let Some((_, Some(s))) = &sub {
        tx.execute("INSERT OR IGNORE INTO team_gone(subscription) VALUES(?)", [s]).map_err(db_err)?;
    }
    Ok(sub)
}

/// Account `id` is being deleted or disabled: the team it owns goes (`delete`), and it leaves any
/// other. A subscription it bought for a team it handed on stops: that team runs out
/// with its paid time, unless its owner subscribes. Returns the subscriptions to
/// cancel once that's committed.
pub(crate) fn erase(tx: &Connection, id: &[u8]) -> R<Subs> {
    let owned: Option<Vec<u8>> = tx.query_row("SELECT id FROM teams WHERE owner = ?", [id], |r| r.get(0)).optional().map_err(db_err)?;
    let mut sub: Subs = match owned {
        Some(t) => delete(tx, &t)?.into_iter().collect(),
        None => vec![],
    };
    sub.extend(unbuy(tx, id)?);
    let other: Option<Vec<u8>> = tx.query_row("SELECT team_id FROM team_members WHERE account_id = ?", [id], |r| r.get(0)).optional().map_err(db_err)?;
    tx.execute("DELETE FROM team_members WHERE account_id = ?", [id]).map_err(db_err)?;
    if let Some(t) = other {
        refresh(tx, &t)?;
    }
    tx.execute("DELETE FROM team_invites WHERE account_id = ?", [id]).map_err(db_err)?;
    Ok(sub)
}

/// A pending team invite for the account signing up with an invite code that names a
/// team, while whoever made the code still owns it (not after they hand it on).
pub(crate) fn invite_on_signup(tx: &Connection, invite: &[u8], account: &[u8]) -> R<()> {
    tx.execute(
        "INSERT OR IGNORE INTO team_invites(team_id, account_id, created) SELECT i.team, ?2, ?3 FROM invites i JOIN teams t ON t.id = i.team
         WHERE i.id = ?1 AND t.until > 0 AND t.owner = (SELECT id FROM accounts WHERE username = i.created_by) AND (SELECT COUNT(*) FROM team_invites WHERE team_id = i.team) < ?4",
        params![invite, account, now(), MAX_INVITES],
    )
    .map_err(db_err)?;
    Ok(())
}

/// The team an invite code made by `c` also invites to (`NewInvite::team`): theirs, which they must own.
pub(crate) fn for_invite(db: &Connection, cfg: &Config, c: &Caller) -> R<Vec<u8>> {
    if !cfg.teams {
        return Err((StatusCode::NOT_FOUND, "this server has no teams"));
    }
    let t = team_of(db, &c.id)?.ok_or(NO_TEAM)?;
    if t.owner != c.id {
        return Err(NOT_OWNER);
    }
    unpaid(&t)?;
    Ok(t.id)
}

// ---------- Routes ----------

/// `GET /v1/team`.
pub(crate) async fn get(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap) -> R<Json<TeamView>> {
    let (mut v, session) = view(&lock(&db), &cfg, &h)?;
    // Stripe is called with the database let go.
    if let (Some(t), Some((reference, seats))) = (v.team.as_mut(), session) {
        t.checkout = tokio::task::spawn_blocking(move || checkout_session(&cfg, &reference, None, Some(seats))).await.ok().flatten();
    }
    Ok(Json(v))
}

/// The teams inviting `account`, the oldest invite first.
pub(crate) fn invites_for(db: &Connection, account: &[u8]) -> R<Vec<TeamInvite>> {
    Ok(db
        .prepare("SELECT t.id, t.name, o.username FROM team_invites i JOIN teams t ON t.id = i.team_id JOIN accounts o ON o.id = t.owner WHERE i.account_id = ? ORDER BY i.created")
        .map_err(db_err)?
        .query_map([account], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get(1)?, r.get(2)?)))
        .map_err(db_err)?
        .filter_map(|r| {
            let (id, name, owner) = r.ok()?;
            Some(TeamInvite { team: Hex(id.try_into().ok()?), name, owner })
        })
        .collect())
}

/// The caller's team view, and the team, seats and buyer (the owner's `stripe_ref`) to make a Checkout Session for.
fn view(db: &Connection, cfg: &Config, h: &HeaderMap) -> R<(TeamView, Option<Sale>)> {
    let c = person(db, cfg, h)?;
    let invites = invites_for(db, &c.id)?;
    let Some(t) = team_of(db, &c.id)? else {
        return Ok((TeamView { team: None, invites }, None));
    };
    let owner: String = db.query_row("SELECT username FROM accounts WHERE id = ?", [&t.owner], |r| r.get(0)).map_err(db_err)?;
    let mine = t.owner == c.id;
    let paid = t.until > now();
    let mut team = Team {
        id: Hex(t.id.clone().try_into().map_err(db_err)?),
        name: t.name,
        owner,
        // Only the owner sees the seats (DESIGN "Teams").
        seats: if mine { t.seats } else { 0 },
        asked: if mine { t.asked } else { 0 },
        until: (t.until > 0).then_some(t.until),
        paid,
        bought: false,
        members: vec![],
        invited: vec![],
        links: 0,
        checkout: None,
        manage: None,
    };
    let bought = t.subscription.is_some() && t.buyer.as_ref() == Some(&c.id);
    let mut session = None;
    // Whoever bought the subscription manages it there, owner or not.
    team.manage = cfg.stripe_portal.clone().filter(|_| bought);
    team.bought = bought;
    if mine {
        team.members = db
            .prepare(
                "SELECT a.username, r.joined, a.last_login, r.covered FROM team_ranked r JOIN accounts a ON a.id = r.account_id
                 WHERE r.team_id = ? ORDER BY r.n",
            )
            .map_err(db_err)?
            .query_map([&t.id], |r| Ok(TeamMember { username: r.get(0)?, joined: r.get(1)?, last_active: r.get(2)?, covered: r.get(3)? }))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?;
        team.invited = db
            .prepare("SELECT a.username FROM team_invites i JOIN accounts a ON a.id = i.account_id WHERE i.team_id = ? ORDER BY a.username")
            .map_err(db_err)?
            .query_map([&t.id], |r| r.get(0))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?;
        team.links = open_invites(db, &c.username)?.iter().filter(|i| i.team).count() as u32;
        // A team that pays now isn't sold a second subscription, unless an earlier owner bought it.
        if cfg.stripe_success.is_some() && (!paid || !bought) {
            session = stripe_ref(db, &c.id).map(|buyer| (format!("team_{}", hex::encode(&t.id)), (t.asked, buyer)));
        }
    }
    Ok((TeamView { team: Some(team), invites }, session))
}

/// `POST /v1/team`: the caller makes a team and is its owner and first member.
pub(crate) async fn create(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Json(req): Json<NewTeam>) -> R<Json<TeamView>> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > TEAM_NAME_MAX || safe_text(name, TEAM_NAME_MAX, false) != name {
        return Err((BAD, "a team's name is 1 to 64 characters of plain text"));
    }
    if !(1..=MAX_SEATS).contains(&req.seats) {
        return Err((BAD, "a team has 1 to 100000 seats"));
    }
    let (v, session) = {
        let mut conn = lock(&db);
        let tx = conn.transaction().map_err(db_err)?;
        let c = person(&tx, &cfg, &h)?;
        if team_of(&tx, &c.id)?.is_some() {
            return Err((StatusCode::CONFLICT, "you're in a team already: leave it first"));
        }
        let id = plaintext_core::crypto::random::<16>();
        let t = now();
        tx.execute("INSERT INTO teams(id, name, owner, seats, asked, created) VALUES(?,?,?,0,?,?)", params![&id[..], name, c.id, req.seats, t])
            .map_err(db_err)?;
        tx.execute("INSERT INTO team_members(account_id, team_id, joined) VALUES(?,?,?)", params![c.id, &id[..], t]).map_err(db_err)?;
        let out = view(&tx, &cfg, &h)?;
        tx.commit().map_err(db_err)?;
        out
    };
    let mut v = v;
    if let (Some(t), Some((reference, seats))) = (v.team.as_mut(), session) {
        t.checkout = tokio::task::spawn_blocking(move || checkout_session(&cfg, &reference, None, Some(seats))).await.ok().flatten();
    }
    Ok(Json(v))
}

/// `DELETE /v1/team`: the owner deletes the team; its subscription is cancelled.
pub(crate) async fn remove(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap) -> R<StatusCode> {
    let sub = {
        let mut conn = lock(&db);
        let tx = conn.transaction().map_err(db_err)?;
        let (_, t) = owned(&tx, &cfg, &h)?;
        let sub = delete(&tx, &t.id)?;
        tx.commit().map_err(db_err)?;
        sub
    };
    if let Some(sub) = sub {
        let _ =
            tokio::task::spawn_blocking(move || cancel_subscriptions(&cfg, vec![sub], "its team was deleted, so check whether to refund the time it paid for"))
                .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /v1/team/invites`: the owner invites a person by username.
pub(crate) async fn invite(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Json(req): Json<TeamPerson>) -> R<StatusCode> {
    let db = lock(&db);
    let (_, t) = owned(&db, &cfg, &h)?;
    unpaid(&t)?;
    let who = account_id(&db, &req.username)?;
    if team_of(&db, &who)?.is_some_and(|o| o.id == t.id) {
        return Err((StatusCode::CONFLICT, "they're in the team already"));
    }
    let pending: i64 = db.query_row("SELECT COUNT(*) FROM team_invites WHERE team_id = ?", [&t.id], |r| r.get(0)).map_err(db_err)?;
    if pending >= MAX_INVITES {
        return Err((StatusCode::CONFLICT, "too many people invited: take some invites back first"));
    }
    db.execute("INSERT OR IGNORE INTO team_invites(team_id, account_id, created) VALUES(?,?,?)", params![t.id, who, now()]).map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /v1/team/invites/{name}`: the owner takes an invite back.
pub(crate) async fn uninvite(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Path(name): Path<String>) -> R<StatusCode> {
    let db = lock(&db);
    let (_, t) = owned(&db, &cfg, &h)?;
    let n = db
        .execute("DELETE FROM team_invites WHERE team_id = ? AND account_id = (SELECT id FROM accounts WHERE username = ?)", params![t.id, name])
        .map_err(db_err)?;
    if n == 0 {
        return Err((StatusCode::NOT_FOUND, "they aren't invited"));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /v1/team/join`: the invitee joins, if there's a seat free.
pub(crate) async fn join(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Json(req): Json<TeamChoice>) -> R<StatusCode> {
    let mut conn = lock(&db);
    let tx = conn.transaction().map_err(db_err)?;
    let c = person(&tx, &cfg, &h)?;
    let invited = tx
        .query_row("SELECT 1 FROM team_invites WHERE team_id = ? AND account_id = ?", params![&req.team.0[..], c.id], |_| Ok(()))
        .optional()
        .map_err(db_err)?;
    if invited.is_none() {
        return Err((StatusCode::NOT_FOUND, "that team hasn't invited you"));
    }
    if team_of(&tx, &c.id)?.is_some() {
        return Err((StatusCode::CONFLICT, "you're in a team already: leave it first"));
    }
    seat_free(&tx, &req.team.0)?;
    tx.execute("INSERT INTO team_members(account_id, team_id, joined) VALUES(?,?,?)", params![c.id, &req.team.0[..], now()]).map_err(db_err)?;
    tx.execute("DELETE FROM team_invites WHERE team_id = ? AND account_id = ?", params![&req.team.0[..], c.id]).map_err(db_err)?;
    refresh(&tx, &req.team.0)?;
    tx.commit().map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether `team` has a seat for one more member: up to the seats it paid for, even once
/// its payments run out (the seats asked for open once they're paid for, so a team that
/// doesn't pay can't grow). Not while its seats are being changed in Stripe, which
/// checked the members against the new seats before it began.
fn seat_free(tx: &Connection, team: &[u8]) -> R<()> {
    if lock(&CHANGING).contains(team) {
        return Err((StatusCode::CONFLICT, "the team's seats are being changed: try again in a moment"));
    }
    let (seats, members): (i64, i64) = tx
        .query_row("SELECT seats, (SELECT COUNT(*) FROM team_members WHERE team_id = teams.id) FROM teams WHERE id = ?", [team], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(db_err)?;
    if members >= seats {
        return Err((StatusCode::CONFLICT, "the team has no seat free: ask its owner to add one"));
    }
    Ok(())
}

/// `POST /v1/team/decline`: the invitee says no.
pub(crate) async fn decline(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Json(req): Json<TeamChoice>) -> R<StatusCode> {
    let db = lock(&db);
    let c = person(&db, &cfg, &h)?;
    let n = db.execute("DELETE FROM team_invites WHERE team_id = ? AND account_id = ?", params![&req.team.0[..], c.id]).map_err(db_err)?;
    if n == 0 {
        return Err((StatusCode::NOT_FOUND, "that team hasn't invited you"));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /v1/team/members/{name}`: the owner removes a member, or a member leaves.
pub(crate) async fn remove_member(
    State(db): State<Db>,
    axum::Extension(cfg): axum::Extension<Config>,
    h: HeaderMap,
    Path(name): Path<String>,
) -> R<StatusCode> {
    let cancel = {
        let mut conn = lock(&db);
        let tx = conn.transaction().map_err(db_err)?;
        let c = person(&tx, &cfg, &h)?;
        let t = team_of(&tx, &c.id)?.ok_or(NO_TEAM)?;
        let who: Vec<u8> = if name == c.username {
            if t.owner == c.id {
                return Err((StatusCode::CONFLICT, "the owner can't leave the team: hand it to someone else or delete it"));
            }
            c.id
        } else if t.owner == c.id {
            tx.query_row(
                "SELECT m.account_id FROM team_members m JOIN accounts a ON a.id = m.account_id WHERE m.team_id = ? AND a.username = ?",
                params![t.id, name],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?
            .ok_or((StatusCode::NOT_FOUND, "they aren't in the team"))?
        } else {
            return Err(NOT_OWNER);
        };
        grace(&tx, &t.id, Some(&who))?;
        tx.execute("DELETE FROM team_members WHERE account_id = ?", [&who]).map_err(db_err)?;
        refresh(&tx, &t.id)?;
        // A former owner who still pays for the team stops paying once out of it.
        let cancel = unbuy(&tx, &who)?;
        tx.commit().map_err(db_err)?;
        cancel
    };
    if !cancel.is_empty() {
        let _ = tokio::task::spawn_blocking(move || cancel_subscriptions(&cfg, cancel, "its buyer is out of the team it paid for")).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `PUT /v1/team/owner`: the owner hands the team to another member.
pub(crate) async fn set_owner(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Json(req): Json<TeamPerson>) -> R<StatusCode> {
    let mut conn = lock(&db);
    let tx = conn.transaction().map_err(db_err)?;
    let (_, t) = owned(&tx, &cfg, &h)?;
    let who = account_id(&tx, &req.username)?;
    if !team_of(&tx, &who)?.is_some_and(|o| o.id == t.id) {
        return Err((StatusCode::NOT_FOUND, "they aren't in the team"));
    }
    tx.execute("UPDATE teams SET owner = ? WHERE id = ?", params![who, t.id]).map_err(db_err)?;
    // The new owner comes first: one past the seats then takes someone's, who gets their grace.
    refresh(&tx, &t.id)?;
    tx.commit().map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `PUT /v1/team/seats`: the owner changes the seats. Once the team pays, that's the
/// subscription's quantity in Stripe, prorated and charged at once: it counts only
/// if the charge goes through.
pub(crate) async fn set_seats(State(db): State<Db>, axum::Extension(cfg): axum::Extension<Config>, h: HeaderMap, Json(req): Json<TeamSeats>) -> R<StatusCode> {
    if !(1..=MAX_SEATS).contains(&req.seats) {
        return Err((BAD, "a team has 1 to 100000 seats"));
    }
    let stripe = {
        let db = lock(&db);
        let (c, t) = owned(&db, &cfg, &h)?;
        if lock(&CHANGING).contains(&t.id) {
            return Err((StatusCode::CONFLICT, "a change to the seats is under way: try again in a moment"));
        }
        let members: u32 = db.query_row("SELECT COUNT(*) FROM team_members WHERE team_id = ?", [&t.id], |r| r.get(0)).map_err(db_err)?;
        if req.seats < members {
            return Err((StatusCode::CONFLICT, "the team has more members than that: remove someone first"));
        }
        match t.subscription {
            // Paid for by this owner: a change in Stripe.
            Some(sub) if t.until > now() && t.buyer.as_ref() == Some(&c.id) => {
                lock(&CHANGING).insert(t.id.clone());
                Some((t.id, sub, t.customer.unwrap_or_default()))
            }
            // Not paying (yet), or paid for by an earlier owner: what this owner's checkout will sell.
            _ => {
                db.execute("UPDATE teams SET asked = ? WHERE id = ?", params![req.seats, t.id]).map_err(db_err)?;
                None
            }
        }
    };
    let Some((team, sub, customer)) = stripe else {
        return Ok(StatusCode::NO_CONTENT);
    };
    // Stripe's change and its record here run to the end together, even if the request
    // is given up on meanwhile, and only then let the next change in.
    let (c2, db2, sub2, seats) = (cfg.clone(), db.clone(), sub.clone(), req.seats);
    let done = tokio::task::spawn_blocking(move || {
        // The quantity Stripe now bills, whatever was asked.
        let record = |q: u32| -> Result<(), String> {
            eprintln!("stripe: subscription {sub2} of customer {customer} now pays for {q} seats");
            let mut conn = lock(&db2);
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            let old: Option<u32> = tx.query_row("SELECT seats FROM teams WHERE id = ? AND subscription = ?", params![team, sub2], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
            tx.execute("UPDATE teams SET seats = ?1, asked = ?1, seats_at = ?2 WHERE id = ?3 AND subscription = ?4", params![q, now(), team, sub2])
                .map_err(|e| e.to_string())?;
            if let Some(old) = old {
                more_seats(&tx, &team, old, q).map_err(|e| e.1.to_owned())?;
            }
            refresh(&tx, &team).map_err(|e| e.1.to_owned())?;
            tx.commit().map_err(|e| e.to_string())
        };
        let r = match stripe_quantity(&c2, &sub2, Some(seats)) {
            Ok(q) => record(q),
            // Stripe may have made the change all the same (its answer lost to the timeout,
            // say): what it bills counts, read back before the next change may start.
            Err(e) => match stripe_quantity(&c2, &sub2, None) {
                Ok(q) => record(q).and(if q == seats { Ok(()) } else { Err(e) }),
                Err(e2) => {
                    eprintln!("stripe: couldn't read subscription {sub2} of customer {customer} back ({e2}): check that team {} has the seats Stripe bills", hex::encode(&team));
                    Err(e)
                }
            },
        };
        lock(&CHANGING).remove(&team);
        r.map_err(|e| (e, customer))
    })
    .await;
    match done.map_err(db_err)? {
        Ok(_) => Ok(StatusCode::NO_CONTENT),
        Err((e, customer)) => {
            eprintln!("stripe: couldn't change subscription {sub} of customer {customer} to {seats} seats: {e}");
            Err((StatusCode::PAYMENT_REQUIRED, "Stripe didn't take the change, so the seats stay as they were. If Stripe charged for it after all, make the same change again"))
        }
    }
}

/// Time paid for fewer seats isn't sold again for more (1 seat for a year, cancelled, then 100
/// for a month; or 1 seat for a year, then raised on a monthly subscription): once `team` has
/// more seats than `old`, it keeps only what its current subscription has paid by itself
/// (`sub_until`), or a renewal's grace until that subscription's invoice comes.
fn more_seats(tx: &Connection, team: &[u8], old: u32, seats: u32) -> R<()> {
    if seats <= old {
        return Ok(());
    }
    let cut: Option<u64> = tx
        .query_row(
            "UPDATE teams SET until = MAX(sub_until, ?2) WHERE id = ?1 AND until > MAX(sub_until, ?2) RETURNING until",
            params![team, now().saturating_add(BILLING_GRACE)],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_err)?;
    if cut.is_some() {
        eprintln!("stripe: team {} went from {old} to {seats} seats, so the time paid before for fewer seats ends: check in Stripe whether to refund that overlap", hex::encode(team));
    }
    Ok(())
}

/// Teams whose seats are being changed in Stripe: one change at a time, so the
/// database ends up with the quantity Stripe bills.
static CHANGING: Mutex<std::collections::BTreeSet<Vec<u8>>> = Mutex::new(std::collections::BTreeSet::new());

/// Sets `sub`'s quantity in Stripe to `seats`, prorated and invoiced at once; an
/// error unless that invoice is paid (Stripe then makes no change). Returns the
/// quantity Stripe answers with; with no `seats`, the one it bills now.
fn stripe_quantity(cfg: &Config, sub: &str, seats: Option<u32>) -> Result<u32, String> {
    let key = cfg.stripe_key.as_deref().ok_or("no PLAINTEXT_STRIPE_API_KEY")?;
    let web: ureq::Agent = ureq::Agent::config_builder().tls_config(crate::tls()).timeout_global(Some(std::time::Duration::from_secs(20))).http_status_as_error(false).build().into();
    let url = format!("{}/v1/subscriptions/{sub}", cfg.stripe_api.as_deref().unwrap_or("https://api.stripe.com"));
    let answer = |r: Result<ureq::http::Response<ureq::Body>, ureq::Error>| -> Result<serde_json::Value, String> {
        let mut r = r.map_err(|e| e.to_string())?;
        let ok = r.status().is_success();
        let body: serde_json::Value = serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or_default();
        if ok { Ok(body) } else { Err(format!("Stripe answered {}: {}", r.status().as_u16(), body["error"]["message"].as_str().unwrap_or_default())) }
    };
    let ours = |s: &serde_json::Value| -> Option<serde_json::Value> {
        s["items"]["data"].as_array()?.iter().find(|i| i["price"]["id"].as_str().is_some_and(|p| cfg.stripe_prices.iter().any(|q| q == p))).cloned()
    };
    let quantity = |s: &serde_json::Value| ours(s).and_then(|i| i["quantity"].as_u64()).map(|q| q.min(MAX_SEATS as u64) as u32).ok_or("Stripe's answer names no quantity");
    let s = answer(web.get(&url).header("authorization", format!("Bearer {key}")).call())?;
    let Some(seats) = seats else { return Ok(quantity(&s)?) };
    let item = ours(&s).and_then(|i| i["id"].as_str().map(str::to_owned)).ok_or("the subscription has no item for PLAINTEXT_STRIPE_PRICES")?;
    let form = [
        ("items[0][id]", item),
        ("items[0][quantity]", seats.to_string()),
        ("proration_behavior", "always_invoice".into()),
        ("payment_behavior", "error_if_incomplete".into()),
    ];
    // Sent again if its answer doesn't come (a timeout, say): with the same key, Stripe
    // answers as it did the first time rather than make the change twice, or with 409
    // while it's still making it, so then again a little later.
    let once = hex::encode(plaintext_core::crypto::random::<16>());
    let post = || answer(web.post(&url).header("authorization", format!("Bearer {key}")).header("idempotency-key", &once).send_form(form.clone()));
    let mut s = post();
    for pause in [0, 5, 5, 5] {
        match &s {
            Err(e) if pause == 0 || e.starts_with("Stripe answered 409") => {}
            _ => break,
        }
        std::thread::sleep(std::time::Duration::from_secs(pause));
        s = post();
    }
    let s = s?;
    Ok(quantity(&s)?)
}

// ---------- Stripe ----------

/// Forgets the team's cached Checkout Sessions once its subscription changes: one made
/// before would be older than the team's subscription, and cancelled once paid.
fn forget_sessions(team: &[u8]) {
    let prefix = format!("team_{}x", hex::encode(team));
    lock(&SESSIONS).retain(|(k, _), _| !k.starts_with(&prefix));
}

/// A Stripe event for a team (DESIGN "Teams"): a checkout naming `team_<id>`, or an
/// invoice of a subscription whose metadata names a team. `None`: not a team's,
/// for `stripe` to take. Paid checkouts only (`stripe` answers unpaid ones first).
pub(crate) fn stripe(db: &Db, cfg: &Config, kind: &str, checkout: bool, o: &serde_json::Value) -> R<Option<Subs>> {
    let sid = |v: &serde_json::Value| v.as_str().filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).map(str::to_owned);
    let id = o["id"].as_str().unwrap_or("?");
    let customer = sid(&o["customer"]);
    // A team's subscription ended in Stripe (cancelled at once in its portal, say): the
    // team keeps the time it paid for, and its owner may subscribe anew. The ones the
    // server cancels itself are no team's by then, so they change nothing.
    if kind == "customer.subscription.deleted" {
        let Some(sub) = sid(&o["id"]) else { return Ok(None) };
        let mut conn = lock(db);
        let tx = conn.transaction().map_err(db_err)?;
        let Some(team) = tx.query_row("SELECT id FROM teams WHERE subscription = ?", [&sub], |r| r.get::<_, Vec<u8>>(0)).optional().map_err(db_err)? else {
            // Before the event that would make it the team's (Stripe retrying a failed delivery), that one adopts a dead subscription.
            if let Some(team) = o["metadata"]["team"].as_str().filter(|_| !tx.query_row("SELECT 1 FROM team_gone WHERE subscription = ?", [&sub], |_| Ok(())).optional().is_ok_and(|g| g.is_some())) {
                eprintln!("stripe: subscription {sub} of team {team} ended before it paid for the team: if the team has it later, set its teams.subscription, customer, buyer and sub_made to NULL by hand");
            }
            return Ok(None);
        };
        tx.execute("INSERT OR IGNORE INTO team_gone(subscription) VALUES(?)", [&sub]).map_err(db_err)?;
        tx.execute("UPDATE teams SET customer = NULL, subscription = NULL, buyer = NULL, sub_made = NULL WHERE id = ?", [&team]).map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        forget_sessions(&team);
        eprintln!("stripe: team {}'s subscription {sub} ended in Stripe: the team runs out with its paid time unless its owner subscribes again", hex::encode(&team));
        return Ok(Some(vec![]));
    }
    // Who paid and when their checkout was made, as the server wrote them into its metadata.
    let (mut buyer, mut made): (Option<Vec<u8>>, Option<u64>) = (None, None);
    let mut from_meta = |m: &serde_json::Value| {
        buyer = m["buyer"].as_str().and_then(|b| hex::decode(b).ok());
        made = m["made"].as_str().and_then(|s| s.parse::<u64>().ok());
    };
    let (team, sub, created) = if checkout {
        let Some(team) = o["client_reference_id"].as_str().and_then(|r| r.strip_prefix("team_")) else {
            return Ok(None);
        };
        from_meta(&o["metadata"]);
        (team.to_owned(), sid(&o["subscription"]), o["created"].as_u64().unwrap_or(0))
    } else if kind == "invoice.paid" {
        // `parent.subscription_details` since Stripe's 2025-03-31 API version, `subscription_details` before.
        let details = if o["parent"]["subscription_details"].is_object() { &o["parent"]["subscription_details"] } else { &o["subscription_details"] };
        let sub = sid(&details["subscription"]).or_else(|| sid(&o["subscription"]));
        from_meta(&details["metadata"]);
        let team = match details["metadata"]["team"].as_str() {
            Some(t) => t.to_owned(),
            // No metadata (an API version that doesn't carry it): a team's subscription all the same.
            None => match sub.as_deref().map(|s| lock(db).query_row("SELECT lower(hex(id)) FROM teams WHERE subscription = ?", [s], |r| r.get(0)).optional()) {
                Some(Ok(Some(t))) => t,
                Some(Err(e)) => return Err(db_err(e)),
                _ => return Ok(None),
            },
        };
        (team, sub, o["created"].as_u64().unwrap_or(0))
    } else {
        return Ok(None);
    };
    let (Some(customer), Some(sub)) = (customer, sub) else {
        eprintln!("stripe: {kind} {id} for team {team} names no customer or subscription: check it by hand");
        return Ok(Some(vec![]));
    };
    let team = hex::decode(&team).unwrap_or_default();
    let mut cancel = vec![];
    let mut conn = lock(db);
    let tx = conn.transaction().map_err(db_err)?;
    let gone = tx.query_row("SELECT 1 FROM team_gone WHERE subscription = ?", [&sub], |_| Ok(())).optional().map_err(db_err)?.is_some();
    let t = tx.query_row(&format!("{ROW} WHERE t.id = ?"), [&team], row).optional().map_err(db_err)?;
    let reason = o["billing_reason"].as_str().unwrap_or_default();
    let Some(t) = t.filter(|_| !gone) else {
        eprintln!(
            "stripe: {kind} {id}: subscription {sub} of customer {customer} pays for no team (replaced, or its team was deleted): cancel and refund it in Stripe if it charged"
        );
        if !gone {
            tx.execute("INSERT OR IGNORE INTO team_gone(subscription) VALUES(?)", [&sub]).map_err(db_err)?;
            cancel.push((customer, Some(sub)));
        }
        tx.commit().map_err(db_err)?;
        return Ok(Some(cancel));
    };
    // Seats as they were when this was made, unless they changed since.
    let seats = if checkout {
        o["metadata"]["seats"].as_str().and_then(|s| s.parse::<u32>().ok())
    } else if matches!(reason, "subscription_create" | "subscription_cycle") {
        let price = |l: &serde_json::Value| l["price"]["id"].as_str().or(l["pricing"]["price_details"]["price"].as_str()).map(str::to_owned);
        o["lines"]["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|l| price(l).is_some_and(|p| cfg.stripe_prices.contains(&p)))
            .filter_map(|l| l["quantity"].as_u64())
            .max()
            .map(|q| q.min(MAX_SEATS as u64) as u32)
    } else {
        None
    };
    // A subscription new to the team (its checkout, or its first invoice, which may come
    // first) replaces the one it had, if its checkout was made later (Stripe may deliver
    // an older one's events last: a slow payment, or retries); otherwise it, or a
    // renewal of any other, pays for nothing.
    let adopt = t.subscription.as_deref() != Some(&sub);
    if adopt {
        // Only a checkout this server made counts: it wrote who pays, when and for how many
        // seats into the metadata, which nobody paying can set (a Payment Link's payer sets
        // only `client_reference_id`, and anyone may learn a team's id). An invoice shows the
        // seats in a line for one of the plan's prices.
        let ours = match (&buyer, made) {
            (Some(b), Some(m)) if seats.is_some_and(|s| s > 0) => Some((b.clone(), m)),
            _ => None,
        };
        // Whoever paid, as the checkout named them (its owner when it was made): still an
        // enabled member, or nobody could manage or stop it (they left, or their account
        // went, while a slow payment cleared).
        let member = |b: &Vec<u8>| {
            tx.query_row(
                "SELECT 1 FROM team_members m JOIN accounts a ON a.id = m.account_id WHERE m.team_id = ? AND m.account_id = ? AND a.disabled = 0",
                params![t.id, b],
                |_| Ok(()),
            )
            .optional()
            .map(|r| r.is_some())
            .map_err(db_err)
        };
        let fits = match &ours {
            Some((b, made)) => {
                let older = t.subscription.as_ref().is_some_and(|old| (*made, sub.as_str()) < (t.sub_made, old.as_str()));
                (checkout || reason == "subscription_create") && !older && member(b)?
            }
            None => false,
        };
        if !fits {
            eprintln!(
                "stripe: {kind} {id}: subscription {sub} of customer {customer} isn't team {}'s (not a checkout this server made, an older one, one replaced, or its buyer is out of the team): it's cancelled, so refund what it charged in Stripe",
                hex::encode(&t.id)
            );
            tx.execute("INSERT OR IGNORE INTO team_gone(subscription) VALUES(?)", [&sub]).map_err(db_err)?;
            tx.commit().map_err(db_err)?;
            return Ok(Some(vec![(customer, Some(sub))]));
        }
        if let Some(old) = &t.subscription {
            eprintln!(
                "stripe: subscription {sub} of customer {customer} replaces team {}'s subscription {old}: check in Stripe whether it had paid for time still to come, and refund the overlap",
                hex::encode(&t.id)
            );
            tx.execute("INSERT OR IGNORE INTO team_gone(subscription) VALUES(?)", [old]).map_err(db_err)?;
            cancel.push((t.customer.clone().unwrap_or_default(), Some(old.clone())));
        }
        let (buyer, made) = ours.unwrap_or_default();
        if buyer != t.owner {
            eprintln!("stripe: subscription {sub} of customer {customer} pays for team {}, which its buyer has handed on since", hex::encode(&t.id));
        }
        tx.execute("UPDATE teams SET customer = ?, subscription = ?, buyer = ?, sub_made = ?, sub_until = 0 WHERE id = ?", params![customer, sub, buyer, made, t.id])
            .map_err(db_err)?;
        forget_sessions(&t.id);
    }
    // A new subscription's seats count whatever the old one's were.
    if let Some(seats) = seats.filter(|&s| s > 0)
        && tx.execute("UPDATE teams SET seats = ?1, asked = ?1, seats_at = ?2 WHERE id = ?3 AND (seats_at <= ?2 OR ?4)", params![seats, created, t.id, adopt]).map_err(db_err)? > 0
    {
        more_seats(&tx, &t.id, t.seats, seats)?;
    }
    if !checkout {
        let (end, note) = invoice_pays(o, &cfg.stripe_prices, true);
        if let Some(note) = note {
            eprintln!("stripe: invoice {id} of customer {customer} {note}: check it by hand");
        }
        if let Some(end) = end {
            tx.execute("UPDATE teams SET until = MAX(until, ?1), sub_until = MAX(sub_until, ?1) WHERE id = ?2", params![end.saturating_add(BILLING_GRACE).min(i64::MAX as u64), t.id])
                .map_err(db_err)?;
        }
    }
    refresh(&tx, &t.id)?;
    tx.commit().map_err(db_err)?;
    Ok(Some(cancel))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every own plan against every kind of team cover: the plan that counts is
    /// whichever lasts longest, an account without a plan keeps none, and one that
    /// never lapses wins.
    #[test]
    fn plan_resolution() {
        type Own = (&'static str, Option<u64>, Option<u64>);
        let db = open_db(":memory:").unwrap();
        let t = now();
        let (far, team_until) = (t + 400 * 86400, t + 10 * 86400);
        // Own plans: none, forever, lapsed, a trial with its own quota, one lasting longer than the team.
        let own: [Option<Own>; 5] = [
            None,
            Some(("personal", None, None)),
            Some(("personal", None, Some(1))),
            Some(("trial", Some(1000), Some(t + 86400))),
            Some(("personal", None, Some(far))),
        ];
        // Covers: in the team (covered), in it past its seats, left it (grace), never in one.
        let covers = ["covered", "no seat", "grace", "none"];
        db.execute_batch("INSERT INTO accounts(id, username, kind, identity, auth_key, account_key, keyring, created) VALUES (x'ff', 'owner', 'human', '', x'', x'', x'', 0);").unwrap();
        db.execute("INSERT INTO teams(id, name, owner, seats, asked, until, created) VALUES (x'01', 'T', x'ff', 2, 2, ?, 0)", [team_until]).unwrap();
        db.execute("INSERT INTO team_members(account_id, team_id, joined) VALUES (x'ff', x'01', 0)", []).unwrap();
        db.execute("INSERT INTO plans(account_id, name, until) VALUES (x'ff', 'trial', 1)", []).unwrap();
        let mut n = 0u8;
        for (i, o) in own.iter().enumerate() {
            for (j, cover) in covers.iter().enumerate() {
                n += 1;
                let id = vec![n];
                db.execute(
                    "INSERT INTO accounts(id, username, kind, identity, auth_key, account_key, keyring, created) VALUES (?, ?, 'human', '', x'', x'', x'', 0)",
                    params![id, format!("u{i}{j}")],
                )
                .unwrap();
                if let Some((name, quota, until)) = o {
                    db.execute("INSERT INTO plans(account_id, name, quota, until) VALUES (?,?,?,?)", params![id, name, quota, until]).unwrap();
                }
                match *cover {
                    // The owner holds one of the two seats: the first to join gets the other.
                    // u20 (a lapsed plan of its own) joined first, so it has the second seat.
                    "covered" => db
                        .execute("INSERT INTO team_members(account_id, team_id, joined) VALUES (?, x'01', ?)", params![id, if i == 2 { 0 } else { 100 + i }])
                        .unwrap(),
                    "no seat" => db.execute("INSERT INTO team_members(account_id, team_id, joined) VALUES (?, x'01', ?)", params![id, 200 + i]).unwrap(),
                    "grace" => db.execute("UPDATE accounts SET team_grace = ? WHERE id = ?", params![t + 5 * 86400, id]).unwrap(),
                    _ => 0,
                };
            }
        }
        // Covered since long ago: the full grace once the team lapses.
        db.execute("UPDATE team_members SET covered_since = 0", []).unwrap();
        let plan = |user: &str| -> Option<Plan> {
            db.query_row("SELECT p.name, p.quota, p.until FROM plan_now p JOIN accounts a ON a.id = p.account_id WHERE a.username = ?", [user], |r| {
                Ok(Plan { name: r.get(0)?, quota: r.get(1)?, until: r.get(2)? })
            })
            .optional()
            .unwrap()
        };
        let team = |until| Some(Plan { name: "team".into(), quota: None, until: Some(until) });
        assert_eq!(plan("owner"), team(team_until + TEAM_GRACE), "the owner always has a seat");
        for (i, o) in own.iter().enumerate() {
            let mine = o.map(|(name, quota, until)| Plan { name: name.into(), quota, until });
            for (j, cover) in covers.iter().enumerate() {
                let u = format!("u{i}{j}");
                let want = match (*cover, &mine) {
                    // No plan of its own: the server's quota for good, whatever the team does.
                    (_, None) => None,
                    // One that never lapses, or lasts longer: its own.
                    (_, Some(p)) if p.until.is_none() || p.until == Some(far) => mine.clone(),
                    _ if u == "u20" => team(team_until + TEAM_GRACE),
                    ("grace", _) => team(t + 5 * 86400),
                    // Past the seats, or never in a team.
                    _ => mine.clone(),
                };
                assert_eq!(plan(&u), want, "{u}: own {o:?}, {cover}");
            }
        }
        // A covered trial gets the server's quota, not the trial's.
        db.execute("UPDATE team_members SET joined = -1 WHERE account_id = (SELECT id FROM accounts WHERE username = 'u30')", []).unwrap();
        assert_eq!(plan("u30"), team(team_until + TEAM_GRACE));
        assert!(pays_for(&db, &db.query_row("SELECT id FROM accounts WHERE username = 'u30'", [], |r| { r.get::<_, Vec<u8>>(0) }).unwrap()).unwrap());
        // Covered for a day before the team's payments run out: a day more after, not 30.
        db.execute("UPDATE team_members SET covered_since = ? WHERE account_id = (SELECT id FROM accounts WHERE username = 'u30')", [team_until - 86400]).unwrap();
        assert_eq!(plan("u30"), team(team_until + 86400));
        // A seat noted only now, past its payments: nothing after them.
        db.execute("UPDATE team_members SET covered_since = NULL WHERE account_id = (SELECT id FROM accounts WHERE username = 'u30')", []).unwrap();
        assert_eq!(plan("u30"), team(team_until));
        db.execute("UPDATE team_members SET covered_since = ? WHERE account_id = (SELECT id FROM accounts WHERE username = 'u30')", [team_until + 86400]).unwrap();
        assert_eq!(plan("u30"), team(team_until));
        // A trial lasting longer than the cover gives way to it, and comes back once the cover ends.
        db.execute("UPDATE plans SET until = ? WHERE account_id = (SELECT id FROM accounts WHERE username = 'u30')", [far]).unwrap();
        assert_eq!(plan("u30"), team(team_until));
        db.execute("UPDATE teams SET until = ?", [t - 1]).unwrap();
        assert_eq!(plan("u30"), Some(Plan { name: "trial".into(), quota: Some(1000), until: Some(far) }));
    }

    /// Nobody joins while the seats are being changed in Stripe: that change checked
    /// the members against the new seats before it began.
    #[test]
    fn no_join_during_seat_change() {
        let db = open_db(":memory:").unwrap();
        let team = b"no_join_during_seat_change".to_vec();
        db.execute_batch("INSERT INTO accounts(id, username, kind, identity, auth_key, account_key, keyring, created) VALUES (x'01', 'o', 'human', '', x'', x'', x'', 0);").unwrap();
        db.execute("INSERT INTO teams(id, name, owner, seats, asked, until, created) VALUES (?, 'T', x'01', 3, 3, ?, 0)", params![team, now() + 86400]).unwrap();
        db.execute("INSERT INTO team_members(account_id, team_id, joined) VALUES (x'01', ?, 0)", [&team]).unwrap();
        assert!(seat_free(&db, &team).is_ok());
        lock(&CHANGING).insert(team.clone());
        let busy = seat_free(&db, &team);
        lock(&CHANGING).remove(&team);
        assert_eq!(busy.unwrap_err().0, StatusCode::CONFLICT);
        db.execute("UPDATE teams SET seats = 1", []).unwrap();
        assert_eq!(seat_free(&db, &team).unwrap_err().0, StatusCode::CONFLICT, "no seat free");
        db.execute("UPDATE teams SET asked = 5, until = 1", []).unwrap();
        assert_eq!(seat_free(&db, &team).unwrap_err().0, StatusCode::CONFLICT, "seats asked for open once paid for");
    }

    /// The purge leaves an account its team covers, or that is in the team's grace;
    /// deleting the owner's account deletes the team, gives the others their grace
    /// and cancels its subscription.
    #[test]
    fn purge_and_erase() {
        let mut db = open_db(":memory:").unwrap();
        let t = now();
        let old = t - 2 * PURGE_AFTER;
        for (id, name) in [(1u8, "owner"), (2, "member"), (3, "left"), (4, "alone"), (6, "payer")] {
            db.execute(
                "INSERT INTO accounts(id, username, kind, identity, auth_key, account_key, keyring, created) VALUES (?, ?, 'human', '', x'', x'', x'', ?)",
                params![vec![id], name, old],
            )
            .unwrap();
            db.execute("INSERT INTO plans(account_id, name, until) VALUES (?, 'trial', ?)", params![vec![id], old]).unwrap();
        }
        db.execute(
            "INSERT INTO teams(id, name, owner, seats, asked, until, customer, subscription, buyer, created) VALUES (x'aa', 'T', x'01', 5, 5, ?, 'cus_t', 'sub_t', x'01', 0)",
            [t + 86400],
        )
        .unwrap();
        db.execute_batch(&format!(
            "INSERT INTO team_members(account_id, team_id, joined) VALUES (x'01', x'aa', 0), (x'02', x'aa', {});
             UPDATE team_members SET covered_since = joined;
             INSERT INTO teams(id, name, owner, seats, asked, until, customer, subscription, buyer, created) VALUES (x'cc', 'V', x'03', 1, 1, {}, 'cus_c', 'sub_c', x'06', 0);
             UPDATE accounts SET team_grace = {} WHERE id = x'03';",
            t - 10 * 86400,
            t + 86400,
            t + 86400
        ))
        .unwrap();
        let due = |db: &Connection| -> Vec<String> {
            let all: Vec<String> = db
                .prepare(&PURGE_DUE.replace("{plan}", "plan_all"))
                .unwrap()
                .query_map(params![(t - PURGE_AFTER) as i64, None::<Vec<u8>>], |r| r.get(1))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            let ids: Vec<Vec<u8>> = db.prepare("SELECT id FROM accounts").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            let one: Vec<String> = ids
                .iter()
                .flat_map(|id| {
                    db.prepare(&PURGE_DUE.replace("{plan}", "plan_now"))
                        .unwrap()
                        .query_map(params![(t - PURGE_AFTER) as i64, id], |r| r.get::<_, String>(1))
                        .unwrap()
                        .map(Result::unwrap)
                        .collect::<Vec<_>>()
                })
                .collect();
            let mut sorted = all.clone();
            sorted.sort();
            assert_eq!(sorted, one.into_iter().collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>(), "the list and the recheck agree");
            all
        };
        assert_eq!(due(&db), ["alone"], "nor one paying for a team it handed on");
        let tx = db.transaction().unwrap();
        let customers = erase_account(&tx, &Config::default(), &[1], "owner", &|_| false, false).unwrap();
        assert_eq!(customers, [("cus_t".to_owned(), Some("sub_t".to_owned()))]);
        let grace: u64 = tx.query_row("SELECT team_grace FROM accounts WHERE id = x'02'", [], |r| r.get(0)).unwrap();
        // From the erase, for as long as they were in it by then (a second may have passed since `t`).
        assert!((t + 10 * 86400..=2 * now() - t + 10 * 86400).contains(&grace), "as long as they were in it: {grace}");
        let left: i64 = tx
            .query_row(
                "SELECT (SELECT COUNT(*) FROM teams WHERE id = x'aa') + (SELECT COUNT(*) FROM team_members) + (SELECT COUNT(*) FROM team_gone WHERE subscription = 'sub_t') - 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
        // A subscription bought for a team since handed on stops with its buyer's account; the team stays.
        tx.execute_batch(
            "INSERT INTO accounts(id, username, kind, identity, auth_key, account_key, keyring, created) VALUES (x'05', 'heir', 'human', '', x'', x'', x'', 0);
             INSERT INTO teams(id, name, owner, seats, asked, until, customer, subscription, buyer, created) VALUES (x'bb', 'U', x'05', 2, 2, 0, 'cus_b', 'sub_b', x'04', 0);
             INSERT INTO team_members(account_id, team_id, joined) VALUES (x'05', x'bb', 0), (x'04', x'bb', 0);",
        )
        .unwrap();
        let customers = erase_account(&tx, &Config::default(), &[4], "alone", &|_| false, false).unwrap();
        assert_eq!(customers, [("cus_b".to_owned(), Some("sub_b".to_owned()))]);
        let kept: Option<String> = tx.query_row("SELECT subscription FROM teams WHERE id = x'bb'", [], |r| r.get(0)).unwrap();
        assert_eq!(kept, None);
    }

    /// A team checkout Stripe refused is asked for again only a few minutes later; meanwhile
    /// the owner is offered none.
    #[test]
    fn checkout_backs_off() {
        use std::io::{BufRead, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = hits.clone();
        std::thread::spawn(move || {
            for mut conn in listener.incoming().flatten() {
                let (mut head, mut r) = (String::new(), std::io::BufReader::new(&conn));
                while r.read_line(&mut head).unwrap_or(0) > 2 && !head.ends_with("\r\n\r\n") {}
                let len = head.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok()).unwrap_or(0);
                let _ = r.read_exact(&mut vec![0; len]);
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let body = r#"{"error":{"message":"Too many requests"}}"#;
                let _ = write!(conn, "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let cfg = Config {
            stripe_key: Some("sk_test".into()),
            stripe_prices: vec!["price_1".into()],
            stripe_success: Some("https://example.org/paid".into()),
            stripe_api: Some(api),
            ..Default::default()
        };
        let buyer = hex::encode(plaintext_core::crypto::random::<16>());
        let team = format!("team_{}", hex::encode(plaintext_core::crypto::random::<16>()));
        assert_eq!(checkout_session(&cfg, &team, None, Some((2, buyer.clone()))), None);
        assert_eq!(checkout_session(&cfg, &team, None, Some((2, buyer.clone()))), None);
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1, "asked again only a few minutes later");
        let reserved = lock(&SESSIONS).get(&(format!("{team}x2b{buyer}"), None)).map(|(url, exp)| (url.is_empty(), *exp <= now() + CHECKOUT_RETRY));
        assert_eq!(reserved, Some((true, true)));
    }

    /// Adds `n` members to a new team `id` owned by its member `owner`: account ids `id` then
    /// the member's number, joined in threes (ties broken by id).
    fn big_team(db: &mut Connection, id: u8, n: u32, owner: u32, seats: u32, until: u64) {
        let acct = |i: u32| [&[id][..], &i.to_be_bytes()].concat();
        let tx = db.transaction().unwrap();
        tx.execute_batch("PRAGMA defer_foreign_keys = ON").unwrap();
        tx.execute("INSERT INTO teams(id, name, owner, seats, asked, until, created) VALUES (?, 'T', ?, ?, ?, ?, 0)", params![vec![id], acct(owner), seats, seats, until])
            .unwrap();
        for i in 0..n {
            tx.execute(
                "INSERT INTO accounts(id, username, kind, identity, auth_key, account_key, keyring, created) VALUES (?, ?, 'human', '', x'', x'', x'', 0)",
                params![acct(i), format!("t{id}u{i}")],
            )
            .unwrap();
            tx.execute("INSERT INTO plans(account_id, name, until) VALUES (?, 'trial', 1)", [acct(i)]).unwrap();
            tx.execute("INSERT INTO team_members(account_id, team_id, joined, covered_since) VALUES (?, ?, ?, ?)", params![acct(i), vec![id], i / 3, (i % 2 == 0).then_some(0)])
                .unwrap();
        }
        tx.commit().unwrap();
    }

    /// `team_ranked` and `plan_all` (ranked once) cover exactly who `team_cover` and
    /// `plan_now` (counted per member) do: ties in when they joined, an owner who joined
    /// last or in the middle, members past the seats, no seats, never paid, lapsed.
    #[test]
    fn ranked_matches_counted() {
        let mut db = open_db(":memory:").unwrap();
        let t = now();
        for (id, n, owner, seats, until) in [(1, 10, 9, 4, t + 86400), (2, 7, 3, 7, t + 86400), (3, 5, 0, 0, t + 86400), (4, 6, 2, 3, 0), (5, 8, 5, 2, t - 86400), (6, 1, 0, 1, t + 86400)] {
            big_team(&mut db, id, n, owner, seats, until);
        }
        db.execute("UPDATE accounts SET team_grace = ? WHERE username = 't5u7'", [t + 9 * 86400]).unwrap();
        let differ = |a: &str, b: &str| -> i64 { db.query_row(&format!("SELECT COUNT(*) FROM ({a} EXCEPT {b})"), [], |r| r.get(0)).unwrap() };
        let ranked = "SELECT account_id, team_id, joined, until FROM team_ranked WHERE covered";
        let counted = "SELECT account_id, team_id, joined, until FROM team_cover";
        assert_eq!((differ(ranked, counted), differ(counted, ranked)), (0, 0));
        let covered: i64 = db.query_row(&format!("SELECT COUNT(*) FROM ({ranked})"), [], |r| r.get(0)).unwrap();
        // Teams 1, 2, 5 (lapsed, still in its cover) and 6; none in 3 (no seats) or 4 (never paid).
        assert_eq!(covered, 4 + 7 + 2 + 1);
        let (all, now) = ("SELECT * FROM plan_all", "SELECT * FROM plan_now");
        assert_eq!((differ(all, now), differ(now, all)), (0, 0));
        // The owner comes first, then by when they joined; past the seats, nobody's covered.
        let order: Vec<(String, bool)> =
            db.prepare("SELECT a.username, r.covered FROM team_ranked r JOIN accounts a ON a.id = r.account_id WHERE r.team_id = x'01' ORDER BY r.n")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect();
        let want: Vec<(String, bool)> = [9, 0, 1, 2, 3, 4, 5, 6, 7, 8].iter().enumerate().map(|(k, i)| (format!("t1u{i}"), k < 4)).collect();
        assert_eq!(order, want);
        // `refresh` and `grace` see the same members as covered: past the seats, those noted as
        // covered (every other one, in the fixture) get their grace and aren't any more.
        let graced = || -> Vec<String> {
            db.prepare("SELECT username FROM accounts WHERE team_grace > 0 AND username LIKE 't1u%' ORDER BY username")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        refresh(&db, &[1]).unwrap();
        assert_eq!(graced(), ["t1u4", "t1u6", "t1u8"]);
        let since: i64 = db.query_row("SELECT COUNT(*) FROM team_members WHERE team_id = x'01' AND covered_since IS NOT NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(since, 4);
        grace(&db, &[1], Some(&[&[1u8][..], &1u32.to_be_bytes()].concat())).unwrap();
        assert_eq!(graced(), ["t1u1", "t1u4", "t1u6", "t1u8"]);
        grace(&db, &[1], None).unwrap();
        assert_eq!(graced(), ["t1u0", "t1u1", "t1u2", "t1u4", "t1u6", "t1u8", "t1u9"]);
    }

    /// Timings for the PR, not a check (`cargo test -p plaintext-server --release --lib big_teams -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn big_teams() {
        let mut db = open_db(":memory:").unwrap();
        let n = 3000;
        for id in 1..=10 {
            big_team(&mut db, id, n, n / 2, 2 * n / 3, now() + 86400);
        }
        let time = |what: &str, f: &mut dyn FnMut()| {
            let t = std::time::Instant::now();
            f();
            eprintln!("{what}: {:?}", t.elapsed());
        };
        time("refresh", &mut || refresh(&db, &[1]).unwrap());
        time("grace", &mut || grace(&db, &[1], None).unwrap());
        time("member list", &mut || {
            db.prepare("SELECT a.username, r.covered FROM team_ranked r JOIN accounts a ON a.id = r.account_id WHERE r.team_id = x'01' ORDER BY r.n")
                .unwrap()
                .query_map([], |_| Ok(()))
                .unwrap()
                .for_each(drop)
        });
        for view in ["plan_all", "plan_now"] {
            time(view, &mut || {
                db.query_row(&format!("SELECT COUNT(*) FROM {view} WHERE until <= ?"), [now()], |r| r.get::<_, i64>(0)).unwrap();
            });
        }
        time("one plan", &mut || {
            db.query_row("SELECT COUNT(*) FROM plan_now WHERE account_id = ?", [[&[1u8][..], &(n - 1).to_be_bytes()].concat()], |r| r.get::<_, i64>(0)).unwrap();
        });
    }
}

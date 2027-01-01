// Signing in by itself, and the account picker in login fields (DESIGN "Signing in by itself"), for every way of
// filling: background.js's own accounts, and the Plaintext app's vaults (lib/app.js), once paired or in Safari
// (safari.js). Each hands these functions `ops`:
//   list(tabId)    the tab's rows as `list` gives them ({rows}); throws `locked` while nothing is unlocked
//   fill(tabId, key, vault, id, {submit, view, quiet, remember, frame})   fillLogin, which with `submit` also presses the
//                  page's sign-in button (`view`: only fields the person sees, as `submit` has it, but no press); `quiet` for a page load's doing, which isn't someone using Plaintext (the idle
//                  lock isn't put off); `remember` goes into the tab's filled:<tabId> with the login
//   fillItem(tabId, key, vault, id, picked, frame)   a card or an identity, picked in the list under its field
//                  (`picked`, its name; `frame`, the payment provider's frame a card's field is in, if any)
//   newPassword(tabId, recipe)   a password made and put into the page's new-password fields, as the popup's generator does
//   listFor(page), creds(page, {key, vault, id}, quiet)   for the browser's own sign-in box (`onBox`), before the tab
//                  is at `page`: its rows, and a login's {username, password} if it's saved for `page`
//   passkeys       {here(), waiting(tabId, at), sign(tabId, at, pick, waits)} where pages' passkey calls come to
//                  Plaintext (background.js `passkeyOps`); none in Safari. `at`: the frame that has the step and its
//                  origin, {frame, origin}
//   unlock()       the app's own unlock prompt, when paired and in Safari; null otherwise (the popup unlocks, with
//                  the password)
//
// The page only ever learns that something filled and pressed its button, as when the person does. What it
// reports (the step it's on, the email addresses it shows, whose accounts its buttons sign in with) only steers the choice;
// the login must still be saved for the page (`fillLogin` checks it with the browser's own address for the tab),
// and its secrets go nowhere but into that page's fields.
//
// What's kept:
//   local    autofill {auto, picker, v}   the two settings: Sign in automatically and the picker (both on; `v`
//                                      2 once saved since Sign in automatically turned on by default). Safari has
//                                      no settings page: there they're the Mac app's (`settingsFrom`).
//            used {site: {key, vault, id, way?} | {google: true}}   the login last signed in with on each site (ids only; `way`: with
//                                      the provider saved in it, not its password):
//                                      first in the picker, and the shortcut's when nothing else decides; neither read nor written in a private window (`lastUsed`)
//            quiet {site: until}       sites where the person closed the picker with Not now, for a day (its cards,
//                                      identities and new passwords under `card:<site>` and so on)
//            never {site: when}        sites where the person never wants the lists, till they say otherwise in the
//                                      settings (in Safari, the Mac app's)
//            generator                  what the popup's generator last made, for the list under a new-password field
//            google {site: {at, key, vault, id, email}}   sites where the person used the site's "Sign in with
//                                      Google", and the Google login (or the account picked in Google's own
//                                      account chooser) they went on with there
//   session  filled:<tabId>            (tabs.js) the login chosen in the tab, which later steps of the same sign-in
//                                      go on with, and when each step was submitted (the loop guard)
//            picker:<tabId> {nonce, kind, emails, typed, mine, ways, passkey, frame, at}   the picker offered in the tab;
//                                      only a frame that names its nonce gets answers. `mine`: what the person typed
//                                      in the username field since, which the list goes by. `passkey`: the page has a
//                                      passkey button. `ways`: whose accounts its buttons sign in with. `frame`: the payment provider's, whose card field it's for.
//                                      `at`: the frame that has the step and the list, and its origin
//            want:<tabId> {view, at}    what the picker's Generate a password or New login has the popup open on
//            wait:<tabId> true          the tab asked to be signed in once Plaintext unlocks (the prompt shown on
//                                      a login step while locked)
//            box:<tabId> {origin, pick}   the browser's own sign-in box shows in the tab (`onBox`), and the login the
//                                      popup's Fill loads the page again with
//            boxes {origin: 'failed' | 'closed'}   where a login didn't take in that box (nothing answers by itself), or
//                                      the person closed the window that asks which (nor does it open by itself)
//            idp:<tabId> {site, at}    the tab (or popup) the site's Google button opened, whose Google login is
//                                      remembered for the site
import { cardInside, cardPage, fail, FILLED_FOR_MS, hintsOf, hostOf, intoOwnFrame, isPrivate, loginFrame, loginPage, rememberFill, siteOf, tabPage, topHints } from './tabs.js'

/** A step submitted again this soon after Plaintext submitted it (a wrong password, a captcha, a code that didn't
 *  take) stops the automatic sign-in: the picker shows instead. */
const LOOP_MS = 2 * 60_000
/** Not now keeps the picker from opening by itself on the site for a day (the mark in the field still opens it). */
const QUIET_MS = 24 * 3600_000
/** From the click on a site's Google button to Google's pages: what's picked there is that site's Google login. */
const IDP_MS = 5 * 60_000
/** Sites remembered in each of `used`, `quiet`, `never` and `google`; the oldest go first. */
const KEEP = 500

let saved = async () => ({ ...(await chrome.storage.local.get('autofill').catch(() => ({}))).autofill, never: Object.keys(await map('never')) })
let keepNever = (site) => setIn('never', site, Date.now())
/** Where the settings come from instead of storage.local, and where a site for `never` goes: in Safari, the Mac app's
 *  Settings (safari.js). */
export const settingsFrom = (f, never) => {
  saved = f
  keepNever = never
}
export async function prefs() {
  return defaults(await saved())
}
/** The settings as saved, over the defaults. Sign in automatically turned on by default with `v` 2: an older saved
 *  "off" was the old default, so it counts as on, unless both were turned off (the person wanted neither). */
export const defaults = (s = {}) => ({ picker: true, ...s, auto: s.v >= 2 || s.picker === false ? s.auto !== false : true })

const map = async (name) => (await chrome.storage.local.get(name).catch(() => ({})))[name] ?? {}
/** Set (or with null, drop) one site's entry, moving it to the end so the oldest are the first to go. */
async function setIn(name, key, value) {
  const m = await map(name)
  delete m[key]
  if (value != null) m[key] = value
  const keys = Object.keys(m)
  for (const k of keys.slice(0, Math.max(0, keys.length - KEEP))) delete m[k]
  // (The person asked for `never` in so many words, so the list says when it wasn't kept.)
  await chrome.storage.local.set({ [name]: m }).catch((e) => {
    if (name === 'never') throw e
  })
}

/** Whether the list `kind` (none: the logins') stays closed on `site`: put off with Not now, or never wanted there. */
const putOff = async (p, site, kind) => Boolean(p.never?.includes(site)) || (await map('quiet'))[kind ? `${kind}:${site}` : site] > Date.now()

/** In a private window (`isPrivate`), the login last used outside it decides nothing, and what's used in it isn't
 *  remembered. */
export const lastUsed = async (tabId, site) => ((await isPrivate(tabId)) ? undefined : (await map('used'))[site])
export const setUsed = async (tabId, site, value) => {
  if (!(await isPrivate(tabId))) await setIn('used', site, value)
}

const same = (r, x) => Boolean(x) && r.account === x.key && r.vault === x.vault && r.id === x.id
const lower = (s) => String(s ?? '').trim().toLowerCase()
/** A login's email, if its username is one: the app gives one without a username its website there. */
const mail = (r) => (lower(r.username).includes('@') ? lower(r.username) : '')

/** The page's own logins (`list` matched them with site::matches, so never an https login on an http page). */
const logins = (rows) => rows.filter((r) => r.here && r.kind === 'login')
/** The passkeys among `rows` the page can take now, a row each, `credential` naming it: those its waiting call takes
 *  (conditional mediation), else, with a passkey `button` of its own to press, any of its site's. */
async function passkeysFor(ops, tabId, at, rows, button) {
  const host = new URL(at.origin).hostname
  // (A company's sign-in frame is on another host than the page.)
  const all = rows.flatMap((r) => (r.passkeys ?? []).map((p) => ({ ...r, ...p }))).filter((p) => host === p.rp || host.endsWith(`.${p.rp}`))
  if (!all.length || !(await ops.passkeys?.here())) return []
  const w = await ops.passkeys.waiting(tabId, at)
  const waits = w ? all.filter((p) => p.rp === (w.rpId || host)) : []
  return waits.length ? waits.map((p) => ({ ...p, waits: true })) : button ? all : []
}
/** Pages ask for their waiting passkeys as they load, which may be after their login step is found. */
const PASSKEY_WAIT_MS = 1000
/** Whether a login can do a step: a password, or for a code step a one-time code. */
const fits = (kind) => (r) => (kind === 'code' ? r.has_totp : kind !== 'way' && r.has_password)
const usable = (rows, kind) => logins(rows).filter(fits(kind))
/** The page's logins that sign in with another account (`core::signin`: "Google"), of those the page has a button for. */
const signedInBy = (rows, ways) => logins(rows).filter((r) => r.sign_in && ways.includes(r.sign_in)).map((r) => ({ ...r, way: r.sign_in }))
/** `r`, which signs in with Google, may be as the Google account remembered for its site. */
const sameGoogle = (r, google) => !mail(r) || !google.email || mail(r) === lower(google.email)
const waysOf = (msg) => (Array.isArray(msg.ways) ? msg.ways : []).filter((w) => typeof w === 'string' && w.length < 30).slice(0, 20)

/** The sign-in going on in the tab: its own filled:<tabId>, or, in a popup a page opened (Google's, say), the
 *  opener's. Gone after FILLED_FOR_MS, as `filledFirst` counts it. */
async function flowOf(tabId) {
  const opener = await chrome.tabs.get(tabId).then((t) => t.openerTabId, () => null)
  for (const t of [tabId, opener]) {
    if (t == null) continue
    const f = (await chrome.storage.session.get(`filled:${t}`).catch(() => ({})))[`filled:${t}`]
    if (f && Date.now() - f.at <= FILLED_FOR_MS) return f
  }
  return null
}

/** Which login is meant, or null (then the picker asks). `rows` are all the page's logins, and `ok` says
 *  which can do this step (a code step needs a one-time code): the choice is made among all of them and then must
 *  pass, so a code step whose account (named, or chosen before) has no code never takes another login's. In order:
 *  one the page names (it shows its email, as Google's password and code steps do, or it's typed in the username
 *  field), the one chosen on an earlier step of this sign-in, the page's only login, the one last used on the site
 *  (`last`: only for the shortcut, which a person presses; a page that opens never signs in with it, #1955).
 *  A username typed that no login has means the person is signing in as someone else, and a password or code step
 *  with no username field (`alone`) that names an email no login has is someone else's account, as is a sign-in begun
 *  for an account (`signInBy`) that isn't saved: nothing then. */
export function choose(rows, { emails = [], typed = '', alone = false }, flow, last, ok = () => true) {
  const said = new Set([...emails, typed, flow?.email].map(lower).filter(Boolean))
  const named = rows.filter((r) => said.has(lower(r.username)))
  if (lower(typed) && !named.some((r) => lower(r.username) === lower(typed))) return null
  const mails = !named.length && rows.every((r) => String(r.username ?? '').includes('@'))
  if (alone && mails && emails.length) return null
  if (mails && looped(flow, 'way') && !flow.key && String(flow?.email ?? '').includes('@')) return null
  const pool = named.length ? named : rows
  const r = pool.find((r) => same(r, flow)) ?? (pool.length === 1 ? pool[0] : (pool.find((r) => same(r, last)) ?? null))
  return r && ok(r) ? r : null
}

/** The picker's order: the one `choose` would take first, then those the page names, then the rest. */
function ordered(rows, hints, flow, last) {
  const said = new Set([...(hints.emails ?? []), hints.typed, flow?.email].map(lower).filter(Boolean))
  const score = (r) => (same(r, flow) ? 3 : 0) + (said.has(lower(r.username)) ? 2 : 0) + (same(r, last) ? 1 : 0) + (same(r, last) && Boolean(r.way) === Boolean(last.way) ? 0.5 : 0)
  return [...rows].sort((a, b) => score(b) - score(a))
}

/** Was step `kind` submitted by Plaintext moments ago in this sign-in? Then the page came back to it. */
const looped = (flow, kind) => Boolean(flow?.steps?.[kind] && Date.now() - flow.steps[kind] < LOOP_MS)

/** Is step `kind` the start of another sign-in (a second Google account, say, in the same tab or one it opened)? It is
 *  once `flow` did that step, or, for the steps a sign-in begins with, any after it: its login isn't meant then. */
const anew = (flow, kind) => [kind, ...(kind === 'chooser' || kind === 'username' ? ['username', 'password', 'code'] : [])].some((k) => flow?.steps?.[k])

/** When each step was submitted, with `kind` now by `r`: those of `flow` too if it goes on with `r`, or if it's another
 *  sign-in, only the ones the loop guard still counts. */
function stepsWith(r, kind, flow) {
  const before = Object.entries((same(r, flow) && flow.steps) || {}).filter(([k]) => !anew(flow, kind) || looped(flow, k))
  return { ...Object.fromEntries(before), [kind]: Date.now() }
}

/** Fill `r` in the step's `frame` and press the page's button, then remember it: for the next steps of this sign-in (with
 *  when this step was submitted) and as the site's last used. */
async function signIn(ops, tabId, page, r, kind, flow, quiet, frame) {
  const steps = stepsWith(r, kind, flow)
  await ops.fill(tabId, r.account, r.vault, r.id, { submit: true, quiet, frame, remember: { auto: true, steps, username: r.username, frame } })
  await setUsed(tabId, siteOf(hostOf(page)), { key: r.account, vault: r.vault, id: r.id })
}

// One after another, so that each sees the list before it, when two frames ask at once. (Nothing here waits on a page, which
// might never answer.)
let offering = Promise.resolve()
const offer = (...a) => (offering = offering.catch(() => {}).then(() => offerNext(...a)))
async function offerNext(tabId, msg, at, frame) {
  const nonce = crypto.randomUUID()
  // One list in a tab: another frame's makes way.
  const before = (await chrome.storage.session.get(`picker:${tabId}`))[`picker:${tabId}`]?.at
  if (before && before.frame !== at.frame) tell(tabId, 'gone', {}, before.frame)
  const emails = (Array.isArray(msg.emails) ? msg.emails : []).filter((e) => typeof e === 'string').slice(0, 20)
  await chrome.storage.session.set({ [`picker:${tabId}`]: { nonce, kind: LISTS.has(msg.kind) || KINDS.has(msg.kind) ? msg.kind : 'password', emails, typed: String(msg.typed ?? '').slice(0, 256), mine: msg.mine === true ? String(msg.typed ?? '').slice(0, 256) : '', ways: waysOf(msg), passkey: Boolean(msg.passkey), frame, at } })
  return nonce
}

const KINDS = new Set(['username', 'password', 'code', 'way', 'chooser', 'methods'])
/** The lists that aren't of logins: cards, identities, and a new password. */
const LISTS = new Set(['card', 'identity', 'new'])
/** After a click on Sign out (or Use another account), how long nothing signs in by itself on that site in that tab. */
const OUT_MS = 10 * 60_000

/** The person signed out (or went to switch accounts) on this page. */
export async function onSignedOut(tabId, page) {
  await chrome.storage.session.set({ [`out:${tabId}`]: { site: siteOf(hostOf(page)), at: Date.now() } })
}

async function justOut(tabId, site) {
  const out = (await chrome.storage.session.get(`out:${tabId}`).catch(() => ({})))[`out:${tabId}`]
  return out?.site === site && Date.now() - out.at < OUT_MS
}

// ---------- The browser's own sign-in box (HTTP authentication) ----------

const boxes = async () => (await chrome.storage.session.get('boxes').catch(() => ({}))).boxes ?? {}
/** How the sign-in box went at `origin`: see `boxes` above. */
export const boxWent = async (origin, how) => chrome.storage.session.set({ boxes: { ...(await boxes()), [origin]: how } })

/** What to do where the site at `page` asks the tab to sign in over HTTP, before the browser shows its box: `{login}`,
 *  the one to answer with; `{rows}`, those to ask the person about, or `{locked}`, in a window of the extension's own;
 *  or null, to leave it to the browser. By the rules of `step`, as far as they apply. `led`: another site led here. Its
 *  link may do something there once signed in (a router's `/reboot`), which the browser's box would have stopped, so the
 *  person is asked. */
export async function onBox(ops, tabId, page, led = false) {
  const p = await prefs()
  if (!p.auto && !p.picker) return null
  const site = siteOf(hostOf(page))
  const went = (await boxes())[new URL(page).origin]
  const ask = went !== 'closed' && !(await putOff(p, site))
  let rows
  try {
    rows = usable(await ops.listFor(page), 'password')
  } catch (e) {
    // (Nor does it start an app that isn't running: that's for the person.)
    return e.name === 'locked' && ask && !(await justOut(tabId, site)) ? { locked: true } : null
  }
  if (rows.length === 1 && p.auto && !went && !led && !(await justOut(tabId, site))) return { login: rows[0] }
  return rows.length && ask && p.picker ? { rows: ordered(rows, {}, null, await lastUsed(tabId, site)) } : null
}

/** The username and password of `r` for the box at `page`, as the browser takes them. */
export async function boxAnswer(ops, tabId, page, r, quiet) {
  const ids = { key: r.account, vault: r.vault, id: r.id }
  const { username, password } = await ops.creds(page, ids, quiet)
  await setUsed(tabId, siteOf(hostOf(page)), ids)
  return { username: username ?? '', password: password ?? '' }
}

/** Not now, in the window that asks: as the picker's. */
export const boxQuiet = (page) => setIn('quiet', siteOf(hostOf(page)), Date.now() + QUIET_MS)

/** The browser's box shows in the tab, for `origin`. */
export const boxShows = (tabId, origin) => chrome.storage.session.set({ [`box:${tabId}`]: { origin } })

/** What the popup's Fill picked for the box at `origin`, once. */
export async function boxPick(tabId, origin) {
  const k = `box:${tabId}`
  const b = (await chrome.storage.session.get(k))[k]
  if (!b) return null
  await chrome.storage.session.remove(k)
  return b.origin === origin && b.pick && Date.now() - b.pick.at < 30_000 ? b.pick : null
}

/** Nothing can type into the browser's box once it shows: the page is loaded again, and the login answers instead. */
async function fillBox(tabId, r) {
  const k = `box:${tabId}`
  const b = (await chrome.storage.session.get(k).catch(() => ({})))[k]
  const page = b && (await tabPage(tabId).catch(() => null))
  if (!page || new URL(page).origin !== b.origin) return false
  await chrome.storage.session.set({ [k]: { ...b, pick: { ...r, at: Date.now() } } })
  await chrome.tabs.reload(tabId)
  return true
}

/** A login step the page's content script found (`kind`: username, password, code; way, a page with only
 *  buttons that sign in with another account, `ways`; chooser, an account chooser listing `emails`; methods, Google's list of ways to prove
 *  it's you, with its Authenticator among them). Signs in by itself when the rules allow, else answers `{nonce}` to
 *  show the picker, `{choose}` to pick that account in a chooser, `{authenticator}` to pick that way, `{later}` where the
 *  page's own step goes before its frame's, or its page went elsewhere meanwhile, or null. `page` is the browser's word for the tab, `at` the frame and its
 *  origin, `url` the tab's address as it asked (`page` may be the one the top frame had when it loaded). */
export async function onStep(ops, tabId, page, msg, at = { frame: 0, origin: new URL(page).origin }, url = page) {
  const now = { tabId, frame: at.frame, at, url, passkey: msg.passkey === true, typed: null }
  for (const s of lookingAt(tabId, at.frame)) looking.delete(s)
  looking.add(now)
  try {
    return await step(ops, tabId, page, msg, now)
  } finally {
    looking.delete(now)
  }
}
/** The steps being answered, one for each frame that has them: what that page says meanwhile (its passkey button is
 *  there now, the person types: `typed`, the username so far), until another step there or a list in the tab takes its place. */
const looking = new Set()
const lookingAt = (tabId, frame) => [...looking].filter((s) => s.tabId === tabId && (frame === undefined || s.frame === frame))

async function step(ops, tabId, page, msg, now) {
  const kind = msg.kind
  // A page that settled without a login step: the sign-in going on in this tab got through, so its steps no longer
  if (!KINDS.has(kind)) return null
  const p = await prefs()
  if (!p.auto && !p.picker) return { off: true }
  const { at } = now
  const site = siteOf(hostOf(page))
  const flow = await flowOf(tabId)
  const again = looped(flow, kind)
  // The sign-in this step goes on with, if any: what's chosen in one doesn't decide the next.
  const going = anew(flow, kind) ? null : flow
  // A login form in the page and one in a frame of its own: the page's goes first, until the person goes into the
  // frame's, and then nothing signs in there by itself, but for the next steps of a login they picked there.
  let around = [] // whose accounts the buttons of the page around that frame sign in with
  if (at.frame && at.origin === new URL(page).origin && going?.frame !== at.frame) {
    const top = await topHints(tabId)
    if (top?.kind) {
      if (msg.focused !== true) return { later: true }
      msg = { ...msg, submit: false }
    }
    around = waysOf(top ?? {})
  }
  // A sign-in the person started from the picker (or "Continue with Google") goes on by itself, whatever the setting;
  // never right after the person signed out here (or went to switch accounts), and never without a button that says
  // it signs in (a password asked again before a deletion or a payment is filled at most, from the picker).
  const signedOut = await justOut(tabId, site)
  const automatic = !again && !signedOut && msg.submit !== false && (p.auto || going?.auto)
  // The page came back to a step just submitted: stop there, and don't go on by itself in this tab.
  if (again && flow?.auto) await rememberFill(tabId, flow.key, flow.vault, flow.id, { ...flow, auto: false })

  if (kind === 'chooser') {
    // Only in a sign-in Plaintext is running, and only the account it's signing in as.
    const want = [going?.username, going?.email].map(lower).find((e) => e && msg.emails?.map(lower).includes(e))
    if (!automatic || !going?.auto || !want) return null
    await rememberFill(tabId, flow.key, flow.vault, flow.id, { ...flow, steps: { ...flow.steps, chooser: Date.now() } })
    return { choose: want }
  }
  if (kind === 'methods') {
    // Only in a sign-in Plaintext is running, whose login has the code the next step asks for. Not once a code was
    // sent: then it didn't take, or the person came back for another way.
    if (!automatic || !going?.auto || looped(flow, 'code')) return null
    const rows = await ops.list(tabId).then((r) => logins(r.rows), () => [])
    if (!choose(rows, msg, going, null, fits('code'))) return null
    await rememberFill(tabId, flow.key, flow.vault, flow.id, { ...flow, steps: { ...flow.steps, methods: Date.now() } })
    return { authenticator: true }
  }

  const ways = kind === 'code' ? [] : waysOf(msg)
  const google = ways.includes('Google') ? (await map('google'))[site] : null
  const last = await lastUsed(tabId, site)
  const quiet = await putOff(p, site)
  let all = []
  let keys = []
  let locked = false
  let button = false // a passkey button that comes later would add passkeys to the list
  let by = [] // the logins one of its buttons signs in to
  try {
    const listed = (await ops.list(tabId)).rows
    all = logins(listed)
    by = signedInBy(all, ways)
    // Only at the start of a sign-in: one the person began with a login goes on with it.
    if (!going && kind !== 'code' && kind !== 'way' && p.picker && !quiet && listed.some((r) => r.passkeys?.length)) {
      for (const until = Date.now() + PASSKEY_WAIT_MS; ; await new Promise((r) => setTimeout(r, 100))) {
        keys = await passkeysFor(ops, tabId, at, listed, now.passkey)
        button = !keys.length && Boolean(await ops.passkeys?.here())
        if (!button || Date.now() > until || !looking.has(now)) break
      }
    }
  } catch (e) {
    // The app not running counts as locked where the host can start it (`app_closed`): its Unlock does. With
    // nothing to start it (`no_app`), the page shows nothing.
    const shut = e.name === 'locked' || e.name === 'app_closed'
    if (kind !== 'way') {
      if (!shut) return null
      locked = true
    } else if (!google) {
      // Only such buttons: any site may have them, so it asks to unlock only where a login was used before, on a page that signs in. (Google,
      // remembered here, needs nothing unlocked.)
      if (!shut || !last || msg.submit === false) return null
      locked = true
    }
  }
  // The page is on another step by now, or a card's list is open there.
  if (!looking.has(now)) return now.over ? { later: true } : null
  const rows = all.filter(fits(kind))
  // A passkey here: the person says whether it's that or the password, since a passkey is only ever used when they pick it.
  // Someone typing signs in by hand.
  if (automatic && !locked && !keys.length && now.typed === null) {
    // Several logins and nothing that says which: the picker asks, whichever was used last (#1955).
    // A login with both a password and a provider goes by the way it was used last, and else asks too.
    const uses = (l, r) => l.id === r.id && l.vault === r.vault && l.account === r.account
    const only = by.length === 1 && all.every((r) => uses(by[0], r)) ? by[0] : null
    const mine = only && same(only, last)
    const pressed = looped(flow, 'way') // and the site came back to this
    const r = choose(all, msg, going, null, fits(kind))
    const either = r && [...by, ...signedInBy(all, around)].some((l) => uses(l, r)) && (!going || flow?.steps?.way) && !(same(r, last) && !last.way)
    // The page names someone else: typed in its username field, or by the email a step without one shows (as `choose` has it).
    const as = lower(only ? only.username : google?.email)
    const said = [msg.typed, ...(msg.alone && as.includes('@') ? (msg.emails ?? []) : [])].map(lower).filter(Boolean)
    const other = said.length > 0 && !said.includes(as)
    try {
      if (r && !either) {
        await signIn(ops, tabId, page, r, kind, flow, true, at.frame)
        return null
      }
      // Last time this site went through that provider, or Google: again (Google's own pages then follow the rules).
      // Not a frame's button where the page around has that one too: the page's own step presses it, or lists it.
      if (!going && !pressed && !other && mine && last.way && p.auto && !around.includes(only.way)) {
        await signInBy(tabId, site, only, at.frame)
        return null
      }
      // (Not as the login's account, if it was another one that went on with it.)
      if (google && last?.google && !rows.length && !pressed && !other && p.auto && !around.includes('Google') && (!by.length || (only?.way === 'Google' && sameGoogle(only, google)))) {
        await (only ? signInBy(tabId, site, only, at.frame) : viaGoogle(tabId, site, google, at.frame))
        return null
      }
    } catch {
      // Refused (a hidden field, a form posting elsewhere) or gone: the picker asks instead.
    }
  }
  // Locked: which sites have logins can't be told, so the page shows a small prompt in its corner instead of the
  // list, Sign in with Plaintext? Unlock there signs in once Plaintext is open (`onUnlockPrompt`). Not on a step
  // just submitted, nor right after signing out, nor where the person said Not now.
  if (locked) {
    if (quiet || again || signedOut) return null
    await tell(tabId, 'asked')
    return { unlock: true }
  }
  if (!p.picker || quiet) return null
  if (!looking.has(now)) return now.over ? { later: true } : null
  const more = button && { passkeys: true }
  if (!rows.length && !by.length && !google && !keys.length) return more || null
  // The step of a page that's gone, which took its time: the list a frame of the next one has stays. (One still there,
  // whose address changed meanwhile, asks again once the person goes into its field, and then of the address it has.)
  const has = (await chrome.storage.session.get(`picker:${tabId}`))[`picker:${tabId}`]?.at
  if (has && has.frame !== at.frame && (await tabPage(tabId).catch(() => null)) !== now.url) return { later: true }
  return { nonce: await offer(tabId, { ...msg, passkey: now.passkey, ...(now.typed !== null && { typed: now.typed, mine: true }) }, at), ...more }
}

/** The page began waiting for a passkey (conditional mediation): its list shows those it takes, and a page whose step
 *  had nothing to offer is looked at again. Not in a sign-in Plaintext just went on with. */
export async function onPasskeyWaiting(tabId, frame) {
  if (ports.has(tabId)) return toPicker(ports.get(tabId), { refresh: true })
  const flow = await flowOf(tabId)
  if (!Object.values(flow?.steps ?? {}).some((at) => Date.now() - at < LOOP_MS)) await tell(tabId, 'look', {}, frame)
}

/** The person went into a card's, an identity's or a new password's field (content.js `offerList`): the picker with their
 *  cards or identities, or a new password to use, unless there are none or it's off or put off here. Locked, it offers
 *  Unlock, so whether there are any can't be told. */
export async function onCard(ops, tabId, page, msg = {}, at, frame) {
  const kind = frame == null && LISTS.has(msg.kind) ? msg.kind : 'card'
  const p = await prefs()
  if (!p.picker || (await putOff(p, siteOf(hostOf(page)), kind))) return null
  try {
    const { rows } = await ops.list(tabId)
    if (kind !== 'new' && !ofKind(rows, kind).length) return null
  } catch (e) {
    if (e.name !== 'locked' && e.name !== 'app_closed') return null
  }
  return offerIn(tabId, page, { ...msg, kind }, at, frame)
}
/** The picker offered to the page's content script, or for a card field in a payment provider's frame, to the page
 *  around it, which draws the list over that frame (it's too small to hold it). `box`: the field's, within the frame.
 *  `deep`: that frame is within another of the page's, which must be one that may hold it. `holder`: the field is for the
 *  name or address of a card's holder, which a frame beside it must take the number of. */
async function offerIn(tabId, page, msg, at, frame) {
  const inner = frame != null && (msg.deep || msg.holder) ? await cardInside(tabId, page, frame, msg.holder === true) : {}
  if (!inner) return null
  for (const s of lookingAt(tabId)) {
    // Another frame's asks again once the person goes into its field.
    s.over = s.frame !== at.frame
    looking.delete(s)
  }
  const nonce = await offer(tabId, msg, at, frame)
  if (frame == null) return { nonce }
  const [left, top, right, bottom] = ['left', 'top', 'right', 'bottom'].map((k) => (Number(msg.box?.[k]) || 0) + (inner[/left|right/.test(k) ? 'left' : 'top'] ?? 0))
  await chrome.tabs.sendMessage(tabId, { action: 'picker', op: 'frame', nonce, box: { left, top, right, bottom }, from: frame }, { frameId: 0 }).catch(() => {})
  return { shown: true }
}
const ofKind = (rows, kind) => rows.filter((r) => r.kind === kind)

// ---------- What the pages send: the content script's steps and clicks, and the picker's frame ----------

/** The content script's messages these answer (the background's `answer`), outside its one-at-a-time `serial`. */
export const AUTO = new Set(['ownFrame', 'loginStep', 'cardStep', 'cardInside', 'cardLeft', 'pickerOpen', 'pickerKey', 'pickerTyped', 'pickerShown', 'googleClicked', 'googleAccount', 'signedOut', 'unlockPrompt'])

/** Those a card field in a payment provider's frame sends. */
const CARD = new Set(['cardStep', 'cardInside', 'cardLeft', 'pickerOpen', 'pickerKey'])

/** One of AUTO from a tab's content script; anything else, or from anywhere else, gets null. */
export async function fromLoginPage(ops, msg, sender) {
  const framed = CARD.has(msg.action) ? cardPage(sender) : null
  const page = framed ?? loginPage(sender)
  if (!page) return null
  const tabId = sender.tab.id
  const frame = framed ? sender.frameId : undefined
  // Where the list goes: a payment provider's is the page's.
  const at = framed ? { frame: 0, origin: new URL(page).origin } : { frame: sender.frameId, origin: new URL(sender.url).origin }
  switch (msg.action) {
    case 'ownFrame':
      return intoOwnFrame(sender).then(() => null)
    case 'loginStep':
      return onStep(ops, tabId, page, msg, at, sender.tab.url)
    case 'cardStep':
      return onCard(ops, tabId, page, msg, at, frame)
    // Whether a provider's frame within another frame is one that takes a card, or one for its holder has a card's beside it.
    case 'cardInside':
      return framed ? Boolean(await cardInside(tabId, page, frame, msg.holder === true)) : null
    // Between a payment provider's frame and the page that shows its list: the person typed in that field or left it
    // (`hide`), left it for something outside its frame, which may be the list (`away`), or the page closed the list
    // (`closed`).
    case 'cardLeft':
      return ['hide', 'away', 'closed'].includes(msg.op) ? tell(tabId, msg.op, { from: frame, deep: msg.deep === true }).then(() => null) : null
    case 'pickerOpen':
      return onMark(tabId, page, framed ? { ...msg, kind: 'card' } : msg, at, frame)
    case 'unlockPrompt':
      return onUnlockPrompt(ops, tabId, page, msg.op)
    case 'pickerKey':
      return onKey(tabId, msg.key).then(() => null)
    case 'pickerTyped':
      return onTyped(tabId, msg.typed, sender.frameId).then(() => null)
    // Shown again, kept from before: what it lists may have changed. Or its page's passkey button is there now.
    case 'pickerShown':
      return onShown(tabId, msg, sender.frameId).then(() => null)
    case 'signedOut':
      return onSignedOut(tabId, page).then(() => null)
    case 'googleClicked':
      return onGoogleClick(tabId, page).then(() => null)
    case 'googleAccount':
      return onAccountClick(tabId, page, msg.email).then(() => null)
  }
  return null
}

/** The account picker's frame (picker.html): an extension page, but one any web page can load, so whatever it asks
 *  goes to `fromPickerFrame` and nowhere else (but a built-in logo's tile, which is no secret), before the background
 *  looks at whether it's one of its own pages. Its
 *  address may be Chrome's per-session one (`use_dynamic_url`), so it's known by its path. */
export function pickerFrame(sender) {
  try {
    const u = new URL(sender.url)
    return /^(chrome|moz|safari-web)-extension:$/.test(u.protocol) && u.pathname === '/picker.html'
  } catch {
    return false
  }
}

/** The picker frame's questions: only `picker`'s, for the tab it's in, with the nonce the tab's content script was
 *  given (`fromPicker`). */
export const fromPickerFrame = (ops, msg, sender) => (msg?.action === 'picker' && sender.tab?.id != null ? fromPicker(ops, sender.tab.id, msg) : null)

// The picker's frame in each tab, over a port (Firefox passes neither the background's messages nor storage.session's
// changes to an extension frame in a web page): kept once it names the nonce offered there.
const ports = new Map()

/** A port from the picker's frame in a tab (`runtime.onConnect`); any other is left alone. */
export function onPickerPort(port) {
  if (port.name !== 'picker' || port.sender?.id !== chrome.runtime.id || !pickerFrame(port.sender) || port.sender.tab?.id == null) return
  const tabId = port.sender.tab.id
  port.onMessage.addListener(async (m) => {
    const rec = (await chrome.storage.session.get(`picker:${tabId}`))[`picker:${tabId}`]
    if (rec && m?.nonce === rec.nonce) ports.set(tabId, port)
  })
  port.onDisconnect.addListener(() => ports.get(tabId) === port && ports.delete(tabId))
}
const toPicker = (port, msg) => {
  try {
    port?.postMessage(msg)
  } catch {}
}

/** ↑, ↓ or Enter in the field, where the browser keeps the focus out of the picker's frame (Firefox): to the frame,
 *  which moves along its list or picks. */
export async function onKey(tabId, key) {
  if (/^(ArrowDown|ArrowUp|Enter)$/.test(key)) toPicker(ports.get(tabId), { key })
}

async function onShown(tabId, msg, frame) {
  if (msg.passkey === true) {
    const [now] = lookingAt(tabId, frame)
    if (now) return void (now.passkey = true)
    const k = `picker:${tabId}`
    const rec = (await chrome.storage.session.get(k))[k]
    if (rec && rec.at.frame !== frame) return
    if (rec && !LISTS.has(rec.kind)) await chrome.storage.session.set({ [k]: { ...rec, passkey: true } })
    return onPasskeyWaiting(tabId, frame)
  }
  if (typeof msg.typed === 'string') await onTyped(tabId, msg.typed, frame)
  toPicker(ports.get(tabId), { refresh: true })
}

/** The person typed in the username field: the list goes by it from now on, on the password step after it too. */
async function onTyped(tabId, typed, frame) {
  const [now] = lookingAt(tabId, frame)
  if (now) return void (now.typed = String(typed ?? '').slice(0, 256))
  const k = `picker:${tabId}`
  const rec = (await chrome.storage.session.get(k))[k]
  if (!rec || LISTS.has(rec.kind) || rec.at.frame !== frame) return
  const mine = String(typed ?? '').slice(0, 256)
  toPicker(ports.get(tabId), { typed: mine })
  await chrome.storage.session.set({ [k]: { ...rec, mine } })
}

// Unlocked (in the popup, say) while a picker shows Unlock: it lists the page's logins. (`?.`: the module also loads
// under Node, through app.js, in the wasm bridge's test.)
// And tabs that asked to sign in once unlocked (the locked prompt) look at their login step again, which signs in.
globalThis.chrome?.storage?.onChanged.addListener(async (c, area) => {
  if (area !== 'session' || !Object.keys(c).some((k) => k.startsWith('session:') && c[k].newValue)) return
  for (const p of ports.values()) toPicker(p, { refresh: true })
  const all = await chrome.storage.session.get(null).catch(() => ({}))
  const waiting = Object.keys(all).filter((k) => k.startsWith('wait:'))
  await chrome.storage.session.remove(waiting).catch(() => {})
  for (const k of waiting) await tell(Number(k.slice(5)), 'relook')
})

/** The prompt a locked login step shows: `unlock` opens Plaintext (the app's own unlock when paired, else the
 *  toolbar popup) and signs the tab in once it's open; `quiet` is Not now, for a day on the site, as the picker's. */
export async function onUnlockPrompt(ops, tabId, page, op) {
  if (op === 'quiet') return setIn('quiet', siteOf(hostOf(page)), Date.now() + QUIET_MS).then(() => true)
  if (op !== 'unlock') return null
  if (!ops.unlock) {
    // The popup unlocks with the password; the tab is told to look again once a session appears (below).
    await chrome.storage.session.set({ [`wait:${tabId}`]: true })
    try {
      await chrome.action.openPopup()
      return true
    } catch {
      return false
    }
  }
  try {
    await ops.unlock()
  } catch (e) {
    // Nothing could start the app: the page says to open it.
    if (e.name === 'no_app' || e.name === 'app_closed') return 'no_app'
    throw e
  }
  await tell(tabId, 'relook')
  return true
}

/** The popup's Fill and the keyboard shortcut: fill `key`/`vault`/`id`, and with Sign in automatically on, press the
 *  page's button and go on through the sign-in's next steps by themselves, as a pick in the picker does. Where it
 *  can't sign in by itself (a field out of view), it only fills. `fill` is the caller's own (already one core call
 *  at a time). */
export async function fillAndGo(fill, tabId, key, vault, id) {
  if (await fillBox(tabId, { account: key, vault, id })) return true
  if (!(await prefs()).auto) return fill(tabId, key, vault, id)
  const hints = await hintsOf(tabId)
  const kind = KINDS.has(hints?.kind) ? hints.kind : 'password'
  const flow = await flowOf(tabId)
  const steps = stepsWith({ account: key, vault, id }, kind, flow)
  try {
    await fill(tabId, key, vault, id, { submit: true, remember: { auto: true, steps } })
  } catch (e) {
    if (e.name !== 'refused') throw e
    return fill(tabId, key, vault, id)
  }
  const page = await tabPage(tabId).catch(() => null)
  if (page) await setUsed(tabId, siteOf(hostOf(page)), { key, vault, id })
  return true
}

/** The mark in a login or card field, clicked: the picker, even on a site where it was closed with Not now. */
export async function onMark(tabId, page, msg, at, frame) {
  if (!(await prefs()).picker) return null
  return offerIn(tabId, page, msg, at, frame)
}

/** Start through the site's Google button: the next steps (in this tab, or the popup it opens) sign in as the Google
 *  login used here last time, or pick the account remembered from Google's chooser. */
async function viaGoogle(tabId, site, google, frame) {
  // A new sign-in: only its own steps count for the loop guard.
  const steps = { way: Date.now() }
  await rememberFill(tabId, google.key, google.vault, google.id, { auto: true, steps, username: google.email ?? '', email: google.email ?? '' })
  // (A private window's sites aren't remembered.)
  if (!(await isPrivate(tabId))) await chrome.storage.session.set({ [`idp:${tabId}`]: { site, at: Date.now() } })
  await setUsed(tabId, site, { google: true })
  await tell(tabId, 'clickWay', { way: 'Google' }, frame)
}

/** Sign in to `r`, a login of this site, with the provider saved in it: through the site's own button in `frame`, and then on the
 *  provider's pages as the account the login names, by the usual rules. */
async function signInBy(tabId, site, r, frame) {
  const email = mail(r)
  if (r.way === 'Google') {
    // With the Google login that went on with it last time, if that's the same account.
    const known = (await map('google'))[site]
    await viaGoogle(tabId, site, known && (!email || lower(known.email) === email) ? known : { email }, frame)
  } else {
    await rememberFill(tabId, undefined, undefined, undefined, { auto: true, steps: { way: Date.now() }, username: r.username, email: lower(r.username) })
    await chrome.storage.session.remove(`idp:${tabId}`) // Google's button, clicked before this one
    await tell(tabId, 'clickWay', { way: r.way }, frame)
  }
  await setUsed(tabId, site, { key: r.account, vault: r.vault, id: r.id, way: true })
}

/** The popup's *Sign in* on a login without a password, whose provider's button is on the page. */
export async function signInFromPopup(rows, { tabId, key, vault, id }) {
  const r = logins(rows).find((x) => x.sign_in && same(x, { key, vault, id }))
  const page = r && (await tabPage(tabId))
  if (!page) throw fail('not_found', /* i18n */ 'That login isn’t saved for this page any more.')
  // The page's own button, or else that of one frame that has it.
  const has = (hints) => waysOf(hints ?? {}).includes(r.sign_in)
  const frame = has(await topHints(tabId)) ? 0 : await loginFrame(tabId, page, has)
  if (frame == null) throw fail('refused', /* i18n */ 'This page has no {provider} button Plaintext knows.', { provider: r.sign_in })
  await signInBy(tabId, siteOf(hostOf(page)), { ...r, way: r.sign_in }, frame)
  return true
}

/** The content script's report of a click on the site's own "Sign in with Google": what's picked next, in this tab
 *  or the popup it opens, is that site's Google login. */
export async function onGoogleClick(tabId, page) {
  if (await isPrivate(tabId)) return
  const site = siteOf(hostOf(page))
  await chrome.storage.session.set({ [`idp:${tabId}`]: { site, at: Date.now() } })
  await setIn('google', site, { ...((await map('google'))[site] ?? {}), at: Date.now() })
  await setIn('used', site, { google: true })
}

/** The site whose Google button opened this tab (or its opener) moments ago, if any. */
async function idpOf(tabId) {
  const opener = await chrome.tabs.get(tabId).then((t) => t.openerTabId, () => null)
  for (const t of [tabId, opener]) {
    if (t == null) continue
    const i = (await chrome.storage.session.get(`idp:${t}`).catch(() => ({})))[`idp:${t}`]
    if (i && Date.now() - i.at <= IDP_MS) return i
  }
  return null
}

/** An account the person clicked in Google's account chooser, after a site's Google button: that site's. */
export async function onAccountClick(tabId, page, email) {
  const i = await idpOf(tabId)
  if (!i || typeof email !== 'string' || !/^[^@\s]+@[^@\s]+$/.test(email) || siteOf(hostOf(page)) === i.site) return
  await setIn('google', i.site, { ...((await map('google'))[i.site] ?? {}), at: Date.now(), email: email.toLowerCase() })
}

/** A login filled in a tab (any way: the popup, the shortcut, the picker): when a site's Google button led there,
 *  it's that site's Google login from now on. */
export async function noteFill(tabId, page, key, vault, id, username) {
  const i = await idpOf(tabId)
  if (!i || !page || siteOf(hostOf(page)) === i.site) return
  await setIn('google', i.site, { at: Date.now(), key, vault, id, email: lower(username) || undefined })
}

/** To the tab's content scripts, whichever frame has the picker (with `nonce`, only that one), or to the one in `frame`. */
const tell = (tabId, op, extra = {}, frame) => chrome.tabs.sendMessage(tabId, { action: 'picker', op, ...extra }, ...(frame === undefined ? [] : [{ frameId: frame }])).catch(() => {})

/** The keyboard shortcut's login: the one the picker would put first for the page's step, if any. */
export async function best(tabId, rows) {
  const hints = await hintsOf(tabId)
  const page = await tabPage(tabId).catch(() => null)
  if (!hints || !page) return null
  const kind = hints.kind === 'code' ? 'code' : 'password'
  return choose(logins(rows), hints, await flowOf(tabId), await lastUsed(tabId, siteOf(hostOf(page))), fits(kind))
}

// ---------- The picker's frame (picker.html, an extension page in the tab) ----------

/** What the picker in `tabId` asks; `msg.nonce` must be the one offered there last. */
export async function fromPicker(ops, tabId, msg) {
  const k = `picker:${tabId}`
  const rec = (await chrome.storage.session.get(k))[k]
  if (!rec || typeof msg.nonce !== 'string' || rec.nonce !== msg.nonce) throw fail('refused', /* i18n */ 'This list is out of date. Click into the field again.')
  const page = await tabPage(tabId)
  if (!page) throw fail('refused', /* i18n */ 'Plaintext fills only web pages (http and https).')
  const site = siteOf(hostOf(page))
  const { nonce, at } = rec
  switch (msg.op) {
    case 'rows':
      return rowsFor(ops, tabId, page, rec)
    case 'pick': {
      const { rows } = await rowsFor(ops, tabId, page, rec)
      const r = rows.find((x) => x.account === msg.key && x.vault === msg.vault && x.id === msg.id && x.credential === msg.credential && x.way === msg.way)
      if (!r) throw LISTS.has(rec.kind) ? fail('not_found', /* i18n */ 'This item is no longer here.') : fail('not_found', /* i18n */ 'That login isn’t saved for this page any more.')
      if (LISTS.has(rec.kind)) await ops.fillItem(tabId, r.account, r.vault, r.id, [r.title, r.username].filter(Boolean).join(', ') || (rec.kind === 'card' ? 'Payment Card' : 'Identity'), rec.frame)
      else if (r.credential) {
        await ops.passkeys.sign(tabId, at, { account: r.account, vault: r.vault, id: r.id, credential: r.credential, seen: msg.seen === true }, r.waits)
        await setUsed(tabId, site, { key: r.account, vault: r.vault, id: r.id })
        await noteFill(tabId, page, r.account, r.vault, r.id, r.username)
      } else if (r.way) {
        // First, as the button may leave the page.
        await chrome.storage.session.remove(k)
        await tell(tabId, 'hide', { nonce })
        await signInBy(tabId, site, r, at.frame)
        return true
      } else {
        const kind = rec.kind
        const flow = await flowOf(tabId)
        if ((await prefs()).auto) await signIn(ops, tabId, page, r, kind, flow, false, at.frame)
        else {
          // Sign in automatically off: the person presses the page's button, and the next step's list has this login first.
          await ops.fill(tabId, r.account, r.vault, r.id, { view: true, frame: at.frame, remember: { steps: (same(r, flow) && flow.steps) || {}, username: r.username, frame: at.frame } })
          await setUsed(tabId, site, { key: r.account, vault: r.vault, id: r.id })
        }
      }
      await chrome.storage.session.remove(k)
      await tell(tabId, 'hide', { nonce })
      return true
    }
    // A new password, like the ones the popup's generator last made, into the page's new-password fields.
    case 'generate': {
      if (rec.kind !== 'new') break
      const { generator } = await chrome.storage.local.get('generator').catch(() => ({}))
      await ops.newPassword(tabId, generator ?? { type: 'random', length: 20, digits: true, symbols: true })
      await chrome.storage.session.remove(k)
      await tell(tabId, 'hide', { nonce })
      return true
    }
    case 'google': {
      const google = (await map('google'))[site]
      if (!rec.ways.includes('Google') || !google) throw fail('refused', /* i18n */ 'This page has no {provider} button Plaintext knows.', { provider: 'Google' })
      await chrome.storage.session.remove(k)
      await tell(tabId, 'hide', { nonce })
      await viaGoogle(tabId, site, google, at.frame)
      return true
    }
    // Not now (for a day), or never here, whichever list.
    case 'quiet':
    case 'never':
      if (msg.op === 'never' && (await isPrivate(tabId))) break
      if (msg.op === 'never') await keepNever(site)
      else await setIn('quiet', LISTS.has(rec.kind) ? `${rec.kind}:${site}` : site, Date.now() + QUIET_MS)
      await chrome.storage.session.remove(k)
      await tell(tabId, 'quiet', { nonce })
      return true
    case 'close':
      await tell(tabId, 'back', { nonce })
      return true
    // The popup opens on this next (tabs.js `takeWanted`): its generator, or its New login.
    case 'open':
      if (!['generate', 'new'].includes(msg.view)) break
      await chrome.storage.session.set({ [`want:${tabId}`]: { view: msg.view, at: Date.now() } })
      return true
    case 'size':
      await tell(tabId, 'size', { nonce, h: Math.max(0, Math.min(480, Number(msg.h) || 0)) })
      return true
    case 'unlock':
      if (!ops.unlock) throw fail('refused', /* i18n */ 'Unlock Plaintext in its toolbar button.')
      await ops.unlock()
      return rowsFor(ops, tabId, page, rec)
  }
  throw fail('refused', `unknown picker request ${msg.op}`)
}

/** The picker's list: titles and usernames only (no secret), passkeys and then logins, the likeliest first; of a card, its network and last four
 *  digits. */
async function rowsFor(ops, tabId, page, rec) {
  const site = siteOf(hostOf(page))
  let google = rec.ways.includes('Google') ? (await map('google'))[site] : null
  let rows = []
  let keys = []
  let several = false
  let locked = false
  try {
    const all = await ops.list(tabId)
    several = Boolean(all.several)
    if (rec.kind === 'card' || rec.kind === 'identity') rows = ofKind(all.rows, rec.kind)
    else if (['username', 'password', 'code', 'way'].includes(rec.kind)) {
      const by = rec.kind === 'code' ? [] : signedInBy(all.rows, rec.ways)
      rows = [...usable(all.rows, rec.kind), ...by]
      // Saved in a login, it isn't offered a second time for being remembered here.
      if (google && by.some((r) => r.way === 'Google' && sameGoogle(r, google))) google = null
      if (rec.kind === 'username' || rec.kind === 'password') keys = await passkeysFor(ops, tabId, rec.at, all.rows, rec.passkey)
    }
  } catch (e) {
    if (e.name !== 'locked' && e.name !== 'no_app' && e.name !== 'app_closed') throw e
    // (Google, remembered for a page with only such buttons, needs nothing unlocked.)
    locked = rec.kind !== 'way' || !google
  }
  if (!LISTS.has(rec.kind)) {
    const [flow, last] = [await flowOf(tabId), await lastUsed(tabId, site)]
    keys = keys.map((k) => ({ ...k, username: k.user || k.username }))
    rows = [...ordered(keys, rec, flow, last), ...ordered(rows, rec, flow, last)]
  }
  return {
    host: hostOf(page),
    // What "never here" covers. Not in a private window: nothing kept says which sites one was on.
    site: (await isPrivate(tabId)) ? null : site,
    locked,
    kind: rec.kind,
    // A pick presses nothing: said so in the row.
    fills: !(await prefs()).auto,
    typed: rec.mine ?? '',
    unlock: Boolean(ops.unlock),
    rows: rows.map((r) => ({ account: r.account, account_name: several ? r.account_name || r.account : null, vault: r.vault, id: r.id, title: r.title, username: r.username || r.subtitle, brand: r.brand, ...(r.credential && { credential: r.credential, waits: r.waits }), ...(r.way && { way: r.way }) })),
    google: google ? { email: google.email ?? null } : null,
  }
}

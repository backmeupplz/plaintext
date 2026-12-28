// Signing in by itself, and the account picker in login fields (DESIGN "Signing in by itself"), for every way of
// filling: background.js's own accounts, and the Plaintext app's vaults (lib/app.js), once paired or in Safari
// (safari.js). Each hands these functions `ops`:
//   list(tabId)    the tab's rows as `list` gives them ({rows}); throws `locked` while nothing is unlocked
//   fill(tabId, key, vault, id, {submit, quiet, remember})   fillLogin, which with `submit` also presses the page's
//                  sign-in button; `quiet` for a page load's doing, which isn't someone using Plaintext (the idle
//                  lock isn't put off); `remember` goes into the tab's filled:<tabId> with the login
//   fillItem(tabId, key, vault, id, picked, frame)   a card, picked in the list under a card field (`picked`, its name;
//                  `frame`, the payment provider's frame that field is in, if any)
//   unlock()       the app's own unlock prompt, when paired and in Safari; null otherwise (the popup unlocks, with
//                  the password)
//
// The page only ever learns that something filled and pressed its button, as when the person does. What it
// reports (the step it's on, the email addresses it shows, whether it has a Google button) only steers the choice;
// the login must still be saved for the page (`fillLogin` checks it with the browser's own address for the tab),
// and its secrets go nowhere but into that page's fields.
//
// What's kept:
//   local    autofill {auto, picker, v}   the two settings: Sign in automatically and the picker (both on; `v`
//                                      2 once saved since Sign in automatically turned on by default). Safari has
//                                      no settings page: there they're the Mac app's (`settingsFrom`).
//            used {site: {key, vault, id} | {google: true}}   the login last signed in with on each site (ids only):
//                                      first in the picker, and the shortcut's when nothing else decides; neither read nor written in a private window (`lastUsed`)
//            quiet {site: until}       sites where the person closed the picker with Not now, for a day (its cards
//                                      under `card:<site>`)
//            google {site: {at, key, vault, id, email}}   sites where the person used the site's "Sign in with
//                                      Google", and the Google login (or the account picked in Google's own
//                                      account chooser) they went on with there
//   session  filled:<tabId>            (tabs.js) the login chosen in the tab, which later steps of the same sign-in
//                                      go on with, and when each step was submitted (the loop guard)
//            picker:<tabId> {nonce, kind, emails, typed, google, frame}   the picker offered in the tab; only a frame
//                                      that names its nonce gets answers. `frame`: the payment provider's, whose card
//                                      field it's for
//            want:<tabId> {view, at}    what the picker's Generate a password or New login has the popup open on
//            wait:<tabId> true          the tab asked to be signed in once Plaintext unlocks (the prompt shown on
//                                      a login step while locked)
//            idp:<tabId> {site, at}    the tab (or popup) the site's Google button opened, whose Google login is
//                                      remembered for the site
import { cardInside, cardPage, fail, FILLED_FOR_MS, hintsOf, hostOf, isPrivate, loginPage, rememberFill, siteOf, tabPage } from './tabs.js'

/** A step submitted again this soon after Plaintext submitted it (a wrong password, a captcha, a code that didn't
 *  take) stops the automatic sign-in: the picker shows instead. */
const LOOP_MS = 2 * 60_000
/** Not now keeps the picker from opening by itself on the site for a day (the mark in the field still opens it). */
const QUIET_MS = 24 * 3600_000
/** From the click on a site's Google button to Google's pages: what's picked there is that site's Google login. */
const IDP_MS = 5 * 60_000
/** Sites remembered in each of `used`, `quiet` and `google`; the oldest go first. */
const KEEP = 500

let saved = async () => (await chrome.storage.local.get('autofill').catch(() => ({}))).autofill
/** Where the settings come from instead of storage.local: in Safari, the Mac app's Settings (safari.js). */
export const settingsFrom = (f) => {
  saved = f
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
  await chrome.storage.local.set({ [name]: m }).catch(() => {})
}

/** In a private window (`isPrivate`), the login last used outside it decides nothing, and what's used in it isn't
 *  remembered. */
export const lastUsed = async (tabId, site) => ((await isPrivate(tabId)) ? undefined : (await map('used'))[site])
export const setUsed = async (tabId, site, value) => {
  if (!(await isPrivate(tabId))) await setIn('used', site, value)
}

const same = (r, x) => Boolean(x) && r.account === x.key && r.vault === x.vault && r.id === x.id
const lower = (s) => String(s ?? '').trim().toLowerCase()

/** The page's own logins (`list` matched them with site::matches, so never an https login on an http page). */
const logins = (rows) => rows.filter((r) => r.here && r.kind === 'login')
/** Whether a login can do a step: a password, or for a code step a one-time code. */
const fits = (kind) => (r) => (kind === 'code' ? r.has_totp : r.has_password)
const usable = (rows, kind) => logins(rows).filter(fits(kind))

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
 *  with no username field (`alone`) that names an email no login has is someone else's account: nothing then. */
export function choose(rows, { emails = [], typed = '', alone = false }, flow, last, ok = () => true) {
  const said = new Set([...emails, typed, flow?.email].map(lower).filter(Boolean))
  const named = rows.filter((r) => said.has(lower(r.username)))
  if (lower(typed) && !named.some((r) => lower(r.username) === lower(typed))) return null
  if (alone && !named.length && emails.length && rows.every((r) => String(r.username ?? '').includes('@'))) return null
  const pool = named.length ? named : rows
  const r = pool.find((r) => same(r, flow)) ?? (pool.length === 1 ? pool[0] : (pool.find((r) => same(r, last)) ?? null))
  return r && ok(r) ? r : null
}

/** The picker's order: the one `choose` would take first, then those the page names, then the rest. */
function ordered(rows, hints, flow, last) {
  const said = new Set([...(hints.emails ?? []), hints.typed, flow?.email].map(lower).filter(Boolean))
  const score = (r) => (same(r, flow) ? 3 : 0) + (said.has(lower(r.username)) ? 2 : 0) + (same(r, last) ? 1 : 0)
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

/** Fill `r` and press the page's button, then remember it: for the next steps of this sign-in (with when this
 *  step was submitted) and as the site's last used. */
async function signIn(ops, tabId, page, r, kind, flow, quiet) {
  const steps = stepsWith(r, kind, flow)
  await ops.fill(tabId, r.account, r.vault, r.id, { submit: true, quiet, remember: { auto: true, steps, username: r.username } })
  await setUsed(tabId, siteOf(hostOf(page)), { key: r.account, vault: r.vault, id: r.id })
}

async function offer(tabId, msg, frame) {
  const nonce = crypto.randomUUID()
  const emails = (Array.isArray(msg.emails) ? msg.emails : []).filter((e) => typeof e === 'string').slice(0, 20)
  await chrome.storage.session.set({ [`picker:${tabId}`]: { nonce, kind: msg.kind === 'card' || KINDS.has(msg.kind) ? msg.kind : 'password', emails, typed: String(msg.typed ?? '').slice(0, 256), google: Boolean(msg.google), frame } })
  return nonce
}

const KINDS = new Set(['username', 'password', 'code', 'google', 'chooser', 'methods'])
/** After a click on Sign out (or Use another account), how long nothing signs in by itself on that site in that tab. */
const OUT_MS = 10 * 60_000

/** The person signed out (or went to switch accounts) on this page. */
export async function onSignedOut(tabId, page) {
  await chrome.storage.session.set({ [`out:${tabId}`]: { site: siteOf(hostOf(page)), at: Date.now() } })
}

/** A login step the page's content script found (`kind`: username, password, code; google, a page with only
 *  the site's Google button; chooser, an account chooser listing `emails`; methods, Google's list of ways to prove
 *  it's you, with its Authenticator among them). Signs in by itself when the rules allow, else answers `{nonce}` to
 *  show the picker, `{choose}` to pick that account in a chooser, `{authenticator}` to pick that way, or null. `page`
 *  is the browser's word for the tab. */
export async function onStep(ops, tabId, page, msg) {
  const kind = msg.kind
  // A page that settled without a login step: the sign-in going on in this tab got through, so its steps no longer
  if (!KINDS.has(kind)) return null
  const p = await prefs()
  if (!p.auto && !p.picker) return { off: true }
  const site = siteOf(hostOf(page))
  const flow = await flowOf(tabId)
  const again = looped(flow, kind)
  // The sign-in this step goes on with, if any: what's chosen in one doesn't decide the next.
  const going = anew(flow, kind) ? null : flow
  // A sign-in the person started from the picker (or "Continue with Google") goes on by itself, whatever the setting;
  // never right after the person signed out here (or went to switch accounts), and never without a button that says
  // it signs in (a password asked again before a deletion or a payment is filled at most, from the picker).
  const out = (await chrome.storage.session.get(`out:${tabId}`).catch(() => ({})))[`out:${tabId}`]
  const signedOut = out?.site === site && Date.now() - out.at < OUT_MS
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

  const google = msg.google ? (await map('google'))[site] : null
  const last = await lastUsed(tabId, site)
  let all = []
  let locked = false
  if (kind === 'google') {
    // Only a Google button: nothing to do on a site where it wasn't used.
    if (!google) return null
  } else {
    try {
      all = logins((await ops.list(tabId)).rows)
    } catch (e) {
      // The app not running counts as locked where the host can start it (`app_closed`): its Unlock does. With
      // nothing to start it (`no_app`), the page shows nothing.
      if (e.name !== 'locked' && e.name !== 'app_closed') return null
      locked = true
    }
  }
  const rows = all.filter(fits(kind))
  if (automatic && !locked) {
    // Several logins and nothing that says which: the picker asks, whichever was used last (#1955).
    const r = kind === 'google' ? null : choose(all, msg, going, null, fits(kind))
    try {
      if (r) {
        await signIn(ops, tabId, page, r, kind, flow, true)
        return null
      }
      // Last time this site went through Google: through Google again (Google's own pages then follow the rules).
      if (google && last?.google && !rows.length && p.auto) {
        await viaGoogle(tabId, site, google)
        return { google: true }
      }
    } catch {
      // Refused (a hidden field, a form posting elsewhere) or gone: the picker asks instead.
    }
  }
  const quiet = (await map('quiet'))[site] > Date.now()
  // Locked: which sites have logins can't be told, so the page shows a small prompt in its corner instead of the
  // list, Sign in with Plaintext? Unlock there signs in once Plaintext is open (`onUnlockPrompt`). Not on a step
  // just submitted, nor right after signing out, nor where the person said Not now.
  if (locked) return !quiet && !again && !signedOut ? { unlock: true } : null
  if (!p.picker || quiet) return null
  if (!rows.length && !google) return null
  return { nonce: await offer(tabId, msg) }
}

/** The person went into a card field (content.js `offerCards`): the picker with their cards, unless there are none or
 *  it's off or put off here. Locked, it offers Unlock, so whether there are any can't be told. */
export async function onCard(ops, tabId, page, msg = {}, frame) {
  if (!(await prefs()).picker || (await map('quiet'))[`card:${siteOf(hostOf(page))}`] > Date.now()) return null
  try {
    if (!cards((await ops.list(tabId)).rows).length) return null
  } catch (e) {
    if (e.name !== 'locked' && e.name !== 'app_closed') return null
  }
  return offerIn(tabId, page, { ...msg, kind: 'card' }, frame)
}
/** The picker offered to the page's content script, or for a card field in a payment provider's frame, to the page
 *  around it, which draws the list over that frame (it's too small to hold it). `box`: the field's, within the frame.
 *  `deep`: that frame is within another of the page's, which must be one that may hold it. `holder`: the field is for the
 *  name or address of a card's holder, which a frame beside it must take the number of. */
async function offerIn(tabId, page, msg, frame) {
  const at = frame != null && (msg.deep || msg.holder) ? await cardInside(tabId, page, frame, msg.holder === true) : {}
  if (!at) return null
  const nonce = await offer(tabId, msg, frame)
  if (frame == null) return { nonce }
  const [left, top, right, bottom] = ['left', 'top', 'right', 'bottom'].map((k) => (Number(msg.box?.[k]) || 0) + (at[/left|right/.test(k) ? 'left' : 'top'] ?? 0))
  await chrome.tabs.sendMessage(tabId, { action: 'picker', op: 'frame', nonce, box: { left, top, right, bottom }, from: frame }, { frameId: 0 }).catch(() => {})
  return { shown: true }
}
const cards = (rows) => rows.filter((r) => r.kind === 'card')

// ---------- What the pages send: the content script's steps and clicks, and the picker's frame ----------

/** The content script's messages these answer (the background's `answer`), outside its one-at-a-time `serial`. */
export const AUTO = new Set(['loginStep', 'cardStep', 'cardInside', 'cardLeft', 'pickerOpen', 'pickerKey', 'googleClicked', 'googleAccount', 'signedOut', 'unlockPrompt'])

/** Those a card field in a payment provider's frame sends. */
const CARD = new Set(['cardStep', 'cardInside', 'cardLeft', 'pickerOpen', 'pickerKey'])

/** One of AUTO from a tab's content script; anything else, or from anywhere else, gets null. */
export async function fromLoginPage(ops, msg, sender) {
  const framed = CARD.has(msg.action) ? cardPage(sender) : null
  const page = framed ?? loginPage(sender)
  if (!page) return null
  const tabId = sender.tab.id
  const frame = framed ? sender.frameId : undefined
  switch (msg.action) {
    case 'loginStep':
      return onStep(ops, tabId, page, msg)
    case 'cardStep':
      return onCard(ops, tabId, page, msg, frame)
    // Whether a provider's frame within another frame is one that takes a card, or one for its holder has a card's beside it.
    case 'cardInside':
      return framed ? Boolean(await cardInside(tabId, page, frame, msg.holder === true)) : null
    // Between a payment provider's frame and the page that shows its list: the person typed in that field or left it
    // (`hide`), left it for something outside its frame, which may be the list (`away`), or the page closed the list
    // (`closed`).
    case 'cardLeft':
      return ['hide', 'away', 'closed'].includes(msg.op) ? tell(tabId, msg.op, { from: frame, deep: msg.deep === true }).then(() => null) : null
    case 'pickerOpen':
      return onMark(tabId, page, framed ? { ...msg, kind: 'card' } : msg, frame)
    case 'unlockPrompt':
      return onUnlockPrompt(ops, tabId, page, msg.op)
    case 'pickerKey':
      return onKey(tabId, msg.key).then(() => null)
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
export async function onMark(tabId, page, msg, frame) {
  if (!(await prefs()).picker) return null
  return offerIn(tabId, page, msg, frame)
}

/** Start through the site's Google button: the next steps (in this tab, or the popup it opens) sign in as the Google
 *  login used here last time, or pick the account remembered from Google's chooser. */
async function viaGoogle(tabId, site, google) {
  // A new sign-in: only its own steps count for the loop guard.
  const steps = { google: Date.now() }
  await rememberFill(tabId, google.key, google.vault, google.id, { auto: true, steps, username: google.email ?? '', email: google.email ?? '' })
  await chrome.storage.session.set({ [`idp:${tabId}`]: { site, at: Date.now() } })
  await setUsed(tabId, site, { google: true })
  await tell(tabId, 'clickGoogle')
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

/** To the tab's content scripts, whichever frame has the picker (the top one, or Apple's sign-in). */
const tell = (tabId, op, extra = {}) => chrome.tabs.sendMessage(tabId, { action: 'picker', op, ...extra }).catch(() => {})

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
  switch (msg.op) {
    case 'rows':
      return rowsFor(ops, tabId, page, rec)
    case 'pick': {
      const { rows } = await rowsFor(ops, tabId, page, rec)
      const r = rows.find((x) => x.account === msg.key && x.vault === msg.vault && x.id === msg.id)
      if (!r) throw rec.kind === 'card' ? fail('not_found', /* i18n */ 'This item is no longer here.') : fail('not_found', /* i18n */ 'That login isn’t saved for this page any more.')
      if (rec.kind === 'card') await ops.fillItem(tabId, r.account, r.vault, r.id, [r.title, r.username].filter(Boolean).join(', ') || 'Payment Card', rec.frame)
      else await signIn(ops, tabId, page, r, rec.kind === 'google' ? 'password' : rec.kind, await flowOf(tabId), false)
      await chrome.storage.session.remove(k)
      await tell(tabId, 'hide')
      return true
    }
    case 'google': {
      const google = (await map('google'))[site]
      if (!rec.google || !google) throw fail('refused', /* i18n */ 'This page has no Google button Plaintext knows.')
      await chrome.storage.session.remove(k)
      await tell(tabId, 'hide')
      await viaGoogle(tabId, site, google)
      return true
    }
    case 'quiet':
      await setIn('quiet', rec.kind === 'card' ? `card:${site}` : site, Date.now() + QUIET_MS)
      await chrome.storage.session.remove(k)
      await tell(tabId, 'quiet')
      return true
    case 'close':
      await tell(tabId, 'back')
      return true
    // The popup opens on this next (tabs.js `takeWanted`): its generator, or its New login.
    case 'open':
      if (!['generate', 'new'].includes(msg.view)) break
      await chrome.storage.session.set({ [`want:${tabId}`]: { view: msg.view, at: Date.now() } })
      return true
    case 'size':
      await tell(tabId, 'size', { h: Math.max(0, Math.min(480, Number(msg.h) || 0)) })
      return true
    case 'unlock':
      if (!ops.unlock) throw fail('refused', /* i18n */ 'Unlock Plaintext in its toolbar button.')
      await ops.unlock()
      return rowsFor(ops, tabId, page, rec)
  }
  throw fail('refused', `unknown picker request ${msg.op}`)
}

/** The picker's list: titles and usernames only (no secret), the likeliest first; of a card, its network and last four
 *  digits. */
async function rowsFor(ops, tabId, page, rec) {
  const site = siteOf(hostOf(page))
  const google = rec.google ? (await map('google'))[site] : null
  let rows = []
  let locked = false
  try {
    if (rec.kind === 'card') rows = cards((await ops.list(tabId)).rows)
    else if (rec.kind !== 'google') rows = usable((await ops.list(tabId)).rows, rec.kind)
  } catch (e) {
    if (e.name !== 'locked' && e.name !== 'no_app' && e.name !== 'app_closed') throw e
    locked = true
  }
  if (rec.kind !== 'card') rows = ordered(rows, rec, await flowOf(tabId), await lastUsed(tabId, site))
  return {
    host: hostOf(page),
    locked,
    card: rec.kind === 'card',
    unlock: Boolean(ops.unlock),
    rows: rows.map((r) => ({ account: r.account, account_name: r.account_name ?? null, vault: r.vault, id: r.id, title: r.title, username: r.username || r.subtitle, brand: r.brand })),
    google: google ? { email: google.email ?? null } : null,
  }
}

// Filling a tab, for both backgrounds: background.js (Chrome and Firefox, the
// vaults in WebAssembly) and safari.js (the Plaintext app's vaults).
import './fields.js'

/** An error for the pages: `message` is English, its {name}s filled from `vars`, and with `vars` the page says it in
 *  its own language from the template (ui.js explain). */
export function fail(name, message, vars) {
  const e = new Error(vars ? fill(message, vars) : message)
  e.name = name
  if (vars) Object.assign(e, { tpl: message, vars })
  return e
}
/** A sync problem made the same way: its English text, and the template a page translates it from (ui.js problemText). */
export const said = (tpl, vars) => ({ text: fill(tpl, vars), tpl, vars })
/** What an error sends to a page besides its name and message, for it to be translated. */
export const words = (e) => (e?.tpl ? { tpl: e.tpl, vars: e.vars } : {})
const fill = (s, vars) => s.replace(/\{(\w+)\}/g, (m, k) => (Object.hasOwn(vars, k) ? String(vars[k]) : m))

/** The tab's address as the browser reports it, when it's a web page. */
export async function tabPage(tabId) {
  const tab = await chrome.tabs.get(tabId)
  return /^https?:/.test(tab.url ?? '') ? tab.url : null
}

// ---------- A login waiting to be saved ----------

// A sign-up may wait on an emailed code before the person gets to the popup.
const PENDING_FOR_MS = 15 * 60_000

// The offer shows as a badge on the toolbar button and is confirmed in the
// popup: nothing in the page, so a page can't learn what's saved from it or
// trick a click on it.
export async function badge(tabId, on) {
  await chrome.action.setBadgeBackgroundColor({ color: '#1f7a4d', tabId }).catch(() => {})
  await chrome.action.setBadgeText({ text: on ? '1' : '', tabId }).catch(() => {})
}

/** The login waiting to be saved on this tab: `{ key, offer, shown, page, username, password, at }`. */
export async function pending(tabId) {
  const k = `pending:${tabId}`
  const p = (await chrome.storage.session.get(k))[k]
  if (p && Date.now() - p.at <= PENDING_FOR_MS) return p
  if (p) await chrome.storage.session.remove(k)
  return null
}

/** Drop the tab's offer (a newer submit replaces it, even when there's nothing to save). */
export async function dropPending(tabId) {
  await chrome.storage.session.remove(`pending:${tabId}`)
  await badge(tabId, false)
}

/** Offer to save a login submitted on `page`, or a password the generator filled there. `offer(username, password)`
 *  gives `{ key, offer, shown }`, or null when it's saved already or could be nothing. `typed`: the password is
 *  the person's own, typed or pasted into the page (or filled by Plaintext); only such a password may update a saved
 *  login, so a page can't put one of its own choosing in place of the person's (`updates` checks it again where the
 *  offer is made later). */
export async function offerSave(tabId, page, username, password, offer, typed) {
  await dropPending(tabId)
  username = String(username ?? '').slice(0, 512)
  password = String(password ?? '')
  if (!password || password.length > 4096) return null
  const pick = await offer(username, password)
  if (!pick || !updates(pick, typed)) return null
  await chrome.storage.session.set({ [`pending:${tabId}`]: { ...pick, page, username, password, typed: typed === true, at: Date.now() } })
  await badge(tabId, true)
  return null
}

/** Whether an offer may stand: anything but an update, or an update of a password the person made. */
export const updates = (pick, typed) => pick.offer !== 'update' || typed === true

/** Refusing a save offered as new, when a login for it was saved since and the password isn't one the person made. */
export const stale = () => fail('refused', /* i18n */ "A login for this was saved since, so Plaintext won't put this password in its place. If it's your new password, update the login yourself.")

/** The waiting login as the popup shows it: never the password, only its first and last characters and its length,
 *  so the person can tell it's the one they just typed (a short one, its length alone). */
export function shownPending(p) {
  const pw = [...p.password]
  const hint = pw.length >= 8 ? { shown: `${pw[0]}${'•'.repeat(6)}${pw.at(-1)}`, n: pw.length } : { n: pw.length } // the popup says it
  return { offer: p.offer, username: p.shown ?? p.username, host: hostOf(p.page), vault: p.vault ?? null, hint }
}

export function hostOf(url) {
  try {
    return new URL(url).host
  } catch {
    return null
  }
}

/** The site a host belongs to, as a key for what's remembered per site (lib/auto.js): the last two labels, or three
 *  under a two-letter country code's short second level (example.co.uk), without the port.
 *  ponytail: not the Public Suffix List core matches logins with (`site::matches`), so a shared host's sites
 *  (x.github.io, y.github.io) share one key; it only orders and remembers, and never decides what fills. Use core's
 *  `site::site` through the wasm once the app mode has a way to ask it. */
export function siteOf(host) {
  const h = String(host ?? '').toLowerCase().replace(/:\d+$/, '')
  if (/^[\d.]+$|^\[/.test(h)) return h
  const l = h.split('.')
  return l.slice(l.length > 2 && l.at(-1).length === 2 && l.at(-2).length <= 3 ? -3 : -2).join('.')
}

const CONTENT = ['lib/fields.js', 'content.js']

/** Ask the content script in the tab's top frame. */
export async function fillTab(tabId, request) {
  const ask = () => chrome.tabs.sendMessage(tabId, request, { frameId: 0 })
  try {
    const r = await ask()
    // Heard only by passkeys-relay.js, which is there before the page has loaded: no answer.
    if (r === undefined) throw r
    return r
  } catch {
    // Opened before the extension was installed, or still loading: no content script yet.
    // A page the browser keeps extensions out of (its own store, say) or a closed tab: not the browser's own words.
    const no = () => {
      throw fail('refused', /* i18n */ 'The browser doesn’t let Plaintext into this page, so it can’t fill it.')
    }
    await chrome.scripting.executeScript({ target: { tabId, frameIds: [0] }, files: CONTENT }).catch(no)
    return ask().catch(no)
  }
}

/** What the page's focused field wants for a new account (the popup then opens the generator): true for a new password,
 *  'username' for the username that goes with one while it's empty, else false. */
export const signupField = (tabId) => chrome.tabs.sendMessage(tabId, { action: 'signupField' }, { frameId: 0 }).then((r) => (r === 'username' ? r : r === true), () => false)

/** Put a username into the tab's sign-up form. Gives the page's address. */
export async function fillUsername(tabId, username) {
  const page = await tabPage(tabId)
  if (!page) throw fail('refused', /* i18n */ 'Plaintext fills only web pages (http and https).')
  if ((await fillTab(tabId, { action: 'fillNewUser', username })) !== 'filled') throw fail('no_form', /* i18n */ 'This page has no username field to fill.')
  return page
}

/** A private window: people open one to sign in as someone else, so nothing kept says which sites it was on. */
export const isPrivate = (tabId) => chrome.tabs.get(tabId).then((t) => t.incognito === true, () => false)

/** The page in `tabId`, as the generator's history notes it (`said`: the website typed in the popup's editor instead):
 *  "" when it isn't a web page, or is in a private window. */
export const siteFor = async (tabId, said) => (tabId == null ? (said ?? '') : (await isPrivate(tabId)) ? '' : (said ?? (await tabPage(tabId).catch(() => null)) ?? ''))

/** Fill a login into the tab. `creds(page)` gives `{ username, password }` if
 *  the login is saved for `page`, and throws if it isn't. `code()` gives the
 *  login's one-time code (or null), asked only once the page has a field for
 *  it and `creds` has passed. With `submit` (an automatic sign-in, or a pick in
 *  the picker), only fields the person can see take it, and the page's own
 *  sign-in button is pressed after (content.js `fill`); `view` holds the fields to the same but presses nothing. `frame`:
 *  the only frame it goes into, when the step is in one of the page's (its own, or its company's sign-in). Gives
 *  the page's address and the login's username. */
export async function fillLogin(tabId, creds, code, { submit = false, view = submit, frame = 0 } = {}) {
  const page = await tabPage(tabId)
  if (!page) throw fail('refused', /* i18n */ 'Plaintext fills only web pages (http and https).')
  const c = await creds(page)
  let r = frame ? { result: 'no-form' } : await fillLoginIn(tabId, 0, page, c, creds, code, { submit, view })
  // No form in the page itself: a frame of the page's own origin, whose content is the site's whoever framed it, or
  // the company's own sign-in frame (lib/fields.js `LOGINS`). Never another origin's, even one of the same site (a tenant's subdomain in an
  // ad's frame, say).
  let elsewhere = null
  if (r?.result === 'no-form') {
    const found = await frames(tabId, (url) => takesLogin(page, url))
    elsewhere = found.elsewhere
    for (const f of found.taken.filter((f) => !frame || f.frameId === frame)) {
      const got = await fillLoginIn(tabId, f.frameId, f.url, c, creds, code, { submit, view })
      // A frame that went away or didn't answer hides none after it.
      if (!got) continue
      r = got
      if (r.result !== 'no-form') break
    }
  }
  if (r?.result === 'moved' || r?.needActions || r?.needCode) throw fail('refused', /* i18n */ 'The page changed before Plaintext could fill it. Try again.')
  if (r?.result === 'no-code') throw fail('no_form', /* i18n */ 'This login has no one-time code to fill.')
  if (r?.result === 'hidden') throw fail('refused', /* i18n */ 'The login form on this page isn’t fully in view, so Plaintext won’t sign in by itself. Fill it from the toolbar button.')
  if (r?.result !== 'filled' && elsewhere) throw fail('refused', /* i18n */ "The login form on this page comes from {host}, so Plaintext won't fill it. Copy the username and password instead.", { host: elsewhere })
  if (r?.result !== 'filled') throw fail('no_form', /* i18n */ "Plaintext couldn't find a login form on this page.")
  return { page, username: c.username }
}

/** One frame's fill: the form's destinations and the one-time code are asked about as that frame needs them. */
async function fillLoginIn(tabId, frameId, url, c, creds, code, how) {
  const req = { action: 'fill', username: c.username, password: c.password, origin: new URL(url).origin, ...how }
  const ask = () => (frameId === 0 ? fillTab(tabId, req) : chrome.tabs.sendMessage(tabId, req, { frameId }).catch(() => null))
  let r = await ask()
  // The form posts somewhere else: fill only if the login is saved for that site too.
  if (r?.needActions) {
    for (const action of r.needActions) {
      if (!/^https?:\/\//i.test(action)) throw fail('refused', /* i18n */ "This form sends what you type somewhere other than a web page, so Plaintext won't fill it.")
      await creds(action)
    }
    req.allowActions = r.needActions
    r = await ask()
  }
  if (r?.needCode) {
    req.code = (await code()) ?? ''
    r = await ask()
  }
  return r
}

const sameOrigin = (page, url) => new URL(url).origin === new URL(page).origin

/** Whether a login for `page` may go into a frame at `url` in it: one of the page's own origin, or its company's
 *  sign-in, which its https pages frame from another of its addresses, where only it gets the login (Apple's from
 *  idmsa.apple.com; lib/fields.js `LOGINS`). */
export const takesLogin = (page, url) => sameOrigin(page, url) || signInFrame(page, url)
const signInFrame = (page, url) => globalThis.plaintextFields.signInFrame(page, new URL(url).origin)

/** The page a content script's message is about, as the browser reports it: its tab's top frame, or one that stands for
 *  the page around it: a frame of the page's own origin, or its company's sign-in (`LOGINS`). Null for any other frame, and
 *  for a sandboxed one, whose origin is opaque whatever its address (Chrome says; content.js doesn't run there at all).
 *  (That no other origin's frame is in between, which the browser doesn't say here, own-frame.js and content.js check.) */
export function loginPage({ tab, frameId, url = '', origin }) {
  if (tab?.id == null || !/^https?:/.test(url) || (origin && origin !== new URL(url).origin)) return null
  if (frameId === 0) return url
  return /^https?:/.test(tab.url ?? '') && takesLogin(tab.url, url) ? tab.url : null
}

/** content.js for the frame of the page's own origin that own-frame.js found itself in. */
export async function intoOwnFrame({ tab, frameId, url }) {
  if (frameId && sameOrigin(tab.url, url)) await chrome.scripting.executeScript({ target: { tabId: tab.id, frameIds: [frameId] }, files: CONTENT }).catch(() => {})
}

/** The page a payment provider's card frame speaks for, as the browser reports both: a secure one that frames an origin
 *  of lib/fields.js `PAYS`. Null for any other frame. */
export function cardPage({ tab, frameId, url = '', origin }) {
  if (tab?.id == null || !frameId || !/^https?:/.test(tab.url ?? '') || !/^https:/.test(url) || (origin && origin !== new URL(url).origin)) return null
  return pays(tab.url, url) ? tab.url : null
}
const pays = (page, url) => secure(page) && globalThis.plaintextFields.PAYS.includes(new URL(url).origin)

/** The top frame's word about its own login step. (Asked by a frame, the page itself may still be loading.) */
export const topHints = (tabId) => fillTab(tabId, { action: 'hints' }).catch(() => null)

/** What the page says about its login step (content.js `hints`): the top frame's word, or when it has no step, that of
 *  a frame that has one: the page's own, or its company's sign-in. */
export async function hintsOf(tabId) {
  const top = await chrome.tabs.sendMessage(tabId, { action: 'hints' }, { frameId: 0 }).catch(() => null)
  if (!top || top.kind) return top
  return (await chrome.tabs.sendMessage(tabId, { action: 'hints', step: true }).catch(() => null)) ?? top
}

/** The tab's other frames whose address `takes` accepts, as `taken`: `{ frameId, url }`, each now with the content
 *  script, which is put there only now that a fill needs it, and only there. The address is the frame's own document's,
 *  read in an extension world, where the page can't change what `location` says; a sandboxed frame (an opaque origin)
 *  and `about:blank` or `srcdoc` frames aren't listed. `elsewhere`: the host of another frame that shows a login form,
 *  or null, to say why nothing filled. */
async function frames(tabId, takes) {
  const read = () => {
    if (!/^https?:$/.test(location.protocol) || window.origin !== location.origin) return null
    const login = [...document.querySelectorAll('input[type=password], input[autocomplete~=username]')].some((i) => i.getBoundingClientRect().width > 0)
    return { url: location.href, login }
  }
  const found = (await chrome.scripting.executeScript({ target: { tabId, allFrames: true }, func: read }).catch(() => []))
    .filter((f) => f.frameId !== 0 && typeof f.result?.url === 'string')
    .map((f) => ({ frameId: f.frameId, ...f.result }))
  const taken = found.filter((f) => takes(f.url))
  if (taken.length) await chrome.scripting.executeScript({ target: { tabId, frameIds: taken.map((f) => f.frameId) }, files: CONTENT }).catch(() => {})
  return { taken, elsewhere: hostOf(found.find((f) => f.login && !takes(f.url))?.url) }
}

/** The first frame that takes a login for `page` and whose word about its step (`hints`) `has` accepts, or null. */
export async function loginFrame(tabId, page, has) {
  for (const { frameId } of (await frames(tabId, (url) => takesLogin(page, url))).taken) {
    if (has(await chrome.tabs.sendMessage(tabId, { action: 'hints' }, { frameId }).catch(() => null))) return frameId
  }
  return null
}

/** A page that may take a card: https, or this computer (as browsers count a secure context). */
const secure = (url) => {
  const u = new URL(url)
  return u.protocol === 'https:' || ['localhost', '127.0.0.1', '[::1]'].includes(u.hostname) || u.hostname.endsWith('.localhost')
}

/** Fill a card's or an identity's fields, from the item as `item` gives it (lib/fields.js `profile`, never a card's
 *  PIN): into the page, or else into a frame of the page's own origin; a card into a payment provider's frames too
 *  (`fillCardFrames`), and never another origin's. `picked`: the card's name, when it was picked in the page's own list,
 *  which is only ever for the page itself, or for the provider's frame `frame` and those beside it, and may ask first
 *  (content.js `sure`); a no there fills nothing and is no error. */
export async function fillForm(tabId, item, picked, frame) {
  const p = globalThis.plaintextFields.profile(item)
  if (!p) throw fail('refused', /* i18n */ 'Plaintext fills logins, cards and identities.')
  const { kind, values, holder } = p
  const page = await tabPage(tabId)
  if (!page) throw fail('refused', /* i18n */ 'Plaintext fills only web pages (http and https).')
  if (kind === 'card' && !secure(page)) throw fail('refused', /* i18n */ 'Plaintext fills cards only into secure (https) pages.')
  const req = { action: 'fillForm', kind, values, origin: new URL(page).origin, ...(picked && { picked }) }
  let r = null
  if (kind === 'card' && (frame != null || !picked)) {
    r = await fillCardFrames(tabId, page, values, holder, picked, frame)
    if (r.result === 'filled') return
  }
  if (!r || r.result === 'own') r = await fillTab(tabId, req)
  if (r?.result === 'no') return
  if (r?.result === 'no-form' && !picked) {
    for (const f of (await frames(tabId, (url) => sameOrigin(page, url))).taken) {
      const got = await chrome.tabs.sendMessage(tabId, req, { frameId: f.frameId }).catch(() => null)
      if (!got) continue
      r = got
      if (r.result !== 'no-form') break
    }
  }
  if (r?.result === 'insecure') throw fail('refused', /* i18n */ 'Plaintext fills cards only into secure (https) pages.')
  if (r?.result === 'moved') throw fail('refused', /* i18n */ 'The page changed before Plaintext could fill it. Try again.')
  // Fields fill only in view, in the form the person is in: they may just be further down, or in another form.
  if (r?.result !== 'filled') throw fail('no_form', kind === 'card' ? /* i18n */ "Plaintext couldn't find card fields in view on this page. Scroll to them, click one, then fill again." : /* i18n */ "Plaintext couldn't find name or address fields in view on this page. Scroll to them, click one, then fill again.")
}

/** The payment providers' frames in the tab that have card fields in view within them, as each frame's own content script
 *  says: `{ frameId, origin, nonce, sent, fields: [{ token, box }], width, height }`. With `name`, each also posts its
 *  nonce to the page around it, whose content script tells by that message which frame it is (`sent`: that nonce, and the
 *  origin it comes from). One within another frame is there only as that frame's content script sees it, with its boxes
 *  and `sent` that frame's (`framesWithin`). */
async function cardFrames(tabId, page, name) {
  const { origin: top } = new URL(page)
  const { taken } = await frames(tabId, (url) => pays(page, url))
  const say = async ({ frameId, url }, to) => {
    const nonce = crypto.randomUUID()
    const r = await chrome.tabs.sendMessage(tabId, { action: 'cardFrame', ...(to && { nonce, to }) }, { frameId }).catch(() => null)
    const origin = new URL(url).origin
    return r?.fields?.length ? { ...r, url, frameId, nonce, origin, sent: { nonce, origin } } : null
  }
  const found = (await Promise.all(taken.map((f) => say(f, name && [top])))).filter(Boolean)
  const deep = found.filter((f) => f.deep)
  return [...found.filter((f) => !f.deep), ...(deep.length ? await framesWithin(tabId, page, deep, say, name) : [])]
}

/** Those of the providers' frames `deep` that are in a frame of the page that may hold one (lib/fields.js `around`), as
 *  that frame's content script says, put there only now. `say` has a provider's frame post its nonce. */
async function framesWithin(tabId, page, deep, say, name) {
  const { taken } = await frames(tabId, (url) => secure(page) && globalThis.plaintextFields.around(page, new URL(url).origin))
  if (!taken.length) return []
  const to = [...new Set(taken.map((f) => new URL(f.url).origin))]
  const said = (await Promise.all(deep.map((f) => say(f, to)))).filter(Boolean)
  // Each answers for the frames that posted to it, so once all are accounted for, the others (still waiting) have none.
  const out = []
  let left = said.length
  await new Promise((done) => {
    const asked = taken.map(async ({ frameId, url }) => {
      const sent = { nonce: crypto.randomUUID(), origin: new URL(url).origin }
      const r = await chrome.tabs.sendMessage(tabId, { action: 'framesWithin', frames: said, ...(name && { nonce: sent.nonce, page: new URL(page).origin }) }, { frameId }).catch(() => null)
      for (const { form, ...w } of r?.within ?? []) out.push({ ...said.find((f) => f.nonce === w.nonce), ...w, width: r.width, height: r.height, sent, group: `${frameId} ${form}` })
      left -= r?.came ?? 0
      if (left <= 0) done()
    })
    Promise.all(asked).then(done)
  })
  return out
}

/** The provider's frame `frameId`, or null when it's within one that may not hold it or doesn't show it; with `holder`, when
 *  no frame of that provider beside it takes a card's number either. Within a frame of the page, `{ left, top }` is where
 *  it shows in that one. */
export async function cardInside(tabId, page, frameId, holder) {
  const all = await cardFrames(tabId, page)
  const f = all.find((x) => x.frameId === frameId)
  return f && (!holder || all.some((x) => x.origin === f.origin && x.group === f.group && has(x, 'cc-number'))) ? f : null
}
const has = (frame, ...tokens) => frame.fields.some((x) => tokens.includes(x.token))

/** Fill a card into a payment provider's frames, which may have a field each. The page's content script says which: only
 *  frames the person can see, held to what a page's own fields are, of one form and one provider (content.js
 *  `cardFrames`, which also fills the holder's name and address that the page asks for itself). `frame`: the one the card was
 *  picked in. The result is `own` when the card is for the page's own fields instead. `just`: into this frame only. */
async function fillCardFrames(tabId, page, values, holder, picked, frame, just) {
  const turn = (turns[tabId] = {})
  const found = await cardFrames(tabId, page, true)
  if (!found.length) return { result: frame == null ? 'own' : 'no-form' }
  const here = found.find((f) => f.frameId === frame)?.nonce
  if (frame != null && !here) return { result: 'no-form' }
  const r = await fillTab(tabId, { action: 'cardFrames', origin: new URL(page).origin, frames: found, here, picked, holder })
  let n = 0
  for (const { nonce, tokens } of r?.take ?? []) {
    const f = found.find((x) => x.nonce === nonce)
    if (just != null && f.frameId !== just) continue
    const got = await chrome.tabs.sendMessage(tabId, { action: 'fillForm', kind: 'card', values, origin: f.origin, only: tokens }, { frameId: f.frameId }).catch(() => null)
    if (got?.result !== 'filled') continue
    n++
    if (just == null && tokens.some((t) => /^(street-address|address-line1)$/.test(t)) && !has(f, ...TOWN)) fillRest(tabId, page, values, f.frameId, turn).catch(() => {})
  }
  return { result: n ? 'filled' : (r?.result ?? 'no-form') }
}
const turns = {} // tab → its last fill of a card into providers' frames
const TOWN = ['address-level2', 'address-level1', 'postal-code']
/** An address form may show only the street's box until that has something in it (Stripe's): once the rest shows, it goes
 *  in too, into fields the page's content script finds seen like the first ones. Not after another fill (`turn`). */
async function fillRest(tabId, page, values, frameId, turn) {
  let n = 0
  for (let i = 0; i < 16; i++) {
    await new Promise((r) => setTimeout(r, 250))
    const now = await chrome.tabs.sendMessage(tabId, { action: 'cardFrame' }, { frameId })
    if (turns[tabId] !== turn) return
    // Drawn in one after another, maybe: once no more come.
    if (has(now, ...TOWN) && now.fields.length === n) return void (await fillCardFrames(tabId, page, values, null, undefined, frameId, frameId))
    n = now.fields.length
  }
}

/** What the account picker's buttons asked the popup to open on for this tab (`generate` or `new`), once, and for a
 *  minute: where the picker can't open the popup, the toolbar button does. */
export async function takeWanted(tabId) {
  const k = `want:${tabId}`
  const w = (await chrome.storage.session.get(k).catch(() => ({})))[k]
  if (w) await chrome.storage.session.remove(k).catch(() => {})
  return w && Date.now() - w.at < 60_000 ? w.view : null
}

/** The kinds of item besides logins the tab's page has fields for ('card', 'identity'), a payment provider's frames in it
 *  included. */
export async function formKinds(tabId) {
  const kinds = await chrome.tabs.sendMessage(tabId, { action: 'formKinds' }, { frameId: 0 }).then((k) => (Array.isArray(k) ? k : []), () => [])
  if (kinds.includes('card')) return kinds
  const page = await tabPage(tabId).catch(() => null)
  const framed = page && (await cardFrames(tabId, page)).some((f) => f.fields.some((x) => x.token === 'cc-number'))
  return framed ? ['card', ...kinds] : kinds
}

// The login last filled in each tab, so a one-time-code step after the
// password step offers that login's code first, and the later steps of a
// sign-in the picker started go on with it (lib/auto.js). Only an order and
// what happened (ids, the username, when each step was submitted; no
// secrets): filling still checks the login is saved for the page, and a
// storage failure just leaves the order as it was.
export const FILLED_FOR_MS = 10 * 60_000

/** `extra`: lib/auto.js's `auto` (the next steps go on by themselves), `steps` and `username`/`email`. */
export const rememberFill = (tabId, key, vault, id, extra = {}) => chrome.storage.session.set({ [`filled:${tabId}`]: { ...extra, key, vault, id, at: Date.now() } }).catch(() => {})

/** The page's rows with the login just filled in this tab first, if it's one of them, then the ones whose username
 *  the page shows (Google's password and code steps show the account's email: with several google.com logins, the
 *  one it's asking about comes first in the popup, and for the shortcut). */
export async function filledFirst(tabId, rows) {
  if (tabId == null) return rows
  const k = `filled:${tabId}`
  let f = (await chrome.storage.session.get(k).catch(() => ({})))[k]
  if (f && Date.now() - f.at > FILLED_FOR_MS) {
    chrome.storage.session.remove(k).catch(() => {})
    f = null
  }
  const hints = await hintsOf(tabId)
  const shown = new Set((Array.isArray(hints?.emails) ? hints.emails : []).map((e) => String(e).toLowerCase()))
  const rank = (r) => (!r.here ? 0 : f && r.account === f.key && r.vault === f.vault && r.id === f.id ? 2 : shown.has(String(r.username ?? '').toLowerCase()) ? 1 : 0)
  // A stable sort: otherwise the order stays as it was.
  return [...rows].sort((a, b) => rank(b) - rank(a))
}

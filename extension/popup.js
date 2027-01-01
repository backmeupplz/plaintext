// The toolbar popup: unlock, the current site's logins first, fill, copy, the
// generator, an item view, and adding or editing a login. Secrets come from the
// background one item at a time, only when the user opens or copies them.
// Everything else is in the full view (app.html), or in Safari the Mac app.
import { ask, busy, copy as copyText, el, explain, generatedRows, icon, iconButton, KIND_LISTS, kindChips, keyStep, monogram, problemText, QUICK_AFTER, quickRows, relay, sendFeedback, unsentText, useKeys } from './lib/ui.js'
import { dateText, LANG, lower, t } from './lib/i18n.js'
import { takeWanted } from './lib/tabs.js'

const main = document.getElementById('main')
// The vaults every account starts with are named in English, so they're shown in this language.
const vaultName = (v) => (v.name === 'Personal' || v.name === 'Account' ? t(v.name) : v.name || t('Unnamed vault'))
const status = document.getElementById('status')
// Firefox for Android shows the popup as a screen of its own, which it fills instead of a desktop popup's box,
// and where focusing the search would open the keyboard over the list.
const PHONE = (await chrome.runtime.getPlatformInfo?.())?.os === 'android'
/** A page's passkey request this window asks about (background.js `openPrompt`), instead of being the toolbar's popup. */
const PASSKEY = new URLSearchParams(location.search).get('passkey')
/** Or a site that asks to sign in over HTTP, before the browser's own box (background.js `askLogin`), and its host. */
const LOGIN = new URLSearchParams(location.search).get('login')
const SITE = new URLSearchParams(location.search).get('site')
const ASKS = Boolean(PASSKEY || LOGIN)
document.documentElement.classList.toggle('phone', PHONE || ASKS)
let statusTimer
function say(text, kind = '') {
  status.textContent = text
  status.className = `status ${kind}`
  clearTimeout(statusTimer)
  if (text) statusTimer = setTimeout(() => (status.textContent = ''), 6000)
}

/** The servers of the accounts here, for *Send feedback*'s "Plaintext Cloud or self-hosted" line. */
let servers = []
// *Send feedback* (UI.md "Feedback"), always at the bottom. Its offer to copy the details shows in the status line.
document.getElementById('feedback').onclick = () =>
  sendFeedback({ platform: 'Extension', version: chrome.runtime.getManifest().version, servers }, (text, action) => {
    say(text)
    if (action) status.append(' ', el('button', { type: 'button', class: 'link', onclick: action.run }, action.label))
  }, true)

// The page under the toolbar popup, or the tab named in ?tab= when the popup
// is opened as a page of its own (only the extension can open its pages).
const [tab] = await chrome.tabs.query({ active: true, currentWindow: true })
const tabId = Number(new URLSearchParams(location.search).get('tab')) || tab?.id
const openSettings = () => chrome.runtime.openOptionsPage().then(() => close())
/** The full view (app.html, the web app inside the extension), or where the app keeps the vaults (Safari, or paired
 *  with the desktop app) the app's own window. */
async function openFull() {
  if (!native) return chrome.tabs.create({ url: chrome.runtime.getURL('app.html') }).then(() => close())
  try {
    await ask('openApp')
    close()
  } catch {
    say(t('Open the Plaintext app on this computer.'), 'error')
  }
}
const fullButton = () => iconButton('external-link', t('Open Plaintext'), openFull)
/** In Safari the Plaintext app holds the accounts (safari.js): it signs in,
 *  syncs and keeps the settings, and Touch ID, an Apple Watch or the Mac password unlocks. */
let native = false
/** Safari: the unlock button's label, as the app's setting names it. */
let nativeUnlock = t('Unlock')
/** Chrome and Firefox paired with the Plaintext app (background.js): native, but Settings can unpair. */
let app = false
/** Whether New login and the generator's Words work: always on this browser's own accounts, and with an app that
 *  says so (an older one can't). */
let canAdd = true
let canWords = true
/** Whether it makes usernames and keeps the history of what was generated. */
let canNames = true
/** How a new login starts *Fill only on this subdomain* (Settings, or the paired app's; one that doesn't say has it on). */
let newExact = true
/** Safari copies through the Mac app (safari.js), as the app copies. */
const copy = (text, say) => copyText(text, say, native && !app)
const header = (...right) =>
  // A window that asks only asks: its buttons would leave it.
  el('header', { class: 'bar' }, el('h1', { class: 'wordmark' }, 'plain', el('span', {}, 'text')), el('div', { class: 'bar-actions' }, ...(ASKS ? [] : right)))

/** Under an error from the paired app: its version and this one's, when they aren't the same. */
async function versions(e) {
  if (!['no_app', 'app_closed', 'refused'].includes(e.name)) return null
  const { app: paired, appVersion } = await chrome.storage.local.get(['app', 'appVersion'])
  const { version } = chrome.runtime.getManifest()
  if (!paired || !appVersion || appVersion === version) return null
  return el('p', { class: 'muted pad' }, t('The app here was version {app}, and this extension is version {extension}. If this keeps happening, update the older one.', { app: appVersion, extension: version }))
}

async function start() {
  let st
  try {
    st = await ask('status')
  } catch (e) {
    // Settings stays at hand: it's where a browser paired with an app that's gone stops using it.
    return main.replaceChildren(header(iconButton('settings', t('Settings'), openSettings)), el('p', { class: 'error pad' }, explain(e)), (await versions(e)) ?? '')
  }
  servers = st.accounts.map((a) => a.server).filter(Boolean)
  native = Boolean(st.native)
  app = Boolean(st.app)
  canAdd = !native || Boolean(st.newLogin)
  canWords = !native || Boolean(st.words)
  canNames = !native || Boolean(st.usernames)
  newExact = st.newExact !== false
  nativeUnlock = st.unlock ? t(st.unlock) : t('Unlock')
  if (!st.accounts.length) return welcome()
  // A sign-in left waiting for its security key (the popup closed meanwhile).
  const waits = (await ask('awaitingKey').catch(() => [])).filter((w) => st.accounts.some((a) => a.key === w.key && !a.unlocked))
  if (waits.length) return keyPanel(waits)
  if (!st.accounts.some((a) => a.unlocked)) return locked(st.accounts, st.pin)
  return landing()
}

/** Unlocked: the generator when the page's focused field wants a new password, or a new account's username
 *  (unless a submitted login is waiting to be saved), the list otherwise. */
async function landing(problems = []) {
  if (PASSKEY) return passkeyPanel()
  if (LOGIN) return loginPanel()
  // The account picker's Generate a password and New login, whatever else waits.
  const wanted = tabId == null ? null : await takeWanted(tabId)
  if (wanted === 'generate') return generator()
  if (wanted === 'new' && canAdd) return home(problems).then(() => editor())
  const [signup, waiting] = await Promise.all([ask('signupField', { tabId }).catch(() => false), ask('pending', { tabId }).catch(() => null)])
  return signup && (signup !== 'username' || canNames) && !waiting && !problems.length ? generator(signup === 'username') : home(problems)
}

// ---------- A page's passkey request ----------

/** Asks about it, once unlocked: which passkey signs in, or whether to save a new one. The background answers the page
 *  and closes this window. */
let arm = () => {}
async function passkeyPanel() {
  const p = await ask('passkeyPrompt', { request: PASSKEY })
  if (!p) return close()
  const { site, user, framed } = p
  const [one] = p.rows
  const has = p.op === 'create' && Boolean(one)
  const name = (r) => r.user || r.title
  const question = has
    ? user ? t('Plaintext already has a passkey for {user} on {site}', { user, site }) : t('Plaintext already has a passkey for {site}', { site })
    : p.op === 'create'
      ? user ? t('Save a passkey for {user} on {site}?', { user, site }) : t('Save a passkey for {site}?', { site })
      : p.rows.length === 1 ? t('Sign in to {site} as {user}?', { site, user: name(one) }) : t('Sign in to {site}?', { site })
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'submit', disabled: true }, icon('key-round'), has ? t('OK') : p.op === 'create' ? t('Save passkey') : t('Sign in'))
  const other = !has && otherPasskey()
  // A page can bring this window up under a click or an Enter meant for itself, or cover it with a window of its own that
  // closes under the click: the button waits each time this window gets the focus.
  let saving = false
  let timer
  const places = p.op === 'create' && !has ? await passkeyPlaces() : null
  arm = () => {
    if (saving) return
    go.disabled = true
    clearTimeout(timer)
    timer = setTimeout(() => (go.disabled = saving), 600)
  }
  arm()
  const form = el(
    'form',
    {
      class: 'center passkey',
      onsubmit: async (e) => {
        e.preventDefault()
        // Nothing to pick for them (no vault of their own to start a login in): the person picks.
        if (places && !places.picked()) return void places.box.querySelector('.passkey-rows input')?.focus()
        saving = true
        // What's said is where it's going.
        if (places) places.box.inert = true
        busy(go, true)
        if (other) other.disabled = true
        err.textContent = ''
        try {
          await ask('passkeyAllow', { request: PASSKEY, pick: places ? places.picked() : Number(form.querySelector('input:checked')?.value ?? 0) })
          close()
        } catch (x) {
          // Locked meanwhile, or the session ended.
          if (x.name === 'locked' || x.name === 'signed_out') return start()
          err.textContent = explain(x)
          // Where it was going may be gone, or shared with someone new.
          if (x.name === 'place') await places.again().catch(() => {})
        } finally {
          saving = false
          if (places) places.box.inert = false
          busy(go, false)
          if (other) other.disabled = false
        }
      },
    },
    el('p', { class: 'passkey-question' }, question),
    framed && el('p', { class: 'muted' }, t('{site} is asking from inside a page on {top}.', framed)),
    p.op === 'get' && p.rows.length > 1 && el('div', { class: 'passkey-rows', role: 'radiogroup', 'aria-label': t('Passkeys') }, ...p.rows.map((r, i) => el('label', { class: 'check' }, el('input', { type: 'radio', name: 'passkey', value: i, checked: !i }), el('span', {}, name(r), el('span', { class: 'muted small-text' }, r.title))))),
    places?.box,
    err,
    go,
    other,
  )
  main.replaceChildren(header(), form)
}

/** Where a new passkey goes (DESIGN "Where it's saved"): the site's logins and *New login*, with one picked, and a search
 *  for any other login. `picked()` is the choice; `again()` drops one that won't do any more and lists afresh. */
async function passkeyPlaces() {
  const rows = el('div', { class: 'passkey-rows', role: 'radiogroup', 'aria-label': t('Where to save it') })
  const shared = el('p', { class: 'warn', role: 'status' })
  let pick = null
  const same = (a, b) => a.account === b?.account && a.vault === b?.vault && a.item === b?.item
  const tell = () => (shared.textContent = pick?.others.length ? t('Everyone in {vault} will be able to use this passkey too: {names}.', { vault: vaultName({ name: pick.vault_name }), names: pick.others.join(', ') }) : '')
  const row = (p, several) => {
    const under = [p.username, vaultName({ name: p.vault_name }), several && p.account].filter(Boolean).join(' · ')
    return el(
      'label',
      { class: 'check' },
      el('input', { type: 'radio', name: 'place', checked: same(p, pick), onchange: () => ((pick = p), tell()) }),
      el('span', {}, p.item ? p.title || t('Untitled') : t('New login'), el('span', { class: 'muted small-text' }, under), p.others.length > 0 && el('span', { class: 'warn small-text' }, t('Shared with {names}', { names: p.others.join(', ') }))),
    )
  }
  let turn = 0
  const list = async (fresh) => {
    const mine = ++turn
    const got = await ask('passkeyPlaces', { request: PASSKEY, query: search.value })
    if (!got || mine !== turn) return
    if (fresh) pick = null
    pick ??= got.find((p) => p.picked)
    const listed = pick && got.find((p) => same(p, pick))
    // Picked, then searched past: it stays in sight, since the button saves there.
    const places = listed || !pick ? got : [pick, ...got]
    pick = listed ?? pick
    const several = new Set(places.map((p) => p.account)).size > 1
    rows.replaceChildren(...places.map((p) => row(p, several)))
    tell()
  }
  const search = el('input', {
    type: 'search',
    placeholder: t('Search logins'),
    'aria-label': t('Search logins'),
    autocomplete: 'off',
    oninput: () => list().catch(() => {}),
    // Enter is for the list, not a yes.
    onkeydown: (e) => e.key === 'Enter' && e.preventDefault(),
  })
  await list()
  return { box: el('div', { class: 'passkey-places' }, el('h2', {}, t('Where to save it')), el('label', { class: 'search' }, icon('search'), search), rows, shared), picked: () => pick, again: () => ((search.value = ''), list(true)) }
}

/** The browser's own prompt instead: another password manager, a phone or a security key. */
const otherPasskey = () => el('button', { type: 'button', onclick: () => ask('passkeyOther', { request: PASSKEY }).finally(() => close()) }, t('Use the browser or a security key'))

/** What the window asks about, over the lock screen, and the way to answer without Plaintext under it. */
const asks = () => ASKS && el('p', { class: 'passkey-question' }, PASSKEY ? t('Unlock Plaintext to use a passkey') : t('Sign in to {site}?', { site: SITE }))
const instead = () => (PASSKEY ? otherPasskey() : LOGIN && notNow())

// ---------- The browser's own sign-in box ----------

/** The browser's box instead, and for a day on the site, as the picker's Not now. */
const notNow = () => el('button', { type: 'button', onclick: () => ask('boxQuiet', { request: LOGIN }).finally(() => close()) }, t('Not now'))

/** Which login the site gets. The background answers the browser and closes this window. */
async function loginPanel() {
  let rows
  try {
    rows = await ask('boxLogins', { request: LOGIN })
  } catch (e) {
    if (e.name === 'locked') return start()
    throw e
  }
  if (!rows) return close()
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'submit', disabled: true }, t('Sign in'))
  // As the passkey's: a click or an Enter meant for the page under it isn't an answer.
  setTimeout(() => (go.disabled = false), 600)
  const form = el(
    'form',
    {
      class: 'center passkey',
      onsubmit: async (e) => {
        e.preventDefault()
        busy(go, true)
        err.textContent = ''
        try {
          await ask('boxUse', { request: LOGIN, login: rows[Number(form.querySelector('input:checked')?.value ?? 0)] })
          close()
        } catch (x) {
          if (x.name === 'locked' || x.name === 'signed_out') return start()
          err.textContent = explain(x)
        } finally {
          busy(go, false)
        }
      },
    },
    rows.length > 1 ? asks() : el('p', { class: 'passkey-question' }, t('Sign in to {site} as {user}?', { site: SITE, user: rows[0].username || rows[0].title })),
    rows.length > 1 && el('div', { class: 'passkey-rows', role: 'radiogroup', 'aria-label': t('Logins') }, ...rows.map((r, i) => el('label', { class: 'check' }, el('input', { type: 'radio', name: 'login', value: i, checked: !i }), el('span', {}, r.username || r.title, r.username && el('span', { class: 'muted small-text' }, r.title))))),
    err,
    go,
    notNow(),
  )
  main.replaceChildren(header(), form)
  form.querySelector('input')?.focus()
}

if (LOGIN) {
  setInterval(() => ask('boxOpen', { request: LOGIN }).then((on) => on || close(), () => {}), 5000)
  // Unlocked elsewhere meanwhile.
  addEventListener('focus', () => document.querySelector('#pw, #pin, .key-step') && ask('status').then((st) => st.accounts.some((a) => a.unlocked) && loginPanel(), () => {}))
}

if (PASSKEY) {
  // The page gave up, or the background forgot (the browser stopped it): nothing to ask any more.
  setInterval(() => ask('passkeyOpen', { request: PASSKEY }).then((on) => on || close(), () => {}), 5000)
  // Unlocked elsewhere meanwhile, as in the security key's tab.
  addEventListener('focus', () => arm())
  addEventListener('focus', () => ask('status').then((st) => document.querySelector('#pw, #pin, .key-step') && st.accounts.some((a) => a.unlocked) && passkeyPanel(), () => {}))
}

const hostOf = (server) => new URL(server).host
/** Unlocking with a security key happens in a settings tab: the browser's prompt for the key would close the popup.
 *  With `key`, the tab unlocks only that account. */
const keyButton = (keys, cls = '', key = '') =>
  el(
    'button',
    { class: cls, type: 'button', onclick: () => chrome.tabs.create({ url: chrome.runtime.getURL(`setup.html#unlock${key && `=${encodeURIComponent(key)}`}`) }).then(() => ASKS || close()) },
    icon('key-round'),
    useKeys(keys.map((k) => k.kind)),
  )
/** "alex on vault.example.com and sam on home.ts.net": which accounts the lock screen opens. */
const names = (accounts) => {
  const all = accounts.map((a) => t('{name} on {host}', { name: a.username, host: hostOf(a.server) }))
  // English as it always read (no comma before "and"); other languages list as they do.
  if (LANG !== 'en') return new Intl.ListFormat(LANG).format(all)
  return all.length > 1 ? `${all.slice(0, -1).join(', ')} and ${all.at(-1)}` : all[0]
}
/** Why an account that was unlocked can't be used now, if it can't. */
const whyLocked = (a) => (a.error ? t('{name} on {host}: {error}', { name: a.username, host: hostOf(a.server), error: explain(a.error) }) : null)

function welcome() {
  if (native) {
    return main.replaceChildren(
      header(),
      el(
        'section',
        { class: 'center' },
        el('p', {}, app ? t('Sign in to the Plaintext app on this computer first. The browser fills from the same vaults.') : t('Sign in to the Plaintext app on this Mac first. Safari fills from the same vaults.')),
        app && el('p', { class: 'muted' }, t('On a computer where you can’t install the app, Plaintext signs in by itself with your Emergency Kit.')),
      ),
    )
  }
  main.replaceChildren(
    header(),
    el(
      'section',
      { class: 'center' },
      el('p', {}, t('Your passwords, encrypted on your devices with post-quantum cryptography. Even a breached server sees them only as ciphertext.')),
      el('p', { class: 'muted' }, t('Create an account, or sign in with your server address, Secret Key and password, to fill and save logins here.')),
      el('div', { class: 'buttons' }, el('button', { class: 'primary', onclick: openFull }, t('Create an account')), el('button', { onclick: openSettings }, t('Sign in'))),
    ),
  )
}

/** `pin`: the PIN opens what was open at the lock, so it's asked first; `why`: said over the password instead. */
function locked(accounts, pin = false, why = '') {
  // Nothing from the unlocked popup (a drop's result, "Up to date.") stays under the password field.
  say('')
  if (native) return nativeLocked(accounts)
  if (pin) return pinLocked(accounts)
  const pw = el('input', { type: 'password', id: 'pw', autocomplete: 'current-password', required: true })
  const go = el('button', { class: 'primary', type: 'submit' }, icon('lock'), t('Unlock'))
  const err = el('p', { class: 'error', role: 'alert' }, why)
  const form = el(
    'form',
    { class: 'center', onsubmit: (e) => unlock(e, pw, go, err) },
    asks(),
    el('p', {}, t('Unlock {names}.', { names: names(accounts) })),
    ...accounts.map(whyLocked).filter(Boolean).map((x) => el('p', { class: 'muted small-text' }, x)),
    el('label', { for: 'pw' }, t('Password')),
    pw,
    err,
    go,
    accounts.some((a) => !a.unlocked && a.keys.length) && keyButton(accounts.filter((a) => !a.unlocked).flatMap((a) => a.keys)),
    instead(),
  )
  main.replaceChildren(header(fullButton(), iconButton('settings', t('Settings'), openSettings)), form)
  pw.focus()
}

function pinLocked(accounts) {
  const pin = el('input', { type: 'password', id: 'pin', inputmode: 'numeric', autocomplete: 'off', maxlength: 12, required: true })
  const go = el('button', { class: 'primary', type: 'submit' }, icon('lock'), t('Unlock'))
  const err = el('p', { class: 'error', role: 'alert' })
  const form = el(
    'form',
    {
      class: 'center',
      onsubmit: async (e) => {
        e.preventDefault()
        busy(go, true)
        err.textContent = ''
        try {
          // As `unlock`: opened from the page's "Sign in with Plaintext?", it gets out of the way.
          const k = `wait:${tabId}`
          const signing = tabId != null && Boolean((await chrome.storage.session.get(k).catch(() => ({})))[k])
          const problems = await ask('unlockPin', { pin: pin.value })
          const st = await ask('status')
          if (!st.accounts.some((a) => a.unlocked)) return locked(st.accounts, st.pin, problems.map(problemText).join(' '))
          if (signing && !problems.length) return close()
          await landing(problems)
        } catch (x) {
          if (x.name === 'pin_gone') return locked(accounts, false, explain(x))
          err.textContent = explain(x)
        } finally {
          busy(go, false)
          pin.select()
        }
      },
    },
    asks(),
    el('p', {}, t('Unlock {names}.', { names: names(accounts) })),
    el('label', { for: 'pin' }, t('PIN')),
    pin,
    err,
    go,
    accounts.some((a) => a.keys.length) && keyButton(accounts.flatMap((a) => a.keys)),
    el('button', { type: 'button', onclick: () => locked(accounts) }, t('Use your password instead')),
    instead(),
  )
  main.replaceChildren(header(fullButton(), iconButton('settings', t('Settings'), openSettings)), form)
  pin.focus()
}

/** Safari: the app's Touch ID (or Apple Watch, or Mac password) unlock opens every account it keeps a session for. */
function nativeLocked(accounts) {
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'button' }, icon('lock'), nativeUnlock)
  go.onclick = async () => {
    busy(go, true)
    err.textContent = ''
    try {
      await ask('unlock')
      await landing()
    } catch (x) {
      err.textContent = explain(x)
    } finally {
      busy(go, false)
    }
  }
  main.replaceChildren(
    header(fullButton(), app ? iconButton('settings', t('Settings'), openSettings) : null),
    el('div', { class: 'center' }, asks(), el('p', {}, t('Unlock {names} to fill from your vaults.', { names: names(accounts) })), ...accounts.map(whyLocked).filter(Boolean).map((x) => el('p', { class: 'muted small-text' }, x)), err, go, instead()),
  )
  go.focus()
}

/** Accounts waiting for their security key, one at a time. */
function keyPanel(waits) {
  say('')
  const next = async (r) => {
    const rest = (await ask('awaitingKey').catch(() => [])).filter((w) => waits.some((x) => x.key === w.key))
    return rest.length ? keyPanel(rest) : landing(r?.problems ?? [])
  }
  main.replaceChildren(header(iconButton('settings', t('Settings'), openSettings)), el('div', { class: 'center' }, keyStep(waits[0], next), instead()))
}

async function unlock(e, pw, go, err) {
  e.preventDefault()
  busy(go, true)
  go.lastChild.textContent = t('Unlocking…')
  err.textContent = ''
  try {
    // Opened from the page's "Sign in with Plaintext?": the page signs in once unlocked, so the popup gets out of the way.
    const k = `wait:${tabId}`
    const signing = tabId != null && Boolean((await chrome.storage.session.get(k).catch(() => ({})))[k])
    const results = await ask('unlock', { password: pw.value })
    const waits = results.filter((r) => r.error === 'key_needed')
    if (waits.length) return keyPanel(waits)
    const failed = results.filter((r) => !r.ok)
    // A password the browser knew but the server refused says more than "didn't match".
    const changed = failed.find((r) => r.error === 'password_changed')
    if (failed.length === results.length) {
      const f = changed ?? failed[0]
      err.textContent = explain({ ...f, name: f?.error })
      return
    }
    const others = failed.length - (changed ? 1 : 0)
    const notes = [changed && explain({ ...changed, name: changed.error }), others && t('{n} accounts use another password and stayed locked.', { n: others })]
    if (failed.length) say(notes.filter(Boolean).join(' '), 'warn')
    const problems = results.flatMap((r) => r.problems ?? [])
    if (signing && !failed.length && !problems.length) return close()
    // Busy until the list is up, not just the unlock.
    return await landing(problems)
  } catch (x) {
    err.textContent = explain(x)
  } finally {
    busy(go, false)
    go.lastChild.textContent = t('Unlock')
    pw.select()
  }
}

// ---------- The list ----------

let query = ''
/** The kind of item the list is narrowed to (UI.md "Categories at the top"), or null for all, and its chips. */
let category = null
let chips
/** The chips of the kinds there are, drawn again only when those change, so the keyboard keeps its place. */
function drawChips(list) {
  const order = Object.keys(KIND_LISTS)
  const at = (k) => order.indexOf(k) + 1 || 99
  const kinds = [...new Set(every.rows.map((r) => r.kind))].sort((a, b) => at(a) - at(b) || a.localeCompare(b))
  // Its last item is gone.
  if (category && !kinds.includes(category)) category = null
  const sig = JSON.stringify(kinds)
  if (chips.dataset.kinds === sig) return
  const next = kindChips(kinds.map((k) => [k, kindList(k)]), category, (k) => ((category = k), render(list))) ?? el('div')
  next.dataset.kinds = sig
  chips.replaceWith(next)
  chips = next
}
async function home(problems = []) {
  const search = el('input', { type: 'search', id: 'search', placeholder: t('Search'), 'aria-label': t('Search'), autocomplete: 'off', value: query })
  const list = el('div', { class: 'list', id: 'list' })
  const note = el('div')
  main.replaceChildren(
    header(
      canAdd ? iconButton('plus', t('New login'), () => editor()) : null,
      iconButton('wand-sparkles', t('Generate a password'), () => generator()),
      native ? null : iconButton('refresh-cw', t('Sync now'), async (e) => {
        const b = e.currentTarget
        busy(b, true)
        say(t('Syncing…'))
        try {
          const p = await ask('sync')
          say(p.length ? '' : t('Up to date.'))
          showProblems(note, p)
          await render(list)
        } catch (x) {
          say(explain(x), 'error')
        } finally {
          busy(b, false)
        }
      }),
      native && !app ? null : iconButton('settings', t('Settings'), openSettings),
      fullButton(),
      iconButton('lock', t('Lock'), async (e) => {
        const b = e.currentTarget
        busy(b, true)
        try {
          await ask('lock')
          await start()
        } catch (x) {
          say(explain(x), 'error')
        } finally {
          busy(b, false)
        }
      }),
    ),
    el('div', { class: 'search' }, icon('search'), search),
    (chips = el('div')),
    note,
    list,
  )
  showProblems(note, problems)
  offerSave(note)
  if (!native) lockedAccounts(note)
  search.addEventListener('input', () => {
    query = search.value
    render(list)
  })
  search.addEventListener('keydown', (e) => {
    const first = list.querySelector('.row')
    if (e.key === 'ArrowDown' && first) {
      e.preventDefault()
      first.focus()
    }
  })
  await render(list)
  if (!PHONE) search.focus()
  // A quiet refresh if the last sync is a while ago, or just the vaults a Save changed (`{ pushed }`, added to what shows).
  ask('sync', { ifOlderThan: 5 * 60_000 })
    .then((p) => p && ((problems = p.pushed ? [...problems, ...p.pushed] : p), showProblems(note, problems), offerSave(note), render(list)))
    .catch(() => {})
  // The server's notice stays until its OK, also in a popup opened between syncs (whatever showed it before
  // closed with the popup: Read more, Escape, a click outside).
  ask('notices')
    .then((ns) => {
      const fresh = ns.filter((n) => !problems.some((p) => p.key === n.key && p.notice === n.notice))
      if (fresh.length) showProblems(note, (problems = [...fresh, ...problems]))
    })
    .catch(() => {})
}

/** A login submitted on this tab, waiting to be saved: confirmed here, never in the page. */
async function offerSave(note) {
  const p = await ask('pending', { tabId }).catch(() => null)
  if (!p) return
  const update = p.offer === 'update'
  const banner = el(
    'div',
    { class: 'banner offer', role: 'group', 'aria-label': t('Save login') },
    el(
      'div',
      { class: 'row-text' },
      // A shared vault is named: everyone in it gets the new password.
      el(
        'div',
        {},
        !update
          ? t('Save the login you just used on {host}?', { host: p.host })
          : p.username
            ? p.vault
              ? t('Update the saved password for {name} on {host}, in the shared vault {vault}?', { name: p.username, host: p.host, vault: p.vault })
              : t('Update the saved password for {name} on {host}?', { name: p.username, host: p.host })
            : p.vault
              ? t('Update the saved password for this login on {host}, in the shared vault {vault}?', { host: p.host, vault: p.vault })
              : t('Update the saved password for this login on {host}?', { host: p.host }),
      ),
      el('div', { class: 'muted small-text' }, p.username ? t('Username: {name}', { name: p.username }) : t('No username')),
      // Enough of the password to tell it's the one just typed, never all of it; isolated so an RTL line keeps its order.
      p.hint && el('div', { class: 'muted small-text' }, ((hint) => (update ? t('New password: {hint}', { hint }) : t('Password: {hint}', { hint })))(p.hint.shown ? t('{shown}, {n} characters', { ...p.hint, shown: `\u2068${p.hint.shown}\u2069` }) : t('{n} characters', p.hint))),
    ),
    el(
      'div',
      { class: 'row-actions' },
      el('button', { class: 'small', type: 'button', onclick: (e) => decide(false, e.currentTarget) }, t('Not now')),
      el('button', { class: 'primary small', type: 'button', onclick: (e) => decide(true, e.currentTarget) }, update ? t('Update') : t('Save')),
    ),
  )
  // The offer stays, busy, until the server has the login: saving can take a while.
  async function decide(yes, btn) {
    for (const b of banner.querySelectorAll('button')) b.disabled = true
    busy(btn, true)
    try {
      const r = await ask('savePending', { tabId, save: yes })
      if (r?.queued) say(t('Saved on this device. It goes to your server at the next sync.'), 'warn')
      else if (r?.saved) say(t('Saved to Plaintext.'))
      if (yes) refreshList()
    } catch (e) {
      say(explain(e), 'error')
    } finally {
      // Gone either way: the background dropped the offer when asked.
      banner.remove()
    }
  }
  note.querySelector('.offer:not(.leave)')?.remove()
  note.prepend(banner)
}

/** Accounts still locked while others are open, each with its own password. */
async function lockedAccounts(note) {
  const st = await ask('status').catch(() => null)
  for (const old of note.querySelectorAll('.locked-account')) old.remove()
  for (const a of st?.accounts.filter((x) => !x.unlocked) ?? []) {
    const pw = el('input', { type: 'password', autocomplete: 'current-password', required: true, 'aria-label': t('Password for {name} on {host}', { name: a.username, host: hostOf(a.server) }) })
    const err = el('p', { class: 'error small-text', role: 'alert' })
    const go = el('button', { class: 'primary small', type: 'submit' }, t('Unlock'))
    const form = el(
      'form',
      {
        class: 'unlock-one',
        hidden: true,
        onsubmit: async (e) => {
          e.preventDefault()
          busy(go, true)
          err.textContent = ''
          try {
            const [r] = await ask('unlock', { password: pw.value, key: a.key })
            if (r?.error === 'key_needed') return keyPanel([r])
            if (!r?.ok) return (err.textContent = explain({ ...r, name: r?.error }))
            home(r.problems ?? [])
          } catch (x) {
            err.textContent = explain(x)
          } finally {
            busy(go, false)
          }
        },
      },
      el('div', { class: 'unlock-row' }, pw, go),
      a.keys.length > 0 && keyButton(a.keys, 'small', a.key),
      err,
    )
    const banner = el(
      'div',
      { class: 'banner locked-account', role: 'group', 'aria-label': t('{name} is locked', { name: a.username }) },
      el(
        'div',
        { class: 'unlock-head' },
        el('div', { class: 'row-text' }, el('div', {}, t('{name} on {host} is locked', { name: a.username, host: hostOf(a.server) })), a.error ? el('div', { class: 'muted small-text' }, explain(a.error)) : null),
        el('button', { class: 'small', type: 'button', onclick: () => ((form.hidden = !form.hidden), form.hidden || pw.focus()) }, icon('lock'), t('Unlock')),
      ),
      form,
    )
    note.append(banner)
  }
}

function showProblems(note, problems) {
  for (const old of note.querySelectorAll('.problem')) old.remove()
  const banners = problems.map((p) => problem(note, p))
  // An open leave confirmation outlives a sync while its vault still offers Leave,
  // standing in for that vault's new banner; it goes once nothing offers it.
  for (const box of note.querySelectorAll('.leave')) {
    box.banner = banners.find((x) => x.leaveKey === box.leaveKey)
    if (!box.banner && !box.busy) box.remove()
  }
  // A review the person has open stays while its warning does, word for word:
  // one that now reads differently (no longer shared, say) needs a new review.
  for (const box of note.querySelectorAll('.unsent')) {
    if (!problems.some((p) => p.key === box.dataset.key && p.unsent === box.dataset.vault && p.text === box.dataset.text)) box.remove()
  }
  const open = new Set([...note.querySelectorAll('.leave')].map((x) => x.leaveKey))
  const reviewing = (p) => p.unsent && note.querySelector(`.unsent${unsentSelector(p)}`)
  note.append(...banners.filter((b, i) => !open.has(b.leaveKey) && !reviewing(problems[i])))
}

const unsentSelector = (p) => `[data-key="${CSS.escape(p.key)}"][data-vault="${CSS.escape(p.unsent)}"][data-text="${CSS.escape(p.text)}"]`

/** One sync problem; one that names a vault you didn't create offers to leave it,
 *  one about changes that can't be sent offers to show and drop them. */
function problem(note, p) {
  const banner = el(
    'div',
    { class: 'banner warn problem', role: 'alert', 'data-key': p.unsent && p.key, 'data-vault': p.unsent, 'data-text': p.unsent && p.text },
    icon('triangle-alert'),
    el('span', { class: 'row-text' }, problemText(p)),
  )
  banner.about = p.about && `${p.key} ${p.about}`
  banner.leaveKey = p.vault && `${p.key} ${p.vault}`
  if (p.vault) banner.append(el('button', { class: 'small', type: 'button', onclick: (e) => confirmLeave(note, banner, p, e.currentTarget) }, t('Leave…')))
  if (p.unsent) banner.append(el('button', { class: 'small', type: 'button', onclick: (e) => reviewUnsent(note, banner, p, e.currentTarget) }, t('Review…')))
  if (p.notice) noticeBanner(banner, p)
  return banner
}

/** The server's notice (background.js `sync`): in full, as plain text, until OK, and then no device shows it again. */
function noticeBanner(banner, p) {
  banner.classList.replace('warn', 'notice')
  banner.firstChild.replaceWith(icon('file-text'))
  banner.querySelector('.row-text').textContent = problemText(p)
  const ok = el('button', { class: 'small', type: 'button' }, t('OK'))
  ok.onclick = async () => {
    busy(ok, true)
    try {
      await ask('dismissNotice', { key: p.key, id: p.notice })
      banner.remove()
    } catch (e) {
      say(explain(e), 'error')
      busy(ok, false)
    }
  }
  let more = null
  try {
    // The client lets only plain https:// links through; one a browser can't read anyway is left out.
    if (p.url) more = el('button', { class: 'small', type: 'button', onclick: () => chrome.tabs.create({ url: p.url }) }, t('Read more on {host}', { host: new URL(p.url).host }))
  } catch {}
  banner.append(el('div', { class: 'row-actions' }, ...[more, ok].filter(Boolean)))
}

/** Say what leaving does, as the CLI does, before it happens. */
async function confirmLeave(note, banner, p, btn) {
  let c
  busy(btn, true)
  try {
    c = await ask('leaveCheck', { key: p.key, vault: p.vault })
  } catch (e) {
    return say(explain(e), 'error')
  } finally {
    busy(btn, false)
  }
  const deletes = c.others?.length === 0
  const warnings = [
    // A vault this device can't open has no name here: say which one by its id.
    c.name ? null : t('Vault {id}.', { id: p.vault }),
    deletes
      ? t('Nobody else can use this vault now, so it will be deleted for good, with everything in it.')
      : c.others
        ? t('This takes you and your agents out of the vault. Everyone else in it keeps access: {names}.', { names: c.others.join(', ') })
        : t("This takes you and your agents out of the vault. If nobody else uses it, it's deleted with everything in it."),
    c.own_login && t('It holds the login for your Plaintext account, with your password and Secret Key. You need both to sign in on a new device, so save your Emergency Kit somewhere else first.'),
    c.only_owner && t("You're its only owner: the others keep it, but nobody can add people to it or replace its key any more."),
    c.may_delete && t("It counts against your storage: if none of the others has room for it, it's deleted for everyone."),
    c.unsent && !deletes && t("Changes to it that haven't reached the server yet are lost."),
  ]
  const title = deletes ? (c.name ? t('Delete {name}?', { name: c.name }) : t('Delete this vault?')) : c.name ? t('Leave {name}?', { name: c.name }) : t('Leave this vault?')
  const key = banner.leaveKey
  // Already open for this vault (a second click while the check was out).
  const already = [...note.querySelectorAll('.leave')].find((x) => x.leaveKey === key)
  if (already) return already.querySelector('button').focus()
  const cancel = el('button', { class: 'small', type: 'button', onclick: () => back() }, t('Cancel'))
  const box = el(
    'div',
    { class: 'banner offer leave', role: 'group', 'aria-label': title },
    el('div', { class: 'row-text' }, el('div', {}, title), el('div', { class: 'muted small-text' }, warnings.filter(Boolean).join(' '))),
    el('div', { class: 'row-actions' }, cancel, el('button', { class: 'primary small', type: 'button', onclick: (e) => leave(e.currentTarget) }, deletes ? t('Delete vault') : t('Leave vault'))),
  )
  box.leaveKey = key
  // A sync during the check may have rebuilt the banners: stand in for this vault's current one.
  box.banner = banner.isConnected ? banner : [...note.querySelectorAll('.problem')].find((x) => x.leaveKey === key)
  if (box.banner) box.banner.replaceWith(box)
  else note.append(box)
  cancel.focus()
  /** Back to the vault's banner, if a problem still offers it. */
  function back() {
    const b = box.banner
    if (b) {
      box.replaceWith(b)
      b.querySelector('button')?.focus()
    } else box.remove()
  }
  async function leave(btn) {
    box.busy = true
    for (const b of box.querySelectorAll('button')) b.disabled = true
    busy(btn, true)
    try {
      await ask('leave', { key: p.key, vault: p.vault })
      box.remove()
      // Nothing the last sync said about the vault applies any more.
      for (const b of note.querySelectorAll('.problem, .unsent')) if (b.about === `${p.key} ${p.vault}`) b.remove()
      say(c.name ? (deletes ? t('Deleted {name}', { name: c.name }) : t('Left {name}.', { name: c.name })) : t('Left the vault.'))
      render(document.getElementById('list'))
    } catch (e) {
      box.busy = false
      busy(btn, false)
      back()
      say(explain(e), 'error')
    }
  }
}

/** What dropping would lose, shown before anything is dropped. */
async function reviewUnsent(note, banner, p, btn) {
  let c
  busy(btn, true)
  try {
    c = await ask('unsentChanges', { key: p.key, vault: p.unsent })
  } catch (e) {
    return say(explain(e), 'error')
  } finally {
    busy(btn, false)
  }
  // A sync that finished meanwhile put up a new banner for it, or none, or one that
  // reads differently (that one has its own Review…).
  if (!banner.isConnected) banner = note.querySelector(`.problem${unsentSelector(p)}`)
  if (!banner) return
  const { lead, lines, after } = unsentText(c)
  const drop = el('button', { class: 'primary small', type: 'button', onclick: () => discard() }, t('Drop changes'))
  const keep = el('button', { class: 'small', type: 'button', onclick: () => box.replaceWith(problem(note, p)) }, t('Keep'))
  const box = el(
    'div',
    { class: 'banner unsent', role: 'group', 'aria-label': t('Unsent changes to {name}', { name: c.name }), 'data-key': p.key, 'data-vault': p.unsent, 'data-text': p.text },
    icon('triangle-alert'),
    el(
      'div',
      { class: 'row-text' },
      el('div', {}, lead),
      lines.length ? el('ul', {}, ...lines.map((l) => el('li', {}, l))) : null,
      el('div', { class: 'muted small-text' }, after),
      el('div', { class: 'row-actions' }, keep, drop),
    ),
  )
  // Leaving the vault drops its changes: this goes with its banner.
  box.about = `${p.key} ${p.unsent}`
  banner.replaceWith(box)
  // Not the button that drops them: Enter shouldn't.
  keep.focus()
  async function discard() {
    keep.disabled = true
    busy(drop, true)
    try {
      const n = await ask('discardChanges', { key: p.key, vault: p.unsent })
      box.remove()
      say(n ? t('Dropped {n} unsent changes to {name}.', { n, name: c.name }) : t('Nothing was left to drop in {name}.', { name: c.name }))
      refreshList()
    } catch (e) {
      keep.disabled = false
      busy(drop, false)
      say(explain(e), 'error')
    }
  }
}

/** Re-render the item list, unless an item is open in its place. */
function refreshList() {
  const list = document.getElementById('list')
  if (list) render(list)
}

/** The kinds of item besides logins the page has fields for ('card', 'identity'): those fill from the popup too,
 *  from this browser's own vaults or the desktop app's (and in Safari, the Mac app's). */
let pageKinds = new Set()
let pageKindsAsked = null
const askPageKinds = () => (pageKindsAsked ??= !tabId ? Promise.resolve() : ask('formKinds', { tabId }).then((k) => (pageKinds = new Set(k)), () => {}))
/** The built-in kinds (the core's), named in this language; someone's own is shown as they typed it. */
const KINDS = new Set('login password note card identity document ssh_key api_credential bank database server wifi passport driver_license membership crypto_wallet software_license'.split(' '))
const IMPORTED = new Map([['ssn', 'Social Security Number'], ['email', 'Email']])
/** As `core::template::own_kind` shows one: without hidden characters, and an id as words. */
function kindName(kind = '') {
  if (kind === 'card') return lower(t('Payment Card'))
  if (KINDS.has(kind)) return t(kind)
  const k = [...kind.slice(0, 1000)].slice(0, 60).join('').replace(/[^\P{C}\u200c\u200d]/gu, '').trim()
  return IMPORTED.get(k) ?? (k.includes('_') && /^[a-z\d_]+$/.test(k) ? k[0].toUpperCase() + k.slice(1).replaceAll('_', ' ') : k || t('item'))
}
/** A kind's chip and list, in the plural. */
const kindList = (k) => (Object.hasOwn(KIND_LISTS, k) ? t(KIND_LISTS[k]) : kindName(k))
/** A login saved for the page, or a card or identity for the page's fields. */
const canFill = (r) => (r.here && (r.has_password || knownWay(r))) || pageKinds.has(r.kind)
/** It signs in with an account whose buttons Plaintext knows on a page (lib/fields.js, which lib/tabs.js loads). */
const knownWay = (r) => globalThis.plaintextFields.WAYS.includes(r.sign_in)
/** A login without a password, which another account signs in to: its button presses the page's for that. */
const byProvider = (r) => Boolean(r.sign_in) && !r.has_password
const fillSays = (r) => (byProvider(r) ? t('Sign in') : t('Fill'))
/** The page under the popup is a web page (the list's `page`). A card's or identity's own view offers to fill it
 *  there even when the page's fields are in a frame of its own, which `pageKinds` doesn't look into. */
let webPage = false
const canFillHere = (r) => canFill(r) || (webPage && (r.kind === 'card' || r.kind === 'identity'))

let renderSeq = 0
/** The list without a search, as last answered. */
let every = null
const LIST_PAGE = 60
async function render(list) {
  const seq = ++renderSeq
  const quick =
    query.trim() &&
    every &&
    setTimeout(() => {
      const rows = quickRows(every.rows, query)
      if (seq === renderSeq && rows.length) draw(list, { ...every, rows })
    }, QUICK_AFTER)
  let data
  try {
    ;[data] = await Promise.all([ask('list', { tabId, query }), askPageKinds()])
  } catch (e) {
    every = null
    if (e.name === 'locked' || e.name === 'signed_out') return start()
    return list.replaceChildren(el('p', { class: 'error pad' }, explain(e)))
  } finally {
    clearTimeout(quick)
  }
  if (seq !== renderSeq) return
  if (!query.trim()) every = data
  if (every) drawChips(list)
  draw(list, data)
}

/** The first rows, and more as the list scrolls near its end: a key that matches hundreds redrew them all. */
function draw(list, data) {
  webPage = Boolean(data.page)
  const rows = category ? data.rows.filter((r) => r.kind === category) : data.rows
  const here = rows.filter((r) => r.here || pageKinds.has(r.kind))
  const rest = rows.filter((r) => !here.includes(r))
  const out = []
  if (here.length) out.push(() => el('h2', {}, t('On {host}', { host: data.page })), ...here.map((r) => () => row(r, data)))
  if (rest.length) out.push(() => el('h2', {}, query ? t('Results') : category ? kindList(category) : t('All items')), ...rest.map((r) => () => row(r, data)))
  if (!rows.length) {
    out.push(() =>
      el(
        'p',
        { class: 'empty' },
        query ? t('Nothing matches “{query}”.', { query }) : t('No items yet. Sign in somewhere and Plaintext offers to save the login, or add items in the Plaintext app.'),
      ),
    )
  }
  const more = () => list.append(...out.splice(0, LIST_PAGE).map((make) => make()))
  list.replaceChildren()
  more()
  list.onscroll = () => out.length && list.scrollTop + 2 * list.clientHeight >= list.scrollHeight && more()
}

function row(r, data) {
  // Picked by its kind, a card or identity fills from here whether or not the page's own fields say they want one.
  const fills = category ? canFillHere(r) : canFill(r)
  const secondary = [r.username || r.subtitle, byProvider(r) && t('Sign in with {provider}', { provider: r.sign_in }), data.several ? r.account_name || r.account : null].filter(Boolean).join(' · ') || vaultName({ name: r.vault_name })
  const actions = el('div', { class: 'row-actions' })
  if (r.username) actions.append(iconButton('user', t('Copy username for {title}', { title: r.title }), (e) => (e.stopPropagation(), copy(r.username, say))))
  if (r.has_password) actions.append(iconButton('copy', t('Copy password for {title}', { title: r.title }), (e) => (e.stopPropagation(), copyField(r, 'password', e.currentTarget))))
  if (r.has_totp) actions.append(iconButton('clock', t('Copy the one-time code of {title}', { title: r.title }), (e) => (e.stopPropagation(), copyField(r, 'totp', e.currentTarget))))
  // Last, so it stays put when pointing at the row brings up the copy buttons.
  if (fills) actions.append(el('button', { class: 'primary small', type: 'button', onclick: (e) => (e.stopPropagation(), fillItem(r, e.currentTarget)) }, fillSays(r)))
  const div = el(
    'div',
    { class: 'row', tabindex: '0', role: 'button', 'aria-label': `${r.title}, ${secondary}`, onclick: () => itemView(r, div) },
    monogram(r.title, r.brand),
    el('div', { class: 'row-text' }, el('div', { class: 'title', title: r.title }, r.title || t('Untitled')), el('div', { class: 'muted small-text', title: secondary }, secondary)),
    actions,
  )
  div.addEventListener('keydown', (e) => {
    if (e.target !== div) return
    if (e.key === 'Enter') fills ? fillItem(r, div) : itemView(r, div)
    if (e.key === 'ArrowDown') div.nextElementSibling?.matches('.row') ? div.nextElementSibling.focus() : null
    if (e.key === 'ArrowUp') (div.previousElementSibling?.matches('.row') ? div.previousElementSibling : document.getElementById('search'))?.focus()
  })
  return div
}

/** `from`: the button or row that started it, busy meanwhile (a row isn't disabled, so it's checked). */
async function fillItem(r, from) {
  if (from.hasAttribute('aria-busy')) return
  busy(from, true)
  try {
    await ask(r.kind === 'card' || r.kind === 'identity' ? 'fillForm' : byProvider(r) ? 'signInWith' : 'fill', { tabId, key: r.account, vault: r.vault, id: r.id })
    close()
  } catch (e) {
    say(explain(e), 'error')
  } finally {
    busy(from, false)
  }
}

async function copyField(r, field, btn) {
  const keyboard = btn.matches(':focus-visible')
  busy(btn, true)
  try {
    const it = await ask('item', { key: r.account, vault: r.vault, id: r.id })
    let text = it[field] ?? ''
    // The code as it is now, worked out here or by the app that has the vaults.
    if (field === 'totp' && !(text = (await ask('totp', { spec: text }))?.[0])) return say(t('That one-time code setting isn’t valid.'), 'error')
    await copy(text, say)
  } catch (e) {
    say(explain(e), 'error')
  } finally {
    busy(btn, false)
    // Disabled while busy, the button lost the keyboard; its row first, which shows it again.
    if (keyboard && document.activeElement === document.body) btn.closest('.row').focus(), btn.focus()
  }
}

// ---------- One item ----------

async function itemView(r, row) {
  if (row.hasAttribute('aria-busy')) return
  let it
  busy(row, true)
  try {
    it = await ask('item', { key: r.account, vault: r.vault, id: r.id })
  } catch (e) {
    return say(explain(e), 'error')
  } finally {
    busy(row, false)
  }
  const fields = []
  const ticks = [] // the one-time codes' rows, all redrawn by one timer
  if (it.username) fields.push(field(t('Username'), it.username))
  if (it.password) fields.push(field(t('Password'), it.password, { secret: true }))
  if (it.totp) fields.push(otpField(t('One-time code'), it.totp, ticks))
  for (const u of it.urls ?? []) fields.push(urlField(u))
  for (const s of it.sections ?? []) {
    for (const f of s.fields ?? []) {
      if (!f.value) continue
      if (f.type === 'otp') fields.push(otpField(f.label ? t(f.label) : t('One-time code'), f.value, ticks))
      else fields.push(field(f.label || s.title ? t(f.label || s.title) : t('Field'), dateText(f.type, f.value), { secret: ['concealed', 'password', 'ssh_key', 'card_number', 'pin'].includes(f.type) }))
    }
  }
  if (it.urls?.length && it.password && r.writable) fields.push(exactHostField(r, it))
  if (it.notes && it.conceal_notes) {
    const hidden = field(t('Notes'), it.notes, { secret: true, mono: false })
    hidden.querySelector('.value').classList.add('notes')
    fields.push(hidden)
  } else if (it.notes) fields.push(el('div', { class: 'field' }, el('div', { class: 'label' }, t('Notes')), el('div', { class: 'notes' }, it.notes)))
  const page = el('div', { class: 'fields' }, ...fields)
  main.replaceChildren(
    el(
      'header',
      { class: 'bar' },
      iconButton('arrow-left', t('Back'), () => home()),
      el(
        'div',
        { class: 'bar-actions' },
        // Logins only: their fields are all the editor here has (the full view edits the rest).
        !native && r.writable && it.kind === 'login' ? iconButton('pen-line', t('Edit'), () => editor(r)) : null,
        canFillHere(r) ? el('button', { class: 'primary small', onclick: (e) => fillItem(r, e.currentTarget) }, fillSays(r)) : null,
      ),
    ),
    el('div', { class: 'item-head' }, monogram(it.title, r.brand), el('div', {}, el('h2', { class: 'item-title' }, it.title || t('Untitled')), el('div', { class: 'muted small-text' }, `${vaultName({ name: r.vault_name })} · ${kindName(it.kind)}`))),
    page,
  )
  if (ticks.length) {
    // Until the page is gone, and never asked again before the last answers came: a late one would put an old code back.
    let asking = false
    const tick = async () => {
      if (!page.isConnected) return clearInterval(timer)
      if (asking) return
      asking = true
      await Promise.all(ticks.map((f) => f()))
      asking = false
    }
    const timer = setInterval(tick, 1000)
    tick()
  }
  main.querySelector('button')?.focus()
}

function field(label, value, { secret = false, mono = secret } = {}) {
  const shown = el('div', { class: `value${mono ? ' mono' : ''}` }, secret ? '••••••••••••' : value)
  const actions = el('div', { class: 'row-actions' })
  if (secret) {
    let open = false
    const eye = iconButton('eye', t('Show {field}', { field: lower(label) }), () => {
      open = !open
      shown.textContent = open ? value : '••••••••••••'
      eye.replaceChildren(icon(open ? 'eye-off' : 'eye'))
      eye.setAttribute('aria-label', open ? t('Hide {field}', { field: lower(label) }) : t('Show {field}', { field: lower(label) }))
    })
    actions.append(eye)
  }
  actions.append(iconButton('copy', t('Copy {field}', { field: lower(label) }), () => copy(value, say)))
  return el('div', { class: 'field' }, el('div', { class: 'field-text' }, el('div', { class: 'label' }, label), shown), actions)
}

/** The current code with its countdown, never its setup. `ticks` gets what draws it, now and each second. */
function otpField(label, spec, ticks) {
  const code = el('div', { class: 'value mono' }, '\u00a0') // as tall as the code that comes
  const left = el('span', { class: 'muted small-text' })
  // The code after this one, in the last 5 seconds (UI.md "Item detail"); an older desktop app doesn't send it.
  const next = el('span', { class: 'muted small-text' })
  const group = (c) => (c.length < 6 ? c : `${c.slice(0, c.length / 2)} ${c.slice(c.length / 2)}`) // Steam's five characters stay together
  let current = ''
  ticks.push(async () => {
    const now = await ask('totp', { spec }).catch(() => null)
    if (!now) return (code.textContent = t('Unreadable one-time code'))
    current = now[0]
    code.textContent = group(current)
    left.textContent = ` ${t('{seconds} s', { seconds: now[1] })}`
    next.textContent = now[1] <= 5 && now[2] ? ` · ${t('Next: {code}', { code: `\u2068${group(now[2])}\u2069` })}` : ''
  })
  return el(
    'div',
    { class: 'field' },
    el('div', { class: 'field-text' }, el('div', { class: 'label' }, label, left, next), code),
    el('div', { class: 'row-actions' }, iconButton('copy', t('Copy {field}', { field: lower(label) }), () => (current ? copy(current, say) : say(t('That one-time code setting isn’t valid.'), 'error')))),
  )
}

function exactHostField(r, it) {
  let host = ''
  try {
    host = new URL(/^https?:\/\//i.test(it.urls[0]) ? it.urls[0] : `https://${it.urls[0]}`).host.replace(/^www\./, '')
  } catch {}
  const box = el('input', { type: 'checkbox', id: 'exact', checked: it.exact_host })
  const label = el('label', { class: 'check', for: 'exact' }, box, host ? t('Fill only on {host} and its subdomains', { host }) : t('Fill only on this subdomain'))
  box.addEventListener('change', async () => {
    // Busy until the server has it, so a second click can't race the first's undo.
    busy(label, true)
    box.disabled = true
    try {
      const done = await ask('setExactHost', { key: r.account, vault: r.vault, id: r.id, exact: box.checked })
      const now = box.checked ? t('Fills only on {host} and its subdomains now.', { host }) : t('Fills anywhere on this site now.')
      say(done?.queued ? `${now} ${t('Saved on this device; it goes to your server at the next sync.')}` : now, done?.queued ? 'warn' : '')
    } catch (e) {
      // Only these left the item as it was; any other error kept the change on this device.
      if (['refused', 'not_found', 'locked'].includes(e.name)) box.checked = !box.checked
      say(explain(e), 'error')
    } finally {
      busy(label, false)
      box.disabled = false
    }
  })
  return el('div', { class: 'field' }, label)
}

function urlField(u) {
  const href = /^https?:\/\//i.test(u) ? u : `https://${u}`
  const safe = /^https?:\/\//i.test(href)
  return el(
    'div',
    { class: 'field' },
    el('div', { class: 'field-text' }, el('div', { class: 'label' }, t('Website')), el('div', { class: 'value' }, u)),
    el('div', { class: 'row-actions' }, safe ? iconButton('external-link', t('Open website'), () => chrome.tabs.create({ url: href })) : null, iconButton('copy', t('Copy website'), () => copy(u, say))),
  )
}

// ---------- Adding or editing a login ----------

/** A login's editor: `r` to edit that one (as this device has it now, not as its view showed it), none for a new
 *  one, filled in for the page under the popup. Saved whole, so the fields this has no box for stay as they were. */
async function editor(r = null) {
  let it = null
  let vaults = []
  /** A new login's id, from the start: a save the server refused but this device kept, or (Safari) one whose answer
   *  got lost, is then edited by the next. */
  let newId = null
  try {
    if (r) it = await ask('item', { key: r.account, vault: r.vault, id: r.id })
    else [vaults, newId] = await Promise.all([ask('vaults'), ask('newItemId')])
  } catch (e) {
    return say(explain(e), 'error')
  }
  /** What the save may replace: the copy this editor opened. */
  let was = it && JSON.stringify(it)
  // New logins fill only on their own subdomain unless Settings says otherwise, as every app's editor starts them.
  const item = it ? structuredClone(it) : { kind: 'login', title: '', exact_host: newExact, created: 0, updated: 0 }
  if (!r) {
    if (!vaults.length) return say(t('None of your vaults can take new logins.'), 'error')
    // The page under the popup: its address and name, if it's a web page.
    const url = tabId == null ? null : (await chrome.tabs.get(tabId).catch(() => null))?.url
    if (/^https?:\/\//.test(url ?? '')) {
      const u = new URL(url)
      item.urls = [u.origin]
      item.title = u.hostname.replace(/^www\./, '')
    }
    item.password = (await ask('generate', { recipe: spec() }).catch(() => null))?.password ?? ''
  }
  const box = (id, label, value, props = {}) => {
    const input = el('input', { id, type: 'text', value: value ?? '', autocomplete: 'off', spellcheck: 'false', ...props })
    return [el('label', { for: id }, label), input]
  }
  const [titleLabel, title] = box('e-title', t('Title'), item.title)
  const [userLabel, username] = box('e-user', t('Username'), item.username, { autocapitalize: 'none' })
  const [passLabel, password] = box('e-pass', t('Password'), item.password, { type: 'password', class: 'mono' })
  const [urlLabel, website] = box('e-url', t('Website'), item.urls?.[0], { inputmode: 'url', placeholder: 'example.com' })
  const exact = el('input', { type: 'checkbox', id: 'e-exact', 'aria-describedby': 'e-exact-note', checked: !!item.exact_host })
  const notes = el('textarea', { id: 'e-notes', rows: 3 }, item.notes ?? '')
  const shown = iconButton('eye', t('Show password'), () => {
    const open = password.type === 'password'
    password.type = open ? 'text' : 'password'
    shown.replaceChildren(icon(open ? 'eye-off' : 'eye'))
    shown.setAttribute('aria-label', open ? t('Hide password') : t('Show password'))
  })
  const wand = iconButton('wand-sparkles', t('Generate a password'), async () => {
    const g = await ask('generate', { recipe: spec() }).catch((e) => say(explain(e), 'error'))
    if (!g) return
    password.value = g.password
    used(g.password, false, website.value)
  })
  // The usernames and addresses in Identity items, as the browser suggests them, and a wand for a new one.
  const names = el('datalist', { id: 'e-names' })
  if (canNames) username.setAttribute('list', 'e-names'), ask('ownNames').then((all) => names.replaceChildren(...all.map((n) => el('option', { value: n.value }, n.title))), () => {})
  const nameWand =
    canNames &&
    iconButton('wand-sparkles', t('Generate a username'), async () => {
      const g = await ask('generate', { recipe: { type: 'username' } }).catch((e) => say(explain(e), 'error'))
      if (!g) return
      username.value = g.password
      used(g.password, true, website.value)
    })
  const where = vaults.length > 1 && el('select', { id: 'e-vault' }, vaults.map((v, i) => el('option', { value: i, selected: v.default }, new Set(vaults.map((x) => x.key)).size > 1 ? `${vaultName(v)} (${v.account})` : vaultName(v))))
  const into = () => vaults[where ? Number(where.value) : 0] ?? vaults.find((v) => v.default) ?? vaults[0]
  const go = el('button', { class: 'primary', type: 'submit' }, t('Save'))
  const err = el('p', { class: 'error', role: 'alert' })
  /** Where a new login went at its first try: a retry goes there too, rather than adding a second. */
  let made = null
  let kept = false
  const save = async (e) => {
    e.preventDefault()
    err.textContent = ''
    item.title = title.value.trim()
    item.username = username.value
    item.password = password.value
    const url = website.value.trim()
    item.urls = [...(url ? [url] : []), ...(item.urls ?? []).slice(1)]
    item.notes = notes.value || undefined
    item.exact_host = exact.checked
    if (!item.title && !url) return (err.textContent = t('Give it a title or a website.'))
    const at = r ? { key: r.account, vault: r.vault, id: r.id } : (made ??= { key: into().key, vault: into().id, id: newId })
    if (where) where.disabled = true
    busy(go, true)
    try {
      await ask('putItem', { ...at, fresh: !r, item, was })
      say(r ? t('Saved.') : t('{title} is saved.', { title: item.title || url }))
      // Saved in this browser (no request); the list's quiet sync sends it, after the list, which would otherwise wait
      // behind the push (background.js `putItem`). Paired (or Safari), the app saved and sent it.
      await home()
    } catch (x) {
      err.textContent = explain(x)
      // A refusal may have kept the change on this device: the next try replaces that copy.
      // As the background read it in the save's own turn: a sync since then is still a change.
      // (Read again only if it couldn't say, a storage write having failed after it, say.)
      if (r && x.name !== 'changed') was = x.was ?? (await ask('item', { key: r.account, vault: r.vault, id: r.id }).then(JSON.stringify, () => was))
      // Paired, the app makes the new login's id, and one it refused may be kept there all the same (out of storage):
      // another Save would add a second copy.
      if (!r && newId == null && x.name === 'refused') kept = true
    } finally {
      busy(go, false)
      if (kept) go.disabled = true
    }
  }
  main.replaceChildren(
    el('header', { class: 'bar' }, iconButton('arrow-left', t('Back'), () => (r ? itemView(r, el('div')) : home())), el('h2', { class: 'bar-title' }, r ? t('Edit login') : t('New login'))),
    el(
      'form',
      { class: 'pad editor', onsubmit: save },
      titleLabel,
      title,
      userLabel,
      el('div', { class: 'with-actions' }, username, nameWand),
      names,
      passLabel,
      el('div', { class: 'with-actions' }, password, shown, wand),
      urlLabel,
      website,
      el('label', { class: 'check', for: 'e-exact' }, exact, t('Fill only on this subdomain')),
      el('p', { class: 'muted', id: 'e-exact-note' }, t('A login for app.example.com fills there and on anything under it, like www.app.example.com, but not on example.com.')),
      el('label', { for: 'e-notes' }, t('Notes')),
      notes,
      where && el('label', { for: 'e-vault' }, t('Vault')),
      where,
      err,
      go,
    ),
  )
  ;(r ? title : username).focus()
}

// ---------- Generator ----------

/** A value the generator made was used, for `site` or the page under the popup: it goes into the history (DESIGN
 *  "Generated values"). Never waited for: a copy is a copy either way. */
const used = (value, username, site) => void ask('recordGenerated', { value, username, tabId, ...(site !== undefined && { site }) }).catch(() => {})

/** The generator's last choices, kept as the web app keeps its own, so New login's password and the editor's wand
 *  make the same kind. */
const recipe = { type: 'random', length: 20, digits: true, symbols: true, words: 4, separator: '-', capitalize: false, number: false }
try {
  Object.assign(recipe, JSON.parse(localStorage.getItem('generator')))
} catch {}
const words = () => canWords && recipe.type === 'memorable'
/** What `generate` gets: characters, or words where they work. */
const spec = () =>
  words()
    ? { type: 'memorable', words: recipe.words, separator: recipe.separator, capitalize: recipe.capitalize, number: recipe.number }
    : { type: 'random', length: recipe.length, digits: recipe.digits, symbols: recipe.symbols }

/** `names`: a username rather than a password (a new account's username field, or Username picked). */
async function generator(names = false) {
  const out = el('div', { class: 'generated mono', 'aria-live': 'polite' })
  const meter = el('div', { class: 'meter' }, el('span'))
  const strengthText = el('span', { class: 'muted small-text' })
  let password = ''
  const regen = async () => {
    const asked = names
    let g
    try {
      g = await ask('generate', { recipe: names ? { type: 'username' } : spec() })
    } catch (e) {
      return say(explain(e), 'error')
    }
    if (asked !== names) return // the other kind was picked meanwhile
    password = g.password
    out.textContent = password
    // Words from the EFF list (7,776 of them), and a digit after one of them: the character estimate would count each
    // letter, several times what a passphrase has.
    const bits = words() ? recipe.words * Math.log2(7776) + (recipe.number ? Math.log2(10 * recipe.words) : 0) : g.bits
    const pct = Math.min(100, (bits / 128) * 100)
    meter.firstChild.style.width = `${pct}%`
    strengthText.textContent = t('About {n} bits', { n: Math.round(bits) })
  }
  const changed = () => {
    if (names) return regen()
    try {
      localStorage.setItem('generator', JSON.stringify(recipe))
      // For the list under a new-password field, which makes one like it (lib/auto.js).
      chrome.storage.local.set({ generator: spec() }).catch(() => {})
    } catch {}
    regen()
  }
  const range = (key, min, max, name, label) => {
    const shown = el('span', {}, String(recipe[key]))
    const input = el('input', { type: 'range', min, max, value: recipe[key], id: key, 'aria-label': name })
    input.addEventListener('input', () => {
      recipe[key] = Number(input.value)
      shown.textContent = input.value
      changed()
    })
    return [el('label', { for: key }, label(shown)), input]
  }
  const toggle = (key, label) => {
    const c = el('input', { type: 'checkbox', id: key, checked: recipe[key] })
    c.addEventListener('change', () => {
      recipe[key] = c.checked
      changed()
    })
    return el('label', { class: 'check', for: key }, c, label)
  }
  const separator = () =>
    el(
      'select',
      { id: 'separator', onchange: (e) => ((recipe.separator = e.target.value), changed()) },
      ['-', '.', '_', ' ', ','].map((s) => el('option', { value: s, selected: s === recipe.separator }, s === ' ' ? t('Space') : s)),
    )
  const opts = el('div', { class: 'pad' })
  /** The person's own usernames and addresses, from their Identity items: each fills the page's field, or copies. */
  const own = el('div')
  const drawOwn = async () => {
    const all = await ask('ownNames').catch(() => [])
    if (!names || !all.length) return
    own.replaceChildren(
      el('h3', { class: 'section' }, t('From your identities')),
      ...all.map((n) =>
        el(
          'div',
          { class: 'field' },
          el('div', { class: 'field-text' }, el('div', { class: 'label' }, n.title), el('div', { class: 'value' }, n.value)),
          el('div', { class: 'row-actions' }, el('button', { type: 'button', 'aria-label': t('Use {name} on this page', { name: n.value }), onclick: (e) => put(e.currentTarget, 'fillUsername', { username: n.value }) }, t('Use')), iconButton('copy', t('Copy {name}', { name: n.value }), () => copy(n.value, say))),
        ),
      ),
    )
  }
  /** Fill the page with what `action` puts there, then get out of the way. */
  const put = async (b, action, what) => {
    busy(b, true)
    try {
      await ask(action, { tabId, ...what })
      close()
    } catch (x) {
      say(explain(x), 'error')
    } finally {
      busy(b, false)
    }
  }
  const title = el('h2', { class: 'bar-title' })
  const after = el('p', { class: 'pad muted small-text' }, t('After you sign up, Plaintext offers to save the new login.'))
  const draw = () => {
    title.textContent = names ? t('New username') : t('New password')
    meter.hidden = strengthText.hidden = names
    own.replaceChildren()
    if (names) drawOwn()
    opts.hidden = names
    opts.replaceChildren(
      ...(words()
        ? [
            ...range('words', 3, 10, t('Words'), (n) => [t('Words'), ' ', n]),
            el('label', { class: 'check separator', for: 'separator' }, t('Separator'), separator()),
            el('div', { class: 'checks' }, toggle('capitalize', t('Capitalize')), toggle('number', t('Add a number'))),
          ]
        : [...range('length', 8, 64, t('Length'), (n) => t('Length {length}', { length: n })), el('div', { class: 'checks' }, toggle('digits', t('Digits')), toggle('symbols', t('Symbols')))]),
    )
  }
  const kinds =
    (canWords || canNames) &&
    el(
      'div',
      { class: 'segmented', role: 'radiogroup', 'aria-label': t('What to generate') },
      [
        ['random', t('Random')],
        ...(canWords ? [['memorable', t('Words')]] : []),
        ...(canNames ? [['username', t('Username')]] : []),
      ].map(([v, label]) =>
        el(
          'label',
          {},
          el('input', {
            type: 'radio',
            name: 'kind',
            value: v,
            checked: v === (names ? 'username' : words() ? 'memorable' : 'random'),
            onchange: () => {
              names = v === 'username'
              if (!names) recipe.type = v
              password = out.textContent = '' // the other kind's, until this one is made
              draw()
              changed()
            },
          }),
          label,
        ),
      ),
    )
  draw()
  main.replaceChildren(
    el('header', { class: 'bar' }, iconButton('arrow-left', t('Back'), () => home()), title, canNames && iconButton('history', t('Generator history'), () => historyView(names))),
    el('div', { class: 'pad' }, kinds, out, meter, strengthText),
    opts,
    el(
      'div',
      { class: 'pad buttons' },
      iconButton('refresh-cw', t('Another one'), regen, 'icon-btn bordered'),
      el('button', { type: 'button', onclick: () => {
        if (!password) return regen()
        // Before the copy's timer, which waits for the core: the popup may close by then.
        used(password, names)
        copy(password, say)
      } }, icon('copy'), t('Copy')),
      el(
        'button',
        {
          class: 'primary',
          type: 'button',
          // None was made (the generator failed): try again rather than fill nothing.
          onclick: (e) => (!password ? regen() : names ? put(e.currentTarget, 'fillUsername', { username: password, generated: true }) : put(e.currentTarget, 'fillPassword', { password })),
        },
        t('Use on this page'),
      ),
    ),
    own,
    after,
  )
  await regen()
}

/** What was generated and used here in the last 30 days (UI.md "The generator"): passwords as dots until revealed. */
async function historyView(names) {
  // Paired, or in Safari, the app keeps it.
  if (native) return say(t('The Plaintext app keeps the history. In the app, open Settings, then Generator history.'))
  let all
  try {
    all = await ask('generatedHistory')
  } catch (e) {
    if (e.name === 'locked') return start()
    return say(explain(e), 'error')
  }
  main.replaceChildren(
    el('header', { class: 'bar' }, iconButton('arrow-left', t('Back'), () => generator(names)), el('h2', { class: 'bar-title' }, t('Generator history'))),
    el('p', { class: 'pad muted small-text' }, t('Passwords and usernames you generated and used in the last 30 days. They stay on this device.')),
    generatedRows(all, (g) => copy(g.value, say)),
    el('div', { class: 'pad buttons' }, all.length > 0 && clearHistory(() => historyView(names))),
  )
}

/** *Clear history*, then once more to be sure: a popup has no room for a dialog. */
function clearHistory(done) {
  const b = el('button', { type: 'button', onclick: () => {
    if (b.classList.contains('danger')) return ask('clearGenerated').then(done, (e) => say(explain(e), 'error'))
    b.classList.add('danger')
    b.textContent = t('Clear it for good?')
  } }, t('Clear history'))
  return b
}

await relay()
start()

// The web app's pages (DESIGN "The web app", UI.md). Everything that touches a
// key happens in Plaintext's core through core.js; this file draws and asks.
import { appPaired, CLEAR_CHOICES, copyToKeep, dateHint, dateRead, dateShown, DEFAULT_SERVER, deviceCode, EXTENSION, fillCardType, generate, holding, holdTab, isItemLink, isPairingCode, isVerifyCode, itemFromTemplate, itemKinds, itemLink, itemTemplate, KEY_RP, KEYS, keysFor, locationLink, locationMoved, locationPlaced, maxAttachment, newItemId, newSshKey, notesBlocks, ON_DEVICE_LOCK, ownKind, parseDeviceCode, pickTag, qrCode, readQr, ready, SCREEN_LOCK, shownSections, splitAddress, sshFile, signInProviders, sshFill, sshImport, sshShown, strength, suggestTags, TELLS_LOCK, templateFromItem, templateIcons, totp, whenLocked, wifiCode } from './core.js'
import { t, dateText, LANG, LANGS, LOCALE, lower as lowerWord, chosen, choose as chooseLang } from './lib/i18n.js'
import { PLATFORM, ask, b64, busy, bytes, copy as copyText, el, explain, forgetPasskey, generatedRows, icon, iconButton, KIND_LISTS, kindChips, keyError, keySecret, keyStep, makeKey, monogram, named, noun, platformAuthenticator, problemText, QUICK_AFTER, quickRows, sendFeedback, touchKey, unsentText, useKeys } from './lib/ui.js'

const app = document.getElementById('app')
const toastBox = document.getElementById('toast')
const MAC = /^Mac|iPhone|iPad/.test(navigator.platform)
const KINDS = new Map()
/** getplaintext.org's count of how far a visit to its site got (privacy page): the site's count.js starts the visit in
 *  this tab's sessionStorage, and the app adds only its sign-up steps for a Plaintext Cloud account to it, there and
 *  nowhere else, with only the visit's source and campaign. */
const VISIT = 'plaintext-visit'
const CLOUD = 'https://vault.getplaintext.org'
function counted(step, server) {
  try {
    const v = JSON.parse(sessionStorage.getItem(VISIT))
    if (location.origin !== 'https://getplaintext.org' || server !== CLOUD || navigator.globalPrivacyControl || navigator.doNotTrack === '1' || !v?.dims || v.sent.includes(step)) return
    v.sent.push(step)
    sessionStorage.setItem(VISIT, JSON.stringify(v))
    // fetch, not sendBeacon: under this page's no-referrer policy a beacon would say it came from no origin (`null`).
    fetch(`${CLOUD}/v1/count`, { method: 'POST', body: JSON.stringify({ step, source: v.dims.source, campaign: v.dims.campaign }), keepalive: true }).catch(() => {})
  } catch {}
}
/** The campaign code the link that opened the app carried (`?c=`, or `utm_campaign=`), else for Plaintext Cloud the
 *  site visit's, passed on with a sign-up so the server can add one to that code's count for the day and keep it with
 *  the account (privacy page). */
function campaignFor(server) {
  const q = new URLSearchParams(location.search)
  let v = null
  try { v = JSON.parse(sessionStorage.getItem(VISIT)) } catch {}
  return [q.get('c'), q.get('utm_campaign'), location.origin === 'https://getplaintext.org' && server === CLOUD && v?.dims?.campaign].find((c) => /^[\w-]{1,64}$/.test(c || ''))
}
const SECRET = new Set(['concealed', 'password', 'ssh_key', 'card_number', 'otp', 'pin'])

/** What the home page shows: which list (`all`, `favorites`, `nearby` (`near`), `kind` or `tag` with `kind` or `tag`, `archive`,
 *  `deleted`; `all` with `key` and `vault` is a vault's), the search, the selected item, and sync problems. */
const ui = { accounts: [], which: 'all', near: null, kind: null, tag: null, key: null, vault: null, query: '', selected: null, picked: [], anchor: null, rows: [], problems: [], editing: null, account: null, person: null, people: null, agent: null, changed: null, breached: null, breachError: null, checking: false, inbox: [], approvals: [], version: null, versionItem: null }
/** Settings, Watchtower, Agents, Vaults and sharing, and the Inbox: pages of their own, with no list beside them. */
const page = () => ['settings', 'watchtower', 'agents', 'inbox', 'sharing', 'people'].includes(ui.which)
/** The list and the item side by side (UI.md "Desktop selection"), as the layout in style.css has them. */
const sideBySide = () => matchMedia('(min-width: 760px)').matches
// A window that widens to show list and item side by side selects one, as UI.md "Desktop selection" has it.
matchMedia('(min-width: 760px)').addEventListener('change', (e) => e.matches && listBox && !page() && renderList())
/** What this browser remembers on its own (UI.md "List width", "Getting started", "Desktop selection"), never from the
 *  vaults but the ids of the item last selected: `listWidth` (px), `setup` ({imported, browser}), `lastItem`. */
const local = {
  get: (k) => {
    try {
      return JSON.parse(localStorage.getItem(`home:${k}`))
    } catch {
      return null
    }
  },
  set: (k, v) => {
    try {
      localStorage.setItem(`home:${k}`, JSON.stringify(v))
    } catch {}
  },
}

/** What stops the camera (`scanCode`), hides a sign-in code on screen (`accountPage`) and stops waiting for a phone
 *  to scan this browser's code (`showCodeStep`), which a lock does too. */
let stopCamera = null
let hideCode = null
let stopPairing = null

/** A new screen. Its heading takes the focus unless something on it (or a sheet) has it already, so a screen
 *  reader says where you are: a live region over the whole page would read out every redraw instead. */
const show = (...nodes) => {
  app.replaceChildren(...nodes)
  queueMicrotask(() => {
    if (app.contains(document.activeElement) || document.querySelector('dialog[open]')) return
    const h = app.querySelector('h1, h2')
    if (h) (h.tabIndex = -1), h.focus({ preventScroll: true })
  })
}
const say = (text) => toast(text)
const copy = (text) => copyText(text, say)

let toastTimer
function toast(text, action) {
  clearTimeout(toastTimer)
  toastBox.replaceChildren(el('span', {}, text), action ? el('button', { type: 'button', onclick: () => (toastBox.hidden = true, action.run()) }, action.label) : '')
  toastBox.hidden = false
  toastTimer = setTimeout(() => (toastBox.hidden = true), action ? 8000 : 4000)
}
toastBox.hidden = true

/** *Send feedback…* (UI.md "Feedback"). The web app has no version of its own; the extension's full view has the extension's. */
const feedback = () =>
  sendFeedback({ platform: EXTENSION ? 'Extension' : 'Web', version: EXTENSION ? chrome.runtime.getManifest().version : '', servers: ui.accounts.map((a) => a.server) }, toast, false, copyToKeep)

const wordmark = (cls = '') => el('div', { class: `wordmark ${cls}` }, 'plain', el('span', {}, 'text'))
/** A server as people read it: its host, and its path if it has one (two servers can share a host). */
const hostOf = (url) => {
  try {
    const u = new URL(url)
    return u.host + u.pathname.replace(/\/+$/, '')
  } catch {
    return url
  }
}
/** A vault's name to show: the two the app makes ("Personal", "Account") in this language, others as named. */
const vaultName = (v) => (v?.name === 'Personal' || v?.name === 'Account' ? t(v.name) : v?.name || t('Unnamed vault'))
const date = (ms) => new Date(ms).toLocaleString(LOCALE, { dateStyle: 'medium', timeStyle: 'short' })

/** A labelled field: label, control, and an optional note under it. */
function field(label, control, note) {
  const target = control.matches('input, select, textarea') ? control : control.querySelector('input, select, textarea')
  const id = target.id || (target.id = `f${Math.random().toString(36).slice(2, 8)}`)
  return el('div', { class: 'field' }, el('label', { for: id }, label), control, note && el('p', { class: 'note' }, note))
}
const input = (props) => el('input', { type: 'text', autocomplete: 'off', spellcheck: 'false', ...props })

/** A field of tags separated by commas, offering the ones in use as you type (UI.md "Tags are suggested as you type"):
 *  `field`'s, with `change(text)` at each key. Once the field has had the keyboard the chips stay, so nothing moves under
 *  a pointer on its way to Save. */
function tagsField(label, props, change, note) {
  let tags = null
  const offers = el('div', { class: 'tag-offers' })
  const offer = () =>
    fill(
      offers,
      tags &&
        suggestTags(box.value, tags).map((g) =>
          el('button', { type: 'button', onpointerdown: (e) => e.preventDefault(), onclick: () => ((box.value = pickTag(box.value, g)), change(box.value), box.focus(), box.setSelectionRange(box.value.length, box.value.length), offer()) }, g),
        ),
    )
  const box = input({
    ...props,
    oninput: () => (change(box.value), offer()),
    onfocus: () => tags ?? ((tags = []), ask('items', { which: 'all' }).then((rows) => ((tags = rows.flatMap((r) => r.tags)), offer()), () => (tags = null))),
  })
  const f = field(label, box, note)
  box.after(offers)
  return [f, box]
}

/** One step of signing up or in: a centered card, with *Send feedback* under it, since this is where people get stuck. */
function step(title, subtitle, ...body) {
  return el(
    'div',
    { class: 'step' },
    el('div', { class: 'card' }, wordmark('small'), el('h1', {}, title), subtitle && el('p', { class: 'muted' }, subtitle), ...body),
    el('button', { type: 'button', class: 'link feedback', onclick: feedback }, t('Send feedback')),
  )
}

/** A sheet (a modal dialog) titled `title`, gone once closed, giving the focus back to what opened it.
 *  `d.hold(true)` keeps it open (Escape, and its `.cancel` buttons) while what it started runs, so nobody
 *  thinks they backed out of it. */
function sheet(title, ...body) {
  const id = `s${Math.random().toString(36).slice(2, 8)}`
  const opener = document.activeElement
  const d = el('dialog', { class: 'sheet', 'aria-labelledby': id }, el('h2', { id }, title), ...body)
  d.hold = (on) => {
    d.busy = on
    for (const b of d.querySelectorAll('.cancel')) b.disabled = on
  }
  d.addEventListener('cancel', (e) => d.busy && e.preventDefault())
  d.addEventListener('close', () => {
    if (!d.isConnected) return // removed at a lock
    // Chrome lets a second Escape close it even after refusing the first: open again while it's held.
    if (d.busy) return d.showModal()
    // Only if nothing else took the focus meanwhile (what closed it may have moved on to another sheet).
    const lost = d.contains(document.activeElement) || document.activeElement === document.body
    d.remove()
    if (lost && opener?.isConnected) opener.focus()
  })
  document.body.append(d)
  d.showModal()
  return d
}

const SVG = 'http://www.w3.org/2000/svg'
/** A QR code (drawn by the core) as inline SVG: dark on white with its quiet zone, in either theme. */
function qr(text, label) {
  const q = JSON.parse(qrCode(text) ?? 'null')
  if (!q) return null // too long for a QR code: left out
  const n = q.size + 8
  const svg = document.createElementNS(SVG, 'svg')
  for (const [k, v] of Object.entries({ viewBox: `-4 -4 ${n} ${n}`, class: 'qr', role: 'img', 'aria-label': label, 'shape-rendering': 'crispEdges' })) svg.setAttribute(k, v)
  const bg = document.createElementNS(SVG, 'rect')
  for (const [k, v] of Object.entries({ x: -4, y: -4, width: n, height: n, fill: '#fff' })) bg.setAttribute(k, v)
  const dots = document.createElementNS(SVG, 'path')
  dots.setAttribute('d', q.path)
  dots.setAttribute('fill', '#000')
  svg.append(bg, dots)
  return svg
}

// ---------- Starting ----------

/** The Emergency Kit is on screen and not dismissed yet: nothing takes it away (`later` runs once it is). */
const kit = { open: false, later: null }

whenLocked(() => {
  dropExport() // even while the kit holds the page
  if (kit.open) return (kit.later = () => (forgetPage(), route()))
  forgetPage()
  route()
})

/** Drop everything the page showed or kept from the vaults, right away: nothing
 *  of it may outlive a lock, not even in a detached view a module still points at. */
function forgetPage() {
  clearInterval(otpTimer)
  clearInterval(syncTimer)
  dropKeyAnswers()
  hideCode?.()
  stopCamera?.()
  stopPairing?.()
  // Sheets live outside the page, so a password in Large type mustn't outlast the lock.
  for (const d of document.querySelectorAll('dialog')) d.remove()
  // A toast may name an item or a file.
  clearTimeout(toastTimer)
  toastBox.hidden = true
  toastBox.replaceChildren()
  dropExport()
  show()
  shell = side = listBox = detail = search = banner = kindBar = vaultBar = manyBar = syncLine = importBtn = setupBox = drawn = drawnWatch = sharingDrawn = null
  // It holds the list's rows (and the box they're in), names and all.
  moreRows = () => false
  listShape = null
  breachRun++ // a breach check still running is dropped
  // The Inbox holds items people sent, secrets and all.
  dragged = null
  clearInterval(approvalTimer)
  approvalRun++ // an Inbox read still running is dropped
  Object.assign(ui, { which: 'all', near: null, kind: null, tag: null, key: null, vault: null, query: '', selected: null, picked: [], anchor: null, focus: null, rows: [], vaults: null, problems: [], editing: null, account: null, person: null, people: null, agent: null, changed: null, breached: null, breachError: null, checking: false, inbox: [], approvals: [], version: null, versionItem: null, every: null })
  badge()
}

/** An item link (DESIGN "Related items and item links") this page was opened with, or got since: kept until the vaults
 *  are open, and out of the address, so a reload doesn't open it again. Any page can open one, so all it does is show
 *  the item. */
let link = null
function takeLink() {
  if (!location.hash.startsWith('#item/')) return
  link = location.hash
  history.replaceState(null, '', location.pathname + location.search)
}
addEventListener('hashchange', () => (takeLink(), link && shell?.isConnected && openLink()))
takeLink()

/** Show the item a link names, `link` or one pasted into the search. */
let linkRun = 0
async function openLink(from = link) {
  const run = ++linkRun
  link = null
  if (!isItemLink(from)) return say(t('That isn’t a link to an item in Plaintext.'))
  const find = () => ask('linked', { link: from }).catch(() => null)
  let r = await find()
  if (!r) {
    // It may be newer than what this browser has.
    await syncNow()
    r = await find()
    if (run !== linkRun) return // another link was opened meanwhile
  }
  if (!shell?.isConnected) return void (link ??= from) // locked meanwhile: after the unlock
  if (!r) return say(t('That link’s item isn’t in your vaults here. It may have been deleted or moved, or its vault isn’t shared with you.'))
  if (ui.editing && !confirmLeave()) return
  ui.editing = null
  openFrom(r, r.deleted ? 'deleted' : r.archived ? 'archive' : 'all')
}

start()

async function start() {
  // Never inside another page, which could cover or restyle what you type into.
  if (top !== self) return show(el('p', { class: 'center' }, t('Plaintext doesn’t open inside another page. Open it in a tab of its own.')))
  try {
    await ready
    KINDS.clear()
    for (const [id, name] of JSON.parse(itemKinds())) KINDS.set(id, name)
  } catch (e) {
    return show(step(t("Plaintext couldn't start"), t(e.message)))
  }
  // The extension paired with the desktop app fills from the app's vaults, not its own.
  if (await appPaired())
    return show(step(t('Your vaults are in the Plaintext app'), t('This browser fills logins from the Plaintext app on this computer, so open your vaults there. To use accounts of this browser’s own instead, stop using the app in the extension’s settings.')))
  if (!(await holdTab(otherTab))) return otherTab()
  route()
}

function otherTab() {
  dropExport() // even while the kit holds the page
  if (kit.open) return (kit.later = otherTab)
  forgetPage()
  const use = el('button', { class: 'primary', type: 'button', onclick: async () => (await holdTab(otherTab, true)) && route() }, t('Use Plaintext here'))
  show(step(t('Plaintext is open in another tab'), t('It works in one tab at a time, so two tabs never overwrite each other’s changes. Using it here locks the other tab.'), use))
}

async function route() {
  const st = await ask('state')
  // Another tab took over while this asked.
  if (!holding()) return otherTab()
  ui.accounts = st.accounts
  // A locked account's messages (whole items) go with it.
  ui.inbox = ui.inbox.filter((m) => st.accounts.some((a) => a.key === m.key && a.unlocked))
  ui.approvals = ui.approvals.filter((m) => st.accounts.some((a) => a.key === m.key && a.unlocked))
  badge()
  ui.settings = st.settings
  ui.pin = st.pin
  // The extension's settings page sends here to sign in with a code.
  if (EXTENSION && location.hash === '#signin') {
    history.replaceState(null, '', location.pathname)
    return serverStep('signin', st.accounts.length > 0)
  }
  if (!st.accounts.length) return welcome()
  if (!st.accounts.some((a) => a.unlocked)) return unlockPage()
  home()
}

// ---------- Welcome, server, create, Emergency Kit, sign in ----------

function welcome(adding = false) {
  show(
    step(
      adding ? t('Add an account') : t('Welcome to Plaintext'),
      adding
        ? t('Add an account on any server: your family’s, your work’s, or Plaintext Cloud.')
        : t('Your passwords, encrypted on your devices with post-quantum cryptography. Even a breached server sees them only as ciphertext.'),
      el(
        'div',
        { class: 'actions' },
        el('button', { class: 'primary', type: 'button', onclick: () => serverStep('create', adding) }, t('Create account')),
        el('button', { type: 'button', onclick: () => serverStep('signin', adding) }, t('Sign in')),
        adding && el('button', { type: 'button', onclick: route }, t('Cancel')),
      ),
    ),
  )
}

function serverStep(next, adding) {
  const own = !EXTENSION && location.hostname !== 'getplaintext.org'
  const address = input({ type: 'url', inputmode: 'url', placeholder: 'vault.example.com', autocomplete: 'url' })
  const choice = (value, title, detail, checked) =>
    el('label', { class: 'choice' }, el('input', { type: 'radio', name: 'server', value, checked, onchange: sync }), el('span', {}, el('strong', {}, title), el('span', { class: 'note' }, detail)))
  const ownBox = field(t('Server address'), address, t('A domain, an IP address or a Tailscale name, with a port if it needs one.'))
  function sync() {
    ownBox.hidden = form.server.value !== 'own'
    if (!ownBox.hidden) address.focus()
  }
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'submit' }, t('Continue'))
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        let server = form.server.value === 'own' ? address.value.trim() : DEFAULT_SERVER
        if (!server) return (err.textContent = t('Type your server’s address.'))
        if (!/^https?:\/\//i.test(server)) server = `https://${server}`
        err.textContent = ''
        busy(go, true)
        try {
          const info = await ask('info', { server })
          next === 'create' ? createStep(info, adding) : signInStep(info.server, adding)
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          busy(go, false)
        }
      },
    },
    el(
      'fieldset',
      { class: 'choices' },
      el('legend', { class: 'sr-only' }, t('Server')),
      own
        ? choice('default', t('This server ({host})', { host: location.host }), t('The Plaintext server this page came from. Your vaults reach it already encrypted, so nobody who breaks in can read them.'), true)
        : choice('default', 'Plaintext Cloud', t('We run the server, so there’s nothing to set up. Your vaults reach it already encrypted, and neither we nor anyone who breaks in can read them.'), true),
      choice('own', own ? t('Another server') : t('My own server'), t('The Plaintext server you or your family run. Your vaults reach it already encrypted too, so nobody who breaks in can read them.'), false),
    ),
    ownBox,
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', onclick: () => welcome(adding) }, t('Back'))),
  )
  ownBox.hidden = true
  show(step(next === 'create' ? t('Where should your account live?') : t('Which server is your account on?'), null, form))
}

function createStep(info, adding) {
  counted('signup_open', info.server)
  const username = input({ autocomplete: 'username', autocapitalize: 'none', placeholder: 'alex', required: true })
  const pw = passwordField({ scope: 'account', autocomplete: 'new-password', placeholder: t('A long, memorable password') })
  const needsInvite = !info.open && !info.first
  const code = input({ class: 'mono', placeholder: info.setup ? t('Setup code') : t('Paste the invite code') })
  const codeField = info.setup
    ? field(t('Setup code'), code, t('The code the person who runs this server set, so nobody else can claim it first.'))
    : !info.first && field(needsInvite ? t('Invite code') : t('Invite code (optional)'), code, t('From the person who invited you. It also confirms who they are.'))
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'submit' }, t('Create account'))
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        err.textContent = ''
        if (!/^[a-z0-9._-]{1,64}$/.test(username.value.trim())) return (err.textContent = t('A username is lowercase letters, digits, dots, dashes or underscores.'))
        if (strength(pw.input.value) < 50) return (err.textContent = t('That password is too easy to guess. Make it longer, or let the wand suggest one.'))
        if ((info.setup || needsInvite) && !code.value.trim()) return (err.textContent = info.setup ? t('Type the setup code.') : t('Paste the invite code you were sent.'))
        busy(go, true)
        try {
          const r = await ask('signup', { server: info.server, username: username.value, password: pw.input.value, invite: code.value, campaign: campaignFor(info.server) })
          counted('signup', info.server)
          kitStep(r, pw.input.value)
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          busy(go, false)
        }
      },
    },
    field(t('Username'), username, t('Lowercase letters, digits, dots, dashes or underscores. People share vaults with you by this name.')),
    field(t('Password'), pw.box, t('Not sure? The wand next to the eye suggests one that’s easy to remember.')),
    codeField,
    info.first && el('p', { class: 'note' }, t('Nobody has an account on this server yet, so yours becomes its admin.')),
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', onclick: () => serverStep('create', adding) }, t('Back'))),
  )
  show(step(t('Create your account'), t('on {server}', { server: hostOf(info.server) }), form))
  username.focus()
}

/** The Emergency Kit (UI.md "First run"): it can't be skipped without saving, printing or copying it. */
function kitStep(r, password) {
  // It may be the only place the Secret Key shows: locking (idle, say) or another tab never takes it away
  // unsaved; that waits until it's dismissed.
  Object.assign(kit, { open: true, saved: false, later: null })
  const leave = () => {
    const later = kit.later
    Object.assign(kit, { open: false, later: null })
    if (later) later()
    else if (!holding()) otherTab()
    else if (r.key) signedIn(r)
    else signInStep(r.server, false)
  }
  const done = el('button', { class: 'primary', type: 'button', disabled: true, onclick: leave }, t('I’ve saved it'))
  const hint = el('p', { class: 'note center' }, t('Save, print or copy the kit first.'))
  const mark = () => {
    kit.saved = true
    done.disabled = false
    hint.hidden = true
  }
  // Never cleared later: it may be the only copy of the Secret Key until it's pasted somewhere safe.
  const copyKit = () =>
    copyToKeep(text).then(
      () => (say(t('Copied. Paste it somewhere safe outside Plaintext.')), mark()),
      () => say(t('Couldn’t copy. Select the text and copy it yourself.')),
    )
  const loginNote = el('p', { class: 'note' })
  if (r.key) {
    // While the kit shows: a slow network never holds it back.
    ask('saveAccountLogin', { key: r.key, password, secretKey: r.secretKey })
      .then((attached) => (loginNote.textContent = attached ? t('Your password and Secret Key are also in a login in your Account vault, with this kit attached. Keep the kit outside the vault too: a copy inside can’t open it.') : t('Your password and Secret Key are also in a login in your Account vault, but the kit couldn’t be attached to it. Keep the kit outside the vault too: a copy inside can’t open it.')))
      .catch(() => (loginNote.textContent = t('Plaintext couldn’t save a login for this account in your Account vault. Save the kit as usual; you can add the login yourself later.')))
  }
  const text = kitText(r)
  show(
    step(
      t('Save your Emergency Kit'),
      t('Your Secret Key and your password together open your account. Nobody can recover them for you, not even whoever runs your server, so keep this kit somewhere safe.'),
      kitSheet(r),
      el('button', { type: 'button', class: 'link', onclick: () => largeType(r.secretKey) }, t('Large type')),
      r.warning && el('p', { class: 'warn' }, t(r.warning)),
      loginNote,
      el(
        'div',
        { class: 'actions' },
        el('button', { type: 'button', onclick: () => (window.print(), mark()) }, icon('printer'), t('Print or save as PDF')),
        el('button', { type: 'button', onclick: copyKit }, icon('copy'), t('Copy as text')),
      ),
      done,
      hint,
    ),
  )
}

const kitText = (r) => `${t('Plaintext Emergency Kit')}\n${t('Server: {server}', { server: r.server })}\n${t('Username: {name}', { name: r.username })}\n${t('Secret Key: {key}', { key: r.secretKey })}`

/** The Emergency Kit (`{secretKey, server, username}`), on screen and printed on its own, with the code a new device scans. */
function kitSheet(r) {
  return el(
    'section',
    { class: 'kit', 'aria-label': t('Emergency Kit') },
    el('div', { class: 'kit-head' }, wordmark(), el('span', {}, t('Emergency Kit'))),
    el('div', { class: 'kit-row' }, el('span', { class: 'label' }, t('Secret Key')), el('code', { class: 'secret-key' }, r.secretKey)),
    el('div', { class: 'kit-row' }, el('span', { class: 'label' }, t('Server')), el('code', {}, r.server)),
    el('div', { class: 'kit-row' }, el('span', { class: 'label' }, t('Username')), el('code', {}, r.username)),
    el('div', { class: 'kit-row print-only' }, el('span', { class: 'label' }, t('Password')), el('span', { class: 'blank' })),
    el('div', { class: 'kit-qr' }, qr(deviceCode(r.server, r.username, r.secretKey), t('Sign-in code')), el('div', {}, el('p', { class: 'note' }, t('In Plaintext, choose Sign in, then Scan your Emergency Kit or another device. You’ll type your password next.')), el('p', { class: 'note qr-warn' }, t('Scan this only with the Plaintext app. It holds your Secret Key.')))),
    el('p', { class: 'note print-only' }, t('Keep this kit somewhere safe. With your password, it opens your account on any device, and nobody can recover either one for you.')),
  )
}

function signInStep(server, adding, code = null) {
  const sk = input({ class: 'mono', placeholder: 'A1-XXXXXXX-XXXXXXX-XXXXXXX-XXXXXXX', autocapitalize: 'characters' })
  if (code) sk.value = code.secret_key
  const pw = passwordField({ autocomplete: 'current-password' })
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'submit' }, t('Sign in'))
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        err.textContent = ''
        busy(go, true)
        try {
          const r = await ask('signIn', { server, secretKey: sk.value, password: pw.input.value })
          if (r.error === 'key_needed') return show(step(t('Use your security key'), null, keyStep(r, signedIn)))
          signedIn(r)
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          busy(go, false)
        }
      },
    },
    code
      ? el('p', { class: 'note' }, t('The code is for {name}. Type that account’s password.', { name: code.username }))
      : el(
          'div',
          { class: 'scan-btns' },
          el('button', { type: 'button', class: 'scan-btn', onclick: () => showCodeStep(server, adding) }, icon('qr-code'), t('Show a code to scan')),
          el('button', { type: 'button', class: 'scan-btn', onclick: () => scanned(adding, err) }, icon('scan-line'), t('Scan your Emergency Kit or another device')),
        ),
    field(t('Secret Key'), sk, t('It starts with A1 and is on your Emergency Kit.')),
    field(t('Password'), pw.box),
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', onclick: () => serverStep('signin', adding) }, t('Back'))),
  )
  show(step(t('Sign in'), t('on {server}', { server: hostOf(server) }), form))
  ;(code ? pw.input : sk).focus()
}

/** The other way round: this browser shows a code, and a signed-in phone scans it and sends the username and Secret
 *  Key, sealed to this browser (DESIGN "Signing in by showing a code"). Then only the password is left. Each wait
 *  gives up after about 20 seconds, so it asks again until the answer comes, the code expires or the step is left. */
function showCodeStep(server, adding) {
  const box = el('div', { class: 'show-code' })
  const status = el('p', { class: 'note center', role: 'status' })
  const err = el('p', { class: 'error', role: 'alert' })
  const refresh = el('button', { class: 'primary', type: 'button', hidden: true, onclick: () => start() }, t('Refresh the code'))
  // Bumped by each new code and by leaving: an older code's wait still runs out, and its answer is dropped.
  let attempt = 0
  const stop = () => {
    attempt++
    if (stopPairing === stop) stopPairing = null
    ask('stopPairing').catch(() => {})
  }
  stopPairing?.()
  stopPairing = stop
  async function start() {
    const a = ++attempt
    box.replaceChildren()
    refresh.hidden = true
    err.textContent = ''
    status.textContent = t('Opening a code…')
    try {
      const code = await ask('startPairing', { server })
      if (a !== attempt) return
      box.replaceChildren(qr(code, t('Sign-in code for your phone')) ?? '')
      status.textContent = t('Waiting for your phone…')
      for (;;) {
        const r = await ask('waitPairing')
        if (a !== attempt) return
        if (r) return stop(), signInStep(r.server, adding, r)
      }
    } catch (x) {
      if (a !== attempt) return
      box.replaceChildren()
      status.textContent = ''
      err.textContent = explain(x)
      refresh.hidden = false
      refresh.focus()
    }
  }
  show(
    step(
      t('Scan this code with your phone'),
      t('On a phone or tablet that’s signed in to this account, open Settings, choose the account, then Add a device → Scan a code on the new device. Your password stays here: you’ll type it next.'),
      box,
      status,
      err,
      el('div', { class: 'actions' }, refresh, el('button', { type: 'button', onclick: () => (stop(), signInStep(server, adding)) }, t('Back'))),
    ),
  )
  start()
}

/** Sign in with a code from the Emergency Kit or another device's Add a device: on the server it names. */
async function scanned(adding, err) {
  const text = await scanCode()
  if (text == null) return
  const c = JSON.parse(parseDeviceCode(text) ?? 'null')
  if (!c) return (err.textContent = t('That isn’t a Plaintext sign-in code. It’s on your Emergency Kit, and under Settings → Add a device where you’re signed in.'))
  try {
    // Checked like a typed address: https://, or this computer.
    const info = await ask('info', { server: c.server })
    signInStep(info.server, adding, c)
  } catch (x) {
    err.textContent = explain(x)
  }
}

/** Read a sign-in code (or, with `o`, another kind: a verification code) from the camera, a picture of it, or
 *  pasted. Only a code `o.ok` takes ends a camera scan. Resolves to its text, or null. */
function scanCode(o = {}) {
  const { title = t('Scan a sign-in code'), note = t('Use the code on your Emergency Kit, or the one under Settings → Add a device on a device where you’re signed in.'), placeholder = 'plaintext:device:…', ok = parseDeviceCode, none = t('There’s no sign-in code in that picture. Try a sharper one, or paste the code.') } = o
  return new Promise((resolve) => {
    let stream = null
    let timer = null
    let done = false
    let starting = false
    const stop = () => {
      clearInterval(timer)
      for (const t of stream?.getTracks() ?? []) t.stop()
      stream = stopCamera = timer = null
    }
    const finish = (text) => {
      done = true
      stop()
      d.close()
      resolve(text)
    }
    const err = el('p', { class: 'error', role: 'alert' })
    const canvas = document.createElement('canvas')
    // Greyscale, at most `max` pixels across, for the core's reader.
    const read = (src, w, h, max) => {
      const f = Math.min(1, max / Math.max(w, h))
      canvas.width = Math.round(w * f)
      canvas.height = Math.round(h * f)
      const c = canvas.getContext('2d', { willReadFrequently: true })
      c.drawImage(src, 0, 0, canvas.width, canvas.height)
      const px = c.getImageData(0, 0, canvas.width, canvas.height).data
      const luma = new Uint8Array(canvas.width * canvas.height)
      for (let i = 0; i < luma.length; i++) luma[i] = (px[i * 4] * 77 + px[i * 4 + 1] * 150 + px[i * 4 + 2] * 29) >> 8
      return readQr(canvas.width, canvas.height, luma)
    }
    const video = el('video', { class: 'scan', playsinline: true, hidden: true, 'aria-label': t('Camera') })
    video.muted = true
    const camera =
      navigator.mediaDevices?.getUserMedia &&
      el(
        'button',
        {
          type: 'button',
          onclick: async () => {
            if (starting || stream) return
            err.textContent = ''
            starting = true
            try {
              const got = await navigator.mediaDevices.getUserMedia({ video: { facingMode: 'environment' } }).finally(() => (starting = false))
              // The sheet closed (or a lock took it) while the browser asked: the camera goes off again.
              if (done || !d.isConnected || !d.open) return got.getTracks().forEach((t) => t.stop())
              stream = got
              stopCamera = stop
              video.srcObject = stream
              video.hidden = false
              await video.play()
              // Closed (or locked) while the video started.
              if (!stream) return
              timer ??= setInterval(() => {
                let txt
                try {
                  txt = video.videoWidth && read(video, video.videoWidth, video.videoHeight, 640)
                } catch {
                  // A frame the reader chokes on: no more tries every 300 ms.
                  stop()
                  video.hidden = true
                  return (err.textContent = t('Plaintext couldn’t read the camera. Pick a picture of the code, or paste it, instead.'))
                }
                // Only a sign-in code ends the scan; a stray QR code in view (a poster, a Wi-Fi code) doesn't.
                if (txt && ok(txt)) finish(txt)
              }, 300)
            } catch {
              stop()
              video.hidden = true
              err.textContent = t('Plaintext couldn’t use the camera. Pick a picture of the code, or paste it, instead.')
            }
          },
        },
        icon('camera'),
        t('Use the camera'),
      )
    const file = el('input', {
      type: 'file',
      accept: 'image/*',
      hidden: true,
      'aria-label': t('A picture of the code'),
      onchange: async () => {
        err.textContent = ''
        const f = file.files[0]
        file.value = ''
        if (!f) return
        let t = null
        try {
          const img = await createImageBitmap(f)
          t = read(img, img.width, img.height, 1600)
          img.close()
        } catch {}
        if (t) finish(t)
        else err.textContent = none
      },
    })
    const pasted = input({ class: 'mono', placeholder, 'aria-label': t('Or paste the code') })
    const d = sheet(
      title,
      el('p', { class: 'note' }, note),
      el('div', { class: 'actions' }, camera, el('button', { type: 'button', onclick: () => file.click() }, icon('image'), t('Pick a picture')), file),
      video,
      el(
        'form',
        { onsubmit: (e) => (e.preventDefault(), pasted.value.trim() && finish(pasted.value.trim())) },
        field(t('Or paste the code'), pasted),
        err,
        el('div', { class: 'actions' }, el('button', { class: 'primary', type: 'submit' }, t('Continue')), el('button', { type: 'button', onclick: () => d.close() }, t('Cancel'))),
      ),
    )
    d.addEventListener('close', () => {
      stop()
      if (!done) resolve(null)
    })
  })
}

function signedIn(r) {
  // Added to what the other unlocked accounts showed, such as a notice still waiting for its OK.
  ui.problems = [...(r.problems ?? []), ...ui.problems.filter((p) => p.key !== r.key)]
  route()
}

/** What unlocks with a password, a passkey or security key, or the extension's PIN: every account, on the unlock page, or
 *  `one` that's locked while others are open, on its own page. `focus()` puts the keyboard in its first field. */
function unlockForm(one) {
  const pw = passwordField({ autocomplete: 'current-password' })
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'submit' }, t('Unlock'))
  // In the extension the PIN comes first, while it opens something (DESIGN "Unlocking with a PIN").
  const pin = !one && ui.pin && el('input', { type: 'password', inputmode: 'numeric', autocomplete: 'off', maxlength: 12 })
  const [pinField, pwField] = [pin && field(t('PIN'), pin), field(t('Password'), pw.box)]
  pwField.hidden = !!pin
  const toPassword = () => {
    if (pin) pinField.hidden = usePw.hidden = true
    pwField.hidden = false
    pw.input.focus()
  }
  const usePw = pin && el('button', { type: 'button', class: 'link', onclick: () => ((err.textContent = ''), toPassword()) }, t('Use your password instead'))
  // The others' problems stay beside those of the one that opened.
  const opened = (problems = [], stepped = false) => {
    ui.problems = [...problems, ...(one ? ui.problems.filter((p) => p.key !== one.key) : [])]
    // Moved on while it opened: what's open now stays (an editor, a new account's Emergency Kit).
    if (one && !stepped && !form.isConnected) {
      if (!shell?.isConnected) return
      for (const a of ui.accounts) if (a.key === one.key) a.unlocked = true
      renderSide()
      if (ui.which === 'agents') renderDetail() // it said this account is locked, and no sync draws it again
      return void syncNow()
    }
    route()
  }
  // The locked accounts' passkeys and security keys (DESIGN "The web app"): one ask opens whichever answered.
  const kinds = [...new Set((one ? [one] : ui.accounts.filter((a) => !a.unlocked)).flatMap((a) => a.keys.map((k) => k.kind)))]
  const use = useKeys(kinds)
  // The key's answer, kept only for the password a renewal needs: kept after anything else, it would let a later click unlock without the PIN.
  let got = null
  let gotTimer
  const forget = () => {
    got = null
    clearTimeout(gotTimer)
    gotTimer = null
    keptKeys.delete(forget)
    keyBtn.lastChild.textContent = use
    go.hidden = false
    back.hidden = true
  }
  // While renewing a key's session, the password is for that: Unlock steps aside, with a way back to it.
  const back = el('button', { type: 'button', class: 'link', hidden: true, onclick: () => (forget(), (err.textContent = ''), pw.input.focus()) }, t('Unlock with the password instead'))
  const keyBtn =
    KEYS &&
    kinds.length > 0 &&
    el(
      'button',
      {
        type: 'button',
        class: 'key-unlock',
        onclick: async () => {
          err.textContent = ''
          busy(keyBtn, true)
          busy(back, true)
          const renew = !!got
          try {
            if (!got) {
              const req = await ask('keyUnlocking', { key: one?.key })
              if (!req.allow.length) throw named('none', t('No locked account here unlocks with a security key or passkey.'))
              got = await keySecret(req.rpId, req.allow)
            }
            const r = await ask('unlockKey', { ...got, password: pw.input.value, renew })
            forget()
            opened(r.problems)
          } catch (x) {
            err.textContent = keyError(x, kinds)
            // (Unless the 2 minutes ran out meanwhile.)
            if (got && (x?.name === 'password_needed' || (renew && x?.name === 'tampered'))) {
              keyBtn.lastChild.textContent = t('Renew with the password')
              go.hidden = true
              back.hidden = false
              // For the renewal only, and not for long: the page is already locked, so no lock drops it.
              keptKeys.add(forget)
              gotTimer ??= setTimeout(() => forget(), 120_000) // from the first ask, not each retry
              toPassword()
            } else forget()
          } finally {
            busy(keyBtn, false)
            busy(back, false)
          }
        },
      },
      // The round target, in the accent color (a browser has no fingerprint reader of its own, so the passkey or
      // security key takes its place); the words under it are the status line, and stay the button's last child.
      el('span', { class: 'target' }, icon('key-round')),
      el('span', { class: 'status' }, use),
    )
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        // The key's session is being renewed: the password is for that.
        if (got) return keyBtn.click()
        err.textContent = ''
        busy(go, true, t('Unlocking'))
        if (pwField.hidden) {
          try {
            return opened(await ask('unlockPin', { pin: pin.value }))
          } catch (x) {
            err.textContent = explain(x)
            if (x.name === 'pin_gone') return toPassword()
            pin.select()
          } finally {
            busy(go, false)
          }
          return
        }
        try {
          const results = await ask('unlock', { password: pw.input.value, key: one?.key })
          const ok = results.filter((r) => r.ok)
          const problems = ok.flatMap((r) => r.problems ?? [])
          const keys = results.filter((r) => r.error === 'key_needed')
          // Each account that needs its security key in turn; one you skip stays locked.
          let shown = null
          const next = (done, from = shown) => {
            // Once per prompt: "Not now" and a finish that was already running both end it.
            if (from !== shown) return
            if (done) problems.push(...(done.problems ?? []))
            const k = (shown = keys.shift())
            if (!k) return opened(problems, !!from)
            if (one && !form.isConnected) return void ask('dropKey', { key: k.key }).catch(() => {})
            const skip = () => ask('dropKey', { key: k.key }).finally(() => next(null, k))
            show(step(t('Use your security key'), null, keyStep(k, (r) => next(r, k)), el('button', { type: 'button', class: 'link', onclick: skip }, t('Not now'))))
          }
          if (keys.length) return next()
          // Through route(), so Settings knows which accounts opened.
          if (ok.length) return opened(problems)
          err.textContent = explain(Object.assign(new Error(results[0]?.message), { name: results[0]?.error }))
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          busy(go, false)
        }
      },
    },
    keyBtn,
    keyBtn && el('p', { class: 'or', 'aria-hidden': 'true' }, t('or')),
    pinField,
    pwField,
    err,
    go,
    usePw,
    keyBtn && back,
  )
  return { form, focus: () => (pin || pw.input).focus() }
}

function unlockPage() {
  // Whose vaults these are (UI.md "Unlock" → "The look"): "alex on vault.example.com", or "alex and sam".
  // The same username on two servers is said with each one's server.
  const on = (a) => t('{name} on {server}', { name: a.username, server: hostOf(a.server) })
  const names = ui.accounts.map((a) => a.username)
  const whose = ui.accounts.length === 1 ? on(ui.accounts[0]) : new Intl.ListFormat(LOCALE, { type: 'conjunction' }).format(new Set(names).size < names.length ? ui.accounts.map(on) : names)
  const { form, focus } = unlockForm()
  // One calm column a little above the middle, the wordmark large; *Sign in with your Emergency Kit* small at the bottom.
  show(
    el(
      'div',
      { class: 'step unlock' },
      el('div', { class: 'card' }, el('h1', { class: 'sr-only' }, t('Unlock Plaintext')), wordmark('big'), el('p', { class: 'muted whose' }, whose), form),
      el(
        'div',
        { class: 'unlock-foot' },
        el('button', { type: 'button', class: 'link', onclick: () => serverStep('signin', true) }, t('Sign in with your Emergency Kit')),
        el('button', { type: 'button', class: 'link', onclick: () => serverStep('create', true) }, t('Create a new account')),
        el('button', { type: 'button', class: 'link', onclick: feedback }, t('Send feedback')),
      ),
    ),
  )
  focus()
}

// ---------- Passwords and the generator ----------

/** A password input with its eye and, with `scope`, the generator's wand and a strength meter. `site`: gives the website
 *  a generated password is for, for its history. */
function passwordField({ scope, site, value = '', onInput, ...props }) {
  const inp = el('input', { type: 'password', spellcheck: 'false', autocapitalize: 'none', class: 'mono', ...props })
  inp.value = value
  const meter = scope && el('div', { class: 'meter', 'aria-live': 'polite' })
  const update = () => {
    if (meter) strengthMeter(meter, inp.value)
    onInput?.(inp.value)
  }
  inp.addEventListener('input', update)
  const eye = iconButton('eye', t('Show password'), () => {
    const shown = inp.type === 'text'
    inp.type = shown ? 'password' : 'text'
    eye.replaceChildren(icon(shown ? 'eye' : 'eye-off'))
    eye.setAttribute('aria-label', shown ? t('Show password') : t('Hide password'))
  })
  const wand =
    scope &&
    iconButton('wand-sparkles', t('Generate a password'), async () => {
      const p = await generator(scope, site?.())
      if (p == null) return
      inp.value = p
      inp.type = 'text'
      eye.replaceChildren(icon('eye-off'))
      update()
    })
  update()
  return { input: inp, box: el('div', { class: 'pw' }, el('div', { class: 'pw-row' }, inp, eye, wand), meter), set: (v) => ((inp.value = v), update()) }
}

const LEVELS = [t('Weak'), t('Fair'), t('Good'), t('Strong')]
function level(bits) {
  return bits < 50 ? 0 : bits < 70 ? 1 : bits < 100 ? 2 : 3
}
function strengthMeter(box, pw) {
  const l = level(strength(pw))
  box.dataset.level = pw ? l : ''
  box.replaceChildren(el('span', { class: 'bar' }, el('span')), el('span', { class: 'note' }, pw ? LEVELS[l] : ''))
}

const RECIPES = {
  account: { type: 'memorable', words: 5, separator: '-', capitalize: false, number: false, length: 20, digits: true, symbols: true },
  item: { type: 'random', length: 20, digits: true, symbols: true, words: 4, separator: '-', capitalize: false, number: false },
}
function recipe(scope) {
  try {
    return { ...RECIPES[scope], ...JSON.parse(localStorage.getItem(`generator:${scope}`)) }
  } catch {
    return { ...RECIPES[scope] }
  }
}
function make(r) {
  const spec = r.type === 'random' ? { type: 'random', length: +r.length, digits: r.digits, symbols: r.symbols } : r.type === 'pin' ? { type: 'pin', length: +r.pinLength || 6 } : { type: 'memorable', words: +r.words, separator: r.separator, capitalize: r.capitalize, number: r.number }
  return generate(JSON.stringify(spec))
}
/** A new password from the last settings, for the editor's refresh button. */
const quickPassword = () => {
  const r = recipe('item')
  return make(r.type === 'pin' ? { ...r, type: 'random' } : r)
}

/** A value the generator made was used: it goes into the history (DESIGN "Generated values"). Not waited for. */
const generatedUsed = (value, username, site) => void ask('recordGenerated', { value, username, site: site ?? '' }).catch(() => {})

/** The generator's history (UI.md "The generator"), over whatever is open. */
async function generatorHistory() {
  let all
  try {
    all = await ask('generatedHistory')
  } catch (e) {
    return say(explain(e))
  }
  const list = el('div', {}, generatedRows(all, (g) => copy(g.value)))
  const clear = el('button', { type: 'button', class: 'danger', onclick: async () => {
    if (!(await ask2(t('Clear the generator history?'), t('What’s in it is gone for good. Passwords you saved stay in your vaults.'), t('Clear history'), true))) return
    try {
      await ask('clearGenerated')
    } catch (e) {
      return say(explain(e))
    }
    list.replaceChildren(generatedRows([], copy))
    clear.remove()
  } }, t('Clear history'))
  const d = sheet(
    t('Generator history'),
    el('p', { class: 'note' }, t('Passwords and usernames you generated and used in the last 30 days. They stay on this device.')),
    list,
    el('div', { class: 'actions' }, all.length > 0 && clear, el('button', { type: 'button', class: 'primary', onclick: () => d.close() }, t('Done'))),
  )
}

/** The generator sheet (UI.md "Add / edit"). `scope`: whose password (`RECIPES`), or 'username' for a username. `site`: the
 *  website it's for, for the history. Resolves to what to use, or null. */
function generator(scope, site) {
  const names = scope === 'username'
  return new Promise((resolve) => {
    const r = names ? { type: 'username' } : recipe(scope)
    const d = el('dialog', { class: 'sheet', 'aria-labelledby': 'gen-title' })
    const preview = el('output', { class: 'preview mono', 'aria-live': 'polite' })
    const meter = el('div', { class: 'meter' })
    const note = el('p', { class: 'note' })
    const use = el('button', { class: 'primary', type: 'button' }, t('Use'))
    let pw = ''
    const opts = el('div', { class: 'gen-opts' })
    const types = el(
      'div',
      { class: 'segmented', role: 'radiogroup', 'aria-label': t('Kind of password') },
      [['random', t('Random')], ['memorable', t('Words')], ...(scope === 'account' ? [] : [['pin', t('PIN')]])].map(([v, label]) =>
        el('label', {}, el('input', { type: 'radio', name: 'gen-type', value: v, checked: r.type === v, onchange: () => ((r.type = v), draw()) }), label),
      ),
    )
    const num = (k, label, min, max) => {
      const out = el('span', { class: 'mono' }, String(r[k]))
      const i = el('input', { type: 'range', min, max, value: r[k], 'aria-label': label, oninput: () => ((r[k] = +i.value), (out.textContent = i.value), regen()) })
      return el('label', { class: 'range' }, el('span', {}, label), i, out)
    }
    const check = (k, label) => el('label', { class: 'check' }, el('input', { type: 'checkbox', checked: r[k], onchange: (e) => ((r[k] = e.target.checked), regen()) }), label)
    const own = el('div')
    // The person's own usernames and addresses, from their Identity items.
    if (names)
      ask('ownNames').then((all) => all.length && own.replaceChildren(
        el('h3', {}, t('From your identities')),
        el('div', { class: 'own-names' }, all.map((n) => el('button', { type: 'button', onclick: () => close(n.value) }, el('span', {}, n.value), el('span', { class: 'muted' }, n.title)))),
      ), () => {})
    function draw() {
      if (names) return regen()
      r.pinLength ||= 6
      opts.replaceChildren(
        ...(r.type === 'random'
          ? [num('length', t('Length'), 8, 64), check('digits', t('Digits')), check('symbols', t('Symbols'))]
          : r.type === 'pin'
            ? [num('pinLength', t('Digits'), 4, 12)]
            : [
                num('words', t('Words'), 3, 10),
                el('label', { class: 'range' }, el('span', {}, t('Separator')), el('select', { 'aria-label': t('Separator'), onchange: (e) => ((r.separator = e.target.value), regen()) }, ['-', '.', '_', ' ', ','].map((s) => el('option', { value: s, selected: s === r.separator }, s === ' ' ? t('Space') : s)))),
                check('capitalize', t('Capitalize')),
                check('number', t('Add a number')),
              ]),
      )
      regen()
    }
    function regen() {
      pw = names ? generate(JSON.stringify(r)) : make(r)
      preview.textContent = pw
      if (names) return
      strengthMeter(meter, pw)
      // An account password must be one signup and changing it accept.
      const weak = scope === 'account' && strength(pw) < 50
      use.disabled = weak
      note.textContent = weak ? t('Too weak for an account password: add words or length.') : ''
    }
    const close = (v) => {
      try {
        if (!names) localStorage.setItem(`generator:${scope}`, JSON.stringify(r))
      } catch {}
      d.close()
      d.remove()
      resolve(v)
    }
    // Never an account's own password, which opens the history (and has no account to keep it with at signup).
    const used = (made) => scope !== 'account' && generatedUsed(made, names, site)
    use.onclick = () => (used(pw), close(pw))
    d.addEventListener('cancel', (e) => (e.preventDefault(), close(null)))
    d.append(
      el('h2', { id: 'gen-title' }, names ? t('Generate a username') : t('Generate a password')),
      ...(names ? [preview, own] : [types, preview, meter, opts, note]),
      el('div', { class: 'actions' }, use, el('button', { type: 'button', onclick: regen }, icon('refresh-cw'), t('Another one')), el('button', { type: 'button', onclick: () => {
        used(pw)
        copy(pw)
      } }, icon('copy'), t('Copy')), el('button', { type: 'button', onclick: () => close(null) }, t('Cancel'))),
      scope !== 'account' && el('button', { type: 'button', class: 'link', onclick: generatorHistory }, icon('history'), t('Generator history')),
    )
    document.body.append(d)
    draw()
    d.showModal()
  })
}

/** A secret one character per box, digits and symbols tinted (UI.md "Item detail"). */
function largeType(text) {
  const d = el('dialog', { class: 'sheet large-type', 'aria-label': t('Large type') })
  d.append(
    el('div', { class: 'chars' }, [...text].map((c, i) => el('span', { class: /\d/.test(c) ? 'digit' : /[^\p{L}]/u.test(c) ? 'symbol' : '' }, c, el('small', {}, String(i + 1))))),
    el('div', { class: 'actions' }, el('button', { class: 'primary', type: 'button', onclick: () => (d.close(), d.remove()) }, t('Done'))),
  )
  d.addEventListener('close', () => d.remove())
  document.body.append(d)
  d.showModal()
}

// ---------- Home: vaults, the list, an item ----------

let shell, side, listBox, detail, search, banner, kindBar, vaultBar, manyBar, syncLine, importBtn, setupBox
let syncTimer
function home() {
  let edge
  search = el('input', { type: 'search', placeholder: t('Search'), 'aria-label': t('Search'), autocomplete: 'off', spellcheck: 'false', oninput: () => (isItemLink(search.value) ? openLink(search.value) : ((ui.query = search.value), renderList(true))), onkeydown: searchKeys })
  search.value = ui.query
  side = el('nav', { class: 'side', 'aria-label': t('Vaults') })
  listBox = el('div', { class: 'list', role: 'listbox', 'aria-label': t('Items'), onkeydown: listKeys, onscroll: fillRows })
  detail = el('section', { class: 'detail', 'aria-label': t('Item') })
  banner = el('div', { class: 'banner', role: 'alert' })
  kindBar = el('div', { hidden: true })
  vaultBar = el('div', { class: 'vault-bar', hidden: true })
  manyBar = el('div', { class: 'many-bar', hidden: true })
  syncLine = el('div', { class: 'sync-line', role: 'status' })
  setupBox = el('div', { class: 'setup-box' })
  importBtn = iconButton('import', t('Import…'), () => importSheet())
  // The list's header bar (UI.md "Keyboard-first"): Import and New item, and the main menu; no Sync button, since sync
  // runs by itself, and F5 and Ctrl+R reload the page in a browser, so *Sync now* is in the menu.
  shell = el(
    'div',
    { class: 'shell' },
    side,
    el(
      'section',
      { class: 'pane' },
      el('header', { class: 'bar' }, iconButton('menu', t('Vaults'), () => shell.classList.toggle('side-open'), 'icon-btn only-narrow'), el('div', { class: 'search' }, icon('search'), search), importBtn, iconButton('plus', t('New item'), () => newItem()), ...mainMenu()),
      banner,
      syncLine,
      kindBar,
      vaultBar,
      setupBox,
      listBox,
      manyBar,
      (edge = listEdge()),
    ),
    detail,
    el('div', { class: 'scrim', onclick: () => shell.classList.remove('side-open') }),
  )
  const width = local.get('listWidth')
  if (width > 0) shell.style.setProperty('--list-w', `${width}px`)
  show(shell)
  const sizes = new ResizeObserver(() => edge.sync())
  sizes.observe(edge.parentElement)
  sizes.observe(shell)
  renderSide()
  renderList()
  renderDetail()
  renderProblems()
  loadInbox()
  clearInterval(syncTimer)
  syncTimer = setInterval(() => document.visibilityState === 'visible' && syncNow(), 5 * 60_000)
  // An agent's session waits for its owner, whose tab may be in the background: its title says so.
  clearInterval(approvalTimer)
  approvalTimer = setInterval(loadApprovals, 30_000)
  if (sideBySide()) search.focus()
  if (link) openLink()
}

/** The header's main menu: Sync now, Keyboard Shortcuts, Settings and Lock. */
function mainMenu() {
  const id = `m${Math.random().toString(36).slice(2, 8)}`
  const open = iconButton('ellipsis-vertical', t('Main menu'), null)
  open.setAttribute('popovertarget', id)
  open.setAttribute('aria-haspopup', 'menu')
  open.setAttribute('aria-expanded', 'false')
  const item = (label, run) => el('button', { type: 'button', role: 'menuitem', tabindex: '-1', onclick: () => (menu.hidePopover(), run()) }, label)
  const menu = el(
    'div',
    { id, class: 'menu', popover: '', role: 'menu', 'aria-label': t('Main menu'), onkeydown: menuKeys },
    item(t('Sync now'), syncByHand),
    item(t('Keyboard Shortcuts'), shortcutsSheet),
    item(t('Settings'), () => go({ which: 'settings' })),
    item(t('Lock'), () => ask('lock')),
  )
  menu.addEventListener('toggle', (e) => {
    open.setAttribute('aria-expanded', String(e.newState === 'open'))
    if (e.newState !== 'open') return
    // Under its button, at the window's edge it opened from.
    const r = open.getBoundingClientRect()
    menu.style.setProperty('top', `${Math.round(r.bottom + 4)}px`)
    if (document.dir === 'rtl') menu.style.setProperty('left', `${Math.round(r.left)}px`)
    else menu.style.setProperty('right', `${Math.round(innerWidth - r.right)}px`)
    menu.querySelector('button').focus()
  })
  function menuKeys(e) {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
    e.preventDefault()
    const items = [...menu.querySelectorAll('button')]
    items[(items.indexOf(document.activeElement) + (e.key === 'ArrowDown' ? 1 : items.length - 1)) % items.length].focus()
  }
  return [open, menu]
}

/** The keys this window has (UI.md "Keyboard-first"), from the main menu and Ctrl+?. */
function shortcutsSheet() {
  const keys = (...k) => (MAC ? k.map((x) => ({ Ctrl: '⌘', Shift: '⇧', Alt: '⌥' })[x] ?? x).join('') : k.join('+'))
  const groups = [
    [
      t('Items'),
      [
        [keys('Ctrl', 'F'), t('Search (or just start typing)')],
        ['↑ ↓', t('Previous or next item')],
        ['Enter', t('Open the item (in the search, the first match)')],
        [keys('Ctrl', 'E'), t('Edit the item')],
        ['Esc', t('Clear the search, or go back')],
      ],
    ],
    [t('Copy from the item'), [[keys('Ctrl', 'C'), t('Password')], [keys('Ctrl', 'Shift', 'C'), t('Username')], [keys('Ctrl', 'Alt', 'C'), t('One-time code')]]],
    ['Plaintext', [[keys('Ctrl', '?'), t('Keyboard shortcuts')]]],
  ]
  const d = sheet(
    t('Keyboard Shortcuts'),
    groups.flatMap(([title, list]) => [el('h3', {}, title), el('dl', { class: 'keys' }, list.flatMap(([k, what]) => [el('dt', {}, el('kbd', {}, k)), el('dd', {}, what)]))]),
    el('div', { class: 'actions' }, el('button', { type: 'button', class: 'primary', onclick: () => d.close() }, t('Done'))),
  )
}

/** Go to a list or a page from the sidebar or the menu. */
function go(sel) {
  if (ui.editing && !confirmLeave()) return
  Object.assign(ui, { which: 'all', kind: null, tag: null, key: null, vault: null, account: null, person: null, people: null, agent: null, picked: [] }, sel)
  ui.selected = ui.editing = null
  shell.classList.remove('side-open', 'detail-open')
  renderSide()
  renderList()
  renderDetail()
  if (sel.which === 'inbox') loadInbox()
  if (sel.which === 'nearby') findNearby()
}

// ---------- Nearby (DESIGN "Locations and Nearby") ----------

/** Where this device is, as the browser says, asked now and kept nowhere: `{lat, lon, accuracy}`, or `{refused}`:
 *  `denied`, `insecure` (a page over plain http isn't told) or `failed`. */
const whereAmI = () =>
  new Promise((done) => {
    if (!isSecureContext) return done({ refused: 'insecure' })
    if (!navigator.geolocation) return done({ refused: 'failed' })
    navigator.geolocation.getCurrentPosition(
      ({ coords: c }) => done({ lat: c.latitude, lon: c.longitude, accuracy: c.accuracy }),
      (e) => done({ refused: e.code === 1 ? 'denied' : 'failed' }),
      { enableHighAccuracy: true, timeout: 20_000 },
    )
  })

/** Look (again) for what's near, for the list that shows it. What was near last time stays until there's an answer. */
async function findNearby() {
  const asked = (ui.near = { ...(ui.near?.refused ? null : ui.near), finding: true })
  renderList()
  const at = await whereAmI()
  if (ui.near !== asked) return // another list, a lock, or asked again
  ui.near = at
  renderList()
}

/** Why the browser didn't say where this is, and what to do about it. */
const refusal = (why) =>
  why === 'denied' ? t('Allow location for this page in your browser, then try again.')
  : why === 'insecure' ? t('Browsers tell a page where it is only over https://.')
  : t('Check that location is turned on for this device, then try again.')

/** Meters as this language writes them. */
const distance = (m) => new Intl.NumberFormat(LOCALE, m < 1000 ? { style: 'unit', unit: 'meter', maximumFractionDigits: 0 } : { style: 'unit', unit: 'kilometer', maximumFractionDigits: 1 }).format(m < 1000 ? m : m / 1000)

/** Without a count to show, a thin bar that fills a step a few times a second, slower as it goes, never every frame,
 *  and not at all when animations are off, under what it says (UI.md "Loading"). `stop()` ends it. */
function progress(text) {
  const fill = el('span')
  let p = 0
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches
  const timer = still ? null : setInterval(() => fill.style.setProperty('--p', (p += (0.9 - p) * 0.08).toFixed(3)), 250)
  return { node: el('div', { class: 'progress' }, el('span', {}, text), el('span', { class: 'bar' }, fill)), stop: () => clearInterval(timer) }
}

/** *Sync now* (the main menu): *Syncing…* over a thin bar above the list until it's done; problems show on the banner. */
let syncing = null
function syncByHand() {
  if (syncing || !syncLine) return
  const bar = progress(t('Syncing…'))
  const line = syncLine
  line.replaceChildren(bar.node)
  syncing = syncNow().finally(() => {
    bar.stop()
    line.replaceChildren()
    syncing = null
  })
}

async function syncNow() {
  if (!shell?.isConnected) return
  ui.problems = await ask('sync').catch(() => ui.problems)
  if (!shell?.isConnected) return
  renderSide()
  renderList()
  renderProblems()
  loadInbox()
  // An item a sync changed is drawn again, unless it's being edited.
  const s = ui.selected
  if (s && !ui.editing && !page()) ask('item', s).then((r) => ui.selected === s && !ui.editing && JSON.stringify([r.item, r.related]) !== drawn && renderDetail(), () => renderDetail())
}

function renderProblems() {
  const review = (p) => p.unsent && el('button', { type: 'button', class: 'link', onclick: (e) => reviewUnsent(p, e.currentTarget) }, t('Review…'))
  banner.replaceChildren(...ui.problems.map((p) => (p.notice ? notice(p) : el('p', {}, icon('triangle-alert'), el('span', {}, problemText(p)), review(p)))))
  banner.hidden = !ui.problems.length
}

/** Changes to a vault that can't be sent (you can only read it now, or it isn't shared with you any more): what
 *  dropping them would lose, shown before anything is dropped, as the popup shows it. */
async function reviewUnsent(p, btn) {
  let c
  busy(btn, true)
  try {
    c = await ask('unsentChanges', { key: p.key, vault: p.unsent })
  } catch (x) {
    return toast(explain(x))
  } finally {
    busy(btn, false)
  }
  // Busy took the focus off it: back on it, so closing the sheet returns there.
  if (btn.isConnected) btn.focus()
  const { lead, lines, after } = unsentText(c)
  const err = el('p', { class: 'error', role: 'alert' })
  const keep = el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Keep'))
  const drop = el('button', { type: 'button', class: 'danger' }, t('Drop changes'))
  drop.onclick = async () => {
    err.textContent = ''
    busy(drop, true)
    d.hold(true)
    try {
      const n = await ask('discardChanges', { key: p.key, vault: p.unsent })
      d.hold(false)
      d.close()
      toast(n ? t('Dropped {n} unsent changes to {name}.', { n, name: c.name }) : t('Nothing was left to drop in {name}.', { name: c.name }))
      ui.problems = ui.problems.filter((x) => x.key !== p.key || x.unsent !== p.unsent)
      renderProblems()
      syncNow()
    } catch (x) {
      err.textContent = explain(x)
      d.hold(false)
    } finally {
      busy(drop, false)
    }
  }
  const d = sheet(t('Unsent changes to {name}', { name: c.name }), el('p', {}, lead), lines.length ? el('ul', {}, lines.map((l) => el('li', {}, l))) : null, el('p', { class: 'note' }, after), err, el('div', { class: 'actions' }, keep, drop))
  // Not the button that drops them: Enter shouldn't.
  keep.focus()
}

/** The server's notice (core.js `notice`), until OK: no device shows it again. */
function notice(p) {
  const ok = el('button', { type: 'button' }, t('OK'))
  ok.onclick = async () => {
    busy(ok, true)
    try {
      await ask('dismissNotice', { key: p.key, id: p.notice })
      // By key and id: a sync that ran meanwhile made new problem objects.
      ui.problems = ui.problems.filter((x) => x.key !== p.key || x.notice !== p.notice)
      renderProblems()
    } catch (x) {
      toast(explain(x))
      busy(ok, false)
    }
  }
  let more = null
  try {
    // The client lets only plain https:// links through; one a browser can't read anyway is left out.
    if (p.url) more = el('a', { href: p.url, target: '_blank', rel: 'noopener noreferrer' }, t('Read more on {host}', { host: new URL(p.url).host }))
  } catch {}
  return el('div', { class: 'notice' }, el('p', {}, p.text), el('p', {}, ...[more, ok].filter(Boolean)))
}

const KIND_ICONS = { login: 'key-round', password: 'lock', note: 'sticky-note', card: 'credit-card', identity: 'user', document: 'file', ssh_key: 'terminal', api_credential: 'terminal', bank: 'landmark', database: 'database', server: 'server', wifi: 'wifi', passport: 'id-card', driver_license: 'id-card', membership: 'id-card', crypto_wallet: 'wallet', software_license: 'file-text' }
/** The pictures someone's own template can have (the core's `templateIcons`). */
const TEMPLATE_ICONS = { key: 'key-round', home: 'house', heart: 'heart', star: 'star', people: 'users', phone: 'phone', mail: 'mail', calendar: 'calendar', clock: 'clock', camera: 'camera', computer: 'monitor', document: 'file-text', game: 'gamepad-2', music: 'music', plane: 'plane', place: 'map-pin' }
// Other people write an item's kind and picture: looked up as own keys only.
const inTable = (table, k) => (Object.hasOwn(table, k) ? table[k] : null)
/** A built-in kind's name in this language; someone's own as they typed it. */
const kindName = (k) => (KINDS.has(k) ? t(KINDS.get(k)) : ownKind(k ?? '') || t('Item'))
const kindList = (k) => (inTable(KIND_LISTS, k) ? t(KIND_LISTS[k]) : kindName(k))
const kindIcon = (k, ico = '') => inTable(TEMPLATE_ICONS, ico) ?? inTable(KIND_ICONS, k) ?? 'layout-template'

/** A button that shows or hides `panel`, at once and kept in this browser: `open()` says which, `keep(open)` keeps it. */
function foldButton(props, panel, open, keep, ...body) {
  const b = el('button', { type: 'button', 'aria-expanded': String(open()), ...props }, ...body, icon('chevron-right'))
  panel.hidden = !open()
  b.onclick = () => {
    keep(!open())
    b.setAttribute('aria-expanded', String(open()))
    panel.hidden = !open()
  }
  return b
}
const isOpen = (id) => !(local.get('folded') ?? []).includes(id)
/** `id`: an account's key, or 'tags'. */
const keepOpen = (id) => (open) => local.set('folded', [...(local.get('folded') ?? []).filter((x) => x !== id), ...(open ? [] : [id])])

/** The chips over the list, where the sidebar isn't beside it (style.css): All items and a kind's list, one chip each.
 *  Drawn again only when the kinds change, so the keyboard keeps its place in them. */
function renderKindBar(kinds) {
  const at = (ui.which === 'all' && !ui.key) || ui.which === 'kind'
  const sig = JSON.stringify(kinds)
  if (kindBar.dataset.kinds !== sig) {
    const chips = kindChips(kinds, ui.which === 'kind' ? ui.kind : null, (k) => go(k ? { which: 'kind', kind: k } : { which: 'all' })) ?? el('div', { hidden: true })
    chips.dataset.kinds = sig
    chips.dataset.none = kinds.length < 2 ? '1' : ''
    kindBar.replaceWith(chips)
    kindBar = chips
  }
  kindBar.hidden = !at || !!kindBar.dataset.none
  const i = ui.which === 'kind' ? kinds.findIndex(([k]) => k === ui.kind) + 1 : 0
  const radio = kindBar.querySelectorAll('input')[i]
  if (radio && !radio.checked) (radio.checked = true), radio.parentElement.parentElement.scrollTo({ left: radio.parentElement.offsetLeft - 12 })
}

/** The sidebar (UI.md "Desktop sidebar"): All items and Favorites, Categories with a row per kind the vaults hold, each account
 *  over its vaults,
 *  Tags, then Watchtower, Inbox, Vaults and sharing, Agents, Archive and Recently Deleted. Kinds and tags count what's
 *  outside Archive; when the last item of a kind or with a tag goes, the list goes back to All items. */
function renderSide() {
  Promise.all([ask('vaults'), ask('items', { which: 'all' })]).then(async ([list, rows]) => {
    // One added in another tab (the extension's).
    if (list.some((x) => !ui.accounts.some((a) => a.key === x.key))) ui.accounts = (await ask('state')).accounts
    if (!side) return
    ui.vaults = list
    for (const x of ui.accounts) x.unlocked = list.some((y) => y.key === x.key)
    const kinds = new Map()
    const tags = new Map()
    const icons = new Map() // the picture of someone's own kind, from an item that has one
    for (const r of rows) {
      kinds.set(r.kind, (kinds.get(r.kind) ?? 0) + 1)
      if (r.icon && !KINDS.has(r.kind) && !icons.has(r.kind)) icons.set(r.kind, r.icon)
      for (const g of r.tags) tags.set(g, (tags.get(g) ?? 0) + 1)
    }
    // (Quietly, under an editor too: it stays open, and the item it was showing stays selected.)
    const placed = rows.some((r) => r.placed)
    if ((ui.which === 'kind' && !kinds.has(ui.kind)) || (ui.which === 'tag' && !tags.has(ui.tag)) || (ui.which === 'nearby' && !placed)) {
      Object.assign(ui, { which: 'all', kind: null, tag: null })
      renderList()
    }
    // Vaults and sharing shows the vaults as they are now (a share, a rename), redrawn only when they changed.
    if (ui.which === 'sharing' && JSON.stringify(list) !== sharingDrawn) renderDetail()
    const several = ui.accounts.length > 1
    const selected = (sel) => ['which', 'key', 'vault', 'kind', 'tag', 'account'].every((k) => (ui[k] ?? null) === (sel[k] ?? (k === 'which' ? 'all' : null)))
    /** An account over its vaults, *New vault* and *People*: its heading opens its settings. A locked one has *Unlock*. */
    const account = (a) => {
      const its = list.find((x) => x.key === a.key)
      const who = t('{name} on {server}', { name: a.username, server: hostOf(a.server) })
      const sel = { which: 'settings', account: a.key }
      const on = selected(sel)
      const heading = el(
        'button',
        { type: 'button', class: `nav account${on ? ' on' : ''}`, 'aria-current': on ? 'page' : null, title: t('Account settings'), onclick: () => go(sel) },
        el('span', {}, el('strong', {}, a.username), ' ', el('small', {}, its ? hostOf(a.server) : `${hostOf(a.server)} · ${t('Locked')}`)),
        icon('settings'),
      )
      const rows =
        its &&
        el(
          'div',
          { class: 'folds' },
          its.vaults.map((v) => entry(vaultName(v), v.writable ? 'folder' : 'eye', { which: 'all', key: a.key, vault: v.id }, v.items, 'count', null, dropOn(its, v))),
          el('button', { type: 'button', class: 'nav add', 'aria-label': several ? t('New vault for {name}', { name: a.username }) : null, onclick: () => newVault(its) }, icon('folder-plus'), el('span', {}, t('New vault'))),
          entry(t('People'), 'users', { which: 'people', account: a.key }, null, 'count', several ? `${t('People')}, ${who}` : null),
        )
      return el(
        'div',
        { class: 'group', role: 'group', 'aria-label': who },
        its
          ? [el('div', { class: 'account-row' }, foldButton({ class: 'icon-btn fold', 'aria-label': `${t('Vaults')}, ${who}` }, rows, () => isOpen(a.key), keepOpen(a.key)), heading), rows]
          : [heading, el('button', { type: 'button', class: 'nav', 'aria-label': several ? `${t('Unlock')}, ${who}` : null, onclick: () => unlockOne(a.key) }, icon('lock-open'), el('span', {}, t('Unlock')))],
      )
    }
    const entry = (label, ico, sel, extra, cls = 'count', aria = null, drop = {}) => {
      const on = selected(sel)
      return el(
        'button',
        { type: 'button', class: `nav${on ? ' on' : ''}`, 'aria-current': on ? 'page' : null, 'aria-label': aria, title: label, ...drop, onclick: () => go(sel) },
        icon(ico),
        el('span', {}, label),
        extra != null && el('span', { class: cls }, extra),
      )
    }
    const order = [...KINDS.keys()]
    const sorted = [...kinds].sort(([a], [b]) => (order.indexOf(a) + 1 || 99) - (order.indexOf(b) + 1 || 99) || a.localeCompare(b))
    renderKindBar(sorted.map(([k]) => [k, kindList(k)]))
    const kindRows = el('div', { class: 'kinds' }, sorted.map(([k, n]) => entry(kindList(k), kindIcon(k, icons.get(k)), { which: 'kind', kind: k }, n)))
    const tagRows = el('div', { class: 'kinds' }, [...tags].sort(([a], [b]) => a.localeCompare(b, LOCALE)).map(([g, n]) => entry(g, 'tag', { which: 'tag', tag: g }, n)))
    const unread = badge()
    fill(
      side,
      wordmark('side-mark'),
      entry(t('All items'), 'layers', { which: 'all' }),
      entry(t('Favorites'), 'star', { which: 'favorites' }),
      // Once an item has a location with coordinates.
      placed && entry(t('Nearby'), 'map-pin', { which: 'nearby' }),
      kinds.size > 0 && foldButton({ class: 'nav', title: t('Categories') }, kindRows, () => !!local.get('categories'), (x) => local.set('categories', x), icon('layout-template'), el('span', {}, t('Categories'))),
      kindRows,
      ui.accounts.map(account),
      tags.size > 0 && el('div', { class: 'group' }, foldButton({ class: 'nav', title: t('Tags') }, tagRows, () => isOpen('tags'), keepOpen('tags'), icon('tag'), el('span', {}, t('Tags'))), tagRows),
      el(
        'div',
        { class: 'group gap' },
        entry(t('Watchtower'), 'shield-check', { which: 'watchtower' }),
        entry(t('Inbox'), 'inbox', { which: 'inbox' }, unread || null, 'count badge', unread ? t('Inbox, {n} new', { n: unread }) : null),
        entry(t('Vaults and sharing'), 'users', { which: 'sharing' }),
        entry(t('Agents'), 'bot', { which: 'agents' }),
        entry(t('Archive'), 'archive', { which: 'archive' }),
        entry(t('Recently Deleted'), 'trash-2', { which: 'deleted' }),
      ),
      el('div', { class: 'side-foot' }, entry(t('Settings'), 'settings', { which: 'settings' }), el('button', { type: 'button', class: 'nav', onclick: feedback }, icon('message-square'), el('span', {}, t('Feedback'))), el('button', { type: 'button', class: 'nav', onclick: () => ask('lock') }, icon('lock'), el('span', {}, t('Lock')))),
    )
    renderVaultBar()
  })
}

/** Where a new item can go from this list: its vault, if you can write to it, or All items. */
const canAdd = () => ui.which === 'all' && (!ui.vault || !!vaultOf(ui.key, ui.vault)?.writable)

/** Three rows' shape in the line color, static, shown when a first load takes over about 200 ms (UI.md "Loading"). */
const skeleton = () => el('div', { class: 'skeleton', 'aria-hidden': 'true' }, [0, 1, 2].map(() => el('div', { class: 'row' }, el('span', { class: 'tile' }), el('span', { class: 'row-text' }, el('span'), el('span')), el('span', { class: 'bone' }))))

/** A search that finds nothing (UI.md "No empty item pane"): in the item pane, or in the list when they're one page at
 *  a time; in All items or a vault you can add to, *New item* starts one with the search as its title. */
function searchMiss() {
  const offer = canAdd()
  return el(
    'div',
    { class: 'empty miss' },
    icon('search'),
    el('h2', {}, t('No matches')),
    el('p', { class: 'muted' }, offer ? t('Nothing in this list matches “{query}”. New item starts one with that title.', { query: ui.query }) : t('Nothing in this list matches “{query}”.', { query: ui.query })),
    offer && el('div', { class: 'actions' }, el('button', { class: 'primary', type: 'button', onclick: () => newItem(ui.query) }, icon('plus'), t('New item'))),
  )
}

/** One step at a time in a card over the list (UI.md "Getting started"): *Import your passwords* (gone after an import
 *  or at 20 items), then *Connect your browser* (not in the extension, which is the browser's already). The import
 *  step's ✕ moves on to the browser step, and the browser step's ✕ dismisses the card; on this browser. */
function setupCard(empty, total) {
  const s = local.get('setup') ?? {}
  const importing = !empty && !s.imported && !s.browser && total < 20
  if (!importing && (EXTENSION || s.browser)) return null
  const [ico, title, line, action] = importing
    ? ['import', t('Import your passwords'), t('From 1Password, Bitwarden or CSV.'), el('button', { type: 'button', onclick: () => importSheet() }, t('Import…'))]
    : ['globe', t('Connect your browser'), t('Fills in logins and passkeys.'), el('a', { class: 'button', href: 'https://getplaintext.org/#get-extension', target: '_blank', rel: 'noopener noreferrer' }, t('Get the extension'))]
  const close = iconButton('x', t('Dismiss {title}', { title }), () => (local.set('setup', { ...s, [importing ? 'imported' : 'browser']: true }), renderList()))
  return el('section', { class: 'setup', 'aria-label': title }, el('span', { class: 'tile' }, icon(ico)), el('div', { class: 'setup-text' }, el('strong', {}, title), el('p', { class: 'note' }, line), action), close)
}

let listRun = 0
/** The list. `top`: the search changed, so its top match is the one selected. */
const LIST_PAGE = 60
/** What the drawn list shows (its query and filter), how many of its rows are drawn, and how to draw more. */
let listShape, listShown = LIST_PAGE, moreRows = () => false
/** Saves (Save in the editor) not kept in this browser or not sent yet: leaving the page asks first, as with the editor
 *  open. */
let savesPending = 0

/** More rows while the list's end is within a screen of being seen (a tall window, a scroll near the end); none while
 *  the list is hidden (an item open on a phone). */
function fillRows() {
  while (listBox?.clientHeight && listBox.scrollTop + 2 * listBox.clientHeight >= listBox.scrollHeight && moreRows());
}

async function renderList(top = false) {
  if (!listBox) return
  if (ui.which !== 'nearby') ui.near = null
  moreRows = () => false
  renderVaultBar()
  const run = ++listRun
  if (page()) {
    listBox.replaceChildren()
    setupBox.replaceChildren()
    shell.classList.remove('nothing')
    shell.classList.add('wide-detail')
    // Watchtower is drawn again only if what it shows changed (a sync calls this), keeping your place. Agents is
    // drawn by whoever opened it, never again by a sync: that would ask the server for everything once more. So is People.
    if (ui.which === 'agents' || ui.which === 'people') return
    // Nor is a locked account's page, with the password being typed there. Whoever opens a page draws it.
    if (detail.querySelector('.unlock-one') && ui.accounts.some((a) => a.key === ui.account && !a.unlocked)) return
    return ui.which === 'watchtower' ? renderWatch(true) : renderDetail()
  }
  shell.classList.remove('wide-detail')
  // The first load since the unlock: its rows' shape if it takes a while (a sync can hold it up).
  const slow = !listBox.dataset.drawn && setTimeout(() => run === listRun && listBox && listBox.replaceChildren(skeleton()), 200)
  const box = listBox
  const want = { query: ui.query, which: ui.which, key: ui.key, vault: ui.vault, kind: ui.kind, tag: ui.tag, near: ui.near?.accuracy != null ? ui.near : null, recent: !!ui.settings?.sortRecent }
  const card = !ui.query && ['all', 'kind', 'tag'].includes(ui.which)
  // The setup card's count of every item is this list's own when it lists them all.
  const all = ui.which === 'all' && !ui.key
  const asked = Promise.all([ask('items', want), card && !all && !(local.get('setup') ?? {}).imported ? ask('items', { which: 'all' }).then((r) => r.length) : 0])
  // A search behind a sync: the matches in the list as it was before the search, until the answer comes.
  const scope = JSON.stringify({ ...want, query: '' })
  const waits = top && ui.query.trim() && ui.every?.scope === scope && !(await Promise.race([asked.then(() => true), new Promise((r) => setTimeout(r, QUICK_AFTER))]))
  if (waits && run !== listRun) return
  const quick = waits ? quickRows(ui.every.rows, ui.query) : []
  const [rows0, total0] = quick.length ? [quick, 0] : await asked
  if (quick.length) {
    // Its top match is the one selected, unless something was picked meanwhile (`at`: as this draw leaves it).
    const sel = () => JSON.stringify([ui.selected, ui.picked])
    let at
    queueMicrotask(() => (at = sel()))
    asked.then(() => run === listRun && renderList(sel() === at), () => {})
  }
  const total = card && all ? rows0.length : total0
  clearTimeout(slow)
  if (!listBox || listBox !== box || run !== listRun) return
  listBox.dataset.drawn = '1'
  // Not Nearby's, whose scope and rows would keep where you are.
  if (!ui.query && ui.which !== 'nearby') ui.every = { scope, rows: rows0 }
  ui.rows = rows0
  // Selected items a sync, a search or a move took out of the list are out of the selection too.
  const kept = ui.picked.filter((p) => ui.rows.some((r) => same(r, p)))
  if (kept.length !== ui.picked.length) {
    Object.assign(ui, kept.length > 1 ? { picked: kept } : { picked: [], selected: kept[0] ?? ui.selected })
    renderDetail()
  }
  renderManyBar()
  listBox.setAttribute('aria-multiselectable', ui.which !== 'deleted')
  renderVaultBar()
  const has = (s) => s && rows0.find((r) => r.id === s.id && r.vault === s.vault && r.key === s.key)
  // One item always selected while the list and the item show side by side (UI.md "Desktop selection"): the one
  // selected before, else the one last selected, else the first; the top match as the search changes. One page at a
  // time, nothing is, until someone picks one. (One the list doesn't show, just saved or opened from Watchtower,
  // stays selected.)
  let picked = false
  if (sideBySide() && !many() && !ui.editing && rows0.length && (top || !ui.selected)) {
    const r = (top && ui.query ? rows0[0] : has(ui.selected) || has(local.get('lastItem'))) || rows0[0]
    picked = !has(ui.selected) || ui.selected.id !== r.id || ui.selected.vault !== r.vault || ui.selected.key !== r.key
    if (picked) ui.selected = { key: r.key, vault: r.vault, id: r.id }
    local.set('lastItem', ui.selected)
  }
  // A few screens of rows at a time (`moreRows`): drawing every one took a frame per search key with 1,400 items. As
  // many as were drawn stay when the same list is drawn again (a click, a sync), so the place in it isn't lost.
  const shape = JSON.stringify(want)
  if (shape !== listShape) (listShape = shape), (listShown = LIST_PAGE)
  // One tab stop in the list: the row the keyboard was last on, else the selected item, else the first row (among
  // the rows drawn, or Tab would skip the list).
  const stop = [ui.focus, many() ? ui.picked[0] : ui.selected].find((x) => x && rows0.slice(0, listShown).some((r) => same(r, x)))
  const row = (r) => {
    const on = many() ? ui.picked.some((p) => same(p, r)) : same(ui.selected, r)
    // A pointer's shortcuts, not controls: an option can't hold any a screen reader or the Tab key reaches. The
    // keyboard copies with ⌘C, ⇧⌘C and ⌥⌘C (Ctrl elsewhere), and the item itself has every copy button.
    const tap = (name, label, f) => el('span', { class: 'icon-btn quick-btn', title: label, onclick: (e) => (e.stopPropagation(), f()) }, icon(name))
    const quick = el(
      'span',
      { class: 'quick', 'aria-hidden': 'true' },
      r.username && tap('user', t('Copy username'), () => copy(r.username)),
      r.has_password && tap('copy', t('Copy password'), () => copySecret(r, 'password')),
      r.has_totp && tap('clock', t('Copy one-time code'), () => copySecret(r, 'totp')),
    )
    const title = r.title || t('Untitled')
    const row = el(
      'div',
      {
        class: `row${on ? ' on' : ''}`,
        role: 'option',
        'aria-selected': on ? 'true' : 'false',
        tabindex: same(stop, r) || (!stop && r === ui.rows[0]) ? '0' : '-1',
        // Recently Deleted's items restore rather than move.
        draggable: ui.which !== 'deleted' ? 'true' : null,
        onclick: (e) => click(r, e),
        onkeydown: (e) => e.key === 'Enter' && select(r),
        ondragstart: (e) => dragStart(e, r),
        ondragend: dragEnd,
      },
      monogram(r.title, r.brand),
      // The title gets the row's width, and shows whole in a tooltip when it's cut short.
      el('span', { class: 'row-text' }, el('span', { class: 'title', title }, el('span', { class: 'name' }, title), r.favorite && el('span', { class: 'star', 'aria-label': t('Favorite') }, icon('star'))), el('span', { class: 'sub' }, r.meters == null ? r.subtitle || kindName(r.kind) : `${distance(r.meters)} · ${r.subtitle || kindName(r.kind)}`)),
      quick,
    )
    swipes(row, r)
    return row
  }
  moreRows = (n = LIST_PAGE) => {
    if (box !== listBox || listShown >= rows0.length) return false
    box.append(...rows0.slice(listShown, (listShown += n)).map(row))
    return true
  }
  if (rows0.length) {
    shell.classList.remove('nothing')
    fill(setupBox, card && setupCard(false, total), ui.which === 'nearby' && nearbyNote())
    listBox.replaceChildren(...rows0.slice(0, listShown).map(row))
    fillRows()
    if (picked) renderDetail()
    return
  }
  if (ui.query) {
    shell.classList.remove('nothing')
    setupBox.replaceChildren()
    listBox.replaceChildren(searchMiss())
    // The search changed and found nothing: the item pane says so. (An item just archived or moved out of the
    // matches by its own page stays on it.)
    // (Never under an editor that's open: it stays as it is.)
    if (!ui.editing) {
      if (sideBySide() && top) ui.selected = null
      if (!ui.selected) renderDetail()
    }
    return
  }
  // Nothing in this list and no search: its empty state takes the list's and the item's place.
  const near = ui.which === 'nearby' && (ui.near ?? { finding: true })
  const [head, line] =
    ui.which === 'deleted' ? [null, t('Nothing here. Deleted items stay here for 30 days, then they’re gone for good.')]
    : ui.which === 'archive' ? [null, t('Nothing archived. Archived items stay out of your list and autofill.')]
    : ui.which === 'favorites' ? [t('No favorites yet'), t('Star an item to keep it here.')]
    : near?.refused ? [near.refused === 'failed' ? t('Couldn’t find where you are') : t('Plaintext can’t see where you are'), refusal(near.refused)]
    : near?.finding ? [null, t('Finding where you are…')]
    : near ? [t('Nothing nearby'), t('Items with a location within a kilometer of you show here.')]
    : [t('No items yet'), t('Add your first login, or import from 1Password or Bitwarden.')]
  const start = near ? !near.finding && el('div', { class: 'actions' }, el('button', { type: 'button', onclick: findNearby }, t('Look again'))) : canAdd() && el('div', { class: 'actions' }, el('button', { class: 'primary', type: 'button', onclick: () => newItem() }, icon('plus'), t('New item')), el('button', { type: 'button', onclick: () => importSheet() }, t('Import…')))
  // (Not while a new item's editor is open beside it.)
  shell.classList.toggle('nothing', !ui.editing)
  if (!ui.editing) (ui.selected = null), shell.classList.remove('detail-open')
  fill(setupBox, ui.which === 'all' && setupCard(true, 0))
  listBox.replaceChildren(el('div', { class: 'empty' }, head && el('h2', {}, head), el('p', { class: 'muted' }, line), start))
}

/** Over Nearby's list: how rough the position is, when that's why something farther away is listed, and a way to look again. */
const nearbyNote = () =>
  el('div', { class: 'near-note' }, ui.near?.accuracy > 1000 && el('p', { class: 'note' }, t('This device knows where you are only to within {distance}, so some of these may be farther away.', { distance: distance(ui.near.accuracy) })), el('button', { type: 'button', class: 'link', disabled: !!ui.near?.finding, onclick: findNearby }, t('Look again')))

/** The edge between the list and the item (UI.md "List width"): it drags (or takes ← →) to make the list wider or
 *  narrower, from 300 px up to what leaves the item 360, and the width is remembered on this browser. Never dragged,
 *  the list takes a quarter of the window's panes, 300–420 px (style.css). */
function listEdge() {
  const h = el('div', { class: 'list-edge', role: 'separator', 'aria-orientation': 'vertical', 'aria-label': t('Drag to resize the list'), title: t('Drag to resize the list'), tabindex: '0', 'aria-valuemin': '300', 'aria-valuemax': '300', 'aria-valuenow': '300' })
  const rtl = () => document.dir === 'rtl'
  const width = () => h.parentElement.getBoundingClientRect().width
  const most = () => Math.max(300, shell.getBoundingClientRect().width - (getComputedStyle(side).position === 'fixed' ? 0 : side.getBoundingClientRect().width) - 360)
  // What a screen reader says it's at: the list's width as it is now (the window or a drag changes it), and how wide it can get.
  h.sync = () => h.isConnected && (h.setAttribute('aria-valuenow', String(Math.round(width()))), h.setAttribute('aria-valuemax', String(Math.round(most()))))
  const set = (w) => {
    const max = most()
    const px = Math.round(Math.min(max, Math.max(300, w)))
    shell.style.setProperty('--list-w', `${px}px`)
    local.set('listWidth', px)
    h.sync()
  }
  let from = null
  h.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return
    e.preventDefault()
    h.setPointerCapture(e.pointerId)
    from = { x: e.clientX, w: width() }
    shell.classList.add('resizing')
  })
  h.addEventListener('pointermove', (e) => from && set(from.w + (e.clientX - from.x) * (rtl() ? -1 : 1)))
  const end = () => ((from = null), shell?.classList.remove('resizing'))
  h.addEventListener('pointerup', end)
  h.addEventListener('pointercancel', end)
  h.addEventListener('keydown', (e) => {
    const d = { ArrowLeft: -16, ArrowRight: 16 }[e.key]
    if (!d) return
    e.preventDefault()
    set(width() + d * (rtl() ? -1 : 1))
  })
  return h
}

async function copySecret(r, what) {
  const { item: it } = await ask('item', r)
  // An item without one (a copy shortcut on a note) copies nothing.
  if (!(what === 'totp' ? it.totp : it.password)) return
  if (what === 'totp') {
    const code = totp(it.totp, Date.now() / 1000)
    return code ? copy(JSON.parse(code)[0]) : say(t('That one-time code setting isn’t valid.'))
  }
  copy(it.password)
}

function select(r) {
  if (ui.editing && !confirmLeave()) return
  ui.selected = ui.anchor = ui.focus = refOf(r)
  ui.picked = []
  local.set('lastItem', ui.selected)
  ui.editing = ui.version = ui.versionItem = null
  shell.classList.add('detail-open')
  renderList().then(() => listBox?.querySelector('.row.on')?.focus({ preventScroll: true }))
  renderDetail()
}

function back() {
  ui.selected = ui.editing = ui.version = ui.versionItem = null
  shell?.classList.remove('detail-open')
  renderDetail()
  // Side by side, one item is always selected: the list picks one again.
  if (sideBySide() && !page()) renderList()
}

// ---------- Selecting many (UI.md "Selecting many") ----------

const same = (a, b) => !!a && !!b && a.key === b.key && a.vault === b.vault && a.id === b.id
const refOf = (r) => ({ key: r.key, vault: r.vault, id: r.id })
/** Several items selected: the item pane (on a phone, a bar under the list) acts on them all. */
const many = () => ui.picked.length > 1
const rowOf = (p) => ui.rows.find((r) => same(r, p))
const titleOf = (p) => rowOf(p)?.title || t('Untitled')

/** A click on a row: ⌘-click (Ctrl elsewhere) adds or removes it, Shift-click selects the range from the last one
 *  clicked. Recently Deleted's list selects one item at a time. */
function click(r, e) {
  if (e.currentTarget?.dataset.swiped) return void delete e.currentTarget.dataset.swiped
  const add = MAC ? e.metaKey : e.ctrlKey
  if (ui.which === 'deleted' || (!add && !e.shiftKey)) return select(r)
  if (e.shiftKey) return pick(range(ui.anchor ?? ui.selected ?? r, r), r)
  const now = ui.picked.length ? ui.picked : ui.selected ? [ui.selected] : []
  ui.anchor = refOf(r)
  pick(now.some((p) => same(p, r)) ? now.filter((p) => !same(p, r)) : [...now, refOf(r)], r)
}

/** The rows from `from` to `to`, as the list shows them. */
function range(from, to) {
  const at = (x) => ui.rows.findIndex((y) => same(x, y))
  const b = at(to)
  const a = at(from) < 0 ? b : at(from)
  return ui.rows.slice(Math.min(a, b), Math.max(a, b) + 1).map(refOf)
}

/** Select `list`: several, one (shown as `select` shows it) or none; the keyboard goes to `focus`'s row. */
function pick(list, focus) {
  if (ui.editing && !confirmLeave()) return
  ui.editing = null
  Object.assign(ui, list.length > 1 ? { picked: list, selected: null } : { picked: [], selected: list[0] ?? null })
  if (list.length === 1) local.set('lastItem', ui.selected)
  if (focus) ui.focus = refOf(focus)
  // On a phone the list stays, with the bar under it.
  if (list.length > 1) shell.classList.remove('detail-open')
  renderList().then(() => focus && listBox?.querySelectorAll('.row')[ui.rows.findIndex((r) => same(r, focus))]?.focus({ preventScroll: true }))
  renderDetail()
}

/** Back to one item (Escape): the one last clicked, if it's still selected. */
function toOne() {
  const one = ui.picked.find((p) => same(p, ui.anchor)) ?? ui.picked[0]
  pick([one], one)
}

/** Why the selection can't be merged into one item, if it can't. */
function mergeOff(refs) {
  const rows = refs.map(rowOf).filter(Boolean)
  const seen = rows.find((r) => !r.writable)
  if (seen) return t('You can only view {vault}, so its items can’t be merged.', { vault: vaultName({ name: seen.vault_name }) })
  return new Set(rows.map((r) => r.kind)).size > 1 ? t('Only items of the same type can be merged.') : ''
}

/** *Move to vault…*, *Merge…* and *Delete* for the selection; none for items you can only view. */
function manyActions() {
  const refs = ui.picked
  const off = !refs.some((p) => rowOf(p)?.writable)
  const why = mergeOff(refs)
  // The merged item is the one selected, unless something else was picked meanwhile.
  const merged = (keep) => refs.some((r) => ui.picked.some((p) => same(p, r))) && Object.assign(ui, { picked: [], selected: keep, anchor: keep })
  return [
    el(
      'div',
      { class: 'actions' },
      el('button', { type: 'button', class: 'primary', disabled: off, onclick: () => moveMany(refs) }, icon('folder-input'), t('Move to vault…')),
      el('button', { type: 'button', disabled: !!why || new Set(refs.map((r) => r.id)).size < 2, title: why || null, onclick: () => mergeSheet(refs, merged) }, icon('merge'), t('Merge…')),
      el('button', { type: 'button', class: 'danger', disabled: off, onclick: () => trashMany(refs) }, icon('trash-2'), t('Delete')),
    ),
    why && el('p', { class: 'note merge-off' }, why),
  ]
}

/** On a phone, where list and item are one page at a time: how many are selected, and what can be done to them. */
function renderManyBar() {
  manyBar.hidden = !many()
  if (many()) manyBar.replaceChildren(el('span', {}, t('{n} items selected', { n: ui.picked.length })), ...manyActions().filter(Boolean))
}

const failure = (r) => explain(r instanceof Error ? r : { name: r?.name, message: r?.message })

/** Delete the selection: all to Recently Deleted at once, with one undo that brings them all back. */
async function trashMany(refs) {
  let r
  try {
    r = await ask('trashItems', { items: refs, trashed: true })
  } catch (e) {
    return shell?.isConnected && say(explain(e))
  }
  // Locked meanwhile: nothing to say on the lock page.
  if (!shell?.isConnected) return
  const done = refs.filter((_, i) => !r[i])
  const bad = r.find(Boolean)
  // The ones that stayed stay selected, to try again.
  const left = refs.filter((_, i) => r[i])
  Object.assign(ui, left.length > 1 ? { picked: left, selected: null } : { picked: [], selected: left[0] ?? null })
  refresh()
  const text = [done.length && t('Moved {n} items to Recently Deleted', { n: done.length }), bad && t("{n} items couldn't be deleted: {error}", { n: refs.length - done.length, error: failure(bad) })].filter(Boolean).join('. ')
  const undo = () =>
    ask('trashItems', { items: done, trashed: false }).then(
      (r) => (refresh(), r.some(Boolean) && say(failure(r.find(Boolean)))),
      (e) => say(explain(e)),
    )
  toast(text, done.length ? { label: t('Undo'), run: undo } : undefined)
}

/** *Move to vault…* for the selection: every vault you can write to, in any account. */
function moveMany(refs) {
  const targets = writableVaults()
  const several = new Set(targets.map((v) => v.key)).size > 1
  const d = sheet(
    t('Move to vault'),
    el('p', { class: 'note' }, targets.length ? t('Move {n} items to:', { n: refs.length }) : t("There's no vault you can move them to.")),
    el(
      'div',
      { class: 'stack targets' },
      targets.map((v) => el('button', { type: 'button', class: 'target', onclick: () => (d.close(), moveBatch(refs, v)) }, icon('folder'), el('span', {}, vaultName(v), several && el('span', { class: 'note' }, v.account)))),
    ),
    el('div', { class: 'actions' }, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))),
  )
}

let moving = false // a batch move running: one at a time
/** Several items moved to `v` at once (`moveItems`: a few requests however many there are, each one's attachments
 *  re-encrypted for it), with progress by step. Ones already there are skipped, and ones that fail are listed at the
 *  end while the rest stay moved. Closing leaves it running, and a toast says how it went. */
async function moveBatch(refs, v) {
  if (moving) return say(t('Still moving the last items'))
  const name = vaultName(v)
  let skipped = 0
  const failed = []
  const work = []
  for (const p of refs) {
    if (p.key === v.key && p.vault === v.id) skipped++
    else if (!rowOf(p)?.writable) failed.push(t('{title}: you can only view its vault.', { title: titleOf(p) }))
    else work.push(p)
  }
  const n = work.length
  const status = el('p', { role: 'status' }, t('Checking {n} items…', { n }))
  const bar = el('progress', {})
  const list = el('ul', { class: 'failures' })
  const close = el('button', { type: 'button', onclick: () => d.close() }, t('Close'))
  const d = sheet(t('Move to vault'), status, bar, list, el('div', { class: 'actions' }, close))
  let closed = false
  d.addEventListener('close', () => (closed = true))
  const step = (s) => {
    if (s.step === 'files') {
      status.textContent = t('Re-encrypting attachments for {name} ({done} of {total})…', { name, done: s.done + 1, total: s.total })
      bar.max = s.total
      bar.value = s.done
    } else {
      status.textContent = s.step === 'copying' ? t('Copying {n} items to {name}…', { n, name }) : s.step === 'removing' ? t('Removing them from where they were…') : t('Checking {n} items…', { n })
      bar.removeAttribute('value')
    }
  }
  moving = true
  let results = []
  try {
    if (n) results = await ask('moveItems', { items: work, toKey: v.key, toVault: v.id, progress: step })
  } catch (e) {
    results = work.map(() => e)
  } finally {
    moving = false
  }
  // Locked meanwhile: the lock took the page. The web app keeps no record of a move cut short, so an item copied before
  // the lock stays in both vaults.
  if (!shell?.isConnected) return
  let moved = 0
  work.forEach((p, i) => (results[i]?.id ? moved++ : failed.push(t('{title}: {error}', { title: titleOf(p), error: failure(results[i]) }))))
  // Only these leave the selection: Close leaves the move running, so something else may be selected by now.
  const gone = (p) => refs.some((r) => same(r, p))
  const left = ui.picked.filter((p) => !gone(p))
  Object.assign(ui, left.length > 1 ? { picked: left } : { picked: [], selected: left[0] ?? (gone(ui.selected) ? null : ui.selected) })
  refresh()
  if (closed) {
    const text = [moved && t('Moved {n} items to {name}', { n: moved, name }), failed.length && t("{n} items couldn't be moved to {name}: {failures}", { n: failed.length, name, failures: failed.join('; ') })].filter(Boolean).join('. ')
    return text && toast(text)
  }
  bar.max = bar.value = 1
  // Whole sentences, one after another.
  status.textContent = [
    !moved && !failed.length ? t('They were all in {name} already.', { name }) : t('Moved {n} items to {name}.', { n: moved, name }),
    skipped && (moved || failed.length) && t('{n} items were already there.', { n: skipped }),
    failed.length && t("{n} items couldn't be moved:", { n: failed.length }),
  ]
    .filter(Boolean)
    .join(' ')
  list.replaceChildren(...failed.map((f) => el('li', { class: 'error' }, f)))
  close.textContent = t('Done')
  close.classList.add('primary')
  close.focus()
}

/** One item moved to `v` (a drag), and still selected where it went. */
async function moveOne(s, v) {
  try {
    const id = await ask('moveItem', { ...s, toKey: v.key, toVault: v.id })
    if (!shell?.isConnected) return
    if (same(ui.selected, s)) ui.selected = ui.anchor = { key: v.key, vault: v.id, id }
    refresh()
    say(t('Moved to {vault}.', { vault: vaultName(v) }))
  } catch (x) {
    if (!shell?.isConnected) return
    say(explain(x))
    // An account's session ended (this one's or the other's): Settings and the list learn which.
    if (/signed_out/.test(x?.name)) route()
    else refresh()
  }
}

// ---------- Dragging items onto a vault ----------

let dragged = null // the items a drag from the list carries
/** A row dragged onto a vault in the sidebar moves there, with the rest of the selection when it's one of them. The
 *  browser starts a drag only once the pointer has moved a few pixels, so clicks select and open as before. */
function dragStart(e, r) {
  const refs = many() && ui.picked.some((p) => same(p, r)) ? ui.picked : [refOf(r)]
  // Only with the sidebar on screen to drop them on, and not items you can only view.
  if (!matchMedia('(min-width: 1100px)').matches || !refs.some((p) => rowOf(p)?.writable)) return e.preventDefault()
  dragged = refs
  e.dataTransfer.effectAllowed = 'move'
  // Firefox starts a drag only with some data; this type is the list's own, so no field or other page takes it.
  e.dataTransfer.setData('application/x-plaintext-items', String(refs.length))
  // Under the pointer: the item's title, or how many.
  const chip = el('div', { class: 'drag-chip' }, refs.length > 1 ? t('{n} items', { n: refs.length }) : r.title || t('Untitled'))
  document.body.append(chip)
  e.dataTransfer.setDragImage(chip, 12, 12)
  setTimeout(() => chip.remove())
}

function dragEnd() {
  dragged = null
  side?.querySelectorAll('.drop').forEach((x) => x.classList.remove('drop'))
}

/** A sidebar vault's side of a drag: only one you can write to takes the items, and not one they're all in already;
 *  the one under the pointer lights up. */
function dropOn(a, v) {
  const takes = () => dragged && v.writable && !dragged.every((p) => p.key === a.key && p.vault === v.id)
  return {
    ondragover: (e) => {
      if (!takes()) return
      e.preventDefault()
      e.dataTransfer.dropEffect = 'move'
      e.currentTarget.classList.add('drop')
    },
    // Not when the pointer only passes onto the vault's own name or icon.
    ondragleave: (e) => e.currentTarget.contains(e.relatedTarget) || e.currentTarget.classList.remove('drop'),
    ondrop: (e) => {
      e.preventDefault()
      const refs = takes() && dragged
      dragEnd()
      if (!refs) return
      // An editor open on one of them would save to where it was.
      if (ui.editing && refs.some((p) => same(p, ui.editing))) {
        if (!confirmLeave()) return
        ui.editing = null
        renderDetail()
      }
      const to = { ...v, key: a.key, account: t('{name} on {server}', { name: a.username, server: hostOf(a.server) }) }
      if (refs.length === 1) moveOne(refs[0], to)
      else moveBatch(refs, to)
    },
  }
}

// ---------- Swipes (UI.md "Home") ----------

/** On a touch screen, a finger across a row past a third of it: toward the end of the line (rightward in left-to-right
 *  languages, from the row's leading edge) copies the password, toward its start opens the row's actions. A swipe that's
 *  mostly up or down scrolls, and a shorter one springs back. */
function swipes(row, r) {
  let start = null
  const reset = () => {
    start = null
    row.style.translate = ''
    row.classList.remove('swiping')
  }
  row.addEventListener('pointerdown', (e) => {
    if (e.pointerType === 'touch') start = { x: e.clientX, y: e.clientY, id: e.pointerId }
  })
  row.addEventListener('pointermove', (e) => {
    if (start?.id !== e.pointerId) return
    const [dx, dy] = [e.clientX - start.x, e.clientY - start.y]
    // Which way it goes is told only after 10 px: a finger's first few moves wander.
    if (!start.across) {
      if (Math.hypot(dx, dy) < 10) return
      if (Math.abs(dy) > Math.abs(dx)) return reset()
      start.across = true
    }
    row.classList.add('swiping')
    row.style.translate = `${dx}px`
  })
  row.addEventListener('pointercancel', reset)
  row.addEventListener('pointerup', (e) => {
    if (start?.id !== e.pointerId) return
    const dx = (e.clientX - start.x) * (document.dir === 'rtl' ? -1 : 1)
    reset()
    if (Math.abs(dx) < row.offsetWidth / 3) return
    // Not the click that may follow: it would open the row.
    row.dataset.swiped = '1'
    setTimeout(() => delete row.dataset.swiped, 400)
    if (dx > 0) return r.has_password && copySecret(r, 'password')
    if (r.writable) swipeActions(r)
  })
}

/** A row's actions after a swipe: Favorite, Archive and Delete, or Restore in Recently Deleted. */
function swipeActions(r) {
  const s = refOf(r)
  const go = (f) => () => (d.close(), f())
  const act = (label, ico, run, cls = '') => el('button', { type: 'button', class: `target ${cls}`, onclick: go(run) }, icon(ico), el('span', {}, label))
  const d = sheet(
    r.title || t('Untitled'),
    el(
      'div',
      { class: 'stack targets' },
      ui.which === 'deleted'
        ? act(t('Restore'), 'archive-restore', () => ask('setTrashed', { ...s, trashed: false }).then(refresh, (e) => say(explain(e))))
        : [
            act(r.favorite ? t('Unfavorite') : t('Favorite'), 'star', () => setFlags(s, { favorite: !r.favorite })),
            act(ui.which === 'archive' ? t('Unarchive') : t('Archive'), 'archive', () => setFlags(s, { archived: ui.which !== 'archive' })),
            act(t('Delete'), 'trash-2', () => trash(s), 'danger'),
          ],
    ),
    el('div', { class: 'actions' }, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))),
  )
}

let otpTimer
let drawn // the item the detail shows with its related ones, as JSON, so a sync can tell whether it changed
async function renderDetail() {
  clearInterval(otpTimer)
  if (!detail) return
  if (ui.which === 'agents') return detail.replaceChildren(agentsPage())
  if (ui.which === 'settings') {
    detail.replaceChildren(ui.account ? accountPage(ui.account) : settingsPage())
    return renderPlans()
  }
  if (ui.which === 'inbox') return detail.replaceChildren(inboxPage())
  if (ui.which === 'sharing') return detail.replaceChildren(sharingPage())
  if (ui.which === 'people') return detail.replaceChildren(peoplePage())
  if (ui.which === 'watchtower' && !ui.editing) return renderWatch()
  if (ui.editing) return detail.replaceChildren(editor(ui.editing))
  if (many()) return detail.replaceChildren(el('div', { class: 'empty many' }, el('span', { class: 'tile' }, icon('layers')), el('h2', {}, t('{n} items selected', { n: ui.picked.length })), el('p', { class: 'muted' }, MAC ? t('⌘+click adds or removes an item, and Shift+click selects a range. Escape goes back to one.') : t('Ctrl+click adds or removes an item, and Shift+click selects a range. Escape goes back to one.')), manyActions()))
  if (!ui.selected) {
    // Nothing to show: on a narrow window the list comes back, never an empty pane without a way back to it. Side by
    // side, the list selects one; a search that found nothing says so here.
    shell?.classList.remove('detail-open')
    return detail.replaceChildren(ui.query && !ui.rows.length && !page() ? searchMiss() : '')
  }
  const s = ui.selected
  let it, inVault, writable, watched, saves, keys, related
  try {
    // The item, its History and its passkeys as of one moment: no sync in between.
    ;[{ item: it, vault_name: inVault, writable, history: saves, passkeys: keys, related }, watched] = await Promise.all([ask('item', { ...s, page: true }), ask('watchtower').catch(() => ({ list: [], duplicates: [], reused: [] }))])
  } catch {
    if (ui.selected !== s) return
    ui.selected = null
    // Gone (deleted for good on another device): side by side, the list selects another.
    return sideBySide() && !page() ? renderList() : renderDetail()
  }
  // Another item was picked (or an editor opened) while this one loaded: never show, or act on, a stale one.
  if (!detail || ui.selected !== s || ui.editing || page()) return
  const trashed = it.trashed > 0 && it.archived
  // An earlier version open (UI.md "Item detail" → History), found again by when it was saved: a sync may have moved it.
  const at = ui.version?.s === s ? (it.history ?? []).findIndex((v) => v.updated === ui.version.updated) : -1
  drawn = JSON.stringify([it, related])
  if (at >= 0) return renderVersion(s, it, at, writable && !trashed)
  ui.version = ui.versionItem = null
  const act = (label, ico, run, cls = '') => el('button', { type: 'button', class: cls, onclick: run }, icon(ico), label)
  const flags = (want) => setFlags(s, want)
  const share = act(t('Share'), 'share-2', () => shareItem(s, it))
  // In the web app's own address, which opens in any browser; the extension's pages open in no one else's, so it's the apps'.
  const copyLink = act(t('Copy item link'), 'link', async () => {
    const l = itemLink(EXTENSION ? undefined : location.origin + location.pathname, s.vault, s.id)
    if (!(await copyToKeep(l).then(() => true, () => false))) return void prompt(t('Couldn’t copy. Select the text and copy it yourself.'), l)
    say(t('Link copied. It opens this item only for people who already have its vault.'))
  })
  // Its fields, never what's in them, to change and save: in its own vault when it can be, else where new items go.
  const intoVault = writable ? s : newItemVault()
  const asTemplate = !trashed && intoVault && act(t('Save as template'), 'layout-template', () => templateSheet({ key: intoVault.key, vault: intoVault.vault ?? intoVault.id, template: JSON.parse(templateFromItem(JSON.stringify(it))), fresh: true }))
  const actions = !writable
    ? [share, !trashed && copyLink, asTemplate, el('p', { class: 'note' }, t('You can only view this vault.'))]
    : trashed
      ? [act(t('Restore'), 'archive-restore', () => ask('setTrashed', { ...s, trashed: false }).then(refresh, (e) => say(explain(e)))), act(t('Delete for good'), 'trash-2', () => purge(s, it), 'danger')]
      : [
          act(t('Edit'), 'pen-line', () => editLatest(s)),
          act(it.favorite ? t('Unfavorite') : t('Favorite'), 'star', () => flags({ favorite: !it.favorite })),
          act(it.archived ? t('Unarchive') : t('Archive'), 'archive', () => flags({ archived: !it.archived })),
          share,
          copyLink,
          act(t('Move'), 'folder-input', () => moveDialog(s, it)),
          asTemplate,
          act(t('Delete'), 'trash-2', () => trash(s), 'danger'),
        ]
  const fields = itemFields(it)
  fields.push(relatedList(s, related, writable && !trashed))
  fields.push(attachments(s, it, writable && !trashed))
  fields.push(passkeyList(s, keys, writable && !trashed))
  if (it.password_history?.length)
    fields.push(el('details', { class: 'history' }, el('summary', {}, t('Password history ({count})', { count: it.password_history.length })), it.password_history.map((p) => secretRow(date(p.changed), p.password))))
  if (it.history?.length) fields.push(historyList(s, saves))
  detail.replaceChildren(
    el(
      'article',
      { class: 'item' },
      el('header', { class: 'item-head' }, iconButton('arrow-left', t('Back to the list'), back, 'icon-btn only-narrow'), monogram(it.title, tileOf(it)), el('div', {}, el('h2', {}, it.title || t('Untitled')), el('p', { class: 'muted' }, `${vaultName({ name: inVault })} · ${kindName(it.kind)}`))),
      trashed && el('p', { class: 'note' }, t('Deleted {date}. It’s deleted for good 30 days after that.', { date: date(it.trashed) })),
      el('div', { class: 'item-actions' }, actions),
      watchNotes(s, writable, watched, !it.archived && ui.breached?.find((b) => b.vault === s.vault && b.id === s.id && b.updated === it.updated), it.title),
      fields,
      el('p', { class: 'note dates' }, it.created ? t('Created {date}', { date: date(it.created) }) : '', it.updated ? ` · ${t('Updated {date}', { date: date(it.updated) })}` : ''),
    ),
  )
}

/** What an item's tile goes by, for `monogram`. */
const tileOf = ({ title, urls, kind, sections }) => ({ title, urls, kind, sections })

/** An item's fields as rows to read and copy, for the item and for an earlier version of it. */
function itemFields(it) {
  const fields = []
  const ticks = [] // the one-time codes' rows, all redrawn by one timer
  if (it.username) fields.push(valueRow('Username', it.username))
  if (it.password) fields.push(secretRow('Password', it.password))
  if (it.totp) fields.push(otpRow('One-time code', it.totp, ticks))
  for (const u of it.urls ?? []) fields.push(urlRow(u))
  for (const sec of shownSections(it)) {
    const rows = sec.fields.filter((f) => f.value).map((f) => (f.type === 'otp' ? otpRow(f.label || 'One-time code', f.value, ticks) : SECRET.has(f.type) ? secretRow(f.label, f.value, f.type === 'ssh_key') : f.type === 'url' ? urlRow(f.value, f.label) : f.type === 'location' ? locationRow(f.label, f.value) : valueRow(f.label, dateText(f.type, f.value))))
    if (rows.length) fields.push(el('div', { class: 'section' }, sec.title && el('h3', {}, t(sec.title)), rows))
  }
  fields.push(wifiQr(it), sshKeyRows(it))
  if (it.notes)
    fields.push(
      it.conceal_notes
        ? secretRow('Notes', it.notes, true, notesView)
        : el('div', { class: 'field-view' }, el('span', { class: 'label' }, t('Notes')), el('div', { class: 'value-row' }, notesView(it.notes), iconButton('copy', t('Copy {label}', { label: lower('Notes') }), () => copy(it.notes)))),
    )
  if (it.tags?.length) fields.push(el('div', { class: 'field-view' }, el('span', { class: 'label' }, t('Tags')), el('p', { class: 'tags' }, it.tags.map((t) => el('span', { class: 'tag' }, t)))))
  // Two views drawn at once (a refresh while one loads) keep one timer, never a stray one that outlives its view.
  clearInterval(otpTimer)
  if (ticks.length) otpTimer = setInterval(() => ticks.forEach((f) => f()), 1000)
  return fields
}

/** Notes with their Markdown shown, as the core reads it (`notesBlocks`, DESIGN "Notes"): only text in elements made
 *  here, never HTML, since anyone who can write to the vault wrote them. A link's address is always in the text. */
function notesView(notes) {
  const span = (s) => {
    let n = s.text
    if (s.code) n = el('code', {}, n)
    if (s.italic) n = el('em', {}, n)
    if (s.bold) n = el('strong', {}, n)
    return s.link ? el('a', { href: s.link, target: s.link.startsWith('mailto:') ? null : '_blank', rel: 'noopener noreferrer' }, n) : n
  }
  const box = el('div', { class: 'notes' })
  let list = null
  for (const b of JSON.parse(notesBlocks(notes))) {
    const kids = b.spans.map(span)
    if (b.kind === 'item') {
      if (!list) box.append((list = el('div', { role: 'list' })))
      list.append(el('div', { role: 'listitem', class: `depth-${b.level}` }, el('span', { class: 'marker' }, `${b.marker} `), kids))
      continue
    }
    list = null
    box.append(b.kind === 'heading' ? el('div', { role: 'heading', 'aria-level': String(Math.min(b.level + 2, 6)), class: `size-${Math.min(b.level, 3)}` }, kids) : el(b.kind === 'code' ? 'pre' : 'p', {}, kids))
  }
  return box
}

/** What an item's private key gives beyond its fields (DESIGN "SSH keys"): the public key and fingerprint where the item
 *  has none, and the key as a file. */
function sshKeyRows(it) {
  const key = JSON.parse(sshShown(JSON.stringify(it)) ?? 'null')
  if (!key) return null
  const save = async () => {
    if (!(await ask2(t('Save the private key as a file?'), t('The file has no passphrase, so anyone who opens it can use the key. The copy in Plaintext stays encrypted.'), t('Save file')))) return
    if (detail) saveFile(key.file, sshFile(JSON.stringify(it)))
  }
  return el(
    'div',
    { class: 'section' },
    key.public && valueRow('Public key', key.public),
    key.fingerprint && valueRow('Fingerprint', key.fingerprint),
    el('div', { class: 'field-view' }, el('button', { type: 'button', class: 'save-key', onclick: save }, icon('download'), t('Save private key…'))),
  )
}

/** A Wi-Fi item's code for a phone's camera (DESIGN "Wi-Fi codes"): it holds the password, so it's drawn only on a
 *  press, as a password shows, and goes with the item's page. */
function wifiQr(it) {
  const wifi = JSON.parse(wifiCode(JSON.stringify(it)) ?? 'null')
  if (!wifi) return null
  if (!wifi.text) return el('p', { class: 'note' }, t("Networks that sign each person in (WPA Enterprise) can't be joined with a QR code."))
  const code = el('div', { class: 'wifi-code' })
  const button = el('button', {
    type: 'button',
    'aria-expanded': 'false',
    onclick: () => {
      const show = !code.firstChild
      code.replaceChildren(...(show ? [qr(wifi.text, t('Wi-Fi QR code')), el('p', { class: 'note' }, t("Scan it with a phone's camera to join the network. Anyone who can see it can join too."))] : []))
      button.replaceChildren(icon('qr-code'), show ? t('Hide QR code') : t('Show QR code'))
      button.setAttribute('aria-expanded', String(show))
    },
  }, icon('qr-code'), t('Show QR code'))
  return el('div', { class: 'field-view' }, button, code)
}

/** One line of an item's History in this language: the core's template (`history`), its value put in; a built-in
 *  field's label (`{what}`) translated as the item shows it. */
const changeText = ([tpl, name, v]) => (name ? t(tpl, { [name]: name === 'n' ? Number(v) : name === 'what' ? t(v) : v }) : t(tpl))

/** History (UI.md "Item detail"): one row per save, newest first, saying what it changed; each earlier one opens
 *  read-only in the item's place. */
function historyList(s, saves) {
  const rows = saves.map((h) => {
    const what = h.changes.map(changeText).join(', ')
    if (h.version == null) return el('li', { class: 'value-row' }, el('span', { class: 'value' }, what), el('span', { class: 'note' }, t('Now · {date}', { date: date(h.updated) })))
    const open = () => {
      ui.version = { s, updated: h.updated }
      renderDetail().then(() => detail?.querySelector('.version-back')?.focus())
    }
    return el('li', {}, el('button', { type: 'button', class: 'value-row history-row', 'data-version': String(h.updated), title: t('Open this version'), onclick: open }, el('span', { class: 'value' }, what), el('span', { class: 'note' }, date(h.updated))))
  })
  return el('div', { class: 'field-view' }, el('span', { class: 'label', id: 'history-label' }, t('History')), el('ul', { class: 'files saves', 'aria-labelledby': 'history-label' }, rows), el('p', { class: 'note' }, t('Plaintext keeps the last 10 versions.')))
}

/** Back from an earlier version to the item, where the row it came from has the keyboard. */
function closeVersion() {
  const at = ui.version?.updated
  ui.version = ui.versionItem = null
  return renderDetail().then(() => detail?.querySelector(`[data-version="${at}"]`)?.focus())
}

/** An earlier version (`index` into the item's `history`) read-only in the item's place, laid out like the item,
 *  with Restore…, which asks first, where the item can be changed. */
async function renderVersion(s, it, index, editable) {
  const at = it.history[index].updated
  const was = JSON.stringify(it)
  let v = null
  try {
    v = await ask('version', { ...s, updated: at })
  } catch {}
  if (!detail || ui.selected !== s || ui.version?.updated !== at || ui.editing || page()) return
  ui.versionItem = v
  const restore =
    editable &&
    v &&
    el('button', {
      type: 'button',
      class: 'primary',
      onclick: async () => {
        if (!(await ask2(t('Restore the version from {date}', { date: date(at) }), t('The item goes back to how it was then. What it is now stays in its history.'), t('Restore')))) return
        busy(restore, true)
        // Only the item as this showed it: another device's change meanwhile asks to look again.
        ask('restoreVersion', { ...s, index, was }).then(
          () => ((ui.version = ui.versionItem = null), refresh(), say(t('Version restored'))),
          (e) => (busy(restore, false), say(explain(e))),
        )
      },
    }, icon('history'), t('Restore…'))
  detail.replaceChildren(
    el(
      'article',
      { class: 'item' },
      el(
        'header',
        { class: 'item-head' },
        iconButton('arrow-left', t('Back to the item'), closeVersion, 'icon-btn version-back'),
        monogram((v ?? it).title, tileOf(v ?? it)),
        el('div', {}, el('h2', {}, (v ? v.title : it.title) || t('Untitled')), el('p', { class: 'muted' }, t('Version from {date}', { date: date(at) }))),
      ),
      restore && el('div', { class: 'item-actions' }, restore),
      v ? itemFields(v) : el('p', { class: 'note' }, t("This version can't be read.")),
    ),
  )
}

/** A question in a sheet, with Cancel and `label` (`danger`: a red one): resolves to whether it was confirmed. */
function ask2(title, text, label, danger = false) {
  return new Promise((done) => {
    let yes = false
    const go = el('button', { type: 'button', class: danger ? 'danger' : 'primary', onclick: () => ((yes = true), d.close()) }, label)
    const no = el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))
    const d = sheet(title, el('p', {}, text), el('div', { class: 'actions' }, no, go))
    d.addEventListener('close', () => done(yes))
    // What can't be undone isn't one Enter away.
    ;(danger ? no : go).focus()
  })
}

/** The items that belong with this one (UI.md "Item detail"), each opening on a press, and where the item can be changed,
 *  taken off, and more added. */
function relatedList(s, rows, editable) {
  if (!rows.length && !editable) return null
  const set = async (r, on) => {
    try {
      await ask('setRelated', { ...s, others: [r.id], on })
      refresh()
    } catch (e) {
      say(explain(e))
    }
  }
  const items = rows.map((r) => {
    const title = r.title || t('Untitled')
    const open = el('button', { type: 'button', class: 'target', onclick: () => openFrom(r, r.archived ? 'archive' : 'all') }, monogram(r.title, r.brand), el('span', {}, title, el('span', { class: 'note' }, r.subtitle || kindName(r.kind))))
    return el('li', { class: 'value-row' }, open, editable && iconButton('x', t('Remove {name} from related items', { name: title }), () => set(r, false)))
  })
  const add = editable && el('button', { type: 'button', class: 'link add-related', onclick: () => pickRelated(s, rows, (r) => set(r, true)) }, icon('plus'), t('Add related item'))
  return el('div', { class: 'field-view' }, el('span', { class: 'label', id: 'related-label' }, t('Related items')), items.length ? el('ul', { class: 'files related', 'aria-labelledby': 'related-label' }, items) : null, add)
}

/** Pick an item of the same vault to add to the related ones. */
function pickRelated(s, rows, done) {
  const q = el('input', { type: 'search', placeholder: t('Search'), 'aria-label': t('Search'), autocomplete: 'off', spellcheck: 'false' })
  const list = el('div', { class: 'stack targets' })
  const draw = async () => {
    const all = await ask('items', { query: q.value, which: 'all', key: s.key, vault: s.vault })
    if (!d.isConnected) return
    const left = all.filter((r) => r.id !== s.id && !rows.some((x) => x.id === r.id))
    list.replaceChildren(
      ...left.slice(0, 50).map((r) => el('button', { type: 'button', class: 'target', onclick: () => (d.close(), done(r)) }, monogram(r.title, r.brand), el('span', {}, r.title || t('Untitled'), el('span', { class: 'note' }, r.subtitle || kindName(r.kind))))),
    )
    if (!left.length) list.replaceChildren(el('p', { class: 'note' }, q.value ? t('No matches') : t('This vault has no other items to add.')))
  }
  q.oninput = draw
  const d = sheet(t('Add related item'), el('p', { class: 'note' }, t('Pick an item in the same vault. Each will show the other on its page.')), q, list, el('div', { class: 'actions' }, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))))
  q.focus()
  draw()
}

/** The item's passkeys (sites, user names, when made), each with Delete where the item can be changed, and how many an
 *  import couldn't read. */
function passkeyList(s, p, editable) {
  if (!p.passkeys.length && !p.unreadable) return null
  const remove = async (k, b) => {
    if (!(await ask2(t('Delete the passkey for {site}?', { site: k.rp_id }), t("You won't be able to sign in to that site with it on any of your devices. This can't be undone."), t('Delete'), true))) return
    busy(b, true)
    try {
      await ask('removePasskey', { ...s, credentialId: k.credential_id })
      say(t('Passkey deleted'))
      refresh()
    } catch (e) {
      busy(b, false)
      say(explain(e))
    }
  }
  const rows = p.passkeys.map((k) => {
    const sub = [k.user_name, k.created > 0 && t('Created {date}', { date: date(k.created) })].filter(Boolean).join(' · ')
    const off = editable && iconButton('trash-2', t('Delete the passkey for {site}', { site: k.rp_id }), () => remove(k, off))
    return el('li', { class: 'value-row' }, icon('key-round'), el('span', { class: 'value' }, k.rp_id, sub && el('span', { class: 'note' }, ` · ${sub}`)), off)
  })
  return el(
    'div',
    { class: 'field-view' },
    el('span', { class: 'label', id: 'passkeys-label' }, t('Passkeys')),
    rows.length ? el('ul', { class: 'files', 'aria-labelledby': 'passkeys-label' }, rows) : null,
    p.unreadable > 0 && el('p', { class: 'note' }, t("{n} passkeys couldn't be imported.", { n: p.unreadable })),
  )
}

const refresh = () => (renderList(), renderDetail(), renderSide())

/** Favorite or archive (`want`), keeping the other flag as this device has it now: a sync may have changed it since
 *  the item or its row was drawn. */
const setFlags = (s, want) =>
  ask('item', s)
    .then((r) => (r.item.trashed > 0 && r.item.archived ? say(t('This item was deleted on another device.')) : ask('setFlags', { ...s, favorite: !!r.item.favorite, archived: !!r.item.archived, ...want })))
    .then(refresh, (e) => say(explain(e)))

/** What went wrong, as a sentence after another ("Couldn’t attach x. …"): the core's own words are lowercase. */
const sentence = (e) => {
  const m = explain(e)
  // A sentence already ending in its language's mark (。, ।, ؟) gets no full stop, and a Thai one never does.
  return cap(m) + (/[.!?。！？।؟]$/.test(m) || LANG === 'th' ? '' : '.')
}
const fileSize = (n) => (n < 1024 * 1024 ? `${Math.max(1, Math.round(n / 1024))} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`)

/** An item's attachments (UI.md "Item detail"): each can be downloaded, and where the item can be changed,
 *  removed, and more added (up to 64 MB each). */
function attachments(s, it, editable) {
  const files = it.files ?? []
  if (!files.length && !editable) return null
  // Locked (or taken over by another tab) since: nothing from the vault comes out after that, not even a file's name.
  const view = detail
  const gone = () => detail !== view
  /** Redraw, then put the focus back where it was (the whole page is drawn again), unless it has moved on
   *  meanwhile (an upload can take minutes): to the search, say, or another item. */
  const redraw = () => {
    const here = document.activeElement === document.body || detail?.contains(document.activeElement)
    return Promise.all([renderList(), renderDetail(), renderSide()]).then(() => here && !gone() && ui.selected?.id === s.id && detail.querySelector('.add-file')?.focus())
  }
  const download = async (f, b) => {
    busy(b, true)
    try {
      const data = await ask('downloadFile', { ...s, file: f.id })
      if (!gone()) saveFile(f.name, data)
    } catch (e) {
      if (!gone()) say(`${t('Couldn’t download {name}.', { name: f.name })} ${sentence(e)}`)
    } finally {
      busy(b, false)
    }
  }
  const remove = async (f, b) => {
    if (!confirm(t('Remove {name}? It’s taken off this item on all your devices.', { name: f.name }))) return
    busy(b, true)
    try {
      await ask('removeFile', { ...s, file: f.id })
      if (!gone()) redraw()
    } catch (e) {
      busy(b, false)
      if (!gone()) say(`${t('Couldn’t remove {name}.', { name: f.name })} ${sentence(e)}`)
    }
  }
  const rows = files.map((f) => {
    const get = iconButton('download', t('Download {name}', { name: f.name }), () => download(f, get))
    const off = editable && iconButton('x', t('Remove {name}', { name: f.name }), () => remove(f, off))
    return el('li', { class: 'value-row' }, icon('paperclip'), el('span', { class: 'value' }, f.name, el('span', { class: 'note' }, ` · ${fileSize(f.size)}`)), get, off)
  })
  let add = null
  let pick = null
  if (editable) {
    pick = el('input', { type: 'file', hidden: true, 'aria-hidden': 'true', tabindex: '-1' })
    const label = el('span', {}, t('Add attachment'))
    add = el('button', { type: 'button', class: 'link add-file', onclick: () => pick.click() }, icon('paperclip'), label)
    pick.onchange = async () => {
      const file = pick.files[0]
      pick.value = ''
      if (!file) return
      // Checked before reading it, so a huge file never fills memory.
      if (file.size > maxAttachment()) return say(t('{name} is too big: attachments can be up to 64 MB.', { name: file.name }))
      busy(add, true)
      label.textContent = t('Attaching {name}…', { name: file.name })
      try {
        // Something to say when it's attached only on this device: the file filled the account.
        const data = new Uint8Array(await file.arrayBuffer())
        // Locked meanwhile (a slow read): never onto the next unlock's session.
        if (gone()) return
        const only = await ask('attachFile', { ...s, name: file.name, data })
        if (gone()) return
        say(only ? `${t('Attached {name} on this device.', { name: file.name })} ${t(only)}` : t('Attached {name}.', { name: file.name }))
        redraw()
      } catch (e) {
        if (gone()) return
        say(`${t('Couldn’t attach {name}.', { name: file.name })} ${sentence(e)}`)
        redraw()
      }
    }
  }
  return el('div', { class: 'field-view' }, el('span', { class: 'label', id: 'files-label' }, t('Attachments')), files.length ? el('ul', { class: 'files', 'aria-labelledby': 'files-label' }, rows) : null, add, pick)
}

/** Save bytes as a file through the browser's downloads, never shown in the page: a blob URL shares the
 *  app's origin, so a web page opened from one could read everything the app keeps. Its URL is kept as an
 *  export's is (`exported`), until the next download or export, or the lock: Safari on iPhone asks first. */
function saveFile(name, data) {
  dropExport()
  const url = (exported = URL.createObjectURL(new Blob([data], { type: 'application/octet-stream' })))
  const a = el('a', { href: url, download: name, hidden: true })
  document.body.append(a)
  a.click()
  a.remove()
}

/** A field's label (English in the item, or as its owner typed it) in this language, and lowercased inside a sentence
 *  ("Copy username"), except in German, where nouns keep their capital. */
const lower = (label) => lowerWord(t(label))

function valueRow(label, value) {
  return el('div', { class: 'field-view' }, el('span', { class: 'label' }, t(label)), el('div', { class: 'value-row' }, el('span', { class: 'value' }, value), iconButton('copy', t('Copy {label}', { label: lower(label) }), () => copy(value))))
}

/** A location, and its place on a map in a new tab: the button says who gets it before it goes there. */
function locationRow(label, value) {
  const row = valueRow(label, value)
  const link = locationLink(value)
  if (link) row.append(el('a', { href: link, target: '_blank', rel: 'noopener noreferrer', class: 'map-link' }, t('Open on OpenStreetMap')))
  return row
}

/** `view`: what draws the revealed value when it's more than its text (`notesView`). */
function secretRow(label, value, multiline = false, view = null) {
  const v = el(view ? 'div' : 'span', { class: `value${view ? '' : ' mono'}${multiline ? ' multiline' : ''}` }, '••••••••••••')
  let shown = false
  const eye = iconButton('eye', t('Show {label}', { label: lower(label) }), () => {
    shown = !shown
    v.replaceChildren(shown ? (view?.(value) ?? value) : '••••••••••••')
    eye.replaceChildren(icon(shown ? 'eye-off' : 'eye'))
    eye.setAttribute('aria-label', shown ? t('Hide {label}', { label: lower(label) }) : t('Show {label}', { label: lower(label) }))
  })
  return el(
    'div',
    { class: 'field-view' },
    el('span', { class: 'label' }, t(label)),
    el('div', { class: 'value-row' }, v, eye, !multiline && iconButton('keyboard', t('Large type'), () => largeType(value)), iconButton('copy', t('Copy {label}', { label: lower(label) }), () => copy(value))),
  )
}

function urlRow(url, label = /* i18n */ 'Website') {
  const safe = /^https?:\/\//i.test(url)
  return el(
    'div',
    { class: 'field-view' },
    el('span', { class: 'label' }, t(label)),
    el('div', { class: 'value-row' }, safe ? el('a', { href: url, target: '_blank', rel: 'noopener noreferrer', class: 'value' }, url) : el('span', { class: 'value' }, url), iconButton('copy', t('Copy website'), () => copy(url))),
  )
}

/** The current code with its countdown, never its setup. `ticks` gets what redraws it each second. */
function otpRow(label, spec, ticks) {
  const row = (...value) => el('div', { class: 'field-view' }, el('span', { class: 'label' }, t(label)), el('div', { class: 'value-row' }, value))
  if (!totp(spec, 0)) return row(el('span', { class: 'value' }, t('This one-time code setting isn’t valid.')))
  const period = JSON.parse(totp(spec, 0))[1] // at 0 the whole period is left
  const code = el('span', { class: 'value mono otp' })
  const left = el('span', { class: 'note otp-left' })
  const ring = el('span', { class: 'ring', 'aria-hidden': 'true' })
  // The code after this one, in the last 5 seconds (UI.md "Item detail").
  const next = el('span', { class: 'note otp-next' })
  const group = (c) => (c.length < 6 ? c : `${c.slice(0, c.length / 2)} ${c.slice(c.length / 2)}`) // Steam's five characters stay together
  const tick = () => {
    const now = Math.floor(Date.now() / 1000)
    const [c, s] = JSON.parse(totp(spec, now))
    code.textContent = group(c)
    left.textContent = t('{seconds} s', { seconds: s })
    ring.style.setProperty('--left', s / period)
    next.textContent = s <= 5 ? t('Next: {code}', { code: `\u2068${group(JSON.parse(totp(spec, now + s))[0])}\u2069` }) : ''
  }
  tick()
  ticks.push(tick)
  // The code as it is at the click: a tab in the background ticks late.
  return row(code, ring, left, next, iconButton('copy', t('Copy {label}', { label: lower(label) }), () => copy(JSON.parse(totp(spec, Date.now() / 1000))[0])))
}

async function trash(s) {
  try {
    await ask('setTrashed', { ...s, trashed: true })
  } catch (e) {
    return say(explain(e))
  }
  if (same(ui.selected, s)) back()
  refresh()
  toast(t('Moved to Recently Deleted.'), { label: t('Undo'), run: () => ask('setTrashed', { ...s, trashed: false }).then(refresh, (e) => say(explain(e))) })
}

async function purge(s, it) {
  if (!confirm(t('Delete “{title}” for good? This can’t be undone.', { title: it.title || t('Untitled') }))) return
  try {
    await ask('purge', s)
    back()
    refresh()
  } catch (e) {
    say(explain(e))
  }
}

/** Move to another vault, also another account's (UI.md "Item detail"). */
function moveDialog(s, it) {
  const all = writableVaults()
  const targets = all.filter((v) => !(v.key === s.key && v.id === s.vault))
  const several = new Set(all.map((v) => v.key)).size > 1
  const err = el('p', { class: 'error', role: 'alert' })
  const go = async (v, b) => {
    for (const x of d.querySelectorAll('.target')) x.disabled = true
    busy(b, true)
    d.hold(true)
    err.textContent = ''
    try {
      const id = await ask('moveItem', { ...s, toKey: v.key, toVault: v.id })
      d.hold(false)
      d.close()
      ui.selected = { key: v.key, vault: v.id, id }
      refresh()
      say(t('Moved to {vault}.', { vault: vaultName(v) }))
    } catch (x) {
      err.textContent = explain(x)
      // An account's session ended (this one's or the other's): Settings and the list learn which.
      if (/signed_out/.test(x?.name)) (d.hold(false), d.close(), say(explain(x)), route())
      else refresh()
    } finally {
      d.hold(false)
      busy(b, false)
      // Not after an error: it may have been copied already, and another try would copy it again.
      // Closing and opening Move again (with the list as it now is) is the retry.
    }
  }
  const d = sheet(
    t('Move “{title}”', { title: it.title || t('Untitled') }),
    targets.length
      ? el('p', { class: 'note' }, several ? t('Everyone who shares the vault you pick sees it there. In another account’s vault it’s encrypted again for that account.') : t('Everyone who shares the vault you pick sees it there.'))
      : el('p', { class: 'note' }, t('There’s no other vault you can move it to.')),
    el(
      'div',
      { class: 'stack targets' },
      targets.map((v) => {
        const b = el('button', { type: 'button', class: 'target', onclick: () => go(v, b) }, icon('folder'), el('span', {}, vaultName(v), several && el('span', { class: 'note' }, v.account)))
        return b
      }),
    ),
    err,
    el('div', { class: 'actions' }, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))),
  )
}

// ---------- Add and edit ----------

function writableVaults() {
  return (ui.vaults ?? []).flatMap((a) => a.vaults.filter((v) => v.writable).map((v) => ({ ...v, key: a.key, account: t('{name} on {server}', { name: a.username, server: hostOf(a.server) }) })))
}

/** The vault new items go to: the one in view, else the default one. */
function newItemVault() {
  const vs = writableVaults()
  return vs.find((v) => v.key === ui.key && v.id === ui.vault) ?? vs.find((v) => v.default) ?? vs[0]
}

/** A new item, with `title` (a search that found nothing) as its title. */
function newItem(title = '') {
  if (ui.editing && !confirmLeave()) return
  const into = newItemVault()
  if (!into) return say(t('None of your vaults can take new items here.'))
  const it = JSON.parse(itemTemplate('login'))
  it.password = quickPassword()
  it.title = title
  // Its id now, so saving again after a save that was kept here edits it instead of adding another.
  ui.editing = { item: it, key: into.key, vault: into.id, id: newItemId(), fresh: true, dirty: false }
  ui.selected = null
  if (page()) Object.assign(ui, { which: 'all', account: null })
  shell.classList.add('detail-open')
  refresh()
}

/** Edit what this device has now, never a copy drawn before a sync changed it: a save writes every field back. */
function editLatest(sel) {
  return ask('item', sel).then(
    (r) => (ui.selected !== sel || ui.editing ? null : r.writable && !(r.item.trashed > 0 && r.item.archived) ? edit(sel, r.item) : say(t('This item can’t be edited here.'))),
    (e) => say(explain(e)),
  )
}

function edit(s, it) {
  ui.version = ui.versionItem = null
  // `was`: the item as the editor opened it, to tell at Save whether another device changed it meanwhile.
  ui.editing = { item: structuredClone(it), was: JSON.stringify(it), key: s.key, vault: s.vault, id: s.id, fresh: false, dirty: false }
  renderDetail()
}

function confirmLeave() {
  return !ui.editing?.dirty || confirm(t('Discard your changes to this item?'))
}

/** The new item in the editor `e` as `next` instead (JSON), with what every kind has as typed. */
function startAs(e, next, template) {
  const it = e.item
  next = JSON.parse(next)
  for (const k of ['title', 'notes', 'conceal_notes', 'tags']) next[k] = it[k]
  if (['login', 'password'].includes(next.kind)) Object.assign(next, { username: it.username, password: it.password || quickPassword(), urls: it.urls, totp: it.totp })
  Object.assign(e, { item: next, template })
  renderDetail()
}
/** From one of `ownTemplates`. */
const fromTemplate = (e, o) => startAs(e, itemFromTemplate(JSON.stringify(o.t)), o.ref)

/** The editor: built-in fields for the kind, its sections' fields, notes and tags. */
function editor(e) {
  const it = e.item
  // A card's address is in separate fields here, one from before too (DESIGN "Payment cards").
  const partAddress = () => it.kind === 'card' && (it.sections = JSON.parse(splitAddress(it.kind, JSON.stringify(it.sections ?? []))))
  partAddress()
  const dirty = () => (e.dirty = true)
  const form = el('form', { class: 'item editor', oninput: dirty, onsubmit: (ev) => (ev.preventDefault(), save()) })
  // Why the last Save wasn't kept, when the editor came back for it.
  const err = el('p', { class: 'error', role: 'alert' }, e.error ?? '')
  const saveBtn = el('button', { class: 'primary', type: 'submit' }, t('Save'))
  const title = input({ value: it.title, placeholder: t('Title'), 'aria-label': t('Title'), class: 'title-input', oninput: (x) => (it.title = x.target.value) })
  const parts = []
  if (e.fresh) {
    const templates = ownTemplates()
    const vs = writableVaults()
    const several = new Set(vs.map((v) => v.key)).size > 1
    parts.push(
      el(
        'div',
        { class: 'two' },
        field(
          t('Kind'),
          el(
            'select',
            {
              onchange: (x) => {
                const own = templates.find((o) => o.ref === x.target.value)
                own ? fromTemplate(e, own) : startAs(e, itemTemplate(x.target.value))
              },
            },
            [...KINDS].map(([id, name]) => el('option', { value: id, selected: !e.template && id === it.kind }, t(name))),
            // One deleted meanwhile leaves the item as it is, of a kind nothing in the list is.
            (e.template ? !templates.some((o) => o.ref === e.template) : !KINDS.has(it.kind)) && el('option', { value: '', selected: true, hidden: true }, kindName(it.kind)),
            templates.length > 0 && el('optgroup', { label: t('Your templates') }, templates.map((o) => el('option', { value: o.ref, selected: o.ref === e.template }, o.t.name))),
          ),
        ),
        field(
          t('Vault'),
          el(
            'select',
            { onchange: (x) => ([e.key, e.vault] = x.target.value.split(/\|(?=[^|]*$)/)) },
            vs.map((v) => el('option', { value: `${v.key}|${v.id}`, selected: v.key === e.key && v.id === e.vault }, several ? `${vaultName(v)} (${v.account})` : vaultName(v))),
          ),
        ),
      ),
      el('button', { type: 'button', class: 'link', onclick: () => templatesSheet(e) }, icon('layout-template'), t('Your templates')),
    )
  }
  if (e.change) {
    const site = (it.urls ?? []).find((u) => /^https?:\/\//i.test(u))
    parts.push(
      el(
        'div',
        { class: 'change-note', role: 'status' },
        el('p', {}, t('Here’s a new password. It’s already in this item’s password history, so it isn’t lost if you leave. Change it on the website, then save it here.')),
        // A link, not a tab opened for you: a browser blocks a page that opens tabs on its own.
        site && el('a', { href: site, target: '_blank', rel: 'noopener noreferrer' }, t('Open {site}', { site: hostOf(site) }), icon('external-link')),
      ),
    )
  }
  parts.push(field(t('Title'), title))
  const login = it.kind === 'login'
  const itsSite = () => (it.urls ?? []).find((u) => u.trim()) ?? ''
  if (login) {
    const name = input({ value: it.username ?? '', autocomplete: 'off', oninput: (x) => (it.username = x.target.value) })
    const wand = iconButton('wand-sparkles', t('Generate a username'), async () => {
      const v = await generator('username', itsSite())
      if (v == null || !name.isConnected) return
      name.value = it.username = v
      dirty()
    })
    parts.push(field(t('Username'), el('div', { class: 'inline' }, name, wand)))
  }
  if (login || it.kind === 'password' || it.password) {
    const pw = passwordField({ scope: 'item', site: itsSite, value: it.password ?? '', autocomplete: 'new-password', onInput: (v) => (it.password = v) })
    pw.box.querySelector('.pw-row').append(iconButton('refresh-cw', t('New password'), () => (pw.set(quickPassword()), generatedUsed(it.password, false, itsSite()), dirty())))
    parts.push(field(t('Password'), pw.box))
  }
  if (login || it.urls?.length) {
    it.urls = it.urls?.length ? it.urls : ['']
    const list = el('div', { class: 'stack' })
    const drawUrls = () =>
      list.replaceChildren(
        ...it.urls.map((u, i) => el('div', { class: 'inline' }, input({ type: 'url', value: u, placeholder: 'https://example.com', 'aria-label': t('Website {number}', { number: i + 1 }), oninput: (x) => (it.urls[i] = x.target.value) }), it.urls.length > 1 && iconButton('x', t('Remove this website'), () => (it.urls.splice(i, 1), dirty(), drawUrls())))),
        el('button', { type: 'button', class: 'link', onclick: () => (it.urls.push(''), drawUrls()) }, icon('plus'), t('Add a website')),
      )
    drawUrls()
    parts.push(el('div', { class: 'field' }, el('span', { class: 'label' }, t('Websites')), list))
    parts.push(
      el(
        'div',
        { class: 'field' },
        el('label', { class: 'check' }, el('input', { type: 'checkbox', 'aria-describedby': 'exact-note', checked: !!it.exact_host, onchange: (x) => (it.exact_host = x.target.checked) }), t('Fill only on this subdomain')),
        el('p', { class: 'note', id: 'exact-note' }, t('A login for app.example.com fills there and on anything under it, like www.app.example.com, but not on example.com.')),
      ),
    )
  }
  if (login || it.totp) {
    const otp = input({ class: 'mono', value: it.totp ?? '', placeholder: t('otpauth:// link or secret'), oninput: (x) => (it.totp = x.target.value) })
    const scan = async () => {
      // A pasted secret counts; the camera stops only on a setup link, not on any QR that happens to read as base32.
      const valid = (x) => totp(x.trim(), 0) != null
      const text = await scanCode({ title: t('Add a one-time code'), note: t('Scan the QR code the website shows when you turn on two-factor authentication.'), placeholder: 'otpauth://totp/…', ok: (x) => /^otpauth:\/\/totp\//i.test(x.trim()) && valid(x), none: t("That isn't a one-time code setup.") })
      if (text == null || !otp.isConnected) return
      if (!valid(text)) return toast(t("That isn't a one-time code setup."))
      otp.value = it.totp = text.trim()
      dirty()
    }
    parts.push(field(t('One-time code'), el('div', { class: 'inline' }, otp, iconButton('scan-line', t('Scan QR code'), scan)), t('Paste the otpauth:// link or the secret the site shows when you turn on two-factor sign-in.')))
  }
  const sections = el('div', { class: 'stack' })
  const drawSections = () => sections.replaceChildren(...(it.sections ?? []).map((sec, si) => sectionEditor(it, sec, si, drawSections, dirty)))
  drawSections()
  parts.push(sections)
  const addType = el('select', { 'aria-label': t('Type of the new field') }, FIELD_TYPES.map(([v, l]) => el('option', { value: v }, t(l))))
  parts.push(
    el(
      'div',
      { class: 'inline add-field' },
      addType,
      el(
        'button',
        {
          type: 'button',
          onclick: () => {
            it.sections ||= []
            if (!it.sections.length) it.sections.push({ fields: [] })
            it.sections.at(-1).fields.push({ label: FIELD_TYPES.find(([v]) => v === addType.value)[1], type: addType.value, value: '' })
            partAddress()
            dirty()
            drawSections()
            // An address's street, or else its name, picked to type over.
            if (addType.value === 'address' && it.kind === 'card') return [...sections.querySelectorAll('.section-edit')].at(-1).querySelector('.field-edit > .inline input').focus()
            const name = [...sections.querySelectorAll('.label-input')].at(-1)
            name.focus()
            name.select()
          },
        },
        icon('plus'),
        t('Add field'),
      ),
      el(
        'button',
        {
          type: 'button',
          onclick: () => {
            // With a field to start, as the Apple apps add one (a section with neither isn't kept), named as Add field names it.
            ;(it.sections ||= []).push({ title: '', fields: [{ label: FIELD_TYPES[0][1], type: 'text', value: '' }] })
            dirty()
            drawSections()
            sections.querySelector('.section-edit:last-of-type legend input')?.focus()
          },
        },
        icon('plus'),
        t('Add section'),
      ),
    ),
  )
  parts.push(field(t('Notes'), el('textarea', { rows: 5, oninput: (x) => (it.notes = x.target.value) }, it.notes ?? '')))
  parts.push(el('label', { class: 'check' }, el('input', { type: 'checkbox', checked: !!it.conceal_notes, onchange: (x) => (it.conceal_notes = x.target.checked) }), t('Hide notes until revealed')))
  parts.push(tagsField(t('Tags'), { value: (it.tags ?? []).join(', '), placeholder: t('work, family') }, (x) => (it.tags = x.split(',')), t('Separate tags with commas.'))[0])

  /** `behind`: saved over another device's change after all while another editor is open, which stays. */
  async function save(behind = false) {
    it.urls = (it.urls ?? []).filter((u) => u.trim())
    const at = { key: e.key, vault: e.vault, id: e.id } // where this save went, should the picker change meanwhile
    // Saved on this device first (no request: milliseconds), so the editor closes at once and the list and the item
    // show the change; the server gets it in the background (`pushVault`), which never holds the page or the next
    // action up. Over a slow link the old Save waited a pull and a push (DESIGN "Saving an item").
    // `was`: the core refuses it if a sync changed the item under the editor. A copy: the form goes now, and what it
    // held is what's saved, even if the save waits its turn behind a sync.
    const saved = ask('putItem', { ...at, fresh: e.fresh, item: structuredClone(it), was: e.fresh ? null : e.was, here: true })
    savesPending++
    if (!behind) {
      ui.editing = null
      ui.selected = at
      e.error = null
      form.remove()
      // Queued after the save, so they read it; the item first, which takes the editor's place.
      renderDetail()
      renderList()
      renderSide()
    }
    try {
      await saved
    } catch (x) {
      savesPending--
      if (!shell?.isConnected) return say(explain(x))
      // A save writes every field, so the other device's change would survive only in the item's history. Asked even
      // with another editor open meanwhile, which stays.
      if (x.name === 'changed' && confirm(t('This item was changed on another device while you were editing it. Save your version over that change? It stays in the item’s history.'))) {
        e.was = x.was
        return save(!!ui.editing)
      }
      // Another editor opened meanwhile stays, and why this save wasn't kept is said.
      if (ui.editing) return x.name === 'changed' || say(explain(x))
      // Not kept here (a vault this device knows is read-only, a change from another device kept): the editor again,
      // with what was typed, back on the list if a page (Settings, the Inbox…) opened meanwhile, where it can't show.
      ui.editing = e
      ui.selected = e.fresh ? null : at
      e.error = x.name === 'changed' ? '' : explain(x)
      if (page()) Object.assign(ui, { which: 'all', account: null }), renderSide(), renderList()
      // On a phone too, where Back or a page took the item off the screen meanwhile.
      shell.classList.add('detail-open')
      return renderDetail()
    }
    // Pending until the push is done too: a tab closed before it would leave the change in this browser only.
    ask('pushVault', at)
      .then(
        () => shell?.isConnected && (renderSide(), renderList()),
        // Offline it waits for the next sync without a word; a refusal (out of storage, a vault now read-only) is said.
        (x) => shell?.isConnected && say(explain(x)),
      )
      .finally(() => savesPending--)
  }
  const cancel = () => {
    if (!confirmLeave()) return
    ui.editing = null
    if (e.fresh) back()
    else renderDetail()
  }
  form.append(
    el('header', { class: 'item-head' }, el('h2', {}, e.fresh ? t('New item') : it.title ? t('Edit {title}', { title: it.title }) : t('Edit item'))),
    ...parts,
    el('div', { class: 'editor-foot' }, err, el('div', { class: 'actions' }, saveBtn, el('button', { type: 'button', onclick: cancel }, t('Cancel')))),
  )
  queueMicrotask(() => title.focus())
  return form
}

const FIELD_TYPES = [
  ['text', /* i18n */ 'Text'],
  ['concealed', /* i18n */ 'Password'],
  ['email', /* i18n */ 'Email'],
  ['url', /* i18n */ 'URL'],
  ['phone', /* i18n */ 'Phone'],
  ['date', /* i18n */ 'Date'],
  ['month_year', /* i18n */ 'Month and year'],
  ['address', /* i18n */ 'Address'],
  ['location', /* i18n */ 'Location'],
  ['otp', /* i18n */ 'One-time code'],
  ['sign_in', /* i18n */ 'Sign in with'],
  ['ssh_key', /* i18n */ 'SSH key'],
]

/** *Use my current location* under a location's field `f`, whose box is `box`, and what Nearby needs of it. */
function locationTools(f, box) {
  const note = el('p', { class: 'note', role: 'status' })
  const say = () => (note.textContent = !f.value ? '' : locationPlaced(f.value) ? t('Nearby shows this item when you’re within a kilometer of here.') : t('An address alone doesn’t show in Nearby. Use your current location, or paste coordinates or a link from a maps app.'))
  const here = el('button', {
    type: 'button',
    onclick: async () => {
      busy(here, true, t('Finding where you are…'))
      const at = await whereAmI()
      busy(here, false)
      if (!here.isConnected) return
      if (at.refused) return (note.textContent = refusal(at.refused))
      box.value = locationMoved(box.value, at.lat, at.lon)
      box.dispatchEvent(new Event('input', { bubbles: true }))
    },
  }, icon('map-pin'), t('Use my current location'))
  box.addEventListener('input', say)
  say()
  return [el('div', { class: 'actions' }, here), note]
}

/** *Generate key* and *Import key* under a private key's field (DESIGN "SSH keys"): `now()` is what it holds, and
 *  `put(was, key, from)` takes what the new key, an OpenSSH file, is in place of, and the button that had the focus. */
function sshKeyTools(now, put) {
  const kind = el('select', { 'aria-label': t('Type of key') }, [['', t('Ed25519 (recommended)')], ['3072', 'RSA 3072'], ['4096', 'RSA 4096']].map(([v, l]) => el('option', { value: v }, l)))
  const make = el('button', {
    type: 'button',
    onclick: async () => {
      const from = document.activeElement === make && make // the focus leaves a disabled button
      busy(make, true, t('Generating'))
      // Saving now would leave the key out, or another field's still being made.
      const save = make.form.querySelector('[type=submit]')
      save.making = (save.making ?? 0) + 1
      save.disabled = true
      const was = now()
      try {
        put(was, await newSshKey(Number(kind.value)), from)
      } catch (x) {
        say(explain(x))
      } finally {
        busy(make, false)
        save.disabled = --save.making > 0
      }
    },
  }, t('Generate key'))
  return el('div', { class: 'inline ssh-tools' }, kind, make, el('button', { type: 'button', onclick: () => importKeySheet(now(), (key) => put(now(), key)) }, t('Import key')))
}

/** *Import key*: a private key pasted or from its file, and its passphrase once it turns out to have one. `now` is the
 *  field's: behind a passphrase, that's the one to open. */
function importKeySheet(now, put) {
  let file = null // the chosen file's text, instead of what's pasted
  const text = el('textarea', { rows: 6, class: 'mono', spellcheck: 'false', autocapitalize: 'none', placeholder: '-----BEGIN OPENSSH PRIVATE KEY-----', oninput: () => ((file = null), (secret.hidden = true), (pass.input.value = '')) })
  const pass = passwordField({ autocomplete: 'off', 'aria-label': t('Passphrase') })
  const secret = el('div', { class: 'key-secret', hidden: true }, field(t('Passphrase'), pass.box, t("This key has a passphrase. Plaintext uses it once, to open the key, and doesn't keep it.")))
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'submit' }, t('Import'))
  const read = async () => {
    if (go.disabled) return
    err.textContent = ''
    // A passphrase is made slow to try, on this thread: the button says so first.
    busy(go, true, t('Importing'))
    if (!secret.hidden) await new Promise((r) => setTimeout(r, 200))
    if (!d.isConnected) return
    const r = JSON.parse(sshImport(file ?? text.value, secret.hidden ? '' : pass.input.value))
    busy(go, false)
    // Closed first: the focus is back on the button by the time the editor is drawn anew.
    if (r.key) return d.close(), put(r.key)
    if (r.error) return (err.textContent = t(r.error))
    // The passphrase left empty is asked for again without a word.
    if (r.passphrase === 'wrong') err.textContent = t("That isn't this key's passphrase.")
    secret.hidden = false
    pass.input.focus()
    pass.input.select()
  }
  const pick = el('input', {
    type: 'file',
    hidden: true,
    'aria-hidden': 'true',
    tabindex: '-1',
    onchange: async () => {
      const f = pick.files[0]
      pick.value = ''
      if (!f) return
      // No key is this big: the rest of a wrong file isn't read.
      const got = await f.slice(0, 1 << 20).text().catch(() => null)
      if (!d.isConnected) return
      if (got == null) return (err.textContent = t('Couldn’t read that file. Check that you can open it, then try again.'))
      ;(text.value = ''), (secret.hidden = true), (pass.input.value = ''), (file = got)
      read()
    },
  })
  const d = sheet(
    t('Import key'),
    el(
      'form',
      { onsubmit: (e) => (e.preventDefault(), read()) },
      field(t('Private key'), text, t('Paste the private key, or choose its file.')),
      el('button', { type: 'button', onclick: () => pick.click() }, t('Choose file…')),
      pick,
      secret,
      err,
      el('div', { class: 'actions' }, go, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))),
    ),
  )
  if (JSON.parse(sshImport(now, '')).passphrase) (file = now), read()
}

/** `redraw()` of the sections by itself, when a key arrives: whoever is typing in them stays where they were, or on `from`
 *  when nothing has the focus. */
function redrawInPlace(redraw, from) {
  const at = (document.activeElement === document.body && from?.isConnected && from) || document.activeElement
  const sec = at?.closest('.section-edit')
  const all = sec?.parentElement
  const [si, i] = sec ? [[...all.children].indexOf(sec), [...sec.elements].indexOf(at)] : []
  const caret = [at?.selectionStart, at?.selectionEnd]
  redraw()
  const now = all?.children[si]?.elements[i]
  now?.focus({ preventScroll: true })
  if (caret[0] != null) now?.setSelectionRange?.(...caret)
}

/** How the browser writes 22 November 2033, which tells the core the order and separator of its dates (`core::dates`). */
const DATE_SAMPLE = new Date(Date.UTC(2033, 10, 22)).toLocaleDateString(undefined, { calendar: 'gregory', numberingSystem: 'latn', timeZone: 'UTC' })

/** A date's or a month's field: the browser's own picker, in its own format. Text in that format where it has none (a
 *  month's in Firefox and Safari) and for a value that isn't a date, which a picker would show as empty. `f` keeps
 *  `YYYY-MM-DD` or `YYYY-MM` either way, and changes only when someone edits it. */
function dateField(f, props) {
  const was = f.value ?? ''
  const at = f.type === 'month_year' ? dateRead(f.type, was, '') : was
  const picker = input({ ...props, type: f.type === 'date' ? 'date' : 'month', value: at, oninput: (x) => (f.value = x.target.value) })
  if (picker.type !== 'text' && picker.value === at) return picker
  return input({ ...props, value: dateShown(f.type, at, DATE_SAMPLE), placeholder: dateHint(f.type, DATE_SAMPLE), oninput: (x) => (f.value = dateRead(f.type, x.target.value, DATE_SAMPLE)) })
}

/** After a card's number changed in the editor (in `at`): its network goes into the Type, unless that's somebody's own
 *  word (the core's `fill_type`). In place, as the other fields' inputs hold on to theirs. */
function typeFromNumber(it, at) {
  const next = JSON.parse(fillCardType(it.kind, JSON.stringify(it.sections)))
  const drawn = at.closest('.section-edit').parentElement.children
  it.sections.forEach((s, si) =>
    s.fields.forEach((f, fi) => {
      const n = next[si].fields[fi]
      if (n.value !== f.value) drawn[si].querySelectorAll('.field-edit')[fi].querySelector('.inline :is(input, textarea)').value = n.value
      delete f.from_number
      Object.assign(f, n)
    }),
  )
}

function sectionEditor(it, sec, si, redraw, dirty) {
  return el(
    'fieldset',
    { class: 'section-edit' },
    el(
      'legend',
      { class: 'inline' },
      input({ value: sec.title ?? '', placeholder: t('Section (optional)'), 'aria-label': t('Section name'), oninput: (x) => (sec.title = x.target.value) }),
      iconButton('x', t('Remove section'), () => {
        if (sec.fields.some((f) => f.value) && !confirm(`${t('Remove this section?')} ${t('This also removes the fields in it.')}`)) return
        it.sections.splice(si, 1)
        dirty()
        redraw()
      }),
    ),
    sec.fields.map((f, fi) => {
      const kind = f.type
      const props = { value: f.value, 'aria-label': f.label ? t(f.label) : t('Value'), oninput: (x) => (f.value = x.target.type === 'checkbox' ? String(x.target.checked) : x.target.value) }
      let control
      control =
        kind === 'ssh_key' || kind === 'address'
          ? el('textarea', { rows: kind === 'ssh_key' ? 4 : 3, class: kind === 'ssh_key' ? 'mono' : '', 'aria-label': props['aria-label'], oninput: props.oninput }, f.value)
          : kind === 'card_number'
            ? // Hidden on the item's page, typed in sight here, as in the other apps (UI.md "Item detail").
              input({ ...props, class: 'mono', inputmode: 'numeric', oninput: (x) => ((f.value = x.target.value), typeFromNumber(it, control)) })
            : SECRET.has(kind)
              ? passwordField({ value: f.value, autocomplete: 'off', 'aria-label': props['aria-label'], onInput: (v) => (f.value = v) }).box
              : kind === 'date' || kind === 'month_year'
                ? dateField(f, props)
                : input({ ...props, placeholder: kind === 'location' ? t('Address or coordinates') : null, type: { email: 'email', url: 'url', phone: 'tel' }[kind] ?? 'text' })
      // The well-known ones to pick from, or any other name typed.
      const names = kind === 'sign_in' && el('datalist', { id: `providers-${si}-${fi}` }, JSON.parse(signInProviders()).map((value) => el('option', { value })))
      if (names) control.setAttribute('list', names.id)
      // A built-in label shows in this language and is kept in English until someone changes it.
      const label = f.label
      return el(
        'div',
        { class: 'field-edit' },
        input({ class: 'label-input', value: label && t(label), 'aria-label': t('Field name'), oninput: (x) => (f.label = label && x.target.value === t(label) ? label : x.target.value) }),
        el('div', { class: 'inline' }, control, iconButton('x', f.label ? t('Remove {label}', { label: t(f.label) }) : t('Remove this field'), () => (sec.fields.splice(fi, 1), sec.fields.length || sec.title || it.sections.splice(si, 1), dirty(), redraw()))),
        names,
        kind === 'location' && locationTools(f, control),
        kind === 'ssh_key' &&
          sshKeyTools(
            () => it.sections[si]?.fields[fi]?.value ?? '',
            (was, key, from) => {
              it.sections = JSON.parse(sshFill(JSON.stringify(it), si, fi, was, key)).sections
              dirty()
              redrawInPlace(redraw, from)
            },
          ),
      )
    }),
  )
}

// ---------- Item templates (DESIGN "Item templates") ----------

/** Every vault's templates by name, `{ref, key, vault, writable, t}`; one in a vault two accounts here share only once. */
function ownTemplates() {
  const seen = new Map()
  for (const a of ui.vaults ?? [])
    for (const v of a.vaults)
      for (const tpl of v.templates) {
        const ref = `${v.id}/${tpl.id}`
        if (!seen.has(ref) || (v.writable && !seen.get(ref).writable)) seen.set(ref, { ref, key: a.key, vault: v, writable: v.writable, t: tpl })
      }
  return [...seen.values()].sort((a, b) => a.t.name.localeCompare(b.t.name, LOCALE) || a.ref.localeCompare(b.ref))
}

/** Save or delete (`template` null) a template on this device, then send it as an item's Save does. */
async function keepTemplate(key, vault, id, template) {
  await ask('saveTemplate', { key, vault, id, template })
  ui.vaults = await ask('vaults')
  savesPending++
  ask('pushVault', { key, vault })
    .catch((x) => shell?.isConnected && say(explain(x)))
    .finally(() => savesPending--)
}

/** *Your templates*, from the editor `e` of a new item: each to change or delete, and *New template*. */
function templatesSheet(e) {
  const list = el('div', { class: 'stack targets' })
  const redraw = () => {
    fill(
      list,
      ownTemplates().map((o) =>
        el(
          'div',
          { class: 'inline own-template' },
          el('button', { type: 'button', class: 'target', onclick: () => (d.close(), ui.editing === e && fromTemplate(e, o)) }, icon(kindIcon(o.t.kind, o.t.icon)), el('span', {}, o.t.name, el('span', { class: 'note' }, vaultName(o.vault)))),
          o.writable && iconButton('pen-line', t('Edit {title}', { title: o.t.name }), () => templateSheet({ key: o.key, vault: o.vault.id, template: structuredClone(o.t), fresh: false }, redraw)),
          o.writable && iconButton('trash-2', t('Delete {title}', { title: o.t.name }), () => drop(o)),
        ),
      ),
      el('button', { type: 'button', class: 'target', onclick: () => templateSheet({ key: e.key, vault: e.vault, template: { id: newItemId(), name: '', sections: [{ fields: [{ label: 'Label', type: 'text' }] }] }, fresh: true }, redraw) }, icon('plus'), el('span', {}, t('New template'))),
    )
    if (d) setTimeout(() => list.querySelector('button').focus())
  }
  const drop = async (o) => {
    const after = o.vault.members > 1 ? t('Everyone in {vault} loses it. Items made from it stay as they are.', { vault: vaultName(o.vault) }) : t('Items made from it stay as they are.')
    if (!confirm(`${t('Delete the template {name}?', { name: o.t.name })}\n\n${after}`)) return
    await keepTemplate(o.key, o.vault.id, o.t.id, null).catch((x) => say(explain(x)))
    if (d.isConnected) redraw()
  }
  let d
  redraw()
  d = sheet(t('Your templates'), list, el('div', { class: 'actions' }, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Done'))))
  // The kinds to choose from have what changed here.
  d.addEventListener('close', () => ui.editing === e && renderDetail())
}

/** *New template*, *Edit template* and *Save as template*: its name, vault, picture, and its fields with their types.
 *  `saved` runs once it's kept. */
function templateSheet({ key, vault, template: tpl, fresh }, saved) {
  let changed = false
  const vs = writableVaults()
  const several = new Set(vs.map((v) => v.key)).size > 1
  tpl.sections ??= []
  const name = input({ value: tpl.name, required: true, maxlength: 60, oninput: (x) => (tpl.name = x.target.value) })
  const into = fresh && el('select', { onchange: (x) => ([key, vault] = x.target.value.split(/\|(?=[^|]*$)/)) }, vs.map((v) => el('option', { value: `${v.key}|${v.id}`, selected: v.key === key && v.id === vault }, several ? `${vaultName(v)} (${v.account})` : vaultName(v))))
  const pictures = el(
    'div',
    { class: 'pictures', role: 'radiogroup', 'aria-label': t('Icon') },
    [['', /* i18n */ 'The kind’s own icon'], ...JSON.parse(templateIcons())].map(([id, label]) =>
      el('label', { title: t(label) }, el('input', { type: 'radio', name: 'picture', class: 'sr-only', checked: (tpl.icon ?? '') === id, 'aria-label': t(label), onchange: () => (tpl.icon = id) }), icon(kindIcon(tpl.kind, id))),
    ),
  )
  const sections = el('div', { class: 'stack' })
  const types = (f) => [...FIELD_TYPES, ...(FIELD_TYPES.some(([v]) => v === f.type) ? [] : [[f.type, f.type.replaceAll('_', ' ')]])]
  const add = (sec) => {
    sec.fields.push({ label: 'Label', type: 'text' })
    changed = true
    draw()
    const labels = sections.children[tpl.sections.indexOf(sec)].querySelectorAll('.label-input')
    labels[labels.length - 1].select()
  }
  const draw = () =>
    sections.replaceChildren(
      ...tpl.sections.map((sec, si) =>
        el(
          'fieldset',
          { class: 'section-edit' },
          el('legend', {}, input({ value: sec.title ?? '', maxlength: 100, placeholder: t('Section (optional)'), 'aria-label': t('Section name'), oninput: (x) => (sec.title = x.target.value) })),
          sec.fields.map((f, fi) =>
            el(
              'div',
              { class: 'inline field-edit' },
              input({ class: 'label-input', value: f.label, maxlength: 100, 'aria-label': t('Field name'), oninput: (x) => (f.label = x.target.value) }),
              el('select', { 'aria-label': t('Type'), onchange: (x) => (f.type = x.target.value) }, types(f).map(([v, l], i) => el('option', { value: v, selected: v === f.type }, i < FIELD_TYPES.length ? t(l) : l))),
              iconButton('x', f.label ? t('Remove {label}', { label: f.label }) : t('Remove this field'), () => (sec.fields.splice(fi, 1), sec.fields.length || tpl.sections.splice(si, 1), (changed = true), draw())),
            ),
          ),
          el('button', { type: 'button', class: 'link', onclick: () => add(sec) }, icon('plus'), t('Add field')),
        ),
      ),
    )
  draw()
  const d = formSheet(
    fresh ? t('New template') : t('Edit template'),
    [
      field(t('Name'), name),
      into && field(t('Vault'), into, t('Everyone in this vault can use it.')),
      !fresh && el('p', { class: 'note' }, t('Items already made from it don’t change.')),
      tpl.kind && el('p', { class: 'note' }, t('Items made from it are of the kind {kind}.', { kind: kindName(tpl.kind) })),
      el('div', { class: 'field' }, el('span', { class: 'label' }, t('Icon')), pictures),
      sections,
      el(
        'div',
        { class: 'inline add-field' },
        el('button', { type: 'button', onclick: () => (tpl.sections.push({ title: '', fields: [] }), add(tpl.sections.at(-1))) }, icon('plus'), t('Add section')),
      ),
      ['login', 'password'].includes(tpl.kind) && el('p', { class: 'note' }, t('The username, password, websites and one-time code are always there.')),
    ],
    t('Save'),
    async () => {
      if (!tpl.name.trim()) throw new Error(t('Give it a name.'))
      await keepTemplate(key, vault, tpl.id, tpl)
      say(t('Saved'))
      if (saved) saved()
    },
  )
  d.addEventListener('input', () => (changed = true))
  // Escape and Cancel ask before a change is lost.
  const keep = (x) => changed && !d.busy && !confirm(t('Discard your changes?')) && (x.preventDefault(), x.stopPropagation())
  d.addEventListener('cancel', keep)
  d.addEventListener('click', (x) => x.target.closest('.cancel') && keep(x), true)
  if (fresh) name.select()
}

// ---------- Vaults and sharing (UI.md "Vaults and sharing") ----------

const ROLES = { reader: t('Can view'), writer: t('Can edit'), owner: t('Can manage') }
const day = (s) => new Date(s * 1000).toLocaleDateString(LOCALE, { dateStyle: 'medium' })
const cap = (s) => s.charAt(0).toLocaleUpperCase(LANG) + s.slice(1)
const EXPIRY = [['', t('Never')], ['86400', t('In a day')], ['604800', t('In a week')], ['2592000', t('In 30 days')]]
const LINK_EXPIRY = [['3600', t('In an hour')], ['86400', t('In a day')], ['604800', t('In a week')], ['2592000', t('In 30 days')]]
/** A `<select>` of `[value, label]` options. */
const choose = (opts, value, label) => el('select', { 'aria-label': label }, opts.map(([v, l]) => el('option', { value: v, selected: v === value }, l)))
/** Seconds since 1970 an expiry choice ends at, or null for never. */
const until = (sel) => (sel.value ? Math.floor(Date.now() / 1000) + +sel.value : null)
const verifiedBadge = () => el('span', { class: 'verified' }, icon('shield-check'), t('Verified'))
/** A fingerprint in groups, large and monospace. */
const fingerprint = (fp) => el('p', { class: 'fingerprint mono' }, fp)
/** `replaceChildren`, leaving out false and null as `el` does (the DOM would write them out as text). */
const fill = (node, ...kids) => node.replaceChildren(...kids.flat().filter((k) => k != null && k !== false))
const vaultOf = (key, id) => ui.vaults?.find((a) => a.key === key)?.vaults.find((v) => v.id === id)
const members = (n) => t('{n} members', { n })

/** Whether you can add people to a vault and change their access. */
const manages = (v) => v.role === 'owner' && !v.account
/** A vault's *Share*, or *Members* when you can only see who's in it: both open its people. */
const peopleButton = (key, v) => el('button', { type: 'button', onclick: () => vaultSheet(key, v.id) }, icon(manages(v) ? 'user-plus' : 'users'), manages(v) ? t('Share') : t('Members'))

/** What's above the list when one vault is picked: its name, your role and its people; with a tag, *Rename* and
 *  *Remove*, which change every item that has it. */
function renderVaultBar() {
  if (!vaultBar) return
  if (importBtn) {
    // Import's tooltip names the vault in view when you can write to it (UI.md "Import / Export").
    const into = ui.which === 'all' && ui.vault && vaultOf(ui.key, ui.vault)
    const label = into?.writable ? t('Import into {name}…', { name: vaultName(into) }) : t('Import…')
    importBtn.setAttribute('aria-label', label)
    importBtn.title = label
  }
  if (ui.which === 'tag' && ui.tag) {
    vaultBar.hidden = false
    return fill(
      vaultBar,
      icon('tag'),
      el('span', { class: 'row-text' }, el('span', { class: 'title', title: ui.tag }, ui.tag), el('span', { class: 'sub' }, t('{n} items', { n: ui.rows.length }))),
      iconButton('pen-line', t('Rename tag'), () => renameTag(ui.tag)),
      iconButton('x', t('Remove tag'), (e) => removeTag(ui.tag, e.currentTarget)),
    )
  }
  const v = ui.which === 'all' && ui.vault && vaultOf(ui.key, ui.vault)
  vaultBar.hidden = !v
  if (!v) return vaultBar.replaceChildren()
  fill(
    vaultBar,
    el('span', { class: 'row-text' }, el('span', { class: 'title', title: vaultName(v) }, vaultName(v)), el('span', { class: 'sub' }, `${ROLES[v.role] ?? t('No access')} · ${members(v.members)}`)),
    // One button for its people, with its name; the rest are icons alone, as the tag's, to fit a 300px list.
    peopleButton(ui.key, v),
    v.writable && iconButton('folder-input', t('Import into {name}…', { name: vaultName(v) }), () => importSheet()),
  )
}

/** What a tag change said (the Linux app's words): how many items changed, and the vaults that kept it. */
function retagged(r, done) {
  const names = (l) => new Intl.ListFormat(LOCALE, { type: 'conjunction' }).format(l.map((n) => vaultName({ name: n })))
  const keep = r.not.length ? ` ${t('You can only view {vaults}, so the items there keep the tag.', { vaults: names(r.not) })}` : ''
  const later = r.failed.length ? ` ${t("The tag changed on this device, but {vaults} didn't take it yet. The next sync tries again.", { vaults: names(r.failed) })}` : ''
  say(done + keep + later)
}

/** A tag on one line, as the core takes it. */
const tagError = (name) => (!name || /[\p{Cc}\u2028\u2029]/u.test(name) ? t('A tag is one line, and can’t be empty.') : null)

/** *Rename* a tag (UI.md "Desktop sidebar"): on every item that has it, archived ones too, in every unlocked account. */
function renameTag(from) {
  nameSheet(t('Rename tag'), from, t('Rename'), async (to) => {
    const bad = tagError(to)
    if (bad) throw new Error(bad)
    if (to === from) return
    // A refusal may still have changed some vaults: the lists show what's there now.
    const r = await ask('retag', { from, to }).catch((x) => (refresh(), Promise.reject(x)))
    if (ui.which === 'tag' && ui.tag === from) ui.tag = to
    refresh()
    retagged(r, t('Renamed the tag on {n} items', { n: r.items }))
  })
}

/** *Remove* a tag from every item that has it; the items stay. */
async function removeTag(tag, b) {
  if (!confirm(`${t('Remove the tag “{tag}”?', { tag })} ${t('It comes off every item that has it. Each item keeps its earlier version in its history.')}`)) return
  busy(b, true)
  try {
    const r = await ask('retag', { from: tag, to: null })
    if (!shell?.isConnected) return
    go({ which: 'all' })
    retagged(r, t('Took the tag off {n} items', { n: r.items }))
  } catch (x) {
    say(explain(x))
    if (shell?.isConnected) refresh()
  } finally {
    busy(b, false)
  }
}

/** A name for a new vault or a vault's new name; `run(name)` saves it, and its error shows in the sheet. */
function nameSheet(title, value, go, run) {
  const name = input({ value, required: true, maxlength: 100 })
  formSheet(title, [field(t('Name'), name)], go, () => {
    if (!name.value.trim()) throw new Error(t('Give it a name.'))
    return run(name.value.trim())
  })
  name.select()
}

/** Vaults and sharing (UI.md "Vaults and sharing"): each account's vaults with your role, their members and items,
 *  *Share* (or *Members*) for each, and *New vault*. */
let sharingDrawn
function sharingPage() {
  const list = ui.vaults ?? []
  sharingDrawn = JSON.stringify(list)
  const several = list.length > 1
  return el(
    'article',
    { class: 'item settings sharing' },
    el('header', { class: 'item-head' }, iconButton('arrow-left', t('Back'), () => go({ which: 'all' }), 'icon-btn only-narrow'), el('h2', {}, t('Vaults and sharing'))),
    list.flatMap((a) => [
      several && el('h3', {}, t('{name} on {server}', { name: a.username, server: hostOf(a.server) })),
      el(
        'ul',
        { class: 'people' },
        a.vaults.map((v) =>
          el(
            'li',
            {},
            el('button', { type: 'button', class: 'person open-vault', onclick: () => go({ which: 'all', key: a.key, vault: v.id }) }, icon(v.writable ? 'folder' : 'eye'), el('span', {}, el('strong', {}, vaultName(v)), el('span', { class: 'note' }, [ROLES[v.role] ?? t('No access'), members(v.members), t('{n} items', { n: v.items })].join(' · ')))),
            peopleButton(a.key, v),
          ),
        ),
      ),
      el('div', { class: 'actions' }, el('button', { type: 'button', class: 'new-vault', onclick: () => newVault(a) }, icon('folder-plus'), several ? t('New vault for {name}', { name: a.username }) : t('New vault')), peopleLink(a)),
    ]),
  )
}

/** The way to an account's People page. */
const peopleLink = (a) => el('button', { type: 'button', onclick: () => go({ which: 'people', account: a.key }) }, icon('users'), t('People'))

/** A locked account's page, with the keyboard in its password. */
function unlockOne(key) {
  go({ which: 'settings', account: key })
  detail?.querySelector('.unlock-one input')?.focus()
}

/** In place of what a locked account would show on a page of every account's. */
const lockedNote = (a) => [el('p', { class: 'note' }, t('This account is locked.')), el('button', { type: 'button', onclick: () => unlockOne(a.key) }, icon('lock-open'), t('Unlock'))]

function newVault(a) {
  nameSheet(ui.vaults?.length > 1 ? t('New vault for {name}', { name: a.username }) : t('New vault'), '', t('Create'), async (name) => {
    const id = await ask('createVault', { key: a.key, name })
    // Its list opens, unless that would lose what's being edited beside it.
    if (ui.editing?.dirty) renderSide()
    else go({ which: 'all', key: a.key, vault: id })
    say(t('Made {name}.', { name }))
  })
}

/** A vault's people (UI.md "Share vault"), in one sheet: whoever manages it adds someone at the top, by a name offered
 *  or an exact username, and changes each member's access or removes them below. Everyone gets Verify, and Leave. */
function vaultSheet(key, id) {
  const v = vaultOf(key, id)
  if (!v) return
  const owner = v.role === 'owner'
  const manage = manages(v)
  const list = el('ul', { class: 'people' })
  const lowering = el('p', { class: 'note', hidden: true }, t('Lowering someone’s access replaces the vault key, as removing them does.'))
  const status = el('p', { class: 'note', role: 'status' })
  const err = el('p', { class: 'error', role: 'alert' })
  const title = el('span', {}, vaultName(v))
  const draw = async () => {
    let ms
    try {
      ms = await ask('members', { key, vault: id })
    } catch (x) {
      return (err.textContent = explain(x))
    }
    if (!d.isConnected) return
    list.replaceChildren(...ms.map(row))
    lowering.hidden = !owner || ms.length < 2
    outIs(ms.length)
    offer()
  }
  /** Nothing else in the sheet while a change to the vault runs: one at a time. */
  const freeze = (on) => {
    d.hold(on)
    for (const b of d.querySelectorAll('button, select, input')) b.disabled = on
    if (!on) roleSel.onchange()
  }
  /** Give someone access, or change what they have. */
  const grant = async (username, role, expires) => {
    freeze(true)
    err.textContent = ''
    try {
      await ask('shareVault', { key, vault: id, username, role, expires })
      await draw()
      renderSide()
      const said = { name: username, vault: vaultName(v) }
      say(role === 'reader' ? t('{name} can view {vault} now.', said) : role === 'writer' ? t('{name} can edit {vault} now.', said) : t('{name} can manage {vault} now.', said))
      return true
    } catch (x) {
      err.textContent = explain(x)
    } finally {
      freeze(false)
      status.textContent = ''
    }
  }

  // Adding someone: the names offered, until one is found; then what they get.
  let people = []
  const share = el('button', { class: 'primary', type: 'submit' }, icon('user-plus'), t('Share'))
  const roleSel = choose(Object.entries(ROLES), 'writer', t('Access'))
  const exp = choose(EXPIRY, '', t('Access ends'))
  // An owner's access never ends (the roster refuses an expiring one).
  roleSel.onchange = () => (exp.disabled = roleSel.value === 'owner') && (exp.value = '')
  const access = el('div', { hidden: true }, el('div', { class: 'two' }, field(t('Access'), roleSel), field(t('Access ends'), exp)), el('div', { class: 'actions' }, share))
  const names = el('div', { class: 'stack targets' })
  const showNames = () => {
    const q = find.input.value.trim().toLowerCase()
    const some = find.found ? [] : people.filter((p) => p.username.includes(q)).slice(0, 6)
    names.replaceChildren(...some.map((p) => el('button', { type: 'button', class: 'target', onclick: () => ((find.input.value = p.username), find.look()) }, icon('user'), el('span', {}, p.username), p.verified ? verifiedBadge() : '')))
    names.hidden = !some.length
  }
  const find = finder(key, (p) => {
    access.hidden = !p
    showNames()
  })
  find.input.addEventListener('input', showNames)
  const offer = () =>
    manage &&
    ask('peopleToAdd', { key, vault: id }).then(
      (ps) => ((people = ps), showNames()),
      () => {}, // an exact username still works
    )
  const add = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        if (!find.found) return
        busy(share, true)
        const done = await grant(find.found.username, roleSel.value, until(exp))
        busy(share, false)
        if (!done) return
        find.input.value = ''
        find.input.oninput()
        showNames()
      },
    },
    find,
    names,
    access,
  )

  const row = (m) => {
    const roles = manage && !m.me && choose(Object.entries(ROLES), m.role, t('Access for {name}', { name: m.username }))
    if (roles)
      roles.onchange = async () => {
        const role = roles.value
        const order = Object.keys(ROLES)
        if (order.indexOf(role) < order.indexOf(m.role)) status.textContent = t('Replacing the vault key…')
        // When it ends stays as it was, but an owner's access never does.
        if (!(await grant(m.username, role, role === 'owner' ? null : m.expires))) roles.value = m.role
      }
    const remove = owner && !m.me && el('button', { type: 'button', class: 'danger', 'aria-label': t('Remove {name}', { name: m.username }) }, t('Remove'))
    if (remove)
      remove.onclick = async () => {
        if (!confirm(t('Remove {name} from {vault}? The vault gets a new key, so they can’t open anything added from now on. Anything they already saw may still be on their devices.', { name: m.username, vault: v.name }))) return
        freeze(true)
        busy(remove, true)
        err.textContent = ''
        status.textContent = t('Removing {name} and replacing the vault key…', { name: m.username })
        try {
          await ask('revoke', { key, vault: id, username: m.username })
          await draw()
          renderSide()
          say(t('Removed {name}. The vault has a new key.', { name: m.username }))
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          busy(remove, false)
          freeze(false)
          status.textContent = ''
        }
      }
    return el(
      'li',
      {},
      el('span', { class: 'person' }, icon('user'), el('span', {}, el('strong', {}, m.username, m.me ? ` ${t('(you)')}` : ''), el('span', { class: 'note' }, [!roles && ROLES[m.role], m.expires && (m.expires > Date.now() / 1000 ? t('until {date}', { date: day(m.expires) }) : t('expired {date}', { date: day(m.expires) }))].filter(Boolean).join(' · ')))),
      m.me ? null : m.verified ? verifiedBadge() : el('button', { type: 'button', class: 'warn', 'aria-label': t('Verify {name}', { name: m.username }), onclick: () => verifySheet(key, m.username, draw) }, t('Verify')),
      roles,
      remove,
    )
  }
  const rename = () =>
    nameSheet(t('Rename vault'), v.name, t('Save'), async (name) => {
      await ask('renameVault', { key, vault: id, name })
      title.textContent = v.name = name
      renderSide()
    })
  const leave = async (b) => {
    err.textContent = ''
    busy(b, true)
    let c
    try {
      c = await ask('leaveCheck', { key, vault: id })
    } catch (x) {
      return (err.textContent = explain(x))
    } finally {
      busy(b, false)
    }
    const deletes = c.others?.length === 0
    const name = c.name || v.name
    const warning = [
      deletes ? (name ? t('Delete {name}?', { name: vaultName({ name }) }) : t('Delete this vault?')) : name ? t('Leave {vault}?', { vault: name }) : t('Leave this vault?'),
      deletes
        ? t('Nobody else can use this vault now, so it will be deleted for good, with everything in it.')
        : c.others
          ? t('This takes you and your agents out of the vault. Everyone else in it keeps access: {names}.', { names: c.others.join(', ') })
          : t('This takes you and your agents out of the vault. If nobody else uses it, it’s deleted with everything in it.'),
      c.own_login && t('It holds the login for your Plaintext account, with your password and Secret Key. You need both to sign in on a new device, so save your Emergency Kit somewhere else first.'),
      c.only_owner && t('You’re its only owner: the others keep it, but nobody can add people to it or replace its key any more.'),
      c.may_delete && t('It counts against your storage: if none of the others has room for it, it’s deleted for everyone.'),
      c.unsent && !deletes && t('Changes to it that haven’t reached the server yet are lost.'),
    ]
    if (!confirm(warning.filter(Boolean).join(' '))) return
    freeze(true)
    busy(b, true)
    try {
      await ask('leaveVault', { key, vault: id })
      freeze(false)
      d.close()
      if (ui.vault === id) Object.assign(ui, { key: null, vault: null, selected: null })
      refresh()
      say(deletes && name ? t('Deleted {name}', { name: vaultName({ name }) }) : v.name ? t('You left {vault}.', { vault: v.name }) : t('You left the vault.'))
    } catch (x) {
      err.textContent = explain(x)
    } finally {
      busy(b, false)
      freeze(false)
    }
  }
  // Leaving a vault nobody else is in deletes it.
  const out = el('button', { type: 'button', class: 'danger', onclick: () => leave(out) })
  const outIs = (n) => out.replaceChildren(icon(n === 1 ? 'trash-2' : 'log-out'), n === 1 ? t('Delete vault') : t('Leave vault'))
  outIs(v.members)
  const d = sheet(
    title,
    el('p', { class: 'note' }, `${ROLES[v.role] ?? t('No access')} · ${t('{n} items', { n: v.items })}`),
    v.account && el('p', { class: 'note' }, t('This vault can’t be shared: it holds the login for your Plaintext account, with its Secret Key.')),
    manage && el('h3', {}, t('Add someone')),
    manage && add,
    status,
    err,
    el('h3', {}, t('Members')),
    list,
    lowering,
    el(
      'div',
      { class: 'actions' },
      owner && el('button', { type: 'button', onclick: rename }, icon('pen-line'), t('Rename')),
      !v.default && out,
      el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Done')),
    ),
  )
  draw()
}

/** Find someone by exact username, as a vault's people and Send to a person do: shows who was found and
 *  whether they're verified. `onFound(person or null)` runs whenever that changes. */
function finder(key, onFound) {
  const a = ui.accounts.find((x) => x.key === key)
  const name = input({ autocapitalize: 'none', placeholder: t('Their username') })
  const who = el('div', { class: 'found', 'aria-live': 'polite' })
  const go = el('button', { type: 'button' }, icon('search'), t('Find'))
  const set = (p) => ((box.found = p), onFound(p))
  let asked = 0
  const look = async () => {
    const u = name.value.trim().toLowerCase()
    if (!u) return
    const n = ++asked
    // Only the latest lookup counts, and only while the field still names who it asked about.
    const stale = () => n !== asked || name.value.trim().toLowerCase() !== u
    set(null)
    busy(go, true)
    who.replaceChildren()
    try {
      const p = await ask('findPerson', { key, username: u })
      if (stale()) return
      if (p.username === a?.username) return who.replaceChildren(el('p', { class: 'error' }, t('That’s you.')))
      const draw = () =>
        fill(
          who,
          el('p', { class: 'person' }, icon('user'), el('strong', {}, p.username), p.verified ? verifiedBadge() : el('span', { class: 'warn' }, t('Not verified'))),
          !p.verified &&
            el(
              'p',
              { class: 'note' },
              `${t('Verify them first if you can, so your server can’t swap their key for its own.')} `,
              el('button', { type: 'button', class: 'link', onclick: () => verifySheet(key, p.username, () => ((p.verified = true), draw())) }, t('Verify {name}', { name: p.username })),
            ),
        )
      draw()
      set(p)
    } catch (x) {
      if (stale()) return
      fill(
        who,
        el('p', { class: 'error' }, x.name === 'not_found' ? t('Nobody on {server} is called “{name}”. It has to be their exact username.', { server: hostOf(a?.server ?? ''), name: u }) : cap(explain(x))),
        x.name === 'key_changed' && el('button', { type: 'button', class: 'link', onclick: () => verifySheet(key, u, () => look()) }, t('Verify {name} again', { name: u })),
      )
    } finally {
      if (n === asked) busy(go, false)
    }
  }
  go.onclick = look
  name.oninput = () => (asked++, busy(go, false), box.found && set(null), who.replaceChildren())
  name.onkeydown = (e) => e.key === 'Enter' && (e.preventDefault(), look())
  const box = el('div', {}, field(t('Username'), el('div', { class: 'inline' }, name, go), t('People are found by their exact username on {server}.', { server: hostOf(a?.server ?? '') })), who)
  box.look = look
  box.input = name
  box.found = null
  return box
}

/** Verify someone (UI.md "Verify"): both fingerprints and your code; scanning theirs, or saying the numbers
 *  match, marks them verified. `done` runs once they are. */
async function verifySheet(key, username, done) {
  const box = el('div', {}, el('p', { class: 'note' }, t('Looking them up…')))
  const err = el('p', { class: 'error', role: 'alert' })
  const cancel = el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))
  const actions = el('div', { class: 'actions' }, cancel)
  const d = sheet(t('Verify {name}', { name: username }), el('p', { class: 'note' }, t('This makes sure your server can’t swap their key for its own. Compare the numbers in person or on a call, or scan each other’s code.')), box, err, actions)
  const verified = () => {
    const ok = el('button', { type: 'button', class: 'primary', onclick: () => d.close() }, t('Done'))
    actions.replaceChildren(el('p', { class: 'verified big' }, icon('shield-check'), t('{name} is verified', { name: username })), ok)
    ok.focus()
    renderSide()
    done?.()
  }
  let them = null, me
  try {
    me = await ask('me', { key })
    them = await ask('findPerson', { key, username })
  } catch (x) {
    if (!me) return (box.replaceChildren(), (err.textContent = explain(x)))
    // Their keys changed: only their own code can show the new ones are theirs.
    err.textContent = cap(explain(x))
  }
  if (!d.isConnected) return
  fill(
    box,
    them && el('h3', {}, t('{name}’s fingerprint', { name: username })),
    them && fingerprint(them.fingerprint),
    el('h3', {}, t('Your fingerprint')),
    fingerprint(me.fingerprint),
    el('div', { class: 'verify-code' }, qr(me.code, t('Your verification code')), el('p', { class: 'note' }, t('Let {name} scan this.', { name: username }))),
  )
  if (them?.verified) return verified()
  const scan = el('button', { type: 'button', class: 'primary' }, icon('scan-line'), t('Scan their code'))
  scan.onclick = async () => {
    const code = await scanCode({ title: t('Scan {name}’s code', { name: username }), note: t('It’s on their Verify screen for you, next to their fingerprint.'), placeholder: 'plaintext:verify:…', ok: isVerifyCode, none: t('There’s no verification code in that picture. Try a sharper one, or paste the code.') })
    if (code == null) return
    busy(scan, true)
    err.textContent = ''
    try {
      const who = await ask('verifyScanned', { key, code })
      if (who !== username) return (err.textContent = t('That code is {other}’s, not {name}’s. {other} is verified now; scan {name}’s code for them.', { other: who, name: username }))
      verified()
    } catch (x) {
      err.textContent = cap(explain(x))
    } finally {
      busy(scan, false)
    }
  }
  const match = them && el('button', { type: 'button' }, t('The numbers match'))
  if (match)
    match.onclick = async () => {
      busy(match, true)
      try {
        await ask('markVerified', { key, username })
        verified()
      } catch (x) {
        err.textContent = explain(x)
        busy(match, false)
      }
    }
  fill(actions, scan, match, cancel)
}

/** Share one item (UI.md "Share item"): send it to a person's Inbox, or make a link. */
function shareItem(s, it) {
  const err = el('p', { class: 'error', role: 'alert' })
  // Send to a person.
  const send = el('button', { class: 'primary', type: 'submit', disabled: true }, icon('send'), t('Send'))
  const f = finder(s.key, (p) => (send.disabled = !p))
  const sendExp = choose(EXPIRY, '', t('It expires'))
  const person = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        const p = f.found
        if (!p) return
        busy(send, true)
        d.hold(true)
        err.textContent = ''
        try {
          await ask('sendItem', { ...s, to: p.username, expires: until(sendExp) })
          d.hold(false)
          d.close()
          say(t('Sent to {name}. It’s in their Inbox now.', { name: p.username }))
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          d.hold(false)
          busy(send, false)
          send.disabled = !f.found
        }
      },
    },
    f,
    field(t('It expires'), sendExp),
    el('p', { class: 'note' }, t('It lands in their Inbox, encrypted to their key. Attachments stay in your vault.')),
    el('div', { class: 'actions' }, send, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))),
  )
  // Create a link.
  const linkExp = choose(LINK_EXPIRY, '86400', t('The link expires'))
  const once = el('input', { type: 'checkbox' })
  const out = el('div', { class: 'stack' })
  const create = el('button', { class: 'primary', type: 'submit', disabled: true }, icon('link'), t('Create link'))
  // What it shows: all of it unless the person leaves something out.
  const what = el('fieldset', { class: 'share-parts', hidden: true }, el('legend', {}, t('What the link shows')))
  const picked = () => [...what.querySelectorAll('input:checked')].map((c) => c.value)
  ask('shareParts', s).then(
    (parts) => {
      what.append(...parts.map((p) => el('label', { class: 'check' }, el('input', { type: 'checkbox', value: p.id, checked: true, onchange: () => (create.disabled = !picked().length) }), p.label ? t(p.label) : t('Field'))))
      what.hidden = !parts.length
      create.disabled = false
    },
    (x) => (err.textContent = explain(x)),
  )
  const link = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        busy(create, true)
        d.hold(true)
        err.textContent = ''
        try {
          const url = await ask('linkItem', { ...s, parts: picked(), expiresIn: +linkExp.value, oneView: once.checked })
          if (!d.isConnected) return
          const shown = input({ class: 'mono', value: url, readonly: true, 'aria-label': t('Link') })
          out.replaceChildren(
            shown,
            el(
              'div',
              { class: 'actions' },
              el('button', { type: 'button', class: 'primary', onclick: () => copy(url) }, icon('copy'), t('Copy link')),
              navigator.share && el('button', { type: 'button', onclick: () => navigator.share({ url }).catch(() => {}) }, icon('share-2'), t('Share link')),
            ),
          )
          create.hidden = what.hidden = true
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          d.hold(false)
          busy(create, false)
        }
      },
    },
    field(t('The link expires'), linkExp),
    el('label', { class: 'check' }, once, t('Only one view')),
    what,
    el('p', { class: 'note' }, t('Anyone with this link can see this item until it expires. The key is in the link itself, so the server can’t read it. Attachments and old passwords stay out of it.')),
    out,
    el('button', { type: 'button', class: 'link cancel', onclick: () => (d.close(), linksSheet(s.key)) }, t('Your share links')),
    el('div', { class: 'actions' }, create, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Done'))),
  )
  link.hidden = true
  const tab = (v, label, checked) => el('label', {}, el('input', { type: 'radio', name: 'share-how', value: v, checked, onchange: () => ((person.hidden = v !== 'person'), (link.hidden = v !== 'link'), err.replaceChildren()) }), label)
  const d = sheet(t('Share “{title}”', { title: it.title || t('Untitled') }), el('div', { class: 'segmented', role: 'radiogroup', 'aria-label': t('How to share') }, tab('person', t('Send to a person'), true), tab('link', t('Create a link'), false)), person, link, err)
  f.input.focus()
}

/** The account's share links that still open (UI.md "Share links"): what each shows, and *Delete link*. */
function linksSheet(key) {
  const box = el('div', { class: 'stack' })
  const err = el('p', { class: 'error', role: 'alert' })
  const d = sheet(t('Share links'), box, err, el('div', { class: 'actions' }, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Done'))))
  const draw = (list) => {
    if (!list.length) return box.replaceChildren(el('p', { class: 'note' }, t('No share links are open right now. To make one, open an item and choose Share.')))
    const row = (l, i) => {
      const title = `share-link-${i}`
      const remove = el('button', { type: 'button', class: 'danger', 'aria-describedby': title }, icon('trash-2'), t('Delete link'))
      remove.onclick = async () => {
        if (!(await ask2(t('Delete this link?'), t('It stops opening for everyone who has it, for good.'), t('Delete link'), true)) || !d.isConnected) return
        // One at a time, as each redraws the list.
        const others = [...box.querySelectorAll('button.danger')].filter((b) => b !== remove)
        for (const b of others) b.disabled = true
        busy(remove, true)
        d.hold(true)
        err.textContent = ''
        try {
          await ask('deleteLink', { key, id: l.id })
          // Off the list only once the server says it's gone.
          draw((list = list.filter((x) => x !== l)))
          box.querySelector('button')?.focus()
          say(t('Link deleted'))
        } catch (x) {
          err.textContent = explain(x)
          busy(remove, false)
          for (const b of others) b.disabled = false
        } finally {
          d.hold(false)
        }
      }
      const shows = l.title == null ? t('Made by an older version of Plaintext, so what it shows is unknown.') : l.shows.length ? t('Shows {what}', { what: l.shows.map((s) => (s ? t(s) : t('Field'))).join(', ') }) : t('Shows only the title')
      return el(
        'li',
        {},
        el('strong', { id: title, dir: 'auto' }, l.title == null ? t('Link without a title') : l.title || t('Untitled')),
        el('span', { class: 'note' }, shows),
        el('span', { class: 'note' }, [t('Expires {date}', { date: date(l.expires * 1000) }), l.views_left != null && t('{n} views left', { n: l.views_left })].filter(Boolean).join(' · ')),
        el('div', { class: 'actions' }, l.url && el('button', { type: 'button', 'aria-describedby': title, onclick: () => copy(l.url) }, icon('copy'), t('Copy link')), remove),
      )
    }
    box.replaceChildren(el('p', { class: 'note' }, t('Anyone who has one of these links can open it. Delete a link, and it stops opening.')), el('ul', { class: 'share-links' }, list.map(row)))
  }
  const load = async () => {
    err.textContent = ''
    box.replaceChildren(el('p', { class: 'note' }, t('Loading…')))
    try {
      draw(await ask('links', { key }))
    } catch (x) {
      err.textContent = explain(x)
      box.replaceChildren(el('button', { type: 'button', onclick: load }, t('Try again')))
    }
  }
  load()
}

// ---------- Inbox (UI.md "Inbox") ----------

const TITLE = document.title
/** Messages saved or dismissed here: a fetch that started before that doesn't bring them back. */
const gone = new Set()
let inboxRun = 0
/** Fetch every unlocked account's Inbox, and show its count on the Inbox entry and the tab. */
async function loadInbox() {
  loadApprovals()
  const run = ++inboxRun
  let list = await ask('inbox').catch(() => null)
  // Only the latest fetch counts: an older one may predate a save or dismiss.
  if (run !== inboxRun || !list || !shell?.isConnected) return
  // An account whose Inbox couldn't be fetched (offline) keeps what it showed, if anything.
  list = list.flatMap((m) => (m.error && m.name !== 'signed_out' && ui.inbox.some((x) => x.key === m.key && x.id) ? ui.inbox.filter((x) => x.key === m.key) : [m]))
  // Nothing from an account whose session ended while this fetch ran.
  const open = new Set(ui.accounts.filter((a) => a.unlocked).map((a) => a.key))
  list = list.filter((m) => open.has(m.key) && !gone.has(`${m.key} ${m.id}`))
  const sig = (l) => l.map((m) => `${m.key} ${m.id} ${m.verified} ${m.error ?? ''}`).join()
  const changed = sig(list) !== sig(ui.inbox)
  ui.inbox = list
  badge()
  if (!changed) return
  renderSide()
  if (ui.which === 'inbox') renderDetail()
}

let approvalRun = 0
let approvalTimer
/** Fetch your agents' sessions waiting to be let in (UI.md "Inbox"): with the Inbox, and every 30 seconds while unlocked. */
async function loadApprovals() {
  const run = ++approvalRun
  let list = await ask('approvals').catch(() => null)
  if (run !== approvalRun || !list || !shell?.isConnected) return
  // An account that couldn't be asked (offline) keeps what it showed.
  list = list.flatMap((x) => (x.error ? (x.name === 'signed_out' ? [] : ui.approvals.filter((y) => y.key === x.key)) : [x]))
  const open = new Set(ui.accounts.filter((a) => a.unlocked).map((a) => a.key))
  list = list.filter((x) => open.has(x.key) && !gone.has(`${x.key} ${x.id}`))
  const sig = (l) => l.map((x) => `${x.key} ${x.id}`).join()
  const changed = sig(list) !== sig(ui.approvals)
  ui.approvals = list
  badge()
  if (!changed) return
  renderSide()
  if (ui.which === 'inbox') renderDetail()
}

function badge() {
  const n = ui.inbox.filter((m) => m.id).length + ui.approvals.length
  document.title = n ? `(${n}) ${TITLE}` : TITLE
  // Only an installed app has an icon to badge.
  ;(n ? navigator.setAppBadge?.(n) : navigator.clearAppBadge?.())?.catch(() => {})
  return n
}

function inboxPage() {
  const several = ui.accounts.filter((a) => a.unlocked).length > 1
  return el(
    'article',
    { class: 'item settings inbox' },
    el('header', { class: 'item-head' }, iconButton('arrow-left', t('Back'), () => ((ui.which = 'all'), refresh()), 'icon-btn only-narrow'), el('h2', {}, t('Inbox'))),
    ui.approvals.length || ui.inbox.length
      ? el('ul', { class: 'messages' }, ui.approvals.map((x) => approval(x, several)), ui.inbox.map((m) => message(m, several)))
      : el('p', { class: 'note' }, t('Items people send you and your agents’ requests show up here.')),
  )
}

/** Gone from the server (a message, or an approval): off the list now, not after the next fetch. `keep`: it may come
 *  back (an approval found not waiting, which the agent may ask again as the same request), so a later fetch shows it. */
function inboxGone(key, id, keep) {
  const is = (x) => x.key === key && x.id === id
  const at = [...ui.approvals, ...ui.inbox].findIndex(is)
  if (!keep) gone.add(`${key} ${id}`)
  ui.approvals = ui.approvals.filter((x) => !is(x))
  ui.inbox = ui.inbox.filter((x) => !is(x))
  badge()
  renderSide()
  renderDetail()
  // The focus goes to the next one itself (or the heading), not lost with this one, and not onto a button: a second
  // Enter never answers the next approval unread.
  const next = document.querySelectorAll('.inbox .messages > li')[Math.min(at, ui.approvals.length + ui.inbox.length - 1)]
  const h = document.querySelector('.inbox h2')
  for (const x of [next, h]) x?.setAttribute('tabindex', '-1')
  ;(next ?? h)?.focus()
}

/** One of your agents' sessions waiting to be let into a vault that asks you first: Allow (for up to 12 hours,
 *  while that session lasts) or Turn down (for that session). */
function approval(x, several) {
  const a = ui.accounts.find((y) => y.key === x.key)
  const vault = x.vault_name && vaultName({ name: x.vault_name })
  const err = el('p', { class: 'error', role: 'alert' })
  const li = el('li', { 'aria-label': t('From {name}', { name: x.agent }) })
  const answer = (allow) => async (e) => {
    const b = e.currentTarget
    const all = [...li.querySelectorAll('button')]
    for (const y of all) y.disabled = true
    busy(b, true)
    err.textContent = ''
    try {
      const answered = await ask('answerApproval', { key: x.key, id: x.id, allow })
      // Gone meanwhile (the session ended, or it asked again): off the Inbox all the same.
      inboxGone(x.key, x.id, !answered)
      say(
        !answered
          ? t("{name}'s session isn't waiting any more", { name: x.agent })
          : !allow
            ? t("Turned down {name}'s session", { name: x.agent })
            : vault
              ? t('{name} can open {vault} in this session', { name: x.agent, vault })
              : t('{name} can open a vault in this session', { name: x.agent }),
      )
    } catch (y) {
      err.textContent = explain(y)
      for (const z of all) z.disabled = false
      busy(b, false)
    }
  }
  li.append(
    el(
      'p',
      { class: 'msg-head' },
      icon('key-round'),
      el('strong', {}, x.agent),
      el('span', { class: 'note' }, t('your agent')),
      several && a && el('span', { class: 'note' }, t('to {name} on {server}', { name: a.username, server: hostOf(a.server) })),
      el('span', { class: 'note' }, date(x.asked * 1000)),
    ),
    el(
      'p',
      {},
      vault
        ? t('A new session of {name} wants to open {vault} and checks with you first. Allow it only if you just started it, or expected it to run now.', { name: x.agent, vault })
        : t('A new session of {name} wants to open a vault and checks with you first. Allow it only if you just started it, or expected it to run now.', { name: x.agent }),
    ),
    x.session && el('p', { class: 'note' }, t('Session {code}: the agent shows the same code where it waits.', { code: x.session })),
    el('div', { class: 'actions' }, el('button', { type: 'button', class: 'primary', onclick: answer(true) }, t('Allow')), el('button', { type: 'button', class: 'danger', onclick: answer(false) }, t('Turn down'))),
    err,
  )
  return li
}

/** One message: who sent it (verified or not, your agent or not) and what you can do with it. */
function message(m, several) {
  const a = ui.accounts.find((x) => x.key === m.key)
  if (m.error) return el('li', {}, el('p', { class: 'note' }, several && a ? t('Couldn’t load the Inbox of {name}: {error}', { name: a.username, error: t(m.error) }) : t('Couldn’t load the Inbox: {error}', { error: t(m.error) })))
  const err = el('p', { class: 'error', role: 'alert' })
  const li = el('li', { 'aria-label': t('From {name}', { name: m.from }) })
  const run = async (b, f) => {
    const all = [...li.querySelectorAll('button, select')]
    for (const x of all) x.disabled = true
    busy(b, true)
    err.textContent = ''
    try {
      await f()
    } catch (x) {
      err.textContent = explain(x)
      for (const x of all) x.disabled = false
    } finally {
      busy(b, false)
    }
  }
  const drop = () => inboxGone(m.key, m.id)
  const dismiss = m.id && el('button', { type: 'button', class: 'danger' }, t('Dismiss'))
  if (dismiss) dismiss.onclick = () => run(dismiss, async () => (await ask('dismissMessage', { key: m.key, id: m.id }), drop()))
  const head = el(
    'p',
    { class: 'msg-head' },
    icon(m.agent ? 'key-round' : 'user'),
    el('strong', {}, m.from),
    m.verified && verifiedBadge(),
    m.agent && el('span', { class: 'note' }, t('your agent')),
    several && a && el('span', { class: 'note' }, t('to {name} on {server}', { name: a.username, server: hostOf(a.server) })),
    m.expires && el('span', { class: 'note' }, t('until {date}', { date: day(m.expires) })),
  )
  let body
  if (m.team != null) {
    const it = { owner: m.from, team: m.team }
    const answer = (action, done) => async (e) =>
      run(e.currentTarget, async () => {
        // Refused, it may be gone: the Inbox is read again.
        await ask('teamDo', { key: m.key, action, arg: m.id }).catch((x) => (loadInbox().then(() => li.isConnected || say(explain(x))), Promise.reject(x)))
        // The same team may invite again.
        inboxRun++
        inboxGone(m.key, m.id, true)
        say(done)
        action === 'join' ? syncNow() : loadInbox()
      })
    const join = answer('join', t('You’re in {owner}’s team {team} now.', it))
    const sure = t('Join {owner}’s team {team}? It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it.', it)
    body = [
      el('p', {}, t('{owner}’s team {team} invites you.', it)),
      el('div', { class: 'actions' }, el('button', { type: 'button', class: 'primary', onclick: (e) => confirm(sure) && join(e) }, t('Join')), el('button', { type: 'button', class: 'danger', onclick: answer('decline', t('Declined {owner}’s team {team}.', it)) }, t('Decline'))),
    ]
  } else if (m.unreadable != null) body = [el('p', { class: 'warn' }, cap(t(m.unreadable)))]
  else if (m.item) {
    const vs = writableVaults().filter((v) => v.key === m.key)
    const to = choose(vs.map((v) => [v.id, vaultName(v)]), vs.find((v) => v.default)?.id, t('Vault to save it in'))
    const save = el('button', { type: 'button', class: 'primary' }, t('Save to vault'))
    save.onclick = () =>
      run(save, async () => {
        const name = vs.find((v) => v.id === to.value)?.name
        await ask('saveMessage', { key: m.key, id: m.id, vault: to.value })
        drop()
        renderList()
        say(name ? t('Saved to {vault}.', { vault: name }) : t('Saved to your vault.'))
      })
    body = [
      el('div', { class: 'msg-item' }, monogram(m.item.title, tileOf(m.item)), el('span', { class: 'row-text' }, el('span', { class: 'title' }, m.item.title || t('Untitled')), el('span', { class: 'sub' }, kindName(m.item.kind)))),
      el('div', { class: 'actions' }, vs.length ? [to, save] : el('p', { class: 'note' }, t('None of this account’s vaults can take new items.')), dismiss),
    ]
  } else {
    const give = el('button', { type: 'button' }, icon('users'), t('Give access to a vault…'))
    give.onclick = () => grantDialog(m, drop)
    const sendOne = el('button', { type: 'button' }, icon('send'), t('Send an item…'))
    sendOne.onclick = () => pickItem(m)
    body = [
      el('p', { class: 'request' }, m.text),
      // Only your own agents ask for access; from anyone else it's a lure.
      m.agent ? el('div', { class: 'actions' }, give, sendOne, dismiss) : [el('p', { class: 'note' }, t('Only your own agents ask for access here, and this isn’t one of them. If you know them, answer outside Plaintext.')), el('div', { class: 'actions' }, dismiss)],
    ]
  }
  li.append(head, ...body.flat(), err)
  return li
}

/** Give the agent that asked access to one of your vaults (never Account: it holds your account's own login). */
function grantDialog(m, drop) {
  const vs = (ui.vaults?.find((a) => a.key === m.key)?.vaults ?? []).filter((v) => v.role === 'owner' && !v.account)
  const err = el('p', { class: 'error', role: 'alert' })
  const go = async (v, b) => {
    for (const x of d.querySelectorAll('.target')) x.disabled = true
    busy(b, true)
    d.hold(true)
    err.textContent = ''
    try {
      // Only adds: refused when another device gave it access since this one looked.
      await ask('addMember', { key: m.key, vault: v.id, username: m.from, role: 'reader' })
      // Access is given either way; a request that couldn't be dismissed stays to dismiss by hand.
      const dismissed = await ask('dismissMessage', { key: m.key, id: m.id }).then(() => true, () => false)
      d.hold(false)
      d.close()
      if (dismissed) drop()
      say(t('{name} can view {vault} now.', { name: m.from, vault: v.name }))
    } catch (x) {
      err.textContent = explain(x)
      for (const x of d.querySelectorAll('.target')) x.disabled = !!x.dataset.has
      await mark(v, b) // the grant synced its members: a refusal shows here too
    } finally {
      d.hold(false)
      busy(b, false)
      if (b.dataset.has) b.disabled = true
    }
  }
  const mark = (v, b) =>
    ask('members', { key: m.key, vault: v.id })
      .then((ms) => {
        if (ms.some((x) => x.username === m.from && !(x.expires && x.expires <= Date.now() / 1000))) {
          b.dataset.has = '1'
          b.disabled = true
          if (!b.querySelector('.note')) b.append(el('span', { class: 'note' }, t('already has access')))
          return
        }
        delete b.dataset.has
        b.disabled = !!d.busy // a grant running for another vault turns it back on when it fails
      })
      .catch((x) => (err.textContent ||= explain(x))) // keeps a refusal shown above it
  const targets = vs.map((v) => {
    // Off until its members say the agent isn't one: giving it view access then would lower a writer and replace the vault key.
    const b = el('button', { type: 'button', class: 'target', disabled: true, 'data-has': '1', onclick: () => go(v, b) }, icon('folder'), el('span', {}, vaultName(v)))
    mark(v, b)
    return b
  })
  const d = sheet(
    t('Give {name} access to', { name: m.from }),
    vs.length ? el('p', { class: 'note' }, t('It can view the vault you pick. Change that, or take it back, from the vault’s Members.')) : el('p', { class: 'note' }, t('You don’t manage a vault you can share. Make a new vault first: your Account vault holds your account’s own login, so it can’t be shared.')),
    el('div', { class: 'stack targets' }, targets),
    err,
    el('div', { class: 'actions' }, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))),
  )
}

/** Send the agent that asked one of this account's items. */
function pickItem(m) {
  const q = el('input', { type: 'search', placeholder: t('Search'), 'aria-label': t('Search'), autocomplete: 'off', spellcheck: 'false' })
  const list = el('div', { class: 'stack targets' })
  const err = el('p', { class: 'error', role: 'alert' })
  const draw = async () => {
    const rows = await ask('items', { query: q.value, which: 'all', key: m.key })
    if (!d.isConnected) return
    list.replaceChildren(
      ...rows.slice(0, 50).map((r) => {
        const b = el('button', { type: 'button', class: 'target' }, monogram(r.title, r.brand), el('span', {}, r.title || t('Untitled'), el('span', { class: 'note' }, r.subtitle || kindName(r.kind))))
        b.onclick = async () => {
          for (const x of list.querySelectorAll('button')) x.disabled = true
          busy(b, true)
          d.hold(true)
          err.textContent = ''
          try {
            await ask('sendItem', { key: m.key, vault: r.vault, id: r.id, to: m.from })
            d.hold(false)
            d.close()
            say(r.title ? t('Sent {title} to {name}.', { title: r.title, name: m.from }) : t('Sent it to {name}.', { name: m.from }))
          } catch (x) {
            err.textContent = explain(x)
            for (const x of list.querySelectorAll('button')) x.disabled = false
          } finally {
            d.hold(false)
            busy(b, false)
          }
        }
        return b
      }),
    )
  }
  q.oninput = draw
  const d = sheet(t('Send to {name}', { name: m.from }), el('p', { class: 'note' }, t('It lands in its Inbox, encrypted to its key. Attachments stay in your vault.')), q, list, err, el('div', { class: 'actions' }, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))))
  q.focus()
  draw()
}

// ---------- Watchtower (UI.md "Watchtower") ----------

let drawnWatch // the findings Watchtower shows, as JSON, so a sync redraws it only when they changed
let breachRun = 0 // which breach check is the current one: locking or turning it off drops the others

/** The summary, the opt-in breach check and a list per finding, with Change for the passwords. */
async function renderWatch(quiet = false) {
  let list = null
  let live = []
  let off = []
  let duplicates = []
  let reused = []
  let sites = false // the list of breached sites is here
  let failed = null
  try {
    ;[{ list, off, duplicates, reused, sites }, live] = await Promise.all([ask('watchtower'), ask('items', { which: 'all' })])
  } catch (e) {
    failed = explain(e)
  }
  if (!detail || ui.which !== 'watchtower' || ui.editing) return
  const on = !!ui.settings?.breachCheck
  // Only what the check said of passwords still there and unchanged (an edit moves `updated`), not archived or deleted.
  const breached = (ui.breached ?? []).filter((b) => live.some((r) => r.vault === b.vault && r.id === b.id && r.updated === b.updated))
  const shown = JSON.stringify([list, off, duplicates, reused, sites, breached, on, ui.checking, ui.breachError, failed])
  if (quiet && shown === drawnWatch) return
  drawnWatch = shown
  if (on && (!ui.breached || (!sites && !failed)) && !ui.checking && !ui.breachError) checkBreaches()
  const of = (f) => (list ?? []).filter((w) => w.findings.includes(f))
  const known = on && ui.breached
  // A count is a button that shows its list, the one named `to`.
  const stat = (label, n, to) => {
    const body = [el('strong', { class: n ? 'warn' : '' }, n == null ? '–' : String(n)), el('span', {}, label)]
    return el('li', n == null ? { 'aria-label': t('{label}: not checked', { label }) } : {}, n ? el('button', { type: 'button', 'data-k': `stat ${to}`, onclick: () => watchGroup(to) }, body) : body)
  }
  const sub = (w, f) =>
    w.count ? t('Seen in {n} breaches', { n: w.count })
    : f === 'expiring' ? expiryText(w)
    : f === 'breached_site' ? breachText(w)
    : w.subtitle || ''
  // One row's button: `act` is 'change' for the password, 'dismiss' or 'show' for the finding `f`, or null.
  const button = (title, w, f, act) => {
    const name = w.title || t('Untitled')
    if (!act || !w.writable) return null
    if (act === 'change') {
      const b = el('button', { type: 'button', 'aria-label': t('Change the password of {title}', { title: name }), 'data-k': `change ${title} ${w.vault} ${w.id}` }, t('Change'))
      b.onclick = () => changeItemPassword(w, b)
      return b
    }
    const two = f === 'no_two_factor'
    const hide = act === 'dismiss'
    // Named with the item for screen readers (its title, hidden), and one `data-k` for both, so the focus follows the
    // item from one group to the other.
    const b = el(
      'button',
      {
        type: 'button',
        title: hide ? (two ? t('Stop suggesting two-factor for {title}', { title: name }) : t('Dismiss this for {title}', { title: name })) : two ? t('Suggest two-factor for {title} again', { title: name }) : t('Show this for {title} again', { title: name }),
        'data-k': `${f} ${w.vault} ${w.id}`,
      },
      hide ? t('Dismiss') : t('Show again'),
      el('span', { class: 'sr-only' }, ` ${name}`),
    )
    b.onclick = () => dismissFinding(w, f, hide, b)
    return b
  }
  const group = (title, rows, f, ...acts) =>
    rows.length > 0 && el('section', { class: 'watch-group' }, el('h3', { 'data-group': f ?? 'breached', tabindex: '-1' }, title), el('ul', { class: 'watch-list' }, rows.map((w) => el('li', {}, watchItem(title, w, sub(w, f)), acts.map((act) => button(title, w, f, act))))))
  const names = { duplicate: t('Duplicates'), expiring: t('Expired or expiring soon'), breached_site: t('Breached sites'), no_two_factor: t('Two-factor available'), passkey_available: t('Passkey available') }
  // Each group of copies with Merge… and Dismiss for all of it.
  const copies =
    duplicates.length > 0 &&
    el(
      'section',
      { class: 'watch-group' },
      el('h3', { 'data-group': 'duplicate', tabindex: '-1' }, names.duplicate),
      duplicates.map((g) => {
        const first = { ...g.items[0], key: g.key, vault: g.vault, writable: g.writable, ids: g.items.map((i) => i.id) }
        const merge = g.writable && g.items.every((i) => i.kind === first.kind) && el('button', { type: 'button', 'aria-label': t('Merge the copies of {title}', { title: first.title || t('Untitled') }), 'data-k': `merge ${g.vault} ${first.id}`, onclick: () => mergeSheet(g.items.map((i) => ({ key: g.key, vault: g.vault, id: i.id }))) }, t('Merge…'))
        return el(
          'div',
          { class: 'watch-copies' },
          el('ul', { class: 'watch-list' }, g.items.map((i) => el('li', {}, watchItem(names.duplicate, { ...i, key: g.key, vault: g.vault }, [i.subtitle, t('Changed {date}', { date: day(i.updated / 1000) })].filter(Boolean).join(' · '))))),
          g.writable && el('div', { class: 'actions' }, merge, button(names.duplicate, first, 'duplicate', 'dismiss')),
        )
      }),
    )
  // Each reused password with its items (a Change each), and Merge… for those that are one login saved more than once.
  const shared =
    reused.length > 0 &&
    el(
      'section',
      { class: 'watch-group' },
      el('h3', { 'data-group': 'reused', tabindex: '-1' }, t('Reused passwords')),
      reused.map((g) => {
        const [first] = g.same
        const merge = first && g.same.every((i) => i.writable) && el('button', { type: 'button', 'aria-label': t('Merge the copies of {title}', { title: first.title || t('Untitled') }), 'data-k': `merge reused ${first.vault} ${first.id}`, onclick: () => mergeSheet(g.same.map(({ key, vault, id }) => ({ key, vault, id }))) }, t('Merge…'))
        return el(
          'div',
          { class: 'watch-copies' },
          el('h4', {}, t('Same password in {n} items', { n: g.items.length })),
          el('ul', { class: 'watch-list' }, g.items.map((i) => el('li', {}, watchItem('reused', i, whereItIs(i)), button('reused', i, 'reused', 'change')))),
          merge && el('div', { class: 'actions' }, merge),
        )
      }),
    )
  // Last, quietly: each thing dismissed with what it was, and Show again.
  const dismissed =
    off?.length > 0 &&
    el(
      'section',
      { class: 'watch-group' },
      el('h3', {}, t('Dismissed')),
      el('ul', { class: 'watch-list' }, off.flatMap((w) => w.findings.map((f) => el('li', {}, watchItem(`${t('Dismissed')} ${f}`, w, names[f]), button(t('Dismissed'), w, f, 'show'))))),
    )
  const toggle = el('input', {
    type: 'checkbox',
    checked: on,
    'data-k': 'toggle',
    onchange: async (x) => {
      const want = x.target.checked
      // Off means off at once: nothing more goes to Have I Been Pwned.
      if (!want) ask('stopBreaches')
      breachRun++
      Object.assign(ui, { breached: null, breachError: null, checking: false })
      // Before the wait, so a redraw meanwhile doesn't start a check that was just turned off.
      ui.settings = { ...ui.settings, breachCheck: want }
      await ask('setSettings', { breachCheck: want })
      renderWatch()
    },
  })
  const status = !on
    ? null
    : ui.checking
      ? el('p', { class: 'note', role: 'status' }, t('Checking…'))
      : ui.breachError && el('div', { role: 'alert' }, el('p', { class: 'error' }, ui.breachError), el('button', { type: 'button', 'data-k': 'retry', onclick: () => (ui.breachError = null, renderWatch()) }, t('Try again')))
  const clean = list && !list.length && !breached.length && !(on && (ui.checking || ui.breachError))
  // Drawn again under the person: their place and the focus stay (a control's `data-k` names it).
  const back = iconButton('arrow-left', t('Back'), () => ((ui.which = 'all'), refresh()), 'icon-btn only-narrow')
  back.dataset.k = 'back'
  const focus = document.activeElement?.closest?.('.watchtower [data-k]')?.dataset.k
  const top = detail.scrollTop
  detail.replaceChildren(
    el(
      'article',
      { class: 'item watchtower' },
      el('header', { class: 'item-head' }, back, el('h2', {}, t('Watchtower'))),
      el(
        'ul',
        { class: 'stats', 'aria-label': t('Summary') },
        [
          [t('Weak'), of('weak').length, 'weak'],
          [t('Reused'), of('reused').length, 'reused'],
          [t('Breached'), known ? breached.length : null, 'breached'],
          [t('Breached sites'), on && sites ? of('breached_site').length : null, 'breached_site'],
          [t('Unsecured'), of('unsecured').length, 'unsecured'],
          [t('Expiring'), of('expiring').length, 'expiring'],
          [t('Duplicates'), of('duplicate').length, 'duplicate'],
          [t('No 2FA'), of('no_two_factor').length, 'no_two_factor'],
          [t('No passkey'), of('passkey_available').length, 'passkey_available'],
        ].map((x) => stat(...x)),
      ),
      el(
        'div',
        { class: 'breach-check' },
        el('label', { class: 'check' }, toggle, t('Check for breached passwords and sites')),
        el('p', { class: 'note' }, t('Plaintext asks Have I Been Pwned about each password. Only the first 5 characters of its hash leave this browser, never the password.')),
        el('p', { class: 'note' }, t('It also downloads Have I Been Pwned’s list of breached sites and compares it with your items here, so nobody learns which sites you use.')),
        status,
      ),
      failed && el('p', { class: 'error', role: 'alert' }, t('Watchtower couldn’t look at your items: {error}', { error: failed })),
      clean && el('p', { class: 'all-clear' }, icon('shield-check'), t('Nothing to fix. Nice.')),
      known && group(t('Breached'), breached, null, 'change'),
      group(names.breached_site, of('breached_site'), 'breached_site', 'change', 'dismiss'),
      group(t('Weak passwords'), of('weak'), 'weak', 'change'),
      shared,
      group(t('Unsecured websites'), of('unsecured'), 'unsecured'),
      group(names.expiring, of('expiring'), 'expiring', 'dismiss'),
      copies,
      group(names.no_two_factor, of('no_two_factor'), 'no_two_factor', 'dismiss'),
      group(names.passkey_available, of('passkey_available'), 'passkey_available', 'dismiss'),
      dismissed,
      // The licence both lists ask for (CC BY 4.0).
      el('p', { class: 'note' }, t('The lists of breached sites and of sites that take passkeys come from Have I Been Pwned and 2factorauth (CC BY 4.0).'), ' ', ['haveibeenpwned.com', 'passkeys.2fa.directory'].flatMap((h, i) => [i ? ' · ' : '', el('a', { href: `https://${h}`, target: '_blank', rel: 'noopener noreferrer' }, h)])),
    ),
  )
  detail.scrollTop = top
  if (focus) detail.querySelector(`[data-k="${CSS.escape(focus)}"]`)?.focus()
  if (list && ui.watchAt) watchGroup(ui.watchAt)
  ui.watchAt = null
}

/** Brings Watchtower's list of `f` (a finding, or 'breached') into view, the keyboard with it. */
function watchGroup(f) {
  const h = detail.querySelector(`[data-group="${f}"]`)
  h?.focus({ preventScroll: true })
  h?.scrollIntoView({ block: 'start' })
}

/** An item in Watchtower's lists and notes, which opens it: `text` under its title, `title` the list it's in. */
const watchItem = (title, w, text) =>
  el('button', { type: 'button', class: 'watch-open', 'data-k': `open ${title} ${w.vault} ${w.id}`, onclick: () => openFrom(w) }, monogram(w.title, w.brand), el('span', { class: 'row-text' }, el('span', { class: 'title' }, w.title || t('Untitled')), el('span', { class: 'sub' }, text)))
/** What tells an item from the others with its password: its username, and its vault where there's more than one. */
const whereItIs = (i) => [i.subtitle, ui.vaults?.flatMap((a) => a.vaults).length > 1 && vaultOf(i.key, i.vault) && vaultName(vaultOf(i.key, i.vault))].filter(Boolean).join(' · ')

/** The opt-in breach check, on Watchtower's first showing once it's turned on. Its results stay until Plaintext locks. */
async function checkBreaches() {
  const run = ++breachRun
  Object.assign(ui, { checking: true, breached: null, breachError: null })
  try {
    const found = await ask('breaches')
    if (run !== breachRun) return
    // Kept even if the list of sites doesn't come.
    ui.breached = found
    await ask('breachedSites')
  } catch (e) {
    // An account signed out meanwhile stopped it: the next showing checks the ones still open.
    if (run === breachRun && e.name !== 'stopped')
      ui.breachError =
        e.name === 'network' ? t('Couldn’t reach Have I Been Pwned, so the breach check didn’t finish. Check your connection and try again.')
        : e.name === 'server' ? t('Have I Been Pwned isn’t answering right now, so the breach check didn’t finish. Try again in a while.')
        : explain(e)
  }
  if (run !== breachRun) return
  ui.checking = false
  if (ui.which === 'watchtower') renderWatch()
}

/** When something runs out, or ran out: "Expires Mar 31, 2027". */
const expiryText = (w) => t(w.expired ? /* i18n */ 'Expired {date}' : /* i18n */ 'Expires {date}', { date: day(w.expires / 1000) })
/** A site's breach: "Adobe · Oct 4, 2013". */
const breachText = (w) => `${w.breach.name} · ${day(w.breach.date / 1000)}`

let mergeAsked = false
/** Merge… (UI.md "Merging"): which of `refs` (a group of copies, or the selection) to keep, asked first; it gets
 *  everything the others have and stays in its vault, and they go to Recently Deleted. `after` hears the one kept. */
async function mergeSheet(refs, after) {
  // The preview waits for a running sync: a second click meanwhile opens no second sheet.
  if (mergeAsked) return
  mergeAsked = true
  let g
  try {
    g = await ask('mergePreview', { items: refs })
  } catch (e) {
    return shell?.isConnected && say(explain(e))
  } finally {
    mergeAsked = false
  }
  if (!shell?.isConnected || g.items.length < 2) return refresh()
  const several = ui.accounts.length > 1
  const go = el('button', { class: 'primary', type: 'submit' }, t('Merge'))
  const where = (i) => {
    const ref = refs[i.at]
    const a = several && ui.accounts.find((x) => x.key === ref.key)
    return [vaultName(vaultOf(ref.key, ref.vault) ?? { name: '' }), a && t('{name} on {server}', { name: a.username, server: hostOf(a.server) })].filter(Boolean).join(' · ')
  }
  const pick = (i, n) =>
    el(
      'label',
      { class: 'choice' },
      el('input', { type: 'radio', name: 'keep', value: n, checked: n === 0, onchange: () => said() }),
      el('span', {}, el('strong', {}, i.title || t('Untitled')), el('span', { class: 'note' }, [i.subtitle, where(i), t('Changed {date}', { date: day(i.updated / 1000) })].filter(Boolean).join(' · '))),
    )
  const list = el('fieldset', { class: 'choices' }, el('legend', {}, t('Which one do you want to keep?')), g.items.map(pick))
  const kept = () => g.items[list.querySelector('input:checked')?.value ?? 0]
  // Who would see something new in the vault it stays in.
  const readers = el('p', { class: 'note', role: 'status' })
  const said = () => {
    const i = kept()
    const ref = refs[i.at]
    readers.hidden = !i.readers.length
    readers.textContent = i.readers.length ? t('It stays in {vault}, so these people and agents will see everything in it: {names}', { vault: vaultName(vaultOf(ref.key, ref.vault) ?? { name: '' }), names: i.readers.join(', ') }) : ''
  }
  said()
  let stayed = []
  sheetForm(
    t('Merge {n} items into one?', { n: g.items.length }),
    [
      list,
      el('p', { class: 'note' }, t('It gets everything the others have that it doesn’t. The others go to Recently Deleted.')),
      g.passwords_differ && el('p', { class: 'note' }, t('Their passwords are different. The one you keep stays in use, and the others go to its password history.')),
      readers,
    ],
    go,
    async () => {
      const keep = kept()
      const others = g.items.filter((i) => i !== keep)
      const r = await ask('mergeItems', { keep: refs[keep.at], others: others.map((i) => refs[i.at]) })
      stayed = others.flatMap((i, n) => (r[n] ? [t('{title}: {error}', { title: i.title || t('Untitled'), error: failure(r[n]) })] : []))
      if (!shell?.isConnected) return
      after?.(refs[keep.at])
      refresh()
    },
    () => {
      const title = kept().title || t('Untitled')
      if (!stayed.length) return t('Merged into {title}', { title })
      // Longer than a toast is up for: it stays until it's closed.
      const d = sheet(
        t('Merged into {title}', { title }),
        el('p', { role: 'alert' }, t('Merged into {title}, but {n} items stayed where they were: {failures}', { title, n: stayed.length, failures: stayed.join('; ') })),
        el('div', { class: 'actions' }, el('button', { type: 'button', class: 'primary', onclick: () => d.close() }, t('Done'))),
      )
    },
  )
}

/** An item from Watchtower, a link or another item's page, in the list it's in. */
function openFrom(w, which = 'all') {
  Object.assign(ui, { which, kind: null, tag: null, key: null, vault: null, account: null, query: '' })
  search.value = ''
  renderSide()
  select(w)
}

/** The notes on an item Watchtower flags (UI.md "Item detail"), with Change for its password, and Dismiss on what can
 *  be dismissed (UI.md "Watchtower" → Dismissing). */
function watchNotes(s, writable, found, b, title) {
  const me = (i) => i.vault === s.vault && i.id === s.id
  const w = found.list.find(me)
  // The others with its password, or that look like copies of it: the first few, and where they all are.
  const others = (f) => {
    const g = f === 'reused' ? found.reused.find((g) => g.items.some(me))?.items : f === 'duplicate' ? found.duplicates.filter((g) => g.vault === s.vault && g.items.some((i) => i.id === s.id)).flatMap((g) => g.items.map((i) => ({ ...i, key: g.key, vault: g.vault })))  : null
    const rest = g?.filter((i) => !me(i))
    if (!rest?.length) return null
    return [
      el('ul', { class: 'watch-others' }, rest.slice(0, 5).map((i) => el('li', {}, watchItem(`note ${f}`, i, whereItIs(i))))),
      el('button', { type: 'button', class: 'link show-group', onclick: () => go({ which: 'watchtower', watchAt: f }) }, t('Show in Watchtower')),
    ]
  }
  // A vault two of your accounts share: Change goes through the one that may write to it.
  const through = writable ? s : [w, b].find((x) => x?.writable)
  // Each note, and the finding *Dismiss* on it dismisses, where the item can be changed.
  const lines = [
    b && [t('This password appeared in {n} data breaches. Change it.', { n: b.count })],
    ...(w?.findings ?? []).map((f) => [
      {
        breached_site: () => t('{site} had a data breach on {date}, after this password was set. Change it.', { site: w.breach.name, date: day(w.breach.date / 1000) }),
        weak: () => t('This password is easy to guess. Change it.'),
        reused: () => t('This password is reused in {n} other items. Change it.', { n: w.reused_with }),
        unsecured: () => t('This website address doesn’t use https, so anyone on the network can see what you send it.'),
        expiring: () => (w.expired ? t('This expired on {date}. Update it, or archive it if you don’t need it any more.', { date: day(w.expires / 1000) }) : t('This expires on {date}.', { date: day(w.expires / 1000) })),
        duplicate: () => t('This looks like a copy of {n} other items in this vault. Watchtower can merge them.', { n: w.copies }),
        no_two_factor: () => t('If this site offers two-factor sign-in, add its one-time code here.'),
        passkey_available: () => t('This site takes passkeys. You can make one in your account’s settings there.'),
      }[f]?.(),
      ['breached_site', 'expiring', 'no_two_factor', 'passkey_available'].includes(f) && f,
      others(f),
    ]),
  ].filter((l) => l?.[0])
  if (!lines.length) return null
  const fix = through && (b || w.findings.some((f) => f === 'weak' || f === 'reused' || f === 'breached_site')) && el('button', { type: 'button' }, icon('refresh-cw'), t('Change password'))
  if (fix) fix.onclick = () => changeItemPassword(through, fix)
  const off = (f) =>
    el(
      'button',
      {
        type: 'button',
        class: 'link',
        title: f === 'no_two_factor' ? t('Stop suggesting two-factor for this item, on every device') : t('Dismiss this for this item, on every device'),
        onclick: (e) => dismissFinding({ ...through, title }, f, true, e.currentTarget).then(() => document.activeElement === document.body && detail?.querySelector('.item-actions button')?.focus()),
      },
      t('Dismiss'),
    )
  return el('div', { class: 'watch-notes', role: 'note', 'aria-label': t('Watchtower') }, lines.flatMap(([line, f, more]) => [el('p', {}, icon('triangle-alert'), el('span', {}, line), f && through && off(f)), ...(more ?? [])]), fix)
}

/** Dismiss a Watchtower finding (its name) on an item (`w`: its key, vault, id and title, or `ids` for a group of
 *  copies), or show it again, on every device; a dismissal has Undo on its toast. */
async function dismissFinding(w, finding, dismissed, b) {
  if (b) busy(b, true)
  try {
    await ask('setDismissed', { key: w.key, vault: w.vault, ids: w.ids ?? [w.id], finding, dismissed })
  } catch (e) {
    if (b?.isConnected) busy(b, false)
    return say(explain(e))
  }
  renderList()
  const shown = renderDetail()
  renderSide()
  const title = w.title || t('Untitled')
  if (dismissed) toast(finding === 'no_two_factor' ? t('Stopped suggesting two-factor for {title}', { title }) : t('Dismissed for {title}', { title }), { label: t('Undo'), run: () => dismissFinding(w, finding, false) })
  // Drawn again: the note's Dismiss waits for it to put the keyboard back in the item.
  return shown
}

/** Change (UI.md "Watchtower"): a fresh password, first kept in the item's history so going to the
 *  website can't lose it, then the item in its editor with that password and a link to the site. */
async function changeItemPassword(w, btn) {
  if (ui.editing && !confirmLeave()) return
  const sel = { key: w.key, vault: w.vault, id: w.id }
  const pw = quickPassword()
  // What's on screen now: if you go elsewhere (another item, a new one) while this saves, it stays there.
  const at = { shell, editing: ui.editing, selected: ui.selected, which: ui.which }
  busy(btn, true)
  let r
  try {
    await ask('keepPassword', { ...sel, password: pw })
    // What it is now, history and all: the editor's Save compares with it.
    r = await ask('item', sel)
  } catch (e) {
    return say(explain(e))
  } finally {
    busy(btn, false)
  }
  // Locked (or taken over) meanwhile: the password is in the history, and nothing opens.
  if (!shell || shell !== at.shell) return
  if (ui.editing !== at.editing || ui.selected !== at.selected || ui.which !== at.which) return say(r.item.title ? t('A new password for {title} is in its password history.', { title: r.item.title }) : t('A new password for that item is in its password history.'))
  Object.assign(ui, { which: 'all', kind: null, tag: null, key: null, vault: null, query: '', selected: sel })
  search.value = ''
  ui.editing = { item: { ...structuredClone(r.item), password: pw }, was: JSON.stringify(r.item), ...sel, fresh: false, dirty: true, change: true }
  shell.classList.add('detail-open')
  refresh()
}

// ---------- Settings ----------

function settingsPage() {
  const lockSel = el(
    'select',
    { onchange: async (x) => (await ask('setSettings', { lockMinutes: +x.target.value }), (ui.settings = { ...ui.settings, lockMinutes: +x.target.value }), say(t('Saved.'))) },
    [1, 5, 10, 30, 60, 240].map((m) => el('option', { value: m, selected: m === ui.settings?.lockMinutes }, m < 60 ? t('After {n} minutes', { n: m }) : t('After {n} hours', { n: m / 60 }))),
  )
  // A web page hears of the lock only with *Lock when you lock the screen* on, so there it comes and goes with that.
  const deviceLock = el('option', { value: ON_DEVICE_LOCK, selected: ui.settings?.lockMinutes === ON_DEVICE_LOCK }, t('When this device locks'))
  if (TELLS_LOCK && (EXTENSION || ui.settings?.lockWithScreen)) lockSel.append(deviceLock)
  const clipSel = el(
    'select',
    { onchange: async (x) => (await ask('setSettings', { clipboardSeconds: +x.target.value }), (ui.settings = { ...ui.settings, clipboardSeconds: +x.target.value }), say(t('Saved.'))) },
    CLEAR_CHOICES.map((s) => el('option', { value: s, selected: s === (ui.settings?.clipboardSeconds ?? 90) }, { 30: t('After 30 seconds'), 90: t('After 90 seconds') }[s] ?? t('After {n} minutes', { n: s / 60 }))),
  )
  // Chromium tells a page when the screen locks, once the person allows it: asked as they turn this on, the
  // browser's prompt needing their click. Firefox and Safari tell a page nothing, so it isn't offered there.
  const refused = t('Your browser didn’t let Plaintext know when the screen locks. Allow it in the site’s settings, then try again.')
  const screenNote = el('p', { class: 'note' })
  const screenBox =
    SCREEN_LOCK &&
    el('input', {
      type: 'checkbox',
      checked: !!ui.settings?.lockWithScreen,
      onchange: async (x) => {
        const box = x.target
        screenNote.textContent = ''
        if (box.checked && (await IdleDetector.requestPermission().catch(() => 'denied')) !== 'granted') {
          box.checked = false
          return say(refused)
        }
        // Without it, locking only then would be never.
        const idle = !box.checked && ui.settings?.lockMinutes === ON_DEVICE_LOCK ? { lockMinutes: 10 } : {}
        try {
          await ask('setSettings', { lockWithScreen: box.checked, ...idle })
        } catch (e) {
          box.checked = !box.checked
          return say(explain(e))
        }
        ui.settings = { ...ui.settings, lockWithScreen: box.checked, ...idle }
        if (box.checked && TELLS_LOCK) lockSel.append(deviceLock)
        else deviceLock.remove()
        lockSel.value = String(ui.settings.lockMinutes)
        say(t('Saved.'))
      },
    })
  // On, but the browser no longer allows it (taken back in the site's settings): shown off, and why, rather than a
  // tick that does nothing.
  if (screenBox?.checked)
    navigator.permissions.query({ name: 'idle-detection' }).then((p) => p.state !== 'granted' && ((screenBox.checked = false), (screenNote.textContent = refused)), () => {})
  // Each server's version (`/v1/info`), filled in as they answer.
  const servers = [...new Set(ui.accounts.map((a) => a.server))]
  const versions = servers.map((server) => {
    const value = el('dd', {}, t('Checking…'))
    ask('info', { server }).then((i) => (value.textContent = i.version || t('Not reachable')), () => (value.textContent = t('Not reachable')))
    return [el('dt', {}, servers.length > 1 ? t('Server {host}', { host: hostOf(server) }) : t('Server version')), value]
  })
  return el(
    'article',
    { class: 'item settings' },
    el('header', { class: 'item-head' }, iconButton('arrow-left', t('Back'), () => ((ui.which = 'all'), refresh()), 'icon-btn only-narrow'), el('h2', {}, t('Settings'))),
    el('h3', {}, t('Accounts')),
    el(
      'ul',
      { class: 'accounts' },
      ui.accounts.map((a) =>
        el(
          'li',
          {},
          el(
            'button',
            { type: 'button', class: 'nav', onclick: () => go({ which: 'settings', account: a.key }) },
            icon('user'),
            el('span', {}, el('strong', {}, a.username), el('span', { class: 'muted' }, ` ${t('on {server}', { server: hostOf(a.server) })}`), !a.unlocked && el('span', { class: 'muted' }, ` · ${t('Locked')}`)),
          ),
        ),
      ),
    ),
    el('button', { type: 'button', onclick: () => welcome(true) }, icon('plus'), t('Add account')),
    el('h3', {}, t('Agents')),
    el('p', { class: 'note' }, t('Accounts for scripts and AI assistants, the vaults they reach, and what they did there.')),
    el('button', { type: 'button', onclick: () => ((ui.which = 'agents'), (ui.agent = null), refresh()) }, icon('bot'), t('Open Agents')),
    el('h3', {}, t('Security')),
    field(
      t('Lock Plaintext'),
      lockSel,
      EXTENSION
        ? t('When you haven’t used it for this long, here or from the toolbar button. Locking it here locks the toolbar button too, and the other way round.')
        : t('When you haven’t used it for this long. Reloading or closing the page locks it too.'),
    ),
    screenBox && el('label', { class: 'check' }, screenBox, t('Lock when you lock the screen')),
    screenBox && screenNote,
    // Set where the password is checked and the sessions are: the extension's own settings page.
    EXTENSION && el('button', { type: 'button', onclick: () => chrome.runtime.openOptionsPage() }, icon('lock'), t('Unlock with a PIN')),
    // Only the extension and Chromium can clear it later (core.js `copied`); elsewhere there's no time to choose.
    (EXTENSION || navigator.userAgentData) && field(t('Clear copied secrets'), clipSel),
    el('button', { type: 'button', onclick: generatorHistory }, icon('history'), t('Generator history')),
    el('h3', {}, t('General')),
    field(
      t('Language'),
      el(
        'select',
        { onchange: (x) => chooseLang(x.target.value || null) },
        el('option', { value: '', selected: !chosen() }, t('Same as this browser')),
        Object.entries(LANGS).map(([code, name]) => el('option', { value: code, selected: code === chosen() }, name)),
      ),
    ),
    el(
      'label',
      { class: 'check' },
      el('input', {
        type: 'checkbox',
        checked: !!ui.settings?.sortRecent,
        onchange: async (x) => {
          ui.settings = { ...ui.settings, sortRecent: x.target.checked }
          await ask('setSettings', { sortRecent: x.target.checked })
          say(t('Saved.'))
        },
      }),
      t('Sort by recently changed'),
    ),
    el(
      'label',
      { class: 'check' },
      el('input', {
        type: 'checkbox',
        'aria-describedby': 'new-exact-note',
        checked: ui.settings?.newExact !== false,
        onchange: async (x) => {
          ui.settings = { ...ui.settings, newExact: x.target.checked }
          await ask('setSettings', { newExact: x.target.checked })
          say(t('Saved.'))
        },
      }),
      t('New logins fill only on their subdomain'),
    ),
    el('p', { class: 'note', id: 'new-exact-note' }, t('You can change it for each login. Logins you already have stay as they are.')),
    el('h3', {}, t('Import and export')),
    el('p', { class: 'note' }, t('Bring your items over from 1Password, Bitwarden, KeePass or a browser, or save them as a file another password manager can import.')),
    el('div', { class: 'actions' }, el('button', { type: 'button', onclick: importSheet }, t('Import…')), el('button', { type: 'button', onclick: exportSheet }, t('Export…'))),
    el('h3', {}, t('Keyboard')),
    el('button', { type: 'button', onclick: shortcutsSheet }, icon('keyboard'), t('Keyboard Shortcuts')),
    el('h3', {}, t('About')),
    // The extension's own version first; the web app has none.
    (EXTENSION || versions.length > 0) && el('dl', { class: 'keys versions' }, EXTENSION && [el('dt', {}, t('Version')), el('dd', {}, chrome.runtime.getManifest().version)], versions.flat()),
    el(
      'p',
      { class: 'note' },
      t('Plaintext uses post-quantum cryptography: ML-KEM-768 with X25519 to seal vault keys, and ML-DSA-65 with Ed25519 for signatures. Your server keeps the vaults only as ciphertext, so nobody who breaks in can read them or crack your password offline. It still sees usernames, device names, IP addresses, who shares which vault, item counts, sizes and timing.'),
    ),
    el(
      'p',
      { class: 'note' },
      EXTENSION
        ? t('This is the same open-source code as Plaintext’s web app, packaged inside the extension, and it runs only in your browser.')
        : t('This web app is the same open-source code on every server, built reproducibly from the Plaintext repository, and it runs only in your browser.'),
    ),
    el('div', { class: 'actions' }, el('button', { type: 'button', onclick: feedback }, icon('message-square'), t('Send feedback…'))),
  )
}

/** An account's page (UI.md "Settings"): its plan and paying for it, People, Add a device, the Emergency Kit, the password, devices, signing out and deleting. */
function accountPage(key) {
  const a = ui.accounts.find((x) => x.key === key)
  if (!a) return (ui.account = null), settingsPage()
  const who = t('{name} on {server}', { name: a.username, server: hostOf(a.server) })
  const parts = []
  if (!a.unlocked) parts.push(el('h3', {}, t('Locked')), el('div', { class: 'unlock-one' }, unlockForm(a).form))
  else {
    const code = el('div', { class: 'device-code' })
    const showCode = el('button', { type: 'button' }, icon('qr-code'), t('Show the code'))
    showCode.onclick = async () => {
      const r = await withSecretKey(a, t('Show the sign-in code'), t('Type your password to show the code. It holds your Secret Key.'))
      if (!r || !code.isConnected) return
      hideCode?.()
      const hide = el('button', { type: 'button' }, t('Hide it now'))
      const h = () => {
        clearTimeout(timer)
        if (hideCode === h) hideCode = null
        const had = code.contains(document.activeElement)
        code.replaceChildren()
        showCode.hidden = false
        if (had) showCode.focus()
      }
      hideCode = h
      const timer = setTimeout(h, 60_000)
      hide.onclick = h
      showCode.hidden = true
      code.replaceChildren(...[qr(deviceCode(r.server, r.username, r.secretKey), t('Sign-in code'))].filter(Boolean), el('p', { class: 'note qr-warn' }, t('Scan this only with the Plaintext app. It holds your Secret Key.')), el('p', { class: 'note' }, t('It hides itself in a minute.')), hide)
      hide.focus()
    }
    const scanErr = el('p', { class: 'error', role: 'alert' })
    const scanNew = el('button', { type: 'button', class: 'primary' }, icon('scan-line'), t('Scan a code on the new device'))
    scanNew.onclick = async () => {
      scanErr.textContent = ''
      const text = await scanCode({ title: t('Scan the new device’s code'), note: t('On the new device, choose Sign in, then Show a code to scan.'), placeholder: 'plaintext:pair:…', ok: isPairingCode, none: t('There’s no code from a new device in that picture. Try a sharper one, or paste the code.') })
      if (text == null || !scanNew.isConnected) return
      if (!isPairingCode(text)) return (scanErr.textContent = t('That isn’t a code from a new device. On the new device, choose Sign in, then Show a code to scan.'))
      let who
      busy(scanNew, true)
      try {
        who = await ask('pairingRequest', { key: a.key, code: text })
      } catch (x) {
        return scanNew.isConnected && (scanErr.textContent = explain(x))
      } finally {
        busy(scanNew, false)
      }
      if (!scanNew.isConnected) return void ask('forgetPairing').catch(() => {})
      const done = await withPassword(
        a,
        t('Sign in {device} as {name}?', { device: who.device, name: a.username }),
        `${t('Only do this for a code on a screen in front of you. Someone who shows you a code, on a call say, is trying to get into your account. That device gets your username and Secret Key, and still needs your password.')}${who.ip ? ` ${t('It asked from {ip}.', { ip: who.ip })}` : ''}`,
        // The scanned code dropped meanwhile, or the server refused it (expired, used): no password helps, so the
        // sheet closes and says why under the button.
        (password) => ask('answerPairing', { key: a.key, password }).then(() => true, (x) => {
          if (x?.name !== 'expired' && x?.name !== 'refused') throw x
          if (scanNew.isConnected) scanErr.textContent = explain(x)
          return false
        }),
        t('Sign it in'),
      )
      if (done) toast(t('{device} is signing in: type your password there.', { device: who.device }))
      else ask('forgetPairing').catch(() => {})
    }
    const devices = el('div', { class: 'devices' })
    drawSessions(devices, a)
    const signinKeys = el('div', { class: 'signin-keys' })
    drawSigninKeys(signinKeys, a)
    const mine = el('div', {}, el('p', { class: 'note' }, t('Looking it up…')))
    parts.push(
      // The plan and paying for it come first (renderPlans fills it in), then People, with a team's payment.
      el('div', { class: 'plan', 'data-plan': a.key, hidden: true }),
      el('h3', {}, t('People')),
      el('p', { class: 'note' }, t('Your team and its payment, your invites, and who’s in your vaults')),
      peopleLink(a),
      el('h3', {}, t('Add a device')),
      el('p', { class: 'note' }, t('On the new device, choose Sign in, then Show a code to scan, and scan it here.')),
      scanNew,
      scanErr,
      el('p', { class: 'note' }, t('Or show this device’s code for the new one to scan: choose Scan your Emergency Kit or another device there.')), el('p', { class: 'note' }, t('That code holds your Secret Key, so only show it to your own devices.')),
      showCode,
      code,
      el('h3', {}, t('Emergency Kit and password')),
      ui.changed === key && el('p', { class: 'warn' }, t('Your password changed. If your Account vault has a login for this Plaintext account, update its password there too.')),
      el(
        'div',
        { class: 'actions' },
        el('button', { type: 'button', onclick: async () => {
          const r = await withSecretKey(a, t('Emergency Kit'), t('Type your password to see your Emergency Kit.'))
          if (r) kitDialog(r)
        } }, icon('file-text'), t('Emergency Kit')),
        el('button', { type: 'button', onclick: () => changePassword(a) }, icon('key-round'), t('Change password')),
      ),
      ...(KEYS ? [el('h3', {}, t('Unlock with a passkey or security key')), unlockKeys(a)] : []),
      el('h3', {}, t('Security keys for signing in')),
      signinKeys,
      el('h3', {}, t('Devices')),
      devices,
      el('h3', {}, t('Share links')),
      el('p', { class: 'note' }, t('See the ones you made, and delete them')),
      el('button', { type: 'button', onclick: () => linksSheet(a.key) }, icon('link'), t('Your share links')),
      el('h3', {}, t('Your fingerprint')),
      mine,
    )
    drawMine(mine, a)
  }
  return el(
    'article',
    { class: 'item settings' },
    el('header', { class: 'item-head' }, iconButton('arrow-left', t('Back to Settings'), () => go({ which: 'settings' })), el('div', {}, el('h2', {}, a.username), el('p', { class: 'muted' }, t('on {server}', { server: hostOf(a.server) })))),
    parts,
    el('h3', {}, t('Sign out')),
    el(
      'div',
      { class: 'actions' },
      el(
        'button',
        {
          type: 'button',
          class: 'danger',
          onclick: async () => {
            if (!confirm(t('Sign out of {account} in this browser? Changes that haven’t synced yet are lost. You’ll need your Emergency Kit to sign in again.', { account: who }))) return
            ui.account = null
            forgetPasskeys(await ask('remove', { key: a.key }))
            route()
          },
        },
        icon('log-out'),
        t('Sign out of this account'),
      ),
      a.unlocked && el('button', { type: 'button', class: 'danger', onclick: () => deleteAccount(a) }, icon('user-x'), t('Delete account')),
    ),
  )
}

/** The account's password, before something that shows its Secret Key: `{secretKey, server, username}`, or null. */
const withSecretKey = (a, title, why) => withPassword(a, title, why, (password) => ask('secretKey', { key: a.key, password }))

/** Ask for the account's password and run `act` with it: what it gives, or null if the sheet was closed.
 *  A refusal shows in the sheet, which stays for another try. */
function withPassword(a, title, why, act, label = t('Continue'), cls = 'primary') {
  return new Promise((resolve) => {
    const pw = passwordField({ autocomplete: 'current-password' })
    const err = el('p', { class: 'error', role: 'alert' })
    const go = el('button', { class: cls, type: 'submit' }, label)
    let done = false
    const form = el(
      'form',
      {
        onsubmit: async (e) => {
          e.preventDefault()
          err.textContent = ''
          busy(go, true)
          d.hold(true)
          try {
            const r = await act(pw.input.value)
            done = true
            d.hold(false)
            d.close()
            resolve(r)
          } catch (x) {
            err.textContent = explain(x)
            pw.input.select()
          } finally {
            d.hold(false)
            busy(go, false)
          }
        },
      },
      el('p', { class: 'note' }, why),
      field(t('Password for {name}', { name: a.username }), pw.box),
      err,
      el('div', { class: 'actions' }, go, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))),
    )
    const d = sheet(title, form)
    d.addEventListener('close', () => done || resolve(null))
    pw.input.focus()
  })
}

/** The Emergency Kit again (UI.md "Settings"): save as PDF, print, or copy as text. */
function kitDialog(r) {
  const d = sheet(
    t('Emergency Kit'),
    el('p', { class: 'note' }, t('Your Secret Key and your password together open your account, and nobody can recover them for you. Keep this kit somewhere safe outside Plaintext.')),
    kitSheet(r),
    el(
      'div',
      { class: 'actions' },
      el('button', { type: 'button', onclick: () => window.print() }, icon('printer'), t('Print or save as PDF')),
      // Never cleared later, as at signup: it's meant to be pasted somewhere safe.
      el('button', { type: 'button', onclick: () => copyToKeep(kitText(r)).then(() => say(t('Copied. Paste it somewhere safe outside Plaintext.')), () => say(t('Couldn’t copy. Select the text and copy it yourself.'))) }, icon('copy'), t('Copy as text')),
      el('button', { type: 'button', onclick: () => largeType(r.secretKey) }, icon('keyboard'), t('Large type')),
      el('button', { class: 'primary', type: 'button', onclick: () => d.close() }, t('Done')),
    ),
  )
}

// ---------- Passkeys and security keys (DESIGN "The web app", "Security keys") ----------

/** The add forms' drops of key answers they keep (a passkey made but not stored yet): nothing uses
 *  those once the form goes, at a lock, or when the page goes. */
const keptKeys = new Set()
const dropKeyAnswers = () => keptKeys.forEach((drop) => drop())
addEventListener('pagehide', dropKeyAnswers)
const forgetPasskeys = (gone) => gone?.passkeys?.forEach((cred) => forgetPasskey(gone.rpId, cred))
/** Settings again, with the accounts' keys as they are now, the focus on `where` if it was lost. */
async function redrawAccount(where = '.unlock-keys button') {
  ui.accounts = (await ask('state')).accounts
  renderDetail()
  if (document.activeElement === document.body) detail?.querySelector(where)?.focus()
}

/** The add button for the computer's own authenticator (PLATFORM.name), as extension/setup.js words it. */
const addPlatform = () => (PLATFORM.name === 'Windows Hello' ? t('Add Windows Hello') : t('Add a passkey'))

/** The passkeys and security keys that unlock `a` in this browser, with Remove, and a form to add either. */
function unlockKeys(a) {
  const msg = el('p', { class: 'note', role: 'status', 'aria-live': 'polite' })
  const name = input({ maxlength: 64, required: true })
  const pw = passwordField({ autocomplete: 'current-password' })
  const go = el('button', { class: 'primary', type: 'submit' })
  const intro = el('p', { class: 'note' })
  // What the form adds, and the key's answer, kept so a wrong password (or name) doesn't ask again.
  let kind = 'key'
  let got = null
  /** Forget a kept passkey answer. Not while adding: it's about to be stored. */
  const drop = () => {
    if (go.disabled) return
    keptKeys.delete(drop)
    if (got && kind === 'passkey') forgetPasskey(KEY_RP, got.cred)
    got = null
  }
  const form = el(
    'form',
    {
      class: 'key-add',
      hidden: true,
      onsubmit: async (e) => {
        e.preventDefault()
        busy(go, true)
        msg.className = 'note'
        try {
          if (!got) {
            msg.textContent = kind === 'passkey' ? t('Use {authenticator} when your browser asks. It asks twice.', { authenticator: PLATFORM.how ? t(PLATFORM.how) : t('a passkey') }) : t('Type your security key’s PIN and touch it when your browser asks. It asks twice.')
            got = await makeKey(await ask('keyAdding', { key: a.key, name: name.value, kind }), kind)
            keptKeys.add(drop)
          }
          msg.textContent = t('Adding…')
          await ask('addKey', { key: a.key, name: name.value, kind, password: pw.input.value, ...got })
          // In use now: a redraw, or a lock, must not forget it.
          got = null
          keptKeys.delete(drop)
          say(t('{key} unlocks {name} in this browser now.', { key: name.value.trim(), name: a.username }))
          redrawAccount()
        } catch (x) {
          msg.className = 'error'
          msg.textContent = keyError(x, [kind])
        } finally {
          busy(go, false)
          // Locked meanwhile: nothing will use what it kept.
          if (!form.isConnected) drop()
        }
      },
    },
    intro,
    field(t('Name for this key'), name),
    field(t('Password for {name}', { name: a.username }), pw.box),
    el('div', { class: 'actions' }, go, el('button', { type: 'button', onclick: () => (drop(), (form.hidden = true)) }, t('Cancel'))),
  )
  /** Open the form for `k`, or close it if it's open for `k` already. */
  const open = (k) => {
    // Not while adding: the kept answer is about to be stored, and must be neither dropped nor forgotten.
    if (go.disabled) return
    if (!form.hidden && kind === k) return (form.hidden = true)
    if (kind !== k) {
      drop()
      kind = k
      msg.textContent = ''
      name.value = k === 'passkey' ? cap(PLATFORM.name.replace(/^a /, '')) : ''
    }
    name.placeholder = k === 'passkey' ? '' : 'YubiKey'
    go.textContent = k === 'passkey' ? addPlatform() : t('Add key')
    intro.textContent =
      k === 'passkey'
        ? PLATFORM.how
          ? t('Your browser can save a passkey that unlocks {name} here instead of your Plaintext password, with {how}. It may sync to your other devices through your {sync}. Your Plaintext password still works, and it’s needed to sign in anywhere else.', { name: a.username, how: t(PLATFORM.how), sync: t(PLATFORM.sync) })
          : t('Your browser can save a passkey that unlocks {name} here instead of your Plaintext password. It may sync to your other devices through your {sync}. Your Plaintext password still works, and it’s needed to sign in anywhere else.', { name: a.username, sync: t(PLATFORM.sync) })
        : t('Your security key can unlock {name} here instead of the password, with its PIN and a touch. Your password still works, and it’s needed to sign in anywhere else.', { name: a.username })
    form.hidden = false
    name.focus()
  }
  // Offered only where the browser has an authenticator of the computer's own.
  const addPasskey = el('button', { type: 'button', hidden: true, onclick: () => open('passkey') }, icon('key-round'), addPlatform())
  platformAuthenticator().then((ok) => (addPasskey.hidden = !ok))
  const remove = async (k, btn) => {
    const sure = k.now
      ? t('Remove {key}? It won’t unlock {name} in this browser any more, and since {name} is unlocked with it, removing it locks {name} now.', { key: k.name, name: a.username })
      : t('Remove {key}? It won’t unlock {name} in this browser any more.', { key: k.name, name: a.username })
    if (!confirm(sure)) return
    busy(btn, true)
    try {
      const gone = await ask('removeKey', { key: a.key, name: k.name })
      if (gone?.kind === 'passkey') forgetPasskey(gone.rpId, gone.cred)
      say(t('Removed {name}.', { name: k.name }))
      // Unlocked with it, the account locked (and Plaintext with it, if it was the only one open).
      if (detail?.isConnected) redrawAccount()
    } catch (x) {
      msg.className = 'error'
      msg.textContent = explain(x)
      busy(btn, false)
    }
  }
  return el(
    'div',
    { class: 'unlock-keys' },
    !a.keys.length && el('p', { class: 'note' }, `${t('A passkey or a security key can unlock {name} in this browser instead of the password.', { name: a.username })} ${EXTENSION ? t('It works only in this browser’s extension.') : t('It works only here, on {host}.', { host: KEY_RP })}`),
    a.keys.length > 0 &&
      el(
        'ul',
        { class: 'accounts' },
        a.keys.map((k) =>
          el(
            'li',
            {},
            el('span', { class: 'device' }, icon('key-round'), el('span', {}, el('strong', {}, k.name), el('span', { class: 'note' }, `${cap(noun([k.kind]))} · ${t('added {date}', { date: new Date(k.added).toLocaleDateString(LOCALE) })}${k.now ? ` · ${t('unlocked with it now')}` : ''}`))),
            el('button', { type: 'button', class: 'danger', 'aria-label': t('Remove {kind} {name}', { kind: noun([k.kind]), name: k.name }), onclick: (e) => remove(k, e.currentTarget) }, t('Remove')),
          ),
        ),
      ),
    el('div', { class: 'actions' }, addPasskey, el('button', { type: 'button', onclick: () => open('key') }, icon('key-round'), t('Add a security key'))),
    form,
    msg,
  )
}

/** The account's security keys for signing in (DESIGN "Signing in with a security key"), its recovery
 *  codes and whether it refuses the approval page. Every change is signed with the password. */
async function drawSigninKeys(box, a) {
  box.replaceChildren(el('p', { class: 'note' }, t('Looking up your security keys…')))
  let k
  try {
    k = await ask('signinKeys', { key: a.key })
  } catch (x) {
    return box.isConnected && box.replaceChildren(el('p', { class: 'note' }, explain(x)), el('button', { type: 'button', onclick: () => drawSigninKeys(box, a) }, t('Try again')))
  }
  if (!box.isConnected) return
  const redraw = async () => {
    if (!box.isConnected) return
    await drawSigninKeys(box, a)
    if (document.activeElement === document.body) box.querySelector('button, input')?.focus()
  }
  /** Sign `action` with the password, then show new codes or say `done`. */
  const change = async (title, why, action, done) => {
    const r = await withPassword(a, title, why, (password) => ask('changeSigninKeys', { key: a.key, password, action }))
    // Locked meanwhile: nothing shows over the unlock page (new codes can be made again).
    if (!detail) return
    if (r?.codes.length) recoveryCodes(r.codes)
    else if (r) say(done)
    redraw()
  }
  // A web page can ask a key only for its own host: only a copy on the server's own address adds one (the extension, any).
  const here = keysFor(a.server)
  const add = here && el('button', { type: 'button', 'aria-label': t('Add a security key for signing in'), onclick: () => addSigninKey(a, k.keys, redraw) }, icon('key-round'), t('Add a security key'))
  const last = k.keys.length === 1 ? ` ${t('It’s the last one, so signing in won’t need a key any more, and the recovery codes stop working.')}` : ''
  const direct = el('input', {
    type: 'checkbox',
    checked: k.direct_only,
    onchange: () => {
      const on = direct.checked
      direct.checked = !on // until the server has it
      change(on ? t('Refuse the approval page') : t('Allow the approval page'), on ? t('Type your password to refuse sign-ins approved on {server}’s page.', { server: hostOf(a.server) }) : t('Type your password to allow sign-ins approved on {server}’s page.', { server: hostOf(a.server) }), { do: 'direct_only', on }, on ? t('Sign-ins approved on the server’s page are refused now.') : t('Sign-ins can be approved on the server’s page again.'))
    },
  })
  const parts = [
    el('p', { class: 'note' }, k.keys.length ? t('Signing in on a new device needs one of these keys, besides the password and Secret Key.') : t('Signing in on a new device needs only the password and Secret Key. With a security key added, it needs the key too.')),
    k.keys.length > 0 &&
      el(
        'ul',
        { class: 'accounts' },
        k.keys.map((s) =>
          el(
            'li',
            {},
            el('span', { class: 'device' }, icon('key-round'), el('span', {}, el('strong', {}, s.name), el('span', { class: 'note' }, `${t('For {site}', { site: s.rp_id })} · ${t('added {date}', { date: new Date(s.added * 1000).toLocaleDateString(LOCALE) })}`))),
            el('button', { type: 'button', class: 'danger', 'aria-label': t('Remove sign-in key {name}', { name: s.name }), onclick: () => change(t('Remove {name}', { name: s.name }), `${t('Type your password to remove {name}.', { name: s.name })}${last}`, { do: 'remove', id: s.id }, t('Removed {name}.', { name: s.name })) }, t('Remove')),
          ),
        ),
      ),
    add || el('p', { class: 'note' }, t('Add one with the Plaintext CLI: plaintext signin-key add NAME.')),
    k.keys.length > 0 && [
      el('p', { class: 'note' }, t('{n} recovery codes left. Each one signs in once in place of a key.', { n: k.codes_left })),
      el('div', { class: 'actions' }, el('button', { type: 'button', onclick: () => change(t('New recovery codes'), t('Type your password to make new recovery codes. The ones you have now stop working.'), { do: 'codes' }, '') }, t('New recovery codes'))),
      el('label', { class: 'check' }, direct, t('Refuse sign-ins approved on the server’s page')),
      el('p', { class: 'note' }, t('Then only a key asked by the device signing in, or a recovery code, finishes a sign-in, so nobody can trick you into approving theirs. An iPad away from Plaintext Cloud, and this web app away from your server’s own address, can then sign in only with a recovery code.')),
    ],
  ]
  box.replaceChildren(...parts.flat().filter(Boolean))
}

/** Add the plugged-in security key for signing in: its name and the password, then two touches. */
function addSigninKey(a, existing, done) {
  const name = input({ maxlength: 64, placeholder: 'YubiKey' })
  const pw = passwordField({ autocomplete: 'current-password' })
  const err = el('p', { class: 'error', role: 'alert' })
  const msg = el('p', { class: 'note', role: 'status', 'aria-live': 'polite' })
  const go = el('button', { class: 'primary', type: 'submit' }, t('Add key'))
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        err.textContent = ''
        if (!name.value.trim()) return (err.textContent = t('Give the key a name.'))
        busy(go, true)
        d.hold(true)
        try {
          const req = await ask('signinKeyChallenge', { key: a.key, password: pw.input.value })
          msg.textContent = t('Touch your security key when your browser asks. It asks twice.')
          const c = await navigator.credentials.create({
            publicKey: {
              rp: { id: req.rpId, name: 'Plaintext' },
              user: { id: crypto.getRandomValues(new Uint8Array(16)), name: req.user, displayName: req.user },
              challenge: crypto.getRandomValues(new Uint8Array(32)),
              // What the server checks: ES256 and EdDSA.
              pubKeyCredParams: [
                { type: 'public-key', alg: -7 },
                { type: 'public-key', alg: -8 },
              ],
              authenticatorSelection: { authenticatorAttachment: 'cross-platform', residentKey: 'discouraged', userVerification: 'discouraged' },
              excludeCredentials: existing.filter((x) => x.rp_id === req.rpId).map((x) => ({ type: 'public-key', id: bytes(x.id) })),
              hints: ['security-key'],
              timeout: 120_000,
            },
          })
          // It proves it works before it's stored, so a key that would lock you out never is. Asked
          // only now, since the change must reach the server within 2 minutes of the challenge.
          const ch = await ask('signinKeyChallenge', { key: a.key })
          const proof = await touchKey({ rpId: ch.rpId, challenge: ch.challenge, allow: [b64(c.rawId)] })
          msg.textContent = t('Adding…')
          const r = await ask('changeSigninKeys', { key: a.key, password: pw.input.value, ts: ch.ts, action: { do: 'add', name: name.value.trim(), rp_id: ch.rpId, registration: b64(c.response.getAuthenticatorData()), proof } })
          // Locked meanwhile: nothing shows over the unlock page (new codes can be made again).
          if (!detail) return
          d.hold(false)
          d.close()
          if (r.codes.length) recoveryCodes(r.codes)
          else say(t('Added {name}.', { name: name.value.trim() }))
          done()
        } catch (x) {
          msg.textContent = ''
          err.textContent = x?.name === 'NotAllowedError' ? t('Your security key didn’t answer, or the request was cancelled. Try again.') : x?.name === 'InvalidStateError' ? t('This security key is already added.') : explain(x)
        } finally {
          d.hold(false)
          busy(go, false)
        }
      },
    },
    el('p', { class: 'note' }, t('Signing in to {name} on a new device will need this key or another one you add, besides the password and Secret Key.', { name: a.username })),
    field(t('Name for this key'), name),
    field(t('Password for {name}', { name: a.username }), pw.box),
    msg,
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))),
  )
  const d = sheet(t('Add a security key for signing in'), form)
  name.focus()
}

/** New recovery codes, shown this once. */
function recoveryCodes(codes) {
  const d = sheet(
    t('Recovery codes'),
    el('p', { class: 'note' }, t('Each code signs in once in place of your security key. Keep them somewhere safe outside Plaintext: they’re shown only now.')),
    el('ul', { class: 'codes mono' }, codes.map((c) => el('li', {}, c))),
    el(
      'div',
      { class: 'actions' },
      // Never cleared later, as the Emergency Kit: they're meant to be pasted somewhere safe.
      el('button', { type: 'button', onclick: () => copyToKeep(codes.join('\n')).then(() => say(t('Copied. Paste them somewhere safe outside Plaintext.')), () => say(t('Couldn’t copy. Select the codes and copy them yourself.'))) }, icon('copy'), t('Copy')),
      el('button', { class: 'primary', type: 'button', onclick: () => d.close() }, t('Done')),
    ),
  )
}

/** Your fingerprint, and the code others scan to verify you. */
async function drawMine(box, a) {
  let me
  try {
    me = await ask('me', { key: a.key })
  } catch (x) {
    return box.isConnected && box.replaceChildren(el('p', { class: 'note' }, explain(x)))
  }
  if (!box.isConnected) return
  box.replaceChildren(
    fingerprint(me.fingerprint),
    el('div', { class: 'verify-code' }, qr(me.code, t('Your verification code'))),
    el('p', { class: 'note' }, t('People who verify you compare this with what their Plaintext shows for you, or scan this code from their Verify screen.')),
  )
}

// ---------- People (UI.md "People") ----------

/** `dayOf`, for a day a server sent that may be past what JavaScript holds. */
const dayOr = (s) => dayOf(s) ?? t('a day this browser can’t show')
const LEAVING = t('They keep the team’s cover for as long as they were in it, up to 30 days, then their own plan applies. Their items stay theirs.')

/** An account's People page: its team and payment, then everyone, or one person of them (`ui.person`). Drawn as it's
 *  opened and after each change here, never by a sync. */
function peoplePage() {
  const a = ui.accounts.find((x) => x.key === ui.account && x.unlocked)
  if (!a) return (ui.which = 'settings'), (ui.account = null), settingsPage()
  const box = el('div', { class: 'people-box' })
  box.addEventListener('focusin', (e) => (box.at = [controlKey(e.target), alike(box, controlKey(e.target)).indexOf(e.target)]))
  drawPeople(box, a)
  const back = ui.person ? iconButton('arrow-left', t('Back to People'), closePerson) : iconButton('arrow-left', t('Back'), () => go({ which: 'all' }), 'icon-btn only-narrow')
  return el(
    'article',
    { class: 'item settings' },
    el('header', { class: 'item-head' }, back, el('div', {}, el('h2', { tabindex: -1 }, ui.person ?? t('People')), el('p', { class: 'muted' }, t('{name} on {server}', { name: a.username, server: hostOf(a.server) })))),
    box,
  )
}

/** Back from someone's page to everyone, on their row. */
function closePerson() {
  const name = ui.person
  ui.person = null
  renderDetail()
  detail.querySelector(`.people-box [data-person="${CSS.escape(name)}"]`)?.focus()
}

/** What the page's controls are found again by after it's drawn anew. */
const controlKey = (x) => x.getAttribute('aria-label') ?? x.dataset.person ?? x.textContent
/** Those with one key: two vaults may have the same name. */
const alike = (box, key) => [...box.querySelectorAll('button, select')].filter((x) => controlKey(x) === key)

/** Draws the People page. After a `change`, which made what was read last wrong, that stays with its controls off until
 *  it's read again; otherwise it shows at once meanwhile. */
async function drawPeople(box, a, change) {
  const turn = (box.turn = (box.turn ?? 0) + 1)
  const show = () => {
    // Drawing again (or turning them off) takes the focus with it: back to the same control, or the page's name.
    const lost = box.at && (box.contains(document.activeElement) || document.activeElement === document.body)
    const p = ui.person && ui.people.people.find((x) => x.username === ui.person)
    fill(box, ...(ui.person ? (p ? personPart(box, a, p) : [el('p', { class: 'note' }, t('They’re not on your People page any more.'))]) : everyonePart(box, a, ui.people)))
    if (lost) (alike(box, box.at[0])[box.at[1]] ?? detail.querySelector('h2'))?.focus()
  }
  if (change) {
    ui.people = null
    for (const b of box.querySelectorAll('button, select')) b.disabled = true
  } else if (ui.people?.key === a.key) show()
  else box.replaceChildren(skeleton())
  try {
    const got = await ask('peoplePage', { key: a.key })
    // A change since then draws the page itself.
    if (!box.isConnected || box.turn !== turn) return
    ui.people = { ...got, key: a.key }
    show()
  } catch (x) {
    if (box.isConnected && box.turn === turn) fill(box, el('p', { class: 'note' }, explain(x)), el('button', { type: 'button', onclick: () => drawPeople(box, a, true) }, t('Try again')))
  }
}

/** Runs one change from button `b` on the People page, says `done` and draws the page again. */
async function peopleDo(box, a, b, method, args, done) {
  busy(b, true)
  // What's being read is from before this.
  box.turn++
  try {
    await ask(method, { key: a.key, ...args })
    if (done) say(done)
    drawPeople(box, a, true)
    return true
  } catch (x) {
    say(explain(x))
    drawPeople(box, a)
  }
}
const textButton = (label, ico, onclick, cls, name) => el('button', { type: 'button', class: cls, 'aria-label': name, onclick: (e) => onclick(e.currentTarget) }, ico && icon(ico), label)

function everyonePart(box, a, page) {
  const own = page.teams?.team?.is_owner
  const heads = { team: t('In your team'), invited: t('Invited'), other: page.teams && t('Other people'), disabled: t('Disabled') }
  const row = (p) =>
    el(
      'li',
      {},
      el(
        'button',
        { type: 'button', class: 'person open-vault', 'data-person': p.username, onclick: () => ((ui.person = p.username), renderDetail(), detail.querySelector('h2')?.focus()) },
        icon(p.agent ? 'key-round' : 'user'),
        el('span', {}, el('strong', {}, p.username), el('span', { class: 'note' }, aboutPerson(p, false))),
      ),
      !p.agent && p.group !== 'disabled' && (p.verified ? verifiedBadge() : el('span', { class: 'warn' }, t('Not verified'))),
    )
  // An invite link nobody has used yet: until when it works and what it gives, with *Copy link* and *Take back*.
  const link = (l) => {
    const id = `link-${l.id}`
    const about = [t('until {date}', { date: dayOr(l.expires) }), l.team && page.teams?.team && t('a seat in {team}', { team: page.teams.team.name }), l.vaults.map((name) => vaultName({ name })).join(', ')]
    const back = (b) => {
      if (confirm(`${t('Take this invite link back?')}\n\n${t('Nobody can sign up with it any more.')}`)) peopleDo(box, a, b, 'teamDo', { action: 'take_back', arg: l.id }, t('Took the invite link back.'))
    }
    return el(
      'li',
      {},
      el('span', { class: 'person' }, icon('link'), el('span', {}, el('strong', {}, t('Invite link')), el('span', { class: 'note', id }, cap(about.filter(Boolean).join(' · '))))),
      l.link && el('button', { type: 'button', 'aria-describedby': id, onclick: () => copy(l.link) }, icon('copy'), t('Copy link')),
      el('button', { type: 'button', class: 'danger', 'aria-describedby': id, onclick: (e) => back(e.currentTarget) }, t('Take back')),
    )
  }
  return [
    el('div', { class: 'actions' }, textButton(t('Add people'), 'user-plus', () => addPeople(a, page, () => drawPeople(box, a, true)), 'primary')),
    page.teams && teamPart(box, a, page),
    ...Object.entries(heads).flatMap(([group, title]) => {
      const some = page.people.filter((p) => p.group === group)
      const links = group === 'invited' ? page.links : []
      return some.length + links.length ? [title && el('h3', {}, title), some.length > 0 && el('ul', { class: 'people sharing' }, some.map(row)), links.length > 0 && el('ul', { class: 'people' }, links.map(link))] : []
    }),
    !page.people.length && !page.links.length && el('p', { class: 'note' }, t('Nobody here yet. Add people to share your vaults with them.')),
    own &&
      el(
        'div',
        { class: 'actions' },
        textButton(t('Delete team'), 'trash-2', async (b) => {
          const name = page.teams.team.name
          if (!confirm(t('Delete {team}? Its subscription is cancelled, and everyone in it keeps its cover for as long as they were in it, up to 30 days. Nobody’s items or vaults change.', { team: name }))) return
          peopleDo(box, a, b, 'teamDo', { action: 'delete' }, t('{team} is deleted.', { team: name }))
        }, 'danger'),
      ),
  ]
}

/** What someone is, in a line: on their page (`full`) with where they stand, which the list's headings say, and in the
 *  list with how many vaults they're in. */
function aboutPerson(p, full) {
  const m = p.member
  const n = p.vaults.filter((v) => v.role).length
  return cap(
    [
      p.agent && t('agent of {name}', { name: p.owner }),
      p.admin && t('admin'),
      full && p.disabled && t('disabled'),
      full && p.group === 'invited' && t('Invited'),
      full && m && t('joined {date}', { date: dayOr(m.joined) }),
      m && (m.last_active ? t('last signed in {date}', { date: dayOr(m.last_active) }) : t('never signed in')),
      m && !m.covered && t('No seat'),
      !full && !p.agent && n > 0 && t('{n} vaults', { n }),
    ]
      .filter(Boolean)
      .join(' · '),
  )
}

/** The team, its seats and payment, on top of People: the owner's; a member's team and Leave; an invitee's Join and
 *  Decline. Paying always shows here: the web app sells outside any store. */
function teamPart(box, a, { teams: v }) {
  const redraw = () => drawPeople(box, a, true)
  const run = (b, action, arg, done) => peopleDo(box, a, b, 'teamDo', { action, arg }, done)
  // Off the Inbox and its count as well, whatever a fetch that's running says.
  const answer = async (b, action, i, done) => {
    // Refused, it may be gone: the Inbox is read again.
    if (!(await run(b, action, i.team, done))) return loadInbox()
    inboxRun++
    ui.inbox = ui.inbox.filter((x) => x.key !== a.key || x.id !== i.team)
    badge()
    renderSide()
    action === 'join' ? syncNow() : loadInbox()
  }
  const invites = v.invites.map((i) =>
    el(
      'div',
      { class: 'team-invite' },
      el('p', {}, t('{owner}’s team {team} invites you.', { owner: i.owner, team: el('strong', {}, i.name) })),
      el(
        'div',
        { class: 'actions' },
        textButton(t('Join'), 'users', async (b) => {
          if (!confirm(t('Join {owner}’s team {team}? It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it.', { owner: i.owner, team: i.name }))) return
          await answer(b, 'join', i, t('You’re in {owner}’s team {team} now.', { owner: i.owner, team: i.name }))
        }, 'primary'),
        textButton(t('Decline'), null, (b) => answer(b, 'decline', i, t('Declined {owner}’s team {team}.', { owner: i.owner, team: i.name }))),
      ),
    ),
  )
  const team = v.team
  const part = (...kids) => el('section', { class: 'team-box', 'aria-label': t('Team') }, el('h3', {}, t('Team')), invites, kids)
  if (!team) {
    return part(
      !invites.length && el('p', { class: 'note' }, t('Pay for your family or team: one person pays for everyone’s plan, and nobody can see anyone else’s items.')),
      !invites.length && textButton(t('Make a team'), 'users', () => newTeam(a, redraw)),
    )
  }
  // Whether and until when it's paid for, as whole sentences: one node for the team's name, for el().
  const paid = { owner: team.owner, team: el('strong', {}, team.name), date: team.until == null ? '' : dayOr(team.until) }
  if (!team.is_owner) {
    return part(
      el('p', {}, team.until == null ? t('You’re in {owner}’s team {team}, not paid for yet.', paid) : team.paid ? t('You’re in {owner}’s team {team}, paid until {date}.', paid) : t('You’re in {owner}’s team {team}, its payment ran out on {date}.', paid)),
      // A former owner whose card still pays for it (a handover) manages that subscription, and leaving cancels it.
      manageLink(team),
      textButton(t('Leave team'), 'log-out', async (b) => {
        const paying = team.bought ? ` ${t('Your subscription for it is cancelled, so it runs out unless its owner subscribes.')}` : ''
        if (!confirm(`${t('Leave {owner}’s team {team}? It keeps paying for your plan for as long as you were in it, up to 30 days, then your own plan applies. Your items stay yours.', { owner: team.owner, team: team.name })}${paying}`)) return
        run(b, 'leave', '', t('You’ve left {team}.', { team: team.name }))
      }, 'danger'),
    )
  }
  const seats = `${t('{n} seats paid for', { n: team.seats })}${team.asked !== team.seats ? ` ${t('({count} asked for)', { count: team.asked })}` : ''}`
  let pay = null
  try {
    if (team.checkout) pay = el('a', { href: team.checkout, target: '_blank', rel: 'noopener noreferrer' }, t('Pay for {n} seats at {host}', { n: team.asked, host: new URL(team.checkout).host }), icon('external-link'))
  } catch {}
  return part(
    el('p', {}, team.until == null ? t('{team}: {seats}, not paid for yet.', { ...paid, seats }) : team.paid ? t('{team}: {seats}, paid until {date}.', { ...paid, seats }) : t('{team}: {seats}, its payment ran out on {date}.', { ...paid, seats })),
    el('p', { class: 'note' }, t('You count as one. On Plaintext Cloud each costs $0.99 a month or $3.49 a year.')),
    team.until == null && el('p', { class: 'note' }, t('Once it’s paid for, invite the people it pays for.')),
    pay && el('p', {}, pay),
    manageLink(team),
    el('div', { class: 'actions' }, textButton(t('Seats'), 'credit-card', () => teamSeats(a, team, redraw))),
  )
}

/** Someone's page: every vault they're in with their role there, and what you can do about them. */
function personPart(box, a, p) {
  const name = p.username
  const redraw = () => drawPeople(box, a, true)
  const run = (b, method, args, done) => peopleDo(box, a, b, method, args, done)
  const team = ui.people.teams?.team
  const theirs = p.vaults.filter((v) => v.role)
  const vault = (v) => {
    const title = vaultName(v)
    const live = !v.expires || v.expires > Date.now() / 1000
    const change = async (x, method, args, done) => {
      // One change at a time, and the vault's key is replaced meanwhile.
      for (const b of box.querySelectorAll('button, select')) b.disabled = true
      await run(x, method, { vault: v.id, username: name, ...args }, done)
      renderSide()
    }
    const roles = v.manage && choose(Object.entries(ROLES), v.role, t('Access to {vault}', { vault: title }))
    if (roles) {
      roles.onchange = () => {
        const role = roles.value
        const said = { name, vault: title }
        // When it ends stays as it was, but an owner's access never does.
        change(roles, 'shareVault', { role, expires: role === 'owner' ? null : v.expires }, role === 'reader' ? t('{name} can view {vault} now.', said) : role === 'writer' ? t('{name} can edit {vault} now.', said) : t('{name} can manage {vault} now.', said))
      }
    }
    const remove =
      v.manage &&
      textButton(t('Remove'), null, (b) => {
        if (!confirm(t('Remove {name} from {vault}? The vault gets a new key, so they can’t open anything added from now on. Anything they already saw may still be on their devices.', { name, vault: title }))) return
        change(b, 'revoke', {}, t('Removed {name}. The vault has a new key.', { name }))
      }, 'danger', t('Remove from {vault}', { vault: title }))
    const note = [!roles && ROLES[v.role], v.expires && (live ? t('until {date}', { date: day(v.expires) }) : t('expired {date}', { date: day(v.expires) }))].filter(Boolean).join(' · ')
    return el('li', {}, el('span', { class: 'person' }, icon('folder'), el('span', {}, el('strong', {}, title), note && el('span', { class: 'note' }, note))), roles, remove)
  }
  const teamActions = team?.is_owner && [
    p.member && textButton(t('Hand over the team'), 'users', () => teamOwner(a, team, name, redraw)),
    p.member && textButton(t('Remove from team'), 'user-x', () => removeFromTeam(a, name, redraw), 'danger'),
    p.group === 'invited' && textButton(t('Cancel invite'), null, (b) => run(b, 'teamDo', { action: 'uninvite', arg: name }, t('{name} isn’t invited any more.', { name }))),
  ]
  return [
    el('p', { class: 'muted' }, aboutPerson(p, true)),
    !p.agent &&
      el(
        'div',
        { class: 'person-verify' },
        p.verified ? verifiedBadge() : [el('p', { class: 'note' }, t('Verify them first if you can, so your server can’t swap their key for its own.')), textButton(t('Verify'), 'shield-check', () => verifySheet(a.key, name, redraw), 'warn', t('Verify {name}', { name }))],
      ),
    !p.agent && el('h3', {}, t('Vaults they can open')),
    !p.agent && (theirs.length ? el('ul', { class: 'people' }, theirs.map(vault)) : el('p', { class: 'note' }, t('You share no vault with them.'))),
    theirs.some((v) => v.manage) && el('p', { class: 'note' }, t('Lowering someone’s access replaces the vault key, as removing them does.')),
    !p.agent && !p.disabled && p.vaults.some((v) => !v.role) && el('div', { class: 'actions' }, textButton(t('Share a vault'), 'user-plus', () => addPeople(a, ui.people, redraw, p), 'primary')),
    teamActions && teamActions.some(Boolean) && [el('h3', {}, t('Team')), el('div', { class: 'actions' }, teamActions)],
    adminActions(a, p, run, redraw),
  ]
}

/** The server admin's *Disable*, then *Enable* or *Delete*. */
function adminActions(a, p, run, redraw) {
  if (!ui.people.admin) return null
  const name = p.username
  return [
    el('h3', {}, t('Account')),
    el(
      'div',
      { class: 'actions' },
      p.disabled && textButton(t('Enable'), null, (b) => run(b, 'enableUser', { username: name }, t('{name} can sign in again.', { name })), null, t('Enable {name}', { name })),
      p.disabled
        ? textButton(t('Delete'), 'trash-2', async () => {
            const why = p.agent
              ? t('This deletes the agent {name} for good, so its key never works again. Nobody can undo this.', { name })
              : t('This deletes {name}’s account for good, with its agents, inbox and share links, and every vault nobody else uses. Vaults they share stay with the other members. Nobody can undo this or recover the data.', { name })
            const done = await withPassword(a, t('Delete {name}?', { name }), why, (password) => ask('deleteUser', { key: a.key, username: name, password }).then(() => true), t('Delete'), 'primary danger-fill')
            if (done) (say(t('Deleted {account}.', { account: name })), (ui.person = ui.people = null), renderDetail(), detail.querySelector('h2')?.focus())
          }, 'danger', t('Delete {name}', { name }))
        : textButton(t('Disable'), null, (b) => {
            const what = p.agent
              ? t('The agent can’t sign in any more. You can enable it again here, or delete it.')
              : `${t('They can’t sign in or sync any more, on any device. You can enable them again here, or delete the account.')}\n\n${t('This also ends a team they own and their Stripe subscription, and turns off their agents. Enabling them again doesn’t bring those back.')}`
            if (confirm(`${t('Disable {name}?', { name })}\n\n${what}`)) run(b, 'disableUser', { username: name }, t('Disabled {name}.', { name }))
          }, 'danger', t('Disable {name}', { name })),
    ),
  ]
}

/** *Add people*: by username or with an invite link, the vaults to share with them at once, and a seat in your team,
 *  buying one when none is free. With `person` (someone's page), only vaults for them. */
function addPeople(a, page, done, person) {
  const team = !person && page.teams?.team?.is_owner && page.teams.team
  const buy = page.seat === 'buy'
  let link = false
  const err = el('p', { class: 'error', role: 'alert' })
  // Not a submit button: Enter in a field submits the form, and only pressing the button may buy a seat.
  const go = el('button', { class: 'primary', type: 'button', onclick: () => add() })
  const seat = el('input', { type: 'checkbox', checked: buy || page.seat === 'free', disabled: !buy && page.seat !== 'free', onchange: () => draw() })
  const price = el('p', { class: 'note' }, t('One more seat costs $0.99 a month or $3.49 a year on Plaintext Cloud. Your card is charged for it right away.'))
  // The vaults you can share, each with what they get.
  const offered = (person ? person.vaults.filter((v) => !v.role) : (ui.vaults?.find((x) => x.key === a.key)?.vaults ?? []).filter(manages)).map((v) => ({ id: v.id, name: vaultName(v), pick: choose([['', t('No access')], ...Object.entries(ROLES)], '', t('Access to {vault}', { vault: vaultName(v) })) }))
  for (const v of offered) v.pick.onchange = () => draw()
  const picked = () => offered.filter((v) => v.pick.value).map((v) => ({ id: v.id, role: v.pick.value }))
  const find = person ? null : finder(a.key, () => draw())
  const tab = (on, label) => el('label', {}, el('input', { type: 'radio', name: 'add-how', checked: on === link, onchange: () => ((link = on), (err.textContent = ''), draw()) }), label)
  const linkNote = el('p', { class: 'note' }, t('For someone new to Plaintext: they sign up with it, and the two of you are verified to each other. It works once, for 7 days.'))
  const later = el('p', { class: 'note' }, t('They get the vaults the next time you open Plaintext after they sign up. Until then, whoever has the link can use it, so send it only to them.'))
  const joins = el('p', { class: 'note' }, t('They join from People in their own Plaintext.'))
  const draw = () => {
    if (find) find.hidden = link
    linkNote.hidden = !link
    later.hidden = !link || !picked().length
    const seated = team && seat.checked
    price.hidden = !seated || !buy
    joins.hidden = !seated
    go.replaceChildren(icon(link ? 'link' : 'user-plus'), seated && buy ? t('Add a seat and invite') : link ? t('Make an invite link') : seated ? t('Invite') : t('Share'))
    go.disabled = !link && ((!person && !find.found) || (!seated && !picked().length))
  }
  const shown = el('div', { class: 'device-code' })
  const buying = () => !!team && buy && seat.checked
  const add = async () => {
    if (go.disabled) return
    const name = person?.username ?? find.found?.username
    const seated = !!team && seat.checked
    err.textContent = ''
    busy(go, true)
    d.hold(true)
    // Nothing in it changes mid-call: the button would come back, and what came of it would show as something else.
    form.inert = true
    try {
      const got = await ask('addPeople', { key: a.key, what: { username: link ? undefined : name, team: seated, seats: seated && buy ? page.next_seats : null, vaults: picked() } })
      done()
      renderSide()
      if (!link) {
        d.hold(false)
        say(seated ? t('Invited {name}.', { name }) : t('Shared with {name}.', { name }))
        return d.close()
      }
      form.replaceWith(shown)
      fill(
        shown,
        qr(got, t('Invite code')),
        el('code', { class: 'invite mono' }, got),
        el('p', { class: 'note' }, t('Send it to them yourself. They scan the code with Plaintext as they create their account, or paste it there.')),
        el(
          'div',
          { class: 'actions' },
          el('button', { type: 'button', class: 'primary', onclick: () => copy(got) }, icon('copy'), t('Copy invite')),
          navigator.share && el('button', { type: 'button', onclick: () => navigator.share({ text: got }).catch(() => {}) }, icon('share-2'), t('Share invite')),
          el('button', { type: 'button', onclick: () => (d.hold(false), d.close()) }, t('Done')),
        ),
      )
      shown.querySelector('button').focus()
      // The button that opened this was drawn again behind it.
      d.addEventListener('close', () => document.activeElement === document.body && detail?.querySelector('.people-box button')?.focus())
    } catch (x) {
      err.textContent = explain(x)
      // What did work shows behind it, a seat bought too: the next try doesn't buy another.
      done()
    } finally {
      // The link shows only here: only Done closes it.
      d.hold(shown.isConnected)
      form.inert = false
      busy(go, false)
      if (d.isConnected) draw()
    }
  }
  const form = el(
    'form',
    { onsubmit: (e) => (e.preventDefault(), buying() || add()) },
    !person && page.link && el('div', { class: 'segmented', role: 'radiogroup', 'aria-label': t('How to add them') }, tab(false, t('By username')), tab(true, t('With a link'))),
    find,
    linkNote,
    team && page.seat !== 'unpaid' && el('label', { class: 'check' }, seat, ' ', t('Give them a seat in {team}', { team: team.name })),
    team && page.seat === 'unpaid' && el('p', { class: 'note' }, t('Once it’s paid for, invite the people it pays for.')),
    team && page.seat === 'full' && el('p', { class: 'note' }, t('No seat is free in {team}. Remove someone, cancel an invite or add seats first.', { team: team.name })),
    joins,
    offered.length > 0 && el('h3', {}, t('Vaults to share')),
    el('ul', { class: 'people' }, offered.map((v) => el('li', {}, el('span', { class: 'person' }, icon('folder'), el('strong', {}, v.name)), v.pick))),
    later,
    price,
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))),
  )
  const d = sheet(person ? t('Share with {name}', { name: person.username }) : t('Add people'), form)
  draw()
  find?.input.focus()
}

/** *Manage subscription* (Stripe's portal), for whoever bought the team's subscription, owner or not. */
function manageLink(team) {
  try {
    return team.manage && el('p', {}, el('a', { href: team.manage, target: '_blank', rel: 'noopener noreferrer' }, t('Manage subscription at {host}', { host: new URL(team.manage).host }), icon('external-link')))
  } catch {}
}

/** A sheet with a form: `body`, then `go`, which runs `run` and closes it, or shows why not. */
function formSheet(title, body, go, run, ...after) {
  const err = el('p', { class: 'error', role: 'alert' })
  const ok = el('button', { class: 'primary', type: 'submit' }, go)
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        busy(ok, true)
        d.hold(true)
        err.textContent = ''
        try {
          await run()
          d.hold(false)
          d.close()
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          d.hold(false)
          busy(ok, false)
        }
      },
    },
    body,
    err,
    el('div', { class: 'actions' }, ok, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))),
  )
  const d = sheet(title, form, ...after)
  return d
}

/** Make a team: its name and how many people it pays for, the owner included. */
function newTeam(a, done) {
  const name = input({ required: true, maxlength: 64 })
  const seats = input({ type: 'number', min: 1, max: 100000, value: 2, required: true, inputmode: 'numeric' })
  formSheet(
    t('Make a team'),
    [
      el('p', { class: 'note' }, t('For your family or team. You pay for everyone’s plan, and nobody can see anyone else’s items.')),
      field(t('Name'), name),
      field(t('People'), seats, t('You count as one. On Plaintext Cloud each costs $0.99 a month or $3.49 a year.')),
    ],
    t('Make team'),
    async () => {
      await ask('teamDo', { key: a.key, action: 'create', arg: JSON.stringify({ name: name.value.trim(), seats: +seats.value }) })
      done()
    },
  )
  name.focus()
}

/** Remove someone from the team, and from the vaults you own that list them (with a new key), if you like. */
async function removeFromTeam(a, username, done) {
  let ids
  try {
    ids = await ask('teamDo', { key: a.key, action: 'vaults', arg: username })
  } catch (x) {
    return say(explain(x))
  }
  // What's still to do survives a failed try: the team won't remove them twice, and each vault once.
  const vaults = ids.map((id) => ({ id, name: vaultOf(a.key, id)?.name || t('Unnamed vault') }))
  let removed = false
  const also = el('input', { type: 'checkbox', checked: true })
  const names = el('span', {}, vaults.map((v) => v.name).join(', '))
  formSheet(
    t('Remove {name}?', { name: username }),
    [el('p', {}, LEAVING), vaults.length > 0 && el('label', { class: 'check' }, also, ' ', t('Also remove them from {vaults} (each gets a new key)', { vaults: names }))],
    t('Remove'),
    async () => {
      if (!removed) {
        // Out already (they left, or another device removed them): the vaults are what's left.
        await ask('teamDo', { key: a.key, action: 'remove', arg: username }).catch((x) => {
          if (!/aren.t in the team/.test(x?.message)) throw x
        })
        removed = true
        done()
      }
      if (!also.checked || !vaults.length) return say(t('{name} is out of your team.', { name: username }))
      try {
        while (vaults.length) {
          await ask('revoke', { key: a.key, vault: vaults[0].id, username })
          vaults.shift()
          names.textContent = vaults.map((v) => v.name).join(', ')
        }
      } catch (x) {
        throw new Error(t('{name} is out of your team, but still in {vaults}: {error}', { name: username, vaults: names.textContent, error: explain(x) }))
      } finally {
        done()
        renderSide()
      }
      say(t('{name} is out of your team and its vaults.', { name: username }))
    },
  )
}

/** How many people the team pays for. Once it pays, Stripe charges or credits the difference at once. */
function teamSeats(a, team, done) {
  const seats = input({ type: 'number', min: Math.max(1, team.members.length), max: 100000, value: Math.max(team.asked, team.seats), required: true, inputmode: 'numeric' })
  formSheet(
    t('Seats'),
    [field(t('People'), seats, team.paid && team.bought ? t('Your card is charged or credited the difference right away. Remove someone first to go below the people in it.') : t('What paying for the team buys. Remove someone first to go below the people in it.'))],
    t('Save'),
    async () => {
      await ask('teamDo', { key: a.key, action: 'seats', arg: String(+seats.value) })
      done()
    },
  )
  seats.select()
}

/** Hand the team to `name`, a member. */
function teamOwner(a, team, name, done) {
  formSheet(
    t('Hand over the team to {name}?', { name }),
    [el('p', {}, `${t('They manage it from then on.')}${team.bought ? ` ${t('Its subscription keeps billing your card until they subscribe themselves, and it’s cancelled then.')}` : ''}`)],
    t('Hand over'),
    async () => {
      await ask('teamDo', { key: a.key, action: 'owner', arg: name })
      say(t('{name} owns the team now.', { name }))
      done()
    },
  )
}

/** This account's devices, each but this browser with Sign out. */
async function drawSessions(box, a) {
  box.replaceChildren(el('p', { class: 'note' }, t('Looking up your devices…')))
  let list
  try {
    list = await ask('sessions', { key: a.key })
  } catch (x) {
    return box.isConnected && box.replaceChildren(el('p', { class: 'note' }, explain(x)), el('button', { type: 'button', onclick: () => drawSessions(box, a) }, t('Try again')))
  }
  if (!box.isConnected) return
  const out = (s, b) => {
    busy(b, true)
    ask('endSession', { key: a.key, id: s.id }).then(
      () => (drawSessions(box, a), say(t('Signed out {device}.', { device: s.device }))),
      (x) => (busy(b, false), say(explain(x))),
    )
  }
  box.replaceChildren(
    el(
      'ul',
      { class: 'accounts' },
      list.map((s) => {
        const b = !s.current && el('button', { type: 'button', class: 'danger', 'aria-label': t('Sign out {device}', { device: s.device }), onclick: () => out(s, b) }, t('Sign out'))
        const note = s.current ? t('This browser') : s.key ? t('{key} unlocks this browser with it', { key: s.key }) : t('Since {date}', { date: date(s.created * 1000) })
        return el('li', {}, el('span', { class: 'device' }, icon(s.current ? 'monitor' : 'smartphone'), el('span', {}, el('strong', {}, s.device), el('span', { class: 'note' }, note))), b)
      }),
    ),
  )
}

/** Change the account's password: the current one, then a new one as strong as signup asks. */
function changePassword(a) {
  const old = passwordField({ autocomplete: 'current-password' })
  const pw = passwordField({ scope: 'account', autocomplete: 'new-password' })
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'submit' }, t('Change password'))
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        err.textContent = ''
        if (strength(pw.input.value) < 50) return (err.textContent = t('That password is too easy to guess. Make it longer, or let the wand suggest one.'))
        busy(go, true)
        d.hold(true)
        try {
          await ask('changePassword', { key: a.key, old: old.input.value, password: pw.input.value })
          d.hold(false)
          d.close()
          ui.changed = a.key
          renderDetail()
          say(t('Password changed. Your other devices sign in again with it.'))
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          d.hold(false)
          busy(go, false)
        }
      },
    },
    el('p', { class: 'muted' }, t('{name} on {server}', { name: a.username, server: hostOf(a.server) })),
    field(t('Current password'), old.box),
    field(t('New password'), pw.box),
    el('p', { class: 'note' }, t('Your other devices sign in again with the new password. Your Secret Key stays the same.')),
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))),
  )
  const d = sheet(t('Change password'), form)
  old.input.focus()
}

/** Delete the account for good, with its password and its username typed out, as the CLI asks. */
function deleteAccount(a) {
  const who = t('{name} on {server}', { name: a.username, server: hostOf(a.server) })
  const pw = passwordField({ autocomplete: 'current-password' })
  const name = input({ autocapitalize: 'none' })
  const more = el('div')
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary danger-fill', type: 'submit' }, t('Delete account'))
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        err.textContent = ''
        if (name.value.trim() !== a.username) return (err.textContent = t('Type {name} to confirm.', { name: a.username }))
        busy(go, true)
        d.hold(true)
        try {
          forgetPasskeys(await ask('deleteAccount', { key: a.key, password: pw.input.value, username: name.value }))
          d.hold(false)
          d.close()
          ui.account = null
          say(t('Deleted {account}.', { account: who }))
          route()
        } catch (x) {
          err.textContent = explain(x)
          // Its session ended: it's locked now, so its page goes too.
          if (x.name === 'signed_out') (d.hold(false), d.close(), say(explain(x)), (ui.account = null), route())
        } finally {
          d.hold(false)
          busy(go, false)
        }
      },
    },
    el('p', {}, t('This deletes {account} for good, with its agents, inbox and share links, and every vault nobody else uses. Vaults you share stay with the other members. Nobody can undo this or recover the data.', { account: who })),
    more,
    field(t('Password'), pw.box),
    field(t('Type {name} to confirm', { name: a.username }), name),
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))),
  )
  const d = sheet(t('Delete account'), form)
  pw.input.focus()
  ask('deleteCheck', { key: a.key }).then(
    (c) =>
      more.replaceChildren(
        ...[
          c.plan &&
            el(
              'p',
              {},
              c.billed === 'play' || c.billed === 'apple'
                ? t('Its plan ends with it, but its {store} subscription doesn’t: cancel it first under Manage subscription, or it keeps renewing.', { store: c.billed === 'play' ? 'Google Play' : 'App Store' })
                : t('Its plan ends with it, and a subscription is cancelled right away. On Plaintext Cloud, the paid time it had left is refunded if you write to support@borodutch.com from the email address you paid with.'),
            ),
          c.limited && el('p', { class: 'note' }, t('A shared vault that counts against your storage is deleted for everyone if none of the others has room for it, unless you created it, still own it and this browser can open it: then your account can’t be deleted until one of them has room or you remove them.')),
        ].filter(Boolean),
      ),
    () => {},
  )
}

/** The plan at the top of an account's page (UI.md "Plan"), as of its last sync. Accounts without one show nothing about plans. */
async function renderPlans() {
  const plans = await ask('plans').catch(() => ({}))
  const page = detail?.querySelector('.settings')
  if (!page) return
  for (const box of page.querySelectorAll('[data-plan]')) {
    const p = plans[box.dataset.plan]
    box.replaceChildren(...(p ? planLines(p) : []))
    box.hidden = !p
  }
  page.dataset.plans = 'shown' // for the tests: the plans are in
}

/** A day (seconds since 1970) as people read it, or null past what JavaScript holds (any server can send one). */
const dayOf = (s) => {
  const d = new Date(s * 1000)
  return isNaN(d) ? null : d.toLocaleDateString(LOCALE, { dateStyle: 'medium' })
}

/** "Trial, until Dec 29, 2026" or "Personal, ended Dec 29, 2026", a trial's days left, the read-only
 *  note once it has lapsed, where to pay: only ever a Stripe page (the core drops any other), and where
 *  to manage the subscription: Stripe's portal or a store's page. */
function planLines(p) {
  // The plans' names, for the catalog: /* i18n */ 'Trial', /* i18n */ 'Personal', /* i18n */ 'Team'
  const name = t(p.name.charAt(0).toUpperCase() + p.name.slice(1))
  // A date past what JavaScript holds (any server can send one) shows as no end at all.
  const end = p.until == null ? null : new Date(p.until * 1000)
  const day = end && dayOf(p.until)
  // Calendar days to the day shown, so the two agree.
  const midnight = (d) => new Date(d.getFullYear(), d.getMonth(), d.getDate())
  const days = day ? Math.round((midnight(end) - midnight(new Date())) / 86_400_000) : -1 // -1: no end to count to
  const left = p.name === 'trial' && !p.lapsed && days >= 0 ? (days ? ` · ${t('{n} days left', { n: days })}` : ` · ${t('ends today')}`) : ''
  let pay = null
  let manage = null
  try {
    if (p.checkout) pay = el('a', { href: p.checkout, target: '_blank', rel: 'noopener noreferrer' }, t('Subscribe at {host}', { host: new URL(p.checkout).host }), icon('external-link'))
    if (p.manage) manage = el('a', { href: p.manage, target: '_blank', rel: 'noopener noreferrer' }, t('Manage subscription at {host}', { host: new URL(p.manage).host }), icon('external-link'))
  } catch {}
  return [
    el('p', {}, el('span', { class: 'muted' }, `${t('Plan:')} `), day ? (p.lapsed ? t('{plan}, ended {date}', { plan: name, date: day }) : t('{plan}, until {date}', { plan: name, date: day })) : name, el('span', { class: 'muted' }, left)),
    p.lapsed &&
      el(
        'p',
        { class: 'note' },
        t('This account is read-only until its plan is renewed. You can still read and export items and delete them for good, and new changes wait in this browser until then. If it stays read-only for 12 months with no sign-in, it may be deleted, along with the vaults nobody else uses.'),
      ),
    pay && el('p', {}, pay),
    manage && el('p', {}, manage),
  ].filter(Boolean)
}

// ---------- Agents and the audit log (UI.md "Agents") ----------

const NO_SHAREABLE = t('Make another vault to share first, with New vault in the sidebar: the one made when you signed up can’t be shared, since it holds the login for your Plaintext account.')

/** What an agent may see and change in a vault (UI.md "Agents"), each with its help, in the Linux app's words. */
const SEE = [
  ['names', t('Names only'), t('Titles, usernames, websites, tags and field names')],
  ['use', t('Use without seeing'), t('Secrets go into commands, never shown to it')],
  ['see', t('See'), t('Everything, as someone who can view')],
]
const CHANGE = [
  ['none', t('Nothing'), t("It can't change the vault")],
  ['add', t('Add new items'), t('Never changes or deletes an item')],
  ['edit', t('Edit'), t('Changes and merges items, deletes none (merged copies go to Archive)')],
  ['delete', t('Edit and delete'), t('Deleted items go to Recently Deleted')],
]
/** What it may see, as a summary starts: "Names only · adds items". */
const LEVEL = { names: t('Names only'), use: t('Uses without seeing'), see: t('Sees contents') }
/** What keys and the server enforce, and what only Plaintext's tools keep (DESIGN "Agents"), in short paragraphs. */
const ENFORCED = [
  t("Keys and the server enforce which vaults it's in, what it may change, Add new items only, and Ask me first."),
  t("What it may see, comparing values and tag limits hold only in Plaintext's own tools. Its key opens each whole vault, so code of its own could read everything there."),
  t('With code of its own, an agent that may change a vault could also make items vanish from it, as anyone who may change it can.'),
]
/** A new grant's start: secrets used, never shown, nothing changed. */
const START = { contents: 'use', changes: 'none', tags: [], ask: false, compare: false }
const EXPIRES = [['', t('Never')], [86_400, t('In a day')], [604_800, t('In a week')], [2_592_000, t('In 30 days')]]

/** "names only · adds items · tagged x · asks you first", as the Linux app says it mid-line, with the expiry. */
function policyText(p, expires) {
  const changes = { add: t('adds items'), edit: t('edits'), delete: t('edits and deletes') }
  const day = (s) => new Date(s * 1000).toLocaleDateString(LOCALE, { dateStyle: 'medium' })
  return [
    lowerWord(LEVEL[p.contents] ?? LEVEL.names),
    changes[p.changes] ?? t('no changes'),
    p.tags?.length && t('tagged {tags}', { tags: p.tags.join(', ') }),
    p.ask && t('asks you first'),
    p.compare && p.contents === 'names' && t('compares values'),
    expires != null && (expires > Date.now() / 1000 ? t('until {date}', { date: day(expires) }) : t('expired {date}', { date: day(expires) })),
  ]
    .filter(Boolean)
    .join(' · ')
}

/** An expiry to pick: the current one first when there is one, then Never and the rest. `.at()`: seconds since 1970, or null. */
function expiry(current) {
  const s = el('select', {}, current != null && el('option', { value: 'keep' }, t('Until {date}', { date: new Date(current * 1000).toLocaleDateString(LOCALE, { dateStyle: 'medium' }) })), EXPIRES.map(([v, l]) => el('option', { value: v }, l)))
  s.at = () => (s.value === 'keep' ? current : s.value ? Math.floor(Date.now() / 1000) + +s.value : null)
  return s
}

/** What an agent may see and change in one vault, its tags, Ask me first and Let it compare values, set as `p` says.
 *  `.policy()` reads them back. An organizer sees names only, whatever this says, so that can't change here. */
function accessFields(p, organizer) {
  const pick = (rows, value) => {
    const s = el('select', {}, rows.map(([v, l]) => el('option', { value: v, selected: v === value }, l)))
    const help = el('span', {})
    const show = () => (help.textContent = rows[s.selectedIndex][2])
    s.addEventListener('change', show)
    show()
    return [s, help]
  }
  const [see, seeHelp] = pick(SEE, organizer ? 'names' : p.contents)
  see.disabled = organizer
  const [change, changeHelp] = pick(CHANGE, p.changes)
  const [tagged, tags] = tagsField(t('Only items tagged (optional)'), { value: (p.tags ?? []).join(', ') }, () => {})
  const ask = el('input', { type: 'checkbox', checked: !!p.ask })
  const compare = el('input', { type: 'checkbox', checked: !!p.compare })
  // Only with names only: where it may use secrets, it could compare a value it chose with the others'.
  const comparing = el('div', {}, el('label', { class: 'check' }, compare, t('Let it compare values')), el('p', { class: 'note' }, t('With names only, it sees fingerprints instead of values. It can tell which items share a password, never what it is.')))
  const gate = () => {
    comparing.hidden = see.value !== 'names'
    if (comparing.hidden) compare.checked = false
  }
  see.addEventListener('change', gate)
  gate()
  return {
    el: [
      field(t('Can see'), see, seeHelp),
      field(t('Can change'), change, changeHelp),
      tagged,
      el('label', { class: 'check' }, ask, t('Ask me first')),
      el('p', { class: 'note' }, t('Each time it starts, it waits for you to allow it in your Inbox')),
      comparing,
    ],
    policy: () => ({
      contents: see.value,
      changes: change.value,
      tags: tags.value.split(',').map((x) => x.trim()).filter(Boolean),
      ask: ask.checked,
      compare: compare.checked && see.value === 'names',
    }),
  }
}

/** `vaults` to tick, each showing what the agent may do there once ticked. `.grants()`: `[{vault, policy}]`, ticked. */
function checklist(vaults, organizer, onTick) {
  const rows = vaults.map((v) => {
    const access = accessFields(START, organizer)
    const box = el('div', { class: 'agent-access', hidden: true }, access.el)
    const tick = el('input', { type: 'checkbox', onchange: () => ((box.hidden = !tick.checked), onTick()) })
    return { v, tick, access, el: el('div', { class: 'agent-vault' }, el('label', { class: 'check' }, tick, vaultName(v)), box) }
  })
  return {
    el: el('div', { class: 'stack' }, rows.map((r) => r.el)),
    grants: () => rows.filter((r) => r.tick.checked).map((r) => ({ vault: r.v.id, name: r.v.name, policy: r.access.policy() })),
  }
}

/** The vaults of account `a` it can give an agent: its own, never Account (it holds the account's own login), as the
 *  client knows them after its last sync (see agentsPage). */
const shareable = (list, a) => list.find((x) => x.key === a.key)?.vaults.filter(manages) ?? []

/** Every unlocked account's agents, with their access, last activity and an off switch; New agent; and a vault's activity. */
function agentsPage() {
  // Synced first: what agents did names items, and their child agents' vaults, as the last sync left them.
  const synced = syncNow()
  if (ui.agent) return agentPage(ui.agent, synced)
  const several = ui.accounts.length > 1
  const activity = el('div', {}, el('p', { class: 'note' }, t('Looking up your vaults…')))
  // The vaults as the client knows them now: the sidebar's copy may be from before a sync.
  ask('vaults')
    .catch(() => ui.vaults ?? [])
    .then((list) => {
      if (!activity.isConnected) return
      const owned = list.flatMap((a) => a.vaults.filter((v) => v.role === 'owner').map((v) => ({ ...v, key: a.key, label: several ? `${v.name} (${t('{name} on {server}', { name: a.username, server: hostOf(a.server) })})` : v.name })))
      const timeline = el('div', { class: 'timeline-box' })
      // First a vault others (or agents) may use: not the one made at signup, nor the Account vault (never shared).
      const first = Math.max(0, owned.findIndex((v) => !v.default && !v.account))
      const pick = el(
        'select',
        { onchange: () => drawAudit(timeline, owned[pick.selectedIndex]) },
        owned.map((v, i) => el('option', { selected: i === first }, v.label || t('Unnamed vault'))),
      )
      if (owned.length) drawAudit(timeline, owned[first])
      activity.replaceChildren(
        ...(owned.length
          ? [el('p', { class: 'note' }, t('What each member and agent did in a vault you own, newest first, as the server logs it: reads by agents, changes by everyone.')), field(t('Vault'), pick), timeline]
          : [el('p', { class: 'note' }, t('Only a vault’s owners see its activity, and you don’t own a vault here.'))]),
      )
    })
  return el(
    'article',
    { class: 'item settings agents' },
    el('header', { class: 'item-head' }, iconButton('arrow-left', t('Back'), () => ((ui.which = 'all'), refresh()), 'icon-btn only-narrow'), el('h2', {}, t('Agents'))),
    el('p', { class: 'note' }, t('An agent is an account for a script or an AI assistant. It reaches only the vaults you give it, until its access expires or you turn it off.')),
    ui.accounts.map((a) => {
      const box = el('div', { class: 'agents-box', 'data-key': a.key })
      if (a.unlocked) drawAgents(box, a, synced)
      else box.append(...lockedNote(a))
      const heading = several ? t('{name} on {server}', { name: a.username, server: hostOf(a.server) }) : t('Your agents')
      return el('section', { 'aria-label': heading }, el('h3', {}, heading), box)
    }),
    el('h3', {}, t('Activity')),
    activity,
  )
}

/** Focus is nowhere else (on the page itself, or in `box`, which a redraw replaced): a slow redraw mustn't pull it away. */
const idle = (box) => document.activeElement === document.body || box.contains(document.activeElement)

/** One account's agents, each with its access in a line, when it was last active and the off switch, opening its page;
 *  then New agent. */
async function drawAgents(box, a, synced) {
  box.replaceChildren(el('p', { class: 'note' }, t('Looking up your agents…')))
  let list
  try {
    await synced
    list = await ask('agents', { key: a.key, lang: LANG })
  } catch (x) {
    return box.isConnected && box.replaceChildren(el('p', { class: 'note' }, explain(x)), el('button', { type: 'button', onclick: () => drawAgents(box, a) }, t('Try again')))
  }
  if (!box.isConnected) return
  // One removed (turned off, in none of the vaults) is gone for good.
  list = list.filter(listed)
  const again = (focus) => box.isConnected && drawAgents(box, a).then(() => idle(box) && box.querySelector(focus)?.focus())
  const row = (ag) => {
    const one = ag.access.length === 1 && ag.access[0]
    const access = [one ? `${vaultName({ name: one.vault_name })} · ${policyText(one.policy)}` : ag.access.length ? t('{n} vaults', { n: ag.access.length }) : t('No vaults'), ag.children.length && t('{n} child agents', { n: ag.children.length })].filter(Boolean).join(' · ')
    return el(
      'li',
      { 'data-name': ag.name },
      el(
        'button',
        { type: 'button', class: 'nav device', onclick: () => openAgent(a, ag.name) },
        icon('bot'),
        el('span', {}, el('strong', {}, ag.name, ag.disabled && el('span', { class: 'muted' }, ` · ${t('Off')}`)), el('span', { class: 'note' }, access), el('span', { class: 'note' }, lastActive(ag.last_active))),
      ),
      // Its switch is off for good now, so focus goes to its row.
      offSwitch(a, ag, () => again(`.agent-list li[data-name="${CSS.escape(ag.name)}"] .nav`)),
    )
  }
  box.replaceChildren(
    list.length ? el('ul', { class: 'accounts agent-list' }, list.map(row)) : el('p', { class: 'note' }, t('No agents yet.')),
    el('button', { type: 'button', class: 'new-agent', onclick: (e) => newAgent(a, box, e.currentTarget, () => again('.new-agent')) }, icon('plus'), t('New agent')),
  )
}

/** Agents worth a row: one removed (turned off, with no vault left) is gone for good. */
const listed = (ag) => !(ag.disabled && !ag.access.length)
const lastActive = (when) => (when ? t('Last active {date}', { date: date(when * 1000) }) : t('Not used yet'))

/** An agent's off switch: off is for good, so it asks first. `done` once it's off. */
function offSwitch(a, ag, done) {
  const sw = el('input', { type: 'checkbox', role: 'switch', class: 'switch', checked: !ag.disabled, disabled: ag.disabled, 'aria-label': ag.name })
  sw.onchange = async () => {
    sw.checked = true
    if (!confirm(t('Turn off {name}? Its key stops working everywhere. This can’t be undone: make a new agent if you need one again.', { name: ag.name }))) return
    sw.disabled = true
    try {
      await ask('disableAgent', { key: a.key, name: ag.name })
      say(t('Turned off {name}.', { name: ag.name }))
      done()
    } catch (x) {
      sw.disabled = false
      say(explain(x))
    }
  }
  return sw
}

/** Open agent `name`'s page; Load more's pages are kept on `ui.agent` until the page is read again. */
function openAgent(a, name) {
  ui.agent = { key: a.key, name, older: [], more: null }
  renderDetail()
  document.querySelector('.agent-page h2')?.focus()
}

/** Back from an agent's page to the list, to the agent's row. */
function closeAgent() {
  const { name, key } = ui.agent ?? {}
  ui.agent = null
  renderDetail()
  const box = document.querySelector(`.agents-box[data-key="${CSS.escape(key ?? '')}"]`)
  // The list is drawn once its agents come.
  box && new MutationObserver((_, o) => {
    // Its row, or New agent once it's gone (removed).
    const drawn = box.querySelector('.new-agent')
    const b = box.querySelector(`.agent-list li[data-name="${CSS.escape(name)}"] .nav`) ?? drawn
    if (b && idle(box)) b.focus()
    if (drawn) o.disconnect()
  }).observe(box, { childList: true, subtree: true })
}

/** The agent's page (UI.md "Agents", as the Linux app has it): on or off, its access per vault, its child agents,
 *  what it did lately, and Remove agent. */
function agentPage(open, synced) {
  const a = ui.accounts.find((x) => x.key === open.key && x.unlocked)
  const box = el('div', { class: 'agents-box' })
  if (a) drawAgent(box, a, open, synced)
  else box.append(...lockedNote(open))
  return el(
    'article',
    { class: 'item settings agents agent-page' },
    el('header', { class: 'item-head' }, iconButton('arrow-left', t('Back'), closeAgent), el('h2', { tabindex: '-1' }, open.name)),
    box,
  )
}

async function drawAgent(box, a, open, synced) {
  if (!box.firstChild) box.append(el('p', { class: 'note' }, t('Looking up your agents…')))
  let list, vaults
  try {
    await synced
    ;[list, vaults] = await Promise.all([ask('agents', { key: a.key, lang: LANG }), ask('vaults').catch(() => ui.vaults ?? [])])
  } catch (x) {
    return box.isConnected && box.replaceChildren(el('p', { class: 'note' }, explain(x)), el('button', { type: 'button', onclick: () => drawAgent(box, a, open) }, t('Try again')))
  }
  if (!box.isConnected || ui.agent !== open) return
  const ag = list.find((x) => x.name === open.name)
  // Removed meanwhile (here, or on another device): back to the list.
  if (!ag || !listed(ag)) return closeAgent()
  // Load more's pages start over with each read: events that fell off the first page meanwhile would be a gap.
  open.older = []
  open.more = null
  const managed = shareable(vaults, a)
  const again = (focus) => box.isConnected && drawAgent(box, a, open).then(() => idle(box) && focus && box.querySelector(focus)?.focus())

  const status = el(
    'ul',
    { class: 'accounts agent-list' },
    el('li', { class: 'status', tabindex: '-1' }, el('span', { class: 'device' }, el('span', {}, el('strong', {}, ag.disabled ? t('Turned off') : t('On')), el('span', { class: 'note' }, lastActive(ag.last_active)))), offSwitch(a, ag, () => again('.status'))),
  )

  // Its access, a row per vault; in one this account can give it, Change.
  const more = ag.disabled ? [] : managed.filter((v) => !ag.access.some((x) => x.vault === v.id))
  const access = [
    el('h3', {}, t('Access')),
    ag.access.length
      ? el(
          'ul',
          { class: 'accounts agent-list' },
          ag.access.map((x) => {
            const vault = vaultName({ name: x.vault_name })
            return el(
              'li',
              { 'data-vault': x.vault },
              el('span', { class: 'device' }, el('span', {}, el('strong', {}, vault), el('span', { class: 'note' }, cap(policyText(x.policy, x.expires))))),
              !ag.disabled &&
                managed.some((v) => v.id === x.vault) &&
                el('button', { type: 'button', class: 'link', 'aria-label': `${t('Change')}: ${t('{name} in {vault}', { name: ag.name, vault })}`, onclick: () => changeAccess(a, ag, x, () => again(`li[data-vault="${x.vault}"] button`)) }, t('Change')),
            )
          }),
        )
      : el('p', { class: 'note' }, t('It has no vaults of yours.')),
    more.length > 0 && el('button', { type: 'button', class: 'give-more', onclick: () => giveAccess(a, ag, more, () => again('.give-more')) }, icon('plus'), t('Give access to more vaults')),
    ENFORCED.map((x) => el('p', { class: 'note' }, x)),
  ]

  // The child agents it made, each reading only copies of a few of its items (DESIGN "Agents").
  const kids = ag.children.length > 0 && [
    el('h3', { tabindex: '-1' }, t('Child agents')),
    el(
      'ul',
      { class: 'accounts agent-list' },
      ag.children.map((c) => {
        const rm = iconButton('trash-2', t('Remove {name}', { name: c.name }), async () => {
          if (!confirm(`${t('Remove {name}?', { name: c.name })}\n\n${t("Its key stops working everywhere and its copies are deleted. This can't be undone.")}`)) return
          busy(rm, true)
          try {
            await ask('removeChild', { key: a.key, name: c.name })
            say(t('Removed {name}', { name: c.name }))
            again('h3[tabindex]')
          } catch (x) {
            busy(rm, false)
            say(explain(x))
          }
        })
        const about = [LEVEL[c.level] ?? LEVEL.names, c.ask && t('asks you first'), c.expires && t('until {date}', { date: day(c.expires) }), lastActive(c.last_active)].filter(Boolean).join(' · ')
        return el('li', {}, el('span', { class: 'device' }, el('span', {}, el('strong', {}, c.name), el('span', { class: 'note' }, c.items.length ? c.items.join(', ') : t('No items')), el('span', { class: 'note' }, about))), rm)
      }),
    ),
    el('p', { class: 'note' }, t('{name} made these for its scripts. Each reads only up-to-date copies of the items listed.', { name: ag.name })),
    el('p', { class: 'note' }, t("They never get more than {name} may, and stop when {name}'s own access ends.", { name: ag.name })),
  ]

  const activity = el('div', {})
  drawActivity(activity, a, ag, open)

  // Remove, at the bottom, asked first: its key stops working and it leaves every vault this account can take it out of.
  const out = ag.access.filter((x) => managed.some((v) => v.id === x.vault))
  const rm = el('button', { type: 'button', class: 'danger remove-agent' }, icon('trash-2'), t('Remove agent'))
  rm.onclick = async () => {
    const text = [
      out.length === 0 ? t('Its key stops working everywhere.') : out.length === 1 ? t('Its key stops working everywhere, and {vault} gets a new key.', { vault: vaultName({ name: out[0].vault_name }) }) : t("Its key stops working everywhere, and the {n} vaults it's in get new keys.", { n: out.length }),
      ag.children.length === 1 ? t('Its child agent goes too, with its copies.') : ag.children.length > 1 && t('Its {n} child agents go too, with their copies.', { n: ag.children.length }),
      t("This can't be undone."),
    ]
    if (!confirm(`${t('Remove {name}?', { name: ag.name })}\n\n${text.filter(Boolean).join(' ')}`)) return
    busy(rm, true)
    try {
      // Off first: its key stops working at once, whatever happens to the rest. Each vault is tried even if one
      // fails, and the page is read again either way, so Remove can simply be tried again.
      if (!ag.disabled) await ask('disableAgent', { key: a.key, name: ag.name })
      const failed = []
      for (const x of out) await ask('revoke', { key: a.key, vault: x.vault, username: ag.name }).catch(() => failed.push(vaultName({ name: x.vault_name })))
      if (failed.length) {
        say(t('{name} is off, but taking it out of {vaults} failed: try Remove again', { name: ag.name, vaults: failed.join(', ') }))
        return again('.remove-agent')
      }
      say(t('Removed {name}', { name: ag.name }))
      if (ui.agent === open) closeAgent()
    } catch (x) {
      busy(rm, false)
      say(explain(x))
    }
  }

  box.replaceChildren(status, ...access.flat().filter(Boolean), ...(kids || []), activity, rm)
}

/** What agent `ag` did, from the logs of the vaults this account owns, newest first, a page at a time (Load more's
 *  pages kept on `open`), with Clear activity. */
function drawActivity(box, a, ag, open) {
  // Load more's pages go after the first: older than its last event, without repeats.
  const end = ag.activity.at(-1)?.seq ?? Infinity
  const events = [...ag.activity, ...open.older.filter((e) => e.seq < end)]
  const more = open.more ?? ag.more_activity
  const buttons = []
  if (events.length) {
    if (more) {
      const load = el('button', { type: 'button', class: 'load-more' }, t('Load more'))
      load.onclick = async () => {
        busy(load, true)
        try {
          const page = await ask('agentActivity', { key: a.key, name: ag.name, before: events.at(-1).seq, lang: LANG })
          if (ui.agent !== open || !box.isConnected) return
          open.older.push(...page.events)
          open.more = page.more
          drawActivity(box, a, ag, open)
          // On to the first of the new ones.
          box.querySelectorAll('.timeline li')[events.length]?.focus()
        } catch (x) {
          busy(load, false)
          say(explain(x))
        }
      }
      buttons.push(load)
    }
    const clear = el('button', { type: 'button', class: 'danger' }, t('Clear activity'))
    clear.onclick = async () => {
      if (!confirm(`${t("Clear {name}'s activity?", { name: ag.name })}\n\n${t("It's deleted for good from the vaults you own.\n\nEach vault's own activity notes that you cleared it.")}`)) return
      busy(clear, true)
      try {
        await ask('clearAgentActivity', { key: a.key, name: ag.name })
        say(t('Activity cleared'))
        if (ui.agent !== open || !box.isConnected) return
        open.older = []
        open.more = null
        ag.activity = []
        ag.more_activity = false
        drawActivity(box, a, ag, open)
        box.querySelector('h3')?.focus()
      } catch (x) {
        busy(clear, false)
        say(explain(x))
      }
    }
    buttons.push(clear)
  }
  box.replaceChildren(
    el('h3', { tabindex: '-1' }, t('Activity')),
    events.length
      ? el(
          'ol',
          { class: 'timeline', 'aria-label': t('Activity') },
          events.map((e) => el('li', { tabindex: '-1' }, el('span', {}, e.text), el('span', { class: 'note' }, `${vaultName({ name: e.vault_name })} · `, el('time', { datetime: new Date(e.ts * 1000).toISOString() }, date(e.ts * 1000))))),
        )
      : el('p', { class: 'note' }, t('Nothing yet. What it opens, uses and changes in your vaults shows here.')),
    ...(buttons.length ? [el('div', { class: 'actions' }, buttons)] : []),
    el('p', { class: 'note' }, t("What it used comes from Plaintext's own tools. Code of its own could leave that out.")),
  )
}

/** A sheet's form that runs `work` from its submit button `go`: busy meanwhile, then closed with `done` said, or the error under it. */
function sheetForm(title, body, go, work, done) {
  const err = el('p', { class: 'error', role: 'alert' })
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        err.textContent = ''
        busy(go, true)
        d.hold(true)
        try {
          await work()
          // Locked meanwhile, which took the sheet: nothing to say on the lock page.
          if (!d.isConnected) return
          const text = typeof done === 'function' ? done() : done
          if (text) say(text)
          d.hold(false)
          d.close()
        } catch (x) {
          err.textContent = explain(x)
          d.hold(false)
          busy(go, false)
        }
      },
    },
    body,
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))),
  )
  const d = sheet(title, form)
  return d
}

/** Change what agent `ag` may do in one vault (`x`, from its access), or take the vault away. */
function changeAccess(a, ag, x, closed) {
  const vault = vaultName({ name: x.vault_name })
  const access = accessFields(x.policy, ag.organizer)
  const exp = expiry(x.expires)
  const go = el('button', { class: 'primary', type: 'submit', disabled: true }, t('Save'))
  const was = JSON.stringify([access.policy(), exp.at()])
  const take = el(
    'button',
    {
      type: 'button',
      class: 'link danger',
      onclick: async () => {
        if (!confirm(`${t('Take {vault} away from {name}?', { vault, name: ag.name })}\n\n${t("The vault gets a new key, so its key can't open anything added from now on.")}`)) return
        busy(take, true)
        go.disabled = true
        d.hold(true)
        try {
          await ask('revoke', { key: a.key, vault: x.vault, username: ag.name })
          say(t('Took {vault} away from {name}', { vault, name: ag.name }))
          d.hold(false)
          d.close()
        } catch (e) {
          d.querySelector('.error').textContent = explain(e)
          d.hold(false)
          busy(take, false)
          check()
        }
      },
    },
    t('Take {vault} away', { vault }),
  )
  const d = sheetForm(
    t('{name} in {vault}', { name: ag.name, vault }),
    [...access.el, field(t('Expires'), exp), el('p', { class: 'note' }, t('Taking away all its changes gives the vault a new key, as when someone is removed.')), take],
    go,
    // Not taking the vault away meanwhile: the save would close the sheet over its answer.
    async () => {
      busy(take, true)
      try {
        await ask('setAgentAccess', { key: a.key, vault: x.vault, name: ag.name, policy: access.policy(), expires: exp.at() })
      } finally {
        busy(take, false)
      }
    },
    t('Changed what {name} may do', { name: ag.name }),
  )
  // Save once something changed. Not while saving or taking the vault away.
  const check = () => (go.disabled = go.hasAttribute('aria-busy') || take.disabled || JSON.stringify([access.policy(), exp.at()]) === was)
  d.addEventListener('change', check)
  d.addEventListener('input', check)
  d.addEventListener('close', closed)
}

/** More vaults for agent `ag`: the same checklist as New agent's, of `vaults` it isn't in. */
function giveAccess(a, ag, vaults, closed) {
  const go = el('button', { class: 'primary', type: 'submit', disabled: true }, t('Give access'))
  // Not while giving: a second Give would run alongside.
  const list = checklist(vaults, ag.organizer, () => (go.disabled = go.hasAttribute('aria-busy') || !list.grants().length))
  const exp = expiry(null)
  const d = sheetForm(
    t('More vaults for {name}', { name: ag.name }),
    [el('p', { class: 'note' }, t('Tick the vaults it may use, then choose what it may do in each.')), list.el, field(t('Expires'), exp)],
    go,
    async () => {
      const until = exp.at()
      for (const g of list.grants()) await ask('setAgentAccess', { key: a.key, vault: g.vault, name: ag.name, policy: g.policy, expires: until })
    },
    t('Gave {name} more vaults', { name: ag.name }),
  )
  d.addEventListener('close', closed)
}

/** New agent (UI.md "Agents"): name, the vaults it may use (each with what it may do there), expiry, then its key,
 *  shown once, with how to use it. */
async function newAgent(a, box, button, done) {
  // A second click while the vaults come opens no second sheet.
  if (button.disabled) return
  button.disabled = true
  const vaults = await ask('vaults')
    .catch(() => ui.vaults ?? [])
    .finally(() => (button.disabled = false))
  // Locked, or another page opened, meanwhile: the Agents page this opened from is gone.
  if (!box.isConnected) return
  const vs = shareable(vaults, a)
  const name = input({ autocapitalize: 'none', placeholder: 'deploy-bot', required: true })
  const go = el('button', { class: 'primary', type: 'submit', disabled: true }, t('Create'))
  // Not while creating: a second Create would make a second agent, or replace the key shown with an error.
  const list = checklist(vs, false, () => (go.disabled = go.hasAttribute('aria-busy') || !list.grants().length))
  const expires = el('select', {}, EXPIRES.map(([v, l]) => el('option', { value: v }, l)))
  const err = el('p', { class: 'error', role: 'alert' })
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        err.textContent = ''
        const grants = list.grants()
        busy(go, true)
        d.hold(true)
        try {
          const made = await ask('createAgent', { key: a.key, name: name.value, vaults: grants.map(({ vault, policy }) => ({ vault, policy })), expiresIn: expires.value ? +expires.value : null })
          // Locked meanwhile (another tab took over, say): the sheet went with it, and the key mustn't come back.
          if (!d.isConnected) return toast(t('{name} was made, but Plaintext locked before its key showed. Turn it off in Agents and make another.', { name: name.value.trim().toLowerCase() }), { label: t('OK'), run: () => {} })
          showKey(made, name.value.trim().toLowerCase(), grants)
        } catch (x) {
          // Locked while it was being made: it may exist, with a key nobody has.
          if (!d.isConnected) return toast(t('Plaintext locked while {name} was being made. If it shows in Agents, turn it off and make another.', { name: name.value.trim().toLowerCase() }), { label: t('OK'), run: () => {} })
          err.textContent = explain(x)
          d.hold(false)
          busy(go, false)
          go.disabled = !list.grants().length
        }
      },
    },
    el('p', { class: 'muted' }, t('{name} on {server}', { name: a.username, server: hostOf(a.server) })),
    field(t('Name'), name, t('Lowercase letters, digits, dots, dashes or underscores. It signs in under this name.')),
    el('h3', {}, t('Vaults')),
    vs.length ? [el('p', { class: 'note' }, t('Tick the vaults it may use, then choose what it may do in each.')), list.el, field(t('Access expires'), expires), ...ENFORCED.map((x) => el('p', { class: 'note' }, x))] : el('p', { class: 'note' }, NO_SHAREABLE),
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))),
  )
  const d = sheet(t('New agent'), form)
  d.addEventListener('close', done)
  name.focus()

  // The key, once: held open (Escape doesn't close it) until Done, so it isn't lost by accident.
  function showKey(made, who, grants) {
    const snippet = (text) => el('pre', { class: 'snippet' }, text)
    const fin = el('button', { class: 'primary', type: 'button', onclick: () => (d.hold(false), d.close()) }, t('Done'))
    const once = `n${Math.random().toString(36).slice(2, 8)}`
    // Focus on Copy, never on Done, which a second Enter would press; it reads out the note too.
    const copyKey = el('button', { type: 'button', 'aria-describedby': `${once} ${once}-who`, onclick: () => copy(made.key) }, icon('copy'), t('Copy'))
    // Names only everywhere: an assistant with only the MCP server, and no shell that could use the key to read contents.
    const how = grants.every((g) => g.policy.contents === 'names')
      ? [
          snippet(`export PLAINTEXT_SERVER=${a.server}\nexport PLAINTEXT_AGENT_KEY=…\nclaude -p "Tidy up my vaults" --tools "" \\\n  --strict-mcp-config --allowedTools mcp__plaintext \\\n  --mcp-config '{"mcpServers":{"plaintext":{"command":"plaintext","args":["mcp"]}}}'`),
          t('It sees names only, so give the assistant only the Plaintext MCP server (command plaintext, argument mcp, with the first two variables), as above.\n\nGive it no shell or file access: with a shell it could use the key to read contents.')
            .split('\n\n')
            .map((x) => el('p', { class: 'note' }, x)),
        ].flat()
      : [
          el('p', { class: 'note' }, t('Run a command with secrets from the vault, as pt:// references in its environment:')),
          snippet(`PLAINTEXT_SERVER=${a.server} PLAINTEXT_AGENT_KEY=… API_TOKEN="pt://${grants.find((g) => g.policy.contents !== 'names')?.name || 'Vault'}/Item/password" plaintext run -- ./deploy.sh`),
          el('p', { class: 'note' }, t('Or give an AI assistant the MCP server, which never hands it secret values:')),
          snippet(`{\n  "mcpServers": {\n    "plaintext": {\n      "command": "plaintext",\n      "args": ["mcp"],\n      "env": { "PLAINTEXT_SERVER": ${JSON.stringify(a.server)}, "PLAINTEXT_AGENT_KEY": "…" }\n    }\n  }\n}`),
        ]
    form.replaceWith(
      el(
        'div',
        { class: 'agent-made' },
        made.warning && el('p', { class: 'warn', role: 'alert' }, t(made.warning)),
        el('p', { class: 'note', id: once }, t('This is the only time {name}’s key is shown. Locking Plaintext takes it away too, so store it where the agent runs now.', { name: who })),
        el('p', { class: 'note', id: `${once}-who` }, t('Anyone with it acts as {name}.', { name: who })),
        el('div', { class: 'field-view' }, el('span', { class: 'label' }, t('Agent key')), el('code', { class: 'agent-key' }, made.key)),
        el('div', { class: 'actions' }, copyKey),
        el('h3', {}, t('Use it')),
        how,
        el('div', { class: 'actions' }, fin),
      ),
    )
    d.hold(true)
    copyKey.focus()
  }
}

/** A vault's activity (owners only), newest first: who did what, and when. */
async function drawAudit(box, v) {
  box.replaceChildren(el('p', { class: 'note' }, t('Looking up its activity…')))
  // A slower answer for a vault picked before mustn't replace this one's.
  const mine = (box.asking = {})
  let log
  try {
    log = await ask('audit', { key: v.key, vault: v.id, lang: LANG })
  } catch (x) {
    return box.isConnected && box.asking === mine && box.replaceChildren(el('p', { class: 'note' }, explain(x)), el('button', { type: 'button', onclick: () => drawAudit(box, v) }, t('Try again')))
  }
  if (!box.isConnected || box.asking !== mine) return
  box.replaceChildren(
    log.length
      ? el('ol', { class: 'timeline', 'aria-label': v.name ? t('Activity in {vault}', { vault: v.name }) : t('Activity in the vault') }, log.map((e) => el('li', {}, el('span', {}, e.text), el('time', { class: 'note', datetime: new Date(e.ts * 1000).toISOString() }, date(e.ts * 1000)))))
      : el('p', { class: 'note' }, t('Nothing yet.')),
  )
}

// ---------- Import and export (UI.md "Import / Export") ----------

const FORMATS = [
  // No `accept` for .1pux: iOS greys out files of a type it doesn't know.
  ['1pux', '1Password (.1pux)', ''],
  ['bitwarden', 'Bitwarden (.json, .zip)', '.json,application/json,.zip,application/zip'],
  ['csv', t('CSV (Chrome, Firefox, Safari, KeePass, others)'), '.csv,text/csv'],
  ['cxf', t('Credential Exchange (.json)'), '.json,application/json'],
]
/** A bigger file would take more of the browser's memory than importing here can count on. */
const IMPORT_MAX_MB = 256

/** The unlocked accounts to choose from (none, if Plaintext locked meanwhile), and a picker when there are several,
 *  starting on account `key` when it's one of them. */
let choosing = false // an Import… or Export… click waiting for the vaults, so a second one opens no second sheet
async function accountChoice(onchange, key) {
  if (choosing) return { list: [] }
  choosing = true
  const list = await ask('vaults')
    .catch(() => [])
    .finally(() => (choosing = false))
  const pick = el('select', { onchange }, list.map((a, i) => el('option', { value: i, selected: a.key === key }, t('{name} on {server}', { name: a.username, server: hostOf(a.server) }))))
  return { list, pick, chosen: () => list[+pick.value || 0], field: list.length > 1 && field(t('Account'), pick) }
}

/** A part of the file that gets a vault of its own name: not Personal or unnamed ones, which go to the default vault. */
const namedPart = (p) => p.name !== '' && p.name.toLowerCase() !== 'personal'
/** "300 items, 4 attachments (24.0 MB)". */
const partCounts = (items, attachments, size) => (attachments ? t('{items}, {n} attachments ({size})', { items: t('{n} items', { n: items }), n: attachments, size: fileSize(size) }) : t('{n} items', { n: items }))
/** "Work", "Work and Family", "Work, Family and Shared". */
const andList = (names) => (names.length < 2 ? (names[0] ?? '') : t('{names} and {last}', { names: names.slice(0, -1).join(', '), last: names.at(-1) }))
const IMPORT_STAGES = ['vaults', 'items', 'attachments', 'sync']

/** How far an import is, 0 to 1. Each stage with anything to do gets a share of the bar (the uploads and the pushes,
 *  the slow parts, the most), filled as its count goes. `vaults`, `attachments`: whether it makes any, has any. */
function importFraction(s, vaults, attachments) {
  const w = [vaults ? 1 : 0, 1, attachments ? 6 : 0, 3]
  const i = IMPORT_STAGES.indexOf(s.stage)
  const part = s.stage === 'attachments' && s.bytesTotal > 0 ? s.bytes / s.bytesTotal : s.total === 0 ? 1 : s.done / s.total
  const sum = (x) => x.reduce((a, b) => a + b, 0)
  return (sum(w.slice(0, i)) + w[i] * Math.min(part, 1)) / sum(w)
}

/** "Saving items 412 of 1,252", "Uploading attachments 3 of 17 (24.0 MB of 130.0 MB)", "Syncing Work…". */
function importStatus(s) {
  const size = (n) => (n ? fileSize(n) : '0 KB')
  if (s.stage === 'vaults') return t('Making vaults…')
  if (s.stage === 'items') return t('Saving items {done} of {total}', { done: s.done, total: s.total })
  if (s.stage === 'attachments') return t('Uploading attachments {done} of {total} ({size} of {total_size})', { done: s.done, total: s.total, size: size(s.bytes), total_size: size(s.bytesTotal) })
  return s.vault ? t('Syncing {name}…', { name: vaultName({ name: s.vault }) }) : t('Syncing…')
}

/** Import (UI.md "Import / Export"), in one sheet: the format and account, then the file, which is read first; what's
 *  in it and where each of its vaults goes, before anything is written; a bar while it imports, which closing asks
 *  to stop; and what it did. Into starts on the vault in view. */
async function importSheet() {
  // The vault in view: Import pressed from its list.
  const view = ui.which === 'all' && ui.key && ui.vault ? { key: ui.key, vault: ui.vault } : null
  const a = await accountChoice(null, view?.key)
  if (!a.list.length) return
  const format = el('select', { onchange: () => (file.accept = FORMATS.find((f) => f[0] === format.value)[2]) }, FORMATS.map(([v, label]) => el('option', { value: v }, label)))
  const file = el('input', { type: 'file', accept: FORMATS[0][2], hidden: true, onchange: read })
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'button', onclick: () => file.click() }, t('Choose file…'))
  const cancel = () => el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, t('Cancel'))
  const body = el(
    'div',
    {},
    field(t('From'), format, t('From KeePass, KeePassXC, Dashlane, Keeper or LastPass, export a CSV file.')),
    a.field,
    el('p', { class: 'note' }, t('Plaintext reads the file first and shows what’s in it before importing anything.')),
    el('p', { class: 'note warn' }, t('Export unencrypted from your old password manager, import here, then delete the export file.')),
    file,
    err,
    el('div', { class: 'actions' }, go, cancel()),
  )
  const d = sheet(t('Import'), body)
  d.classList.add('port')
  let stop = null // while it imports: asks whether to stop it
  // Esc while it imports asks whether to stop, unless the browser won't keep the sheet open (it's opened again then).
  d.addEventListener('cancel', (e) => e.cancelable && stop?.())

  /** The file chosen: read it and show what's in it. */
  async function read() {
    const f = file.files[0]
    file.value = '' // so choosing the same file again reads it again
    err.textContent = ''
    if (!f) return
    if (f.size > IMPORT_MAX_MB << 20) return (err.textContent = t('That file is over {size} MB, too big to import in a browser. Import it with the Plaintext app instead.', { size: IMPORT_MAX_MB }))
    const fmt = format.value
    const account = a.chosen()
    busy(go, true)
    let data
    try {
      data = new Uint8Array(await f.arrayBuffer())
      if (!d.isConnected) return // locked meanwhile
      const parts = await ask('importPreview', { key: account.key, format: fmt, data })
      if (d.isConnected) summary(f, fmt, account, parts)
    } catch (x) {
      err.textContent = data ? explain(x) : t('Couldn’t read that file. Check that you can open it, then try again.')
    } finally {
      data?.fill(0)
      busy(go, false)
    }
  }

  /** What's in the file and where each part goes, with Into: vaults with the same names (a file with vaults besides
   *  Personal starts there), or one vault, starting on the vault in view, else the default one. */
  function summary(f, fmt, account, parts) {
    const vaults = account.vaults.filter((v) => v.writable)
    const total = parts.reduce((n, p) => ({ items: n.items + p.items, attachments: n.attachments + p.attachments, bytes: n.bytes + p.bytes }), { items: 0, attachments: 0, bytes: 0 })
    const named = parts.some(namedPart)
    // The vaults an import into vaults of the same names makes, each once (as the import does).
    const made = []
    for (const p of parts) if (!p.vault && namedPart(p) && !made.some((n) => n.toLowerCase() === p.name.toLowerCase())) made.push(p.name)
    const shown = view?.key === account.key ? account.vaults.find((v) => v.id === view.vault) : null
    const first = (shown?.writable && shown) || vaults.find((v) => v.default) || vaults[0]
    const into = el('select', { 'aria-label': named ? t('Put everything into') : null, onchange: () => (other && (other.checked = true), redraw()) }, vaults.map((v) => el('option', { value: v.id, selected: v === first }, vaultName(v))))
    const group = `g${Math.random().toString(36).slice(2, 8)}`
    const same = named && el('input', { type: 'radio', name: group, checked: true, onchange: () => redraw() })
    const other = named && el('input', { type: 'radio', name: group, onchange: () => redraw() })
    const rows = parts.map((p) => el('span', { class: 'sub' }))
    const go = el('button', { class: 'primary', type: 'button', disabled: !vaults.length, onclick: () => start() })
    const chosen = () => (named && same.checked ? null : vaults.find((v) => v.id === into.value))
    const nameOf = (id) => (account.vaults.find((v) => v.id === id) ? vaultName(account.vaults.find((v) => v.id === id)) : t('your vault'))
    // Where a part goes now: [vault, 'have' | 'new' | 'default'].
    const dest = (p, to = chosen()) => (to ? [vaultName(to), 'have'] : p.vault ? [nameOf(p.vault), 'have'] : !namedPart(p) ? [t('Your default vault'), 'default'] : [p.name, 'new'])
    function redraw() {
      parts.forEach((p, i) => {
        const [name, how] = dest(p)
        const counts = partCounts(p.items, p.attachments, p.bytes)
        rows[i].textContent = how === 'new' ? t('{counts} → new vault {name}', { counts, name }) : how === 'default' ? t('{counts} → your default vault', { counts }) : t('{counts} → your vault {name}', { counts, name })
      })
      const to = chosen()
      go.textContent = to ? t('Import into {name}', { name: vaultName(to) }) : made.length ? t('Create {n} vaults and import', { n: made.length }) : t('Import')
    }
    redraw()
    const where = named
      ? [
          el('ul', { class: 'import-parts' }, parts.map((p, i) => el('li', {}, el('span', { class: 'title' }, p.name || t('Without a vault')), rows[i]))),
          el('h3', {}, t('Where it goes')),
          el(
            'div',
            { class: 'choices', role: 'radiogroup', 'aria-label': t('Where it goes') },
            el('label', { class: 'choice' }, same, el('span', {}, el('strong', {}, t('Vaults with the same names')), made.length > 0 && el('span', { class: 'note' }, t('Makes {names}', { names: andList(made) })))),
            el('label', { class: 'choice' }, other, el('span', { class: 'grow' }, el('strong', {}, t('Put everything into')), into)),
          ),
        ]
      : [
          field(t('Into'), into),
          shown && !shown.writable && el('p', { class: 'note' }, first ? t('You can only view {name}, so Into starts on {vault}.', { name: vaultName(shown), vault: vaultName(first) }) : t('You can only view {name}, so Into starts on your default vault.', { name: vaultName(shown) })),
        ]
    body.replaceChildren(
      el('p', { class: 'import-total' }, t('{counts} in {file}', { counts: partCounts(total.items, total.attachments, total.bytes), file: f.name })),
      ...where.filter(Boolean),
      err,
      el('div', { class: 'actions' }, go, cancel()),
    )
    go.focus()

    function start() {
      const to = chosen()
      // What goes where, for the end: [vault, items, attachments, bytes, how].
      const out = []
      for (const p of parts) {
        const [name, how] = dest(p, to)
        const o = out.find((o) => o[0].toLowerCase() === name.toLowerCase() && o[4] === how)
        if (o) (o[1] += p.items), (o[2] += p.attachments), (o[3] += p.bytes)
        else out.push([name, p.items, p.attachments, p.bytes, how])
      }
      run(f, fmt, account, to, out, !to && made.length > 0, total.attachments > 0)
    }
  }

  /** The import itself: a bar and what it's doing until it's done, then what it did. Closing the sheet meanwhile
   *  asks whether to stop; a stop comes after the item it's on, and what it imported by then stays and is said. */
  async function run(f, fmt, account, to, out, makes, attachments) {
    const sid = `p${Math.random().toString(36).slice(2, 8)}`
    const status = el('p', { class: 'import-status', id: sid, tabindex: '-1' }, makes ? t('Making vaults…') : t('Importing…'))
    const bar = el('progress', { max: 1, value: 0, 'aria-labelledby': sid })
    const stopping = { on: false }
    // Not the second click of a double-click on Import, which this button took the place of.
    const halt = el('button', { type: 'button', onclick: (e) => e.detail < 2 && stop() }, t('Stop importing'))
    let asking = null
    stop = () => {
      if (stopping.on || asking) return
      const keep = el('button', { class: 'primary', type: 'button', onclick: () => asking.close() }, t('Keep importing'))
      const yes = el('button', { class: 'warn', type: 'button', onclick: () => ((stopping.on = true), (status.textContent = t('Stopping after this item…')), (halt.disabled = true), asking.close(), status.focus()) }, t('Stop'))
      asking = sheet(t('Stop importing?'), el('p', {}, t("It stops after the item it's on. What it imported by then stays in your vaults, so importing this file again would add those items twice.")), el('div', { class: 'actions' }, keep, yes))
      asking.addEventListener('close', () => (asking = null))
      keep.focus()
    }
    body.replaceChildren(status, bar, el('p', { class: 'note' }, t("Keep Plaintext open until it's done.")), el('div', { class: 'actions' }, halt))
    halt.focus()
    d.hold(true)
    let data, r
    try {
      data = new Uint8Array(await f.arrayBuffer())
      if (!d.isConnected) return // locked while the file was read: nothing was imported
      r = await ask('importItems', {
        key: account.key,
        format: fmt,
        data,
        vault: to?.id ?? null,
        progress: (s) => {
          bar.value = importFraction(s, makes, attachments)
          if (!stopping.on) status.textContent = importStatus(s)
          return !stopping.on
        },
      })
    } catch (x) {
      // Signed out before it started (a push that fails later is a warning, not an error): nothing came in.
      if (!d.isConnected)
        return say(
          x.name === 'busy' ? explain(x)
          : x.name === 'signed_out' ? t('Plaintext locked before the import started, so nothing was imported.')
          : t('Plaintext locked during the import, so some of it may be missing. Check your items before importing that file again, and keep the file until then.'),
        )
      r = { error: data ? explain(x) : t('Couldn’t read that file. Check that you can open it, then try again.') }
    } finally {
      data?.fill(0)
      stop = null
      asking?.close()
    }
    // Locked meanwhile: said on the unlock page, which names nothing from the vaults (the warning may name files).
    if (!d.isConnected)
      return say(
        t('Plaintext imported {n} items before it locked.', { n: r.items }) +
          ` ${r.stopped && !r.items ? t('You can import this file again.') : r.stopped ? t("Importing this file again would add them twice: add what's missing by hand, or delete what was imported and import it again.") : r.incomplete ? t('Some of it may not have reached the server. Check your items before importing that file again, and keep the file until then.') : t('Delete the export file now: it holds your passwords unencrypted.')}`,
      )
    d.hold(false)
    // Getting started's import step is done.
    if (r.items) local.set('setup', { ...local.get('setup'), imported: true })
    report(r, fmt, out)
    refresh()
  }

  /** What an import did: what went where (unless it stopped), and what it left out. */
  function report(r, fmt, out) {
    const done = el('button', { class: 'primary', type: 'button', onclick: () => d.close() }, t('Done'))
    let what
    if (r.error) what = [el('p', { class: 'import-total' }, t("Couldn't import")), el('p', {}, r.error)]
    else if (r.stopped) {
      const made = out.filter((o) => o[4] === 'new').map((o) => o[0])
      const text = [
        r.items === 0 ? t('Nothing was imported.') : t("They're in your vaults."),
        made.length === 1 ? t('It made the vault {name}.', { name: made[0] }) : made.length > 1 && t('It made the vaults {names}.', { names: andList(made) }),
        r.items === 0 ? t('You can import this file again.') : t("Importing this file again would add them twice: add what's missing by hand, or delete what was imported and import it again."),
      ]
      what = [el('p', { class: 'import-total' }, t('Stopped after {done} of {n} items', { done: r.items, n: out.reduce((n, o) => n + o[1], 0) })), el('p', {}, text.filter(Boolean).join(' '))]
    } else
      what = [
        el('p', { class: 'import-total' }, icon('check'), t('Imported {n} items.', { n: r.items })),
        el(
          'ul',
          { class: 'import-parts' },
          out.map(([name, items, files, size, how]) => {
            // After a failed upload the warning below says which attachments are missing, so no counts of them here.
            const counts = r.skipped > 0 ? t('{n} items', { n: items }) : partCounts(items, files, size)
            return el('li', {}, el('span', { class: 'title' }, name), el('span', { class: 'sub' }, how === 'new' ? `${counts} · ${lowerWord(t('New vault'))}` : counts))
          }),
        ),
        fmt === '1pux' && el('p', { class: 'note' }, t('1Password’s export file doesn’t include passkeys. The Plaintext apps on iPhone, iPad and Android can take them straight from 1Password; otherwise create new ones on the sites where you used them.')),
      ]
    body.replaceChildren(
      ...[
        ...what,
        r.warning && el('p', { class: 'warn import-warning' }, t(r.warning)),
        !r.error && !r.stopped && !r.incomplete && el('p', { class: 'note warn' }, t('Delete the export file now: it holds your passwords unencrypted.')),
        el('div', { class: 'actions' }, done),
      ].filter(Boolean),
    )
    done.focus()
  }
}

let exported = null // the last export's or download's link, until the next one or Plaintext locks
function dropExport() {
  if (exported) URL.revokeObjectURL(exported)
  exported = null
}

/** Export: an account's every vault or one, as unencrypted Bitwarden JSON, like `plaintext export`. */
async function exportSheet() {
  const a = await accountChoice(() => fillWhich())
  if (!a.list.length) return
  const which = el('select')
  const fillWhich = () => which.replaceChildren(el('option', { value: '' }, t('Every vault')), ...a.chosen().vaults.map((v) => el('option', { value: v.id }, vaultName(v))))
  fillWhich()
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'button', onclick: save }, t('Save file'))
  const d = sheet(
    t('Export'),
    a.field,
    field(t('Export'), which),
    el('p', { class: 'note' }, t('A Bitwarden JSON file, which most password managers can import. It leaves out attachments, passkeys, tags, password history, earlier versions and vault names. Archived items come out like the rest, and cards, identities and other kinds become logins that keep their fields but not their section headings.')),
    el('p', { class: 'note warn' }, t('The file isn’t encrypted: anyone who opens it can read every password in it. Import it where you need it, then delete it.')),
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', onclick: () => d.close() }, t('Cancel'))),
  )
  d.classList.add('port')

  async function save() {
    err.textContent = ''
    busy(go, true)
    try {
      const json = await ask('exportItems', { key: a.chosen().key, vault: which.value || null })
      if (!d.isConnected) return
      dropExport()
      const url = (exported = URL.createObjectURL(new Blob([json], { type: 'application/json' })))
      // Kept until the next export or the lock: Safari on iPhone asks before it downloads, however long that takes.
      el('a', { href: url, download: 'Plaintext export.json' }).click()
      d.close()
      say(t('Exported. Delete the file once it’s imported where you need it.'))
    } catch (x) {
      err.textContent = explain(x)
    } finally {
      busy(go, false)
    }
  }
}

// ---------- Keyboard (UI.md "Home", "Keyboard-first") ----------

/** ↑ ↓ move the selection through the list, from the row with the focus, or from the selected one. */
function listKeys(e) {
  if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
  e.preventDefault()
  let rows = [...listBox.querySelectorAll('.row:not(.skeleton .row)')]
  if (!rows.length) return
  let at = rows.indexOf(document.activeElement)
  if (at < 0) at = rows.findIndex((r) => r.classList.contains('on'))
  // Down from the last row drawn draws the next ones.
  if (e.key === 'ArrowDown' && at === rows.length - 1 && moreRows()) rows = [...listBox.querySelectorAll('.row')]
  const n = at < 0 ? 0 : Math.max(0, Math.min(rows.length - 1, at + (e.key === 'ArrowDown' ? 1 : -1)))
  // Shift+↑↓ in the list selects a range (UI.md "Selecting many"), from a row the keyboard is on.
  if (e.shiftKey && rows.includes(document.activeElement) && ui.which !== 'deleted') return pick(range(ui.anchor ?? ui.selected ?? ui.rows[at], ui.rows[n]), ui.rows[n])
  rows[n].focus()
  rows[n].click()
}

/** In the search: ↑ ↓ as in the list, Enter opens the first match, Escape clears it. */
function searchKeys(e) {
  if (e.key === 'Enter' && ui.rows.length) {
    e.preventDefault()
    return select(ui.rows[0])
  }
  if (e.key === 'Escape' && search.value) {
    // Before the browser's own clearing, which not every browser does.
    e.preventDefault()
    e.stopPropagation()
    search.value = ui.query = ''
    return renderList(true)
  }
  listKeys(e)
}

addEventListener('keydown', (e) => {
  if (!shell?.isConnected || document.querySelector('dialog[open], :popover-open')) return
  const mod = MAC ? e.metaKey : e.ctrlKey
  const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement?.tagName) || document.activeElement?.isContentEditable
  const k = e.key.toLowerCase()
  if (mod && k === 'f') {
    e.preventDefault()
    search.focus()
    search.select()
  } else if (mod && k === 'a' && (!typing || document.activeElement === search) && !page() && !ui.editing && ui.which !== 'deleted' && ui.rows.length) {
    // Every item the list shows: after a search, only the matches. From the search too, rather than its text.
    e.preventDefault()
    const at = [...listBox.querySelectorAll('.row')].indexOf(document.activeElement)
    pick(ui.rows.map(refOf), ui.rows[at])
  } else if (k === 'escape' && many() && (!typing || document.activeElement === search)) {
    // Escape anywhere goes back to one item.
    toOne()
  } else if (mod && e.code === 'KeyC' && (!typing || (document.activeElement === search && search.selectionStart === search.selectionEnd && !ui.editing)) && !getSelection().toString() && ui.selected && ui.version?.s === ui.selected && !page()) {
    // An earlier version open: from it, as its copy buttons do (nothing, from one that can't be read).
    const v = ui.versionItem
    e.preventDefault()
    if (!v) return
    if (e.altKey) {
      const code = v.totp && totp(v.totp, Date.now() / 1000)
      if (code) copy(JSON.parse(code)[0])
      else if (v.totp) say(t('That one-time code setting isn’t valid.'))
    } else if (e.shiftKey) v.username && copy(v.username)
    else if (v.password) copy(v.password)
  } else if (mod && e.code === 'KeyC' && (!typing || (document.activeElement === search && search.selectionStart === search.selectionEnd && !ui.editing)) && !getSelection().toString() && ui.selected && !page()) {
    // The item's password, username (Shift) or one-time code (Alt), as the item has it now.
    e.preventDefault()
    const r = { ...ui.selected }
    if (e.altKey) copySecret(r, 'totp')
    else if (e.shiftKey) ask('item', r).then(({ item }) => item.username && copy(item.username), () => {})
    else copySecret(r, 'password')
  } else if (mod && k === 'e' && ui.selected && !ui.editing && !page()) {
    e.preventDefault()
    editLatest(ui.selected)
  } else if (mod && k === 'n') {
    // Where the browser lets a page have it (an installed app's window): elsewhere it opens a window.
    e.preventDefault()
    newItem()
  } else if ((e.ctrlKey || e.metaKey) && e.key === '?') {
    e.preventDefault()
    shortcutsSheet()
  } else if (k === 'escape' && !typing) {
    if (ui.editing) return leaveEditor()
    if (shell.classList.contains('side-open')) return shell.classList.remove('side-open')
    if (ui.version && ui.version.s === ui.selected && !page()) return closeVersion()
    // Esc leaves Settings, Watchtower, Agents, Vaults and sharing and the Inbox too, as the shortcuts say.
    if (ui.which === 'agents' && ui.agent) return closeAgent()
    if (ui.which === 'people' && ui.person) return closePerson()
    if (page()) {
      go({ which: 'all' })
      return search.focus()
    }
    if (ui.query) {
      search.value = ui.query = ''
      renderList(true)
    } else if (!sideBySide()) back()
    search.focus()
  } else if (!typing && !e.ctrlKey && !e.metaKey && !e.altKey && !e.isComposing && e.key.length === 1 && e.key !== ' ' && !page() && !ui.editing) {
    // Typing in the item lists outside a field goes to the search (from an item opened in a narrow window too).
    e.preventDefault()
    if (!sideBySide() && shell.classList.contains('detail-open')) back()
    search.focus()
    search.setRangeText(e.key, search.value.length, search.value.length, 'end')
    ui.query = search.value
    renderList(true)
  }
})

// ---------- The browser's Back ----------
//
// Back (a phone's, or its gesture) closes what's open over the list instead of leaving the page. Each thing open has an
// entry of its own in the browser's history, `{layer: n}`, added as it opens and gone back over as it closes by its own
// button, so the last Back leaves from the list.

/** What's open over the list of all items, the outermost first, each as what closes it. One may stay open: an editor
 *  whose changes the person keeps, or a sheet that's busy. */
function layers() {
  const out = []
  if (shell?.isConnected) {
    const item = !sideBySide() && ui.selected && !page() && shell.classList.contains('detail-open')
    if (ui.which !== 'all' || ui.vault) out.push(() => go({ which: 'all' }))
    if (ui.which === 'settings' && ui.account) out.push(() => go({ which: 'settings' }))
    if (ui.which === 'agents' && ui.agent) out.push(closeAgent)
    if (ui.which === 'people' && ui.person) out.push(closePerson)
    if (item) out.push(back)
    if (ui.version && ui.version.s === ui.selected && !page()) out.push(closeVersion)
    if (ui.editing) out.push(leaveEditor)
    if (shell.classList.contains('side-open')) out.push(() => shell.classList.remove('side-open'))
  }
  for (const d of document.querySelectorAll('dialog[open]')) out.push(() => d.dispatchEvent(new Event('cancel', { cancelable: true })) && d.close())
  return out
}

/** Close the editor, unless the person keeps its changes. */
function leaveEditor() {
  if (!confirmLeave()) return
  ui.editing = null
  return ui.selected ? renderDetail() : back()
}

let going = 0 // the timer of a move through the history that hasn't landed yet
/** One entry in the history for each layer. */
function keepHistory() {
  if (going) return
  const at = history.state?.layer ?? 0
  const open = layers().length
  for (let n = at + 1; n <= open; n++) history.pushState({ layer: n }, '')
  if (open >= at) return
  // (It lands with a `popstate`, unless the entries went with an earlier page.)
  going = setTimeout(() => (going = 0), 1000)
  history.go(open - at)
}
addEventListener('popstate', () => {
  if (going) {
    clearTimeout(going)
    going = 0
    return keepHistory()
  }
  if (location.hash.startsWith('#item/')) return // an item link (takeLink), not Back
  const to = history.state?.layer ?? 0
  for (let open = layers(); open.length > to; ) {
    open.at(-1)()
    const left = layers()
    if (left.length >= open.length) break // it stays open
    open = left
  }
  keepHistory()
})
new MutationObserver(keepHistory).observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'open'] })

// Leaving with an editor open would lose its changes.
addEventListener('beforeunload', (e) => {
  if (ui.editing?.dirty || savesPending || (kit.open && !kit.saved)) e.preventDefault()
})

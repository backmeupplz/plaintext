// The web app's pages (DESIGN "The web app", UI.md). Everything that touches a
// key happens in Plaintext's core through core.js; this file draws and asks.
import { appPaired, CLEAR_S, copyToKeep, DEFAULT_SERVER, deviceCode, EXTENSION, generate, holdTab, holding, isPairingCode, isVerifyCode, itemKinds, itemTemplate, KEY_RP, KEYS, keysFor, maxAttachment, newItemId, parseDeviceCode, qrCode, readQr, ready, strength, totp, whenLocked } from './core.js'
import { PLATFORM, ask, b64, busy, bytes, copy as copyText, el, explain, forgetPasskey, icon, iconButton, keyError, keySecret, keyStep, makeKey, monogram, named, noun, platformAuthenticator, problemText, sendFeedback, touchKey, useKeys } from './lib/ui.js'

const app = document.getElementById('app')
const toastBox = document.getElementById('toast')
const MAC = /^Mac|iPhone|iPad/.test(navigator.platform)
const MOD = MAC ? '⌘' : 'Ctrl+'
const KINDS = new Map()
/** The campaign code the link that opened the app carried (`?c=`, or `utm_campaign=`), passed on with a sign-up so
 *  the server can add one to that code's count for the day (privacy page). The app never writes it anywhere. */
const CAMPAIGN = ((q) => [q.get('c'), q.get('utm_campaign')].find((c) => /^[\w-]{1,64}$/.test(c ?? '')))(new URLSearchParams(location.search))
const SECRET = new Set(['concealed', 'password', 'ssh_key', 'card_number', 'otp', 'pin'])

/** What the home page shows: which list, the search, the selected item, and sync problems. */
const ui = { accounts: [], which: 'all', key: null, vault: null, query: '', selected: null, rows: [], problems: [], editing: null, account: null, changed: null, breached: null, breachError: null, checking: false, inbox: [] }
/** Settings, Watchtower, Agents and the Inbox: pages of their own, with no list beside them. */
const page = () => ui.which === 'settings' || ui.which === 'watchtower' || ui.which === 'agents' || ui.which === 'inbox'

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
const date = (ms) => new Date(ms).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })

/** A labelled field: label, control, and an optional note under it. */
function field(label, control, note) {
  const target = control.matches('input, select, textarea') ? control : control.querySelector('input, select, textarea')
  const id = target.id || (target.id = `f${Math.random().toString(36).slice(2, 8)}`)
  return el('div', { class: 'field' }, el('label', { for: id }, label), control, note && el('p', { class: 'note' }, note))
}
const input = (props) => el('input', { type: 'text', autocomplete: 'off', spellcheck: 'false', ...props })

/** One step of signing up or in: a centered card, with *Send feedback* under it, since this is where people get stuck. */
function step(title, subtitle, ...body) {
  return el(
    'div',
    { class: 'step' },
    el('div', { class: 'card' }, wordmark('small'), el('h1', {}, title), subtitle && el('p', { class: 'muted' }, subtitle), ...body),
    el('button', { type: 'button', class: 'link feedback', onclick: feedback }, 'Send feedback'),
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
  shell = side = listBox = detail = search = banner = vaultBar = drawn = drawnWatch = null
  breachRun++ // a breach check still running is dropped
  // The Inbox holds items people sent, secrets and all.
  Object.assign(ui, { which: 'all', key: null, vault: null, query: '', selected: null, rows: [], vaults: null, problems: [], editing: null, account: null, changed: null, breached: null, breachError: null, checking: false, inbox: [] })
  badge()
}

start()

async function start() {
  // Never inside another page, which could cover or restyle what you type into.
  if (top !== self) return show(el('p', { class: 'center' }, 'Plaintext doesn’t open inside another page. Open it in a tab of its own.'))
  try {
    await ready
    KINDS.clear()
    for (const [id, name] of JSON.parse(itemKinds())) KINDS.set(id, name)
  } catch (e) {
    return show(step("Plaintext couldn't start", e.message))
  }
  // The extension paired with the desktop app fills from the app's vaults, not its own.
  if (await appPaired())
    return show(step('Your vaults are in the Plaintext app', 'This browser fills logins from the Plaintext app on this computer, so open your vaults there. To use accounts of this browser’s own instead, stop using the app in the extension’s settings.'))
  if (!(await holdTab(otherTab))) return otherTab()
  route()
}

function otherTab() {
  dropExport() // even while the kit holds the page
  if (kit.open) return (kit.later = otherTab)
  forgetPage()
  const use = el('button', { class: 'primary', type: 'button', onclick: async () => (await holdTab(otherTab, true)) && route() }, 'Use Plaintext here')
  show(step('Plaintext is open in another tab', 'It works in one tab at a time, so two tabs never overwrite each other’s changes. Using it here locks the other tab.', use))
}

async function route() {
  const st = await ask('state')
  // Another tab took over while this asked.
  if (!holding()) return otherTab()
  ui.accounts = st.accounts
  // A locked account's messages (whole items) go with it.
  ui.inbox = ui.inbox.filter((m) => st.accounts.some((a) => a.key === m.key && a.unlocked))
  badge()
  ui.settings = st.settings
  if (!st.accounts.length) return welcome()
  if (!st.accounts.some((a) => a.unlocked)) return unlockPage()
  home()
}

// ---------- Welcome, server, create, Emergency Kit, sign in ----------

function welcome(adding = false) {
  show(
    step(
      adding ? 'Add an account' : 'Welcome to Plaintext',
      adding
        ? 'Add an account on any server: your family’s, your work’s, or Plaintext Cloud.'
        : 'Your passwords, encrypted on your devices with post-quantum cryptography. Even a breached server sees them only as ciphertext.',
      el(
        'div',
        { class: 'actions' },
        el('button', { class: 'primary', type: 'button', onclick: () => serverStep('create', adding) }, 'Create account'),
        el('button', { type: 'button', onclick: () => serverStep('signin', adding) }, 'Sign in'),
        adding && el('button', { type: 'button', onclick: route }, 'Cancel'),
      ),
    ),
  )
}

function serverStep(next, adding) {
  const own = !EXTENSION && location.hostname !== 'getplaintext.org'
  const address = input({ type: 'url', inputmode: 'url', placeholder: 'vault.example.com', autocomplete: 'url' })
  const choice = (value, title, detail, checked) =>
    el('label', { class: 'choice' }, el('input', { type: 'radio', name: 'server', value, checked, onchange: sync }), el('span', {}, el('strong', {}, title), el('span', { class: 'note' }, detail)))
  const ownBox = field('Server address', address, 'A domain, an IP address or a Tailscale name, with a port if it needs one.')
  function sync() {
    ownBox.hidden = form.server.value !== 'own'
    if (!ownBox.hidden) address.focus()
  }
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'submit' }, 'Continue')
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        let server = form.server.value === 'own' ? address.value.trim() : DEFAULT_SERVER
        if (!server) return (err.textContent = 'Type your server’s address.')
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
      el('legend', { class: 'sr-only' }, 'Server'),
      own
        ? choice('default', `This server (${location.host})`, 'The Plaintext server this page came from. Your vaults reach it already encrypted, so nobody who breaks in can read them.', true)
        : choice('default', 'Plaintext Cloud', 'We run the server, so there’s nothing to set up. Your vaults reach it already encrypted, and neither we nor anyone who breaks in can read them.', true),
      choice('own', own ? 'Another server' : 'My own server', 'The Plaintext server you or your family run. Your vaults reach it already encrypted too, so nobody who breaks in can read them.', false),
    ),
    ownBox,
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', onclick: () => welcome(adding) }, 'Back')),
  )
  ownBox.hidden = true
  show(step(next === 'create' ? 'Where should your account live?' : 'Which server is your account on?', null, form))
}

function createStep(info, adding) {
  const username = input({ autocomplete: 'username', autocapitalize: 'none', placeholder: 'alex', required: true })
  const pw = passwordField({ scope: 'account', autocomplete: 'new-password', placeholder: 'A long, memorable password' })
  const needsInvite = !info.open && !info.first
  const code = input({ class: 'mono', placeholder: info.setup ? 'Setup code' : 'Paste the invite code' })
  const codeField = info.setup
    ? field('Setup code', code, 'The code the person who runs this server set, so nobody else can claim it first.')
    : !info.first && field(needsInvite ? 'Invite code' : 'Invite code (optional)', code, 'From the person who invited you. It also confirms who they are.')
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'submit' }, 'Create account')
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        err.textContent = ''
        if (!/^[a-z0-9._-]{1,64}$/.test(username.value.trim())) return (err.textContent = 'A username is lowercase letters, digits, dots, dashes or underscores.')
        if (strength(pw.input.value) < 50) return (err.textContent = 'That password is too easy to guess. Make it longer, or let the wand suggest one.')
        if ((info.setup || needsInvite) && !code.value.trim()) return (err.textContent = info.setup ? 'Type the setup code.' : 'Paste the invite code you were sent.')
        busy(go, true)
        try {
          const r = await ask('signup', { server: info.server, username: username.value, password: pw.input.value, invite: code.value, campaign: CAMPAIGN })
          kitStep(r, pw.input.value)
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          busy(go, false)
        }
      },
    },
    field('Username', username, 'Lowercase letters, digits, dots, dashes or underscores. People share vaults with you by this name.'),
    field('Password', pw.box, 'Not sure? The wand next to the eye suggests one that’s easy to remember.'),
    codeField,
    info.first && el('p', { class: 'note' }, 'Nobody has an account on this server yet, so yours becomes its admin.'),
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', onclick: () => serverStep('create', adding) }, 'Back')),
  )
  show(step('Create your account', `on ${hostOf(info.server)}`, form))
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
  const done = el('button', { class: 'primary', type: 'button', disabled: true, onclick: leave }, 'I’ve saved it')
  const hint = el('p', { class: 'note center' }, 'Save, print or copy the kit first.')
  const mark = () => {
    kit.saved = true
    done.disabled = false
    hint.hidden = true
  }
  // Never cleared later: it may be the only copy of the Secret Key until it's pasted somewhere safe.
  const copyKit = () =>
    copyToKeep(text).then(
      () => (say('Copied. Paste it somewhere safe outside Plaintext.'), mark()),
      () => say('Couldn’t copy. Select the text and copy it yourself.'),
    )
  const loginNote = el('p', { class: 'note' })
  if (r.key) {
    // While the kit shows: a slow network never holds it back.
    ask('saveAccountLogin', { key: r.key, password, secretKey: r.secretKey })
      .then((attached) => (loginNote.textContent = `Your password and Secret Key are also in a login in your Account vault${attached ? ', with this kit attached' : ', but the kit couldn’t be attached to it'}. Keep the kit outside the vault too: a copy inside can’t open it.`))
      .catch(() => (loginNote.textContent = 'Plaintext couldn’t save a login for this account in your Account vault. Save the kit as usual; you can add the login yourself later.'))
  }
  const text = kitText(r)
  show(
    step(
      'Save your Emergency Kit',
      'Your Secret Key and your password together open your account. Nobody can recover them for you, not even whoever runs your server, so keep this kit somewhere safe.',
      kitSheet(r),
      el('button', { type: 'button', class: 'link', onclick: () => largeType(r.secretKey) }, 'Large type'),
      r.warning && el('p', { class: 'warn' }, r.warning),
      loginNote,
      el(
        'div',
        { class: 'actions' },
        el('button', { type: 'button', onclick: () => (window.print(), mark()) }, icon('printer'), 'Print or save as PDF'),
        el('button', { type: 'button', onclick: copyKit }, icon('copy'), 'Copy as text'),
      ),
      done,
      hint,
    ),
  )
}

const kitText = (r) => `Plaintext Emergency Kit\nServer: ${r.server}\nUsername: ${r.username}\nSecret Key: ${r.secretKey}`

/** The Emergency Kit (`{secretKey, server, username}`), on screen and printed on its own, with the code a new device scans. */
function kitSheet(r) {
  return el(
    'section',
    { class: 'kit', 'aria-label': 'Emergency Kit' },
    el('div', { class: 'kit-head' }, wordmark(), el('span', {}, 'Emergency Kit')),
    el('div', { class: 'kit-row' }, el('span', { class: 'label' }, 'Secret Key'), el('code', { class: 'secret-key' }, r.secretKey)),
    el('div', { class: 'kit-row' }, el('span', { class: 'label' }, 'Server'), el('code', {}, r.server)),
    el('div', { class: 'kit-row' }, el('span', { class: 'label' }, 'Username'), el('code', {}, r.username)),
    el('div', { class: 'kit-row print-only' }, el('span', { class: 'label' }, 'Password'), el('span', { class: 'blank' })),
    el('div', { class: 'kit-qr' }, qr(deviceCode(r.server, r.username, r.secretKey), 'Sign-in code'), el('p', { class: 'note' }, 'To sign in on a new device, scan this code there with Plaintext, then type your password.')),
    el('p', { class: 'note print-only' }, 'Keep this kit somewhere safe. With your password, it opens your account on any device, and nobody can recover either one for you.'),
  )
}

function signInStep(server, adding, code = null) {
  const sk = input({ class: 'mono', placeholder: 'A1-XXXXXXX-XXXXXXX-XXXXXXX-XXXXXXX', autocapitalize: 'characters' })
  if (code) sk.value = code.secret_key
  const pw = passwordField({ autocomplete: 'current-password' })
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'submit' }, 'Sign in')
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        err.textContent = ''
        busy(go, true)
        try {
          const r = await ask('signIn', { server, secretKey: sk.value, password: pw.input.value })
          if (r.error === 'key_needed') return show(step('Use your security key', null, keyStep(r, signedIn)))
          signedIn(r)
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          busy(go, false)
        }
      },
    },
    code
      ? el('p', { class: 'note' }, `The code is for ${code.username}. Type that account’s password.`)
      : el(
          'div',
          { class: 'scan-btns' },
          el('button', { type: 'button', class: 'scan-btn', onclick: () => showCodeStep(server, adding) }, icon('qr-code'), 'Show a code to scan'),
          el('button', { type: 'button', class: 'scan-btn', onclick: () => scanned(adding, err) }, icon('scan-line'), 'Scan a sign-in code'),
        ),
    field('Secret Key', sk, 'It starts with A1 and is on your Emergency Kit.'),
    field('Password', pw.box),
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', onclick: () => serverStep('signin', adding) }, 'Back')),
  )
  show(step('Sign in', `on ${hostOf(server)}`, form))
  ;(code ? pw.input : sk).focus()
}

/** The other way round: this browser shows a code, and a signed-in phone scans it and sends the username and Secret
 *  Key, sealed to this browser (DESIGN "Signing in by showing a code"). Then only the password is left. Each wait
 *  gives up after about 20 seconds, so it asks again until the answer comes, the code expires or the step is left. */
function showCodeStep(server, adding) {
  const box = el('div', { class: 'show-code' })
  const status = el('p', { class: 'note center', role: 'status' })
  const err = el('p', { class: 'error', role: 'alert' })
  const refresh = el('button', { class: 'primary', type: 'button', hidden: true, onclick: () => start() }, 'Refresh the code')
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
    status.textContent = 'Opening a code…'
    try {
      const code = await ask('startPairing', { server })
      if (a !== attempt) return
      box.replaceChildren(qr(code, 'Sign-in code for your phone') ?? '')
      status.textContent = 'Waiting for your phone…'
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
      'Scan this code with your phone',
      'On a phone or tablet that’s signed in to this account, open Settings, choose the account, then Add a device → Scan a code on the new device. Your password stays here: you’ll type it next.',
      box,
      status,
      err,
      el('div', { class: 'actions' }, refresh, el('button', { type: 'button', onclick: () => (stop(), signInStep(server, adding)) }, 'Back')),
    ),
  )
  start()
}

/** Sign in with a code from the Emergency Kit or another device's Add a device: on the server it names. */
async function scanned(adding, err) {
  const text = await scanCode()
  if (text == null) return
  const c = JSON.parse(parseDeviceCode(text) ?? 'null')
  if (!c) return (err.textContent = 'That isn’t a Plaintext sign-in code. It’s on your Emergency Kit, and under Settings → Add a device where you’re signed in.')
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
  const { title = 'Scan a sign-in code', note = 'Use the code on your Emergency Kit, or the one under Settings → Add a device on a device where you’re signed in.', placeholder = 'plaintext:device:…', ok = parseDeviceCode, none = 'There’s no sign-in code in that picture. Try a sharper one, or paste the code.' } = o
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
    const video = el('video', { class: 'scan', playsinline: true, hidden: true, 'aria-label': 'Camera' })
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
                let t
                try {
                  t = video.videoWidth && read(video, video.videoWidth, video.videoHeight, 640)
                } catch {
                  // A frame the reader chokes on: no more tries every 300 ms.
                  stop()
                  video.hidden = true
                  return (err.textContent = 'Plaintext couldn’t read the camera. Pick a picture of the code, or paste it, instead.')
                }
                // Only a sign-in code ends the scan; a stray QR code in view (a poster, a Wi-Fi code) doesn't.
                if (t && ok(t)) finish(t)
              }, 300)
            } catch {
              stop()
              video.hidden = true
              err.textContent = 'Plaintext couldn’t use the camera. Pick a picture of the code, or paste it, instead.'
            }
          },
        },
        icon('camera'),
        'Use the camera',
      )
    const file = el('input', {
      type: 'file',
      accept: 'image/*',
      hidden: true,
      'aria-label': 'A picture of the code',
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
    const pasted = input({ class: 'mono', placeholder, 'aria-label': 'Or paste the code' })
    const d = sheet(
      title,
      el('p', { class: 'note' }, note),
      el('div', { class: 'actions' }, camera, el('button', { type: 'button', onclick: () => file.click() }, icon('image'), 'Pick a picture'), file),
      video,
      el(
        'form',
        { onsubmit: (e) => (e.preventDefault(), pasted.value.trim() && finish(pasted.value.trim())) },
        field('Or paste the code', pasted),
        err,
        el('div', { class: 'actions' }, el('button', { class: 'primary', type: 'submit' }, 'Continue'), el('button', { type: 'button', onclick: () => d.close() }, 'Cancel')),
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

function unlockPage() {
  const pw = passwordField({ autocomplete: 'current-password' })
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'submit' }, icon('lock'), 'Unlock')
  const names = ui.accounts.map((a) => `${a.username} on ${hostOf(a.server)}`)
  // The locked accounts' passkeys and security keys (DESIGN "The web app"): one ask opens whichever answered.
  const kinds = [...new Set(ui.accounts.filter((a) => !a.unlocked).flatMap((a) => a.keys.map((k) => k.kind)))]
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
  const back = el('button', { type: 'button', class: 'link', hidden: true, onclick: () => (forget(), (err.textContent = ''), pw.input.focus()) }, 'Unlock with the password instead')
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
              const req = await ask('keyUnlocking')
              if (!req.allow.length) throw named('none', 'No locked account here unlocks with a security key or passkey.')
              got = await keySecret(req.rpId, req.allow)
            }
            const r = await ask('unlockKey', { ...got, password: pw.input.value, renew })
            forget()
            ui.problems = r.problems ?? []
            route()
          } catch (x) {
            err.textContent = keyError(x, kinds)
            // (Unless the 2 minutes ran out meanwhile.)
            if (got && (x?.name === 'password_needed' || (renew && x?.name === 'tampered'))) {
              keyBtn.lastChild.textContent = 'Renew with the password'
              go.hidden = true
              back.hidden = false
              // For the renewal only, and not for long: the page is already locked, so no lock drops it.
              keptKeys.add(forget)
              gotTimer ??= setTimeout(() => forget(), 120_000) // from the first ask, not each retry
              pw.input.focus()
            } else forget()
          } finally {
            busy(keyBtn, false)
            busy(back, false)
          }
        },
      },
      icon('key-round'),
      el('span', {}, use),
    )
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        // The key's session is being renewed: the password is for that.
        if (got) return keyBtn.click()
        err.textContent = ''
        busy(go, true)
        try {
          const results = await ask('unlock', { password: pw.input.value })
          const opened = results.filter((r) => r.ok)
          ui.problems = opened.flatMap((r) => r.problems ?? [])
          const keys = results.filter((r) => r.error === 'key_needed')
          // Each account that needs its security key in turn; one you skip stays locked.
          let shown = null
          const next = (done, from = shown) => {
            // Once per prompt: "Not now" and a finish that was already running both end it.
            if (from !== shown) return
            if (done) ui.problems.push(...(done.problems ?? []))
            const k = (shown = keys.shift())
            if (!k) return route()
            const skip = () => ask('dropKey', { key: k.key }).finally(() => next(null, k))
            show(step('Use your security key', null, keyStep(k, (r) => next(r, k)), el('button', { type: 'button', class: 'link', onclick: skip }, 'Not now')))
          }
          if (keys.length) return next()
          // Through route(), so Settings knows which accounts opened.
          if (opened.length) return route()
          err.textContent = explain(Object.assign(new Error(results[0]?.message), { name: results[0]?.error }))
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          busy(go, false)
        }
      },
    },
    el('ul', { class: 'accounts-list' }, names.map((n) => el('li', {}, n))),
    field('Password', pw.box),
    err,
    go,
    keyBtn,
    keyBtn && back,
    el('div', { class: 'actions links' }, el('button', { type: 'button', class: 'link', onclick: () => serverStep('signin', true) }, 'Sign in with your Emergency Kit'), el('button', { type: 'button', class: 'link', onclick: () => serverStep('create', true) }, 'Create a new account')),
  )
  show(step('Unlock Plaintext', null, form))
  pw.input.focus()
}

// ---------- Passwords and the generator ----------

/** A password input with its eye and, with `scope`, the generator's wand and a strength meter. */
function passwordField({ scope, value = '', onInput, ...props }) {
  const inp = el('input', { type: 'password', spellcheck: 'false', autocapitalize: 'none', class: 'mono', ...props })
  inp.value = value
  const meter = scope && el('div', { class: 'meter', 'aria-live': 'polite' })
  const update = () => {
    if (meter) strengthMeter(meter, inp.value)
    onInput?.(inp.value)
  }
  inp.addEventListener('input', update)
  const eye = iconButton('eye', 'Show password', () => {
    const shown = inp.type === 'text'
    inp.type = shown ? 'password' : 'text'
    eye.replaceChildren(icon(shown ? 'eye' : 'eye-off'))
    eye.setAttribute('aria-label', shown ? 'Show password' : 'Hide password')
  })
  const wand =
    scope &&
    iconButton('wand-sparkles', 'Generate a password', async () => {
      const p = await generator(scope)
      if (p == null) return
      inp.value = p
      inp.type = 'text'
      eye.replaceChildren(icon('eye-off'))
      update()
    })
  update()
  return { input: inp, box: el('div', { class: 'pw' }, el('div', { class: 'pw-row' }, inp, eye, wand), meter), set: (v) => ((inp.value = v), update()) }
}

const LEVELS = ['Weak', 'Fair', 'Good', 'Strong']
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

/** The generator sheet (UI.md "Add / edit"). Resolves to the password to use, or null. */
function generator(scope) {
  return new Promise((resolve) => {
    const r = recipe(scope)
    const d = el('dialog', { class: 'sheet', 'aria-labelledby': 'gen-title' })
    const preview = el('output', { class: 'preview mono', 'aria-live': 'polite' })
    const meter = el('div', { class: 'meter' })
    const note = el('p', { class: 'note' })
    const use = el('button', { class: 'primary', type: 'button' }, 'Use')
    let pw = ''
    const opts = el('div', { class: 'gen-opts' })
    const types = el(
      'div',
      { class: 'segmented', role: 'radiogroup', 'aria-label': 'Kind of password' },
      [['random', 'Random'], ['memorable', 'Words'], ...(scope === 'account' ? [] : [['pin', 'PIN']])].map(([v, label]) =>
        el('label', {}, el('input', { type: 'radio', name: 'gen-type', value: v, checked: r.type === v, onchange: () => ((r.type = v), draw()) }), label),
      ),
    )
    const num = (k, label, min, max) => {
      const out = el('span', { class: 'mono' }, String(r[k]))
      const i = el('input', { type: 'range', min, max, value: r[k], 'aria-label': label, oninput: () => ((r[k] = +i.value), (out.textContent = i.value), regen()) })
      return el('label', { class: 'range' }, el('span', {}, label), i, out)
    }
    const check = (k, label) => el('label', { class: 'check' }, el('input', { type: 'checkbox', checked: r[k], onchange: (e) => ((r[k] = e.target.checked), regen()) }), label)
    function draw() {
      r.pinLength ||= 6
      opts.replaceChildren(
        ...(r.type === 'random'
          ? [num('length', 'Length', 8, 64), check('digits', 'Digits'), check('symbols', 'Symbols')]
          : r.type === 'pin'
            ? [num('pinLength', 'Digits', 4, 12)]
            : [
                num('words', 'Words', 3, 10),
                el('label', { class: 'range' }, el('span', {}, 'Separator'), el('select', { 'aria-label': 'Separator', onchange: (e) => ((r.separator = e.target.value), regen()) }, ['-', '.', '_', ' ', ','].map((s) => el('option', { value: s, selected: s === r.separator }, s === ' ' ? 'Space' : s)))),
                check('capitalize', 'Capitalize'),
                check('number', 'Add a number'),
              ]),
      )
      regen()
    }
    function regen() {
      pw = make(r)
      preview.textContent = pw
      strengthMeter(meter, pw)
      // An account password must be one signup and changing it accept.
      const weak = scope === 'account' && strength(pw) < 50
      use.disabled = weak
      note.textContent = weak ? 'Too weak for an account password: add words or length.' : ''
    }
    const close = (v) => {
      try {
        localStorage.setItem(`generator:${scope}`, JSON.stringify(r))
      } catch {}
      d.close()
      d.remove()
      resolve(v)
    }
    use.onclick = () => close(pw)
    d.addEventListener('cancel', (e) => (e.preventDefault(), close(null)))
    d.append(
      el('h2', { id: 'gen-title' }, 'Generate a password'),
      types,
      preview,
      meter,
      opts,
      note,
      el('div', { class: 'actions' }, use, el('button', { type: 'button', onclick: regen }, icon('refresh-cw'), 'Another one'), el('button', { type: 'button', onclick: () => copy(pw) }, icon('copy'), 'Copy'), el('button', { type: 'button', onclick: () => close(null) }, 'Cancel')),
    )
    document.body.append(d)
    draw()
    d.showModal()
  })
}

/** A secret one character per box, digits and symbols tinted (UI.md "Item detail"). */
function largeType(text) {
  const d = el('dialog', { class: 'sheet large-type', 'aria-label': 'Large type' })
  d.append(
    el('div', { class: 'chars' }, [...text].map((c, i) => el('span', { class: /\d/.test(c) ? 'digit' : /[^\p{L}]/u.test(c) ? 'symbol' : '' }, c, el('small', {}, String(i + 1))))),
    el('div', { class: 'actions' }, el('button', { class: 'primary', type: 'button', onclick: () => (d.close(), d.remove()) }, 'Done')),
  )
  d.addEventListener('close', () => d.remove())
  document.body.append(d)
  d.showModal()
}

// ---------- Home: vaults, the list, an item ----------

let shell, side, listBox, detail, search, banner, vaultBar
let syncTimer
function home() {
  search = el('input', { type: 'search', placeholder: 'Search', 'aria-label': 'Search', autocomplete: 'off', spellcheck: 'false', oninput: () => ((ui.query = search.value), renderList()), onkeydown: listKeys })
  search.value = ui.query
  side = el('nav', { class: 'side', 'aria-label': 'Vaults' })
  listBox = el('div', { class: 'list', role: 'listbox', 'aria-label': 'Items', onkeydown: listKeys })
  detail = el('section', { class: 'detail', 'aria-label': 'Item' })
  banner = el('div', { class: 'banner', role: 'alert' })
  vaultBar = el('div', { class: 'vault-bar', hidden: true })
  shell = el(
    'div',
    { class: 'shell' },
    side,
    el(
      'section',
      { class: 'pane' },
      el('header', { class: 'bar' }, iconButton('menu', 'Vaults', () => shell.classList.toggle('side-open'), 'icon-btn only-narrow'), el('div', { class: 'search' }, icon('search'), search), iconButton('plus', `New item (${MOD}N)`, () => newItem())),
      banner,
      vaultBar,
      listBox,
    ),
    detail,
    el('div', { class: 'scrim', onclick: () => shell.classList.remove('side-open') }),
  )
  show(shell)
  renderSide()
  renderList()
  renderDetail()
  renderProblems()
  loadInbox()
  clearInterval(syncTimer)
  syncTimer = setInterval(() => document.visibilityState === 'visible' && syncNow(), 5 * 60_000)
  if (matchMedia('(min-width: 760px)').matches) search.focus()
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
  if (s && !ui.editing && !page()) ask('item', s).then((r) => ui.selected === s && !ui.editing && JSON.stringify(r.item) !== drawn && renderDetail(), () => renderDetail())
}

function renderProblems() {
  banner.replaceChildren(...ui.problems.map((p) => (p.notice ? notice(p) : el('p', {}, icon('triangle-alert'), problemText(p.text)))))
  banner.hidden = !ui.problems.length
}

/** The server's notice (core.js `notice`), until OK: no device shows it again. */
function notice(p) {
  const ok = el('button', { type: 'button' }, 'OK')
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
    if (p.url) more = el('a', { href: p.url, target: '_blank', rel: 'noopener noreferrer' }, `Read more on ${new URL(p.url).host}`)
  } catch {}
  return el('div', { class: 'notice' }, el('p', {}, p.text), el('p', {}, ...[more, ok].filter(Boolean)))
}

function renderSide() {
  const accts = ask('vaults')
  accts.then((list) => {
    if (!side) return
    ui.vaults = list
    const several = list.length > 1
    const entry = (label, ico, sel, extra, cls = 'count') => {
      const on = ui.which === sel.which && ui.key === (sel.key ?? null) && ui.vault === (sel.vault ?? null)
      return el(
        'button',
        {
          type: 'button',
          class: `nav${on ? ' on' : ''}`,
          'aria-current': on ? 'page' : null,
          onclick: () => {
            Object.assign(ui, { which: 'all', key: null, vault: null, account: null }, sel)
            ui.selected = ui.editing = null
            shell.classList.remove('side-open')
            renderSide()
            renderList()
            renderDetail()
            if (sel.which === 'inbox') loadInbox()
          },
        },
        icon(ico),
        el('span', {}, label),
        extra != null && el('span', { class: cls }, extra),
      )
    }
    side.replaceChildren(
      wordmark('side-mark'),
      entry('All items', 'layers', { which: 'all' }),
      entry('Inbox', 'inbox', { which: 'inbox' }, badge() || null, 'count badge'),
      ...list.map((a) =>
        el(
          'div',
          { class: 'group' },
          several && el('p', { class: 'group-label' }, `${a.username} on ${hostOf(a.server)}`),
          a.vaults.map((v) => entry(v.name || 'Unnamed vault', 'folder', { which: 'all', key: a.key, vault: v.id }, v.items)),
          el('button', { type: 'button', class: 'nav add', onclick: () => (shell.classList.remove('side-open'), newVault(a)) }, icon('folder-plus'), el('span', {}, several ? `New vault for ${a.username}` : 'New vault')),
        ),
      ),
      el('div', { class: 'group' }, entry('Watchtower', 'shield-check', { which: 'watchtower' }), entry('Archive', 'archive', { which: 'archive' }), entry('Recently Deleted', 'trash-2', { which: 'deleted' })),
      el('div', { class: 'side-foot' }, entry('Agents', 'bot', { which: 'agents' }), entry('Settings', 'settings', { which: 'settings' }), el('button', { type: 'button', class: 'nav', onclick: feedback }, icon('message-square'), el('span', {}, 'Feedback')), el('button', { type: 'button', class: 'nav', onclick: () => ask('lock') }, icon('lock'), el('span', {}, 'Lock'))),
    )
    renderVaultBar()
  })
}

async function renderList() {
  if (!listBox) return
  renderVaultBar()
  if (page()) {
    listBox.replaceChildren()
    shell.classList.add('wide-detail')
    // Watchtower is drawn again only if what it shows changed (a sync calls this), keeping your place. Agents is
    // drawn by whoever opened it, never again by a sync: that would ask the server for everything once more.
    if (ui.which === 'agents') return
    return ui.which === 'watchtower' ? renderWatch(true) : renderDetail()
  }
  shell.classList.remove('wide-detail')
  const rows0 = await ask('items', { query: ui.query, which: ui.which, key: ui.key, vault: ui.vault })
  if (!listBox) return
  ui.rows = rows0
  const rows = ui.rows.map((r) => {
    const on = ui.selected && r.id === ui.selected.id && r.vault === ui.selected.vault
    // A pointer's shortcuts, not controls: an option can't hold any a screen reader or the Tab key reaches. The
    // keyboard copies with ⌘C and ⇧⌘C (Ctrl elsewhere), and the item itself has every copy button.
    const tap = (name, label, f) => el('span', { class: 'icon-btn quick-btn', title: label, onclick: (e) => (e.stopPropagation(), f()) }, icon(name))
    const quick = el(
      'span',
      { class: 'quick', 'aria-hidden': 'true' },
      r.username && tap('user', 'Copy username', () => copy(r.username)),
      r.has_password && tap('copy', 'Copy password', () => copySecret(r, 'password')),
      r.has_totp && tap('clock', 'Copy one-time code', () => copySecret(r, 'totp')),
    )
    return el(
      'div',
      { class: `row${on ? ' on' : ''}`, role: 'option', 'aria-selected': on ? 'true' : 'false', tabindex: on || (!ui.selected && r === ui.rows[0]) ? '0' : '-1', onclick: () => select(r), onkeydown: (e) => e.key === 'Enter' && select(r) },
      monogram(r.title),
      el('span', { class: 'row-text' }, el('span', { class: 'title' }, r.title || 'Untitled', r.favorite && el('span', { class: 'star', 'aria-label': 'Favorite' }, icon('star'))), el('span', { class: 'sub' }, r.subtitle || KINDS.get(r.kind) || '')),
      quick,
    )
  })
  if (rows.length) return listBox.replaceChildren(...rows)
  const empty =
    ui.query ? `Nothing matches “${ui.query}”.`
    : ui.which === 'deleted' ? 'Nothing here. Deleted items stay here for 30 days, then they’re gone for good.'
    : ui.which === 'archive' ? 'Nothing archived. Archived items stay out of your list and autofill.'
    : 'Add your first login, or import from 1Password or Bitwarden.'
  const start = !ui.query && ui.which === 'all' && el('div', { class: 'actions' }, el('button', { class: 'primary', type: 'button', onclick: () => newItem() }, icon('plus'), 'New item'), el('button', { type: 'button', onclick: importSheet }, 'Import…'))
  listBox.replaceChildren(el('div', { class: 'empty' }, el('p', { class: 'muted' }, empty), start))
}

async function copySecret(r, what) {
  const { item: it } = await ask('item', r)
  if (what === 'totp') {
    const t = totp(it.totp, Date.now() / 1000)
    return t ? copy(JSON.parse(t)[0]) : say('That one-time code setting isn’t valid.')
  }
  copy(it.password)
}

function select(r) {
  if (ui.editing && !confirmLeave()) return
  ui.selected = { key: r.key, vault: r.vault, id: r.id }
  ui.editing = null
  shell.classList.add('detail-open')
  renderList().then(() => listBox?.querySelector('.row.on')?.focus({ preventScroll: true }))
  renderDetail()
}

function back() {
  ui.selected = ui.editing = null
  shell?.classList.remove('detail-open')
  renderDetail()
}

let otpTimer
let drawn // the item the detail shows, as JSON, so a sync can tell whether it changed
async function renderDetail() {
  clearInterval(otpTimer)
  if (!detail) return
  if (ui.which === 'agents') return detail.replaceChildren(agentsPage())
  if (ui.which === 'settings') {
    detail.replaceChildren(ui.account ? accountPage(ui.account) : settingsPage())
    return renderPlans()
  }
  if (ui.which === 'inbox') return detail.replaceChildren(inboxPage())
  if (ui.which === 'watchtower' && !ui.editing) return renderWatch()
  if (ui.editing) return detail.replaceChildren(editor(ui.editing))
  if (!ui.selected) {
    // Nothing to show: on a narrow window the list comes back, never an empty pane without a way back to it.
    shell?.classList.remove('detail-open')
    return detail.replaceChildren(el('div', { class: 'empty' }, el('p', { class: 'muted' }, ui.rows?.length ? 'Pick an item to see it here.' : '')))
  }
  const s = ui.selected
  let it, vaultName, writable, watched
  try {
    ;[{ item: it, vault_name: vaultName, writable }, watched] = await Promise.all([ask('item', s), ask('watchtower').catch(() => [])])
  } catch {
    if (ui.selected !== s) return
    ui.selected = null
    return renderDetail()
  }
  // Another item was picked (or an editor opened) while this one loaded: never show, or act on, a stale one.
  if (!detail || ui.selected !== s || ui.editing || page()) return
  const trashed = it.trashed > 0 && it.archived
  const act = (label, ico, run, cls = '') => el('button', { type: 'button', class: cls, onclick: run }, icon(ico), label)
  // The other flag as this device has it now: a sync may have changed it since this was drawn.
  const flags = (want) =>
    ask('item', s)
      .then((r) => (r.item.trashed > 0 && r.item.archived ? say('This item was deleted on another device.') : ask('setFlags', { ...s, favorite: !!r.item.favorite, archived: !!r.item.archived, ...want })))
      .then(refresh, (e) => say(explain(e)))
  const share = act('Share', 'share-2', () => shareItem(s, it))
  const actions = !writable
    ? [share, el('p', { class: 'note' }, 'You can only view this vault.')]
    : trashed
      ? [act('Restore', 'archive-restore', () => ask('setTrashed', { ...s, trashed: false }).then(refresh, (e) => say(explain(e)))), act('Delete for good', 'trash-2', () => purge(s, it), 'danger')]
      : [
          act('Edit', 'pen-line', () => editLatest(s)),
          act(it.favorite ? 'Unfavorite' : 'Favorite', 'star', () => flags({ favorite: !it.favorite })),
          act(it.archived ? 'Unarchive' : 'Archive', 'archive', () => flags({ archived: !it.archived })),
          share,
          act('Move', 'folder-input', () => moveDialog(s, it)),
          act('Delete', 'trash-2', () => trash(s), 'danger'),
        ]
  const fields = []
  if (it.username) fields.push(valueRow('Username', it.username))
  if (it.password) fields.push(secretRow('Password', it.password))
  if (it.totp) fields.push(otpRow(it.totp))
  for (const u of it.urls ?? []) fields.push(urlRow(u))
  for (const sec of it.sections ?? []) {
    const rows = sec.fields.filter((f) => f.value).map((f) => (SECRET.has(f.type) ? secretRow(f.label, f.value, f.type === 'ssh_key') : f.type === 'url' ? urlRow(f.value, f.label) : valueRow(f.label, f.value)))
    if (rows.length) fields.push(el('div', { class: 'section' }, sec.title && el('h3', {}, sec.title), rows))
  }
  if (it.notes) fields.push(it.conceal_notes ? secretRow('Notes', it.notes, true, false) : el('div', { class: 'field-view' }, el('span', { class: 'label' }, 'Notes'), el('p', { class: 'notes' }, it.notes)))
  if (it.tags?.length) fields.push(el('div', { class: 'field-view' }, el('span', { class: 'label' }, 'Tags'), el('p', { class: 'tags' }, it.tags.map((t) => el('span', { class: 'tag' }, t)))))
  fields.push(attachments(s, it, writable && !trashed))
  if (it.password_history?.length)
    fields.push(el('details', { class: 'history' }, el('summary', {}, `Password history (${it.password_history.length})`), it.password_history.map((p) => secretRow(date(p.changed), p.password))))
  drawn = JSON.stringify(it)
  if (it.history?.length && writable && !trashed) {
    const was = drawn
    const restore = (i, b) => {
      busy(b, true)
      ask('restoreVersion', { ...s, index: i, was }).then(
        () => (refresh(), say('Version restored. The one it replaced is under Earlier versions.')),
        (e) => (busy(b, false), say(explain(e))),
      )
    }
    fields.push(
      el(
        'details',
        { class: 'history' },
        el('summary', {}, `Earlier versions (${it.history.length})`),
        it.history.map((v, i) => {
          const b = el('button', { type: 'button', 'aria-label': `Restore the version from ${date(v.updated)}`, onclick: () => restore(i, b) }, 'Restore')
          return el('div', { class: 'field-view' }, el('div', { class: 'value-row' }, el('span', { class: 'value' }, v.title || 'Untitled', el('span', { class: 'note' }, ` · ${date(v.updated)}`)), b))
        }),
      ),
    )
  }
  detail.replaceChildren(
    el(
      'article',
      { class: 'item' },
      el('header', { class: 'item-head' }, iconButton('arrow-left', 'Back to the list', back, 'icon-btn only-narrow'), monogram(it.title), el('div', {}, el('h2', {}, it.title || 'Untitled'), el('p', { class: 'muted' }, `${vaultName} · ${KINDS.get(it.kind) ?? it.kind ?? 'Item'}`))),
      trashed && el('p', { class: 'note' }, `Deleted ${date(it.trashed)}. It’s deleted for good 30 days after that.`),
      el('div', { class: 'item-actions' }, actions),
      watchNotes(s, writable, watched.find((w) => w.vault === s.vault && w.id === s.id), !it.archived && ui.breached?.find((b) => b.vault === s.vault && b.id === s.id && b.updated === it.updated)),
      fields,
      el('p', { class: 'note dates' }, it.created ? `Created ${date(it.created)}` : '', it.updated ? ` · Updated ${date(it.updated)}` : ''),
    ),
  )
}

const refresh = () => (renderList(), renderDetail(), renderSide())

/** What went wrong, as a sentence after another ("Couldn’t attach x. …"): the core's own words are lowercase. */
const sentence = (e) => {
  const t = explain(e)
  return t.charAt(0).toUpperCase() + t.slice(1) + (/[.!?]$/.test(t) ? '' : '.')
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
      if (!gone()) say(`Couldn’t download ${f.name}. ${sentence(e)}`)
    } finally {
      busy(b, false)
    }
  }
  const remove = async (f, b) => {
    if (!confirm(`Remove ${f.name}? It’s taken off this item on all your devices.`)) return
    busy(b, true)
    try {
      await ask('removeFile', { ...s, file: f.id })
      if (!gone()) redraw()
    } catch (e) {
      busy(b, false)
      if (!gone()) say(`Couldn’t remove ${f.name}. ${sentence(e)}`)
    }
  }
  const rows = files.map((f) => {
    const get = iconButton('download', `Download ${f.name}`, () => download(f, get))
    const off = editable && iconButton('x', `Remove ${f.name}`, () => remove(f, off))
    return el('li', { class: 'value-row' }, icon('paperclip'), el('span', { class: 'value' }, f.name, el('span', { class: 'note' }, ` · ${fileSize(f.size)}`)), get, off)
  })
  let add = null
  let pick = null
  if (editable) {
    pick = el('input', { type: 'file', hidden: true, 'aria-hidden': 'true', tabindex: '-1' })
    const label = el('span', {}, 'Add attachment')
    add = el('button', { type: 'button', class: 'link add-file', onclick: () => pick.click() }, icon('paperclip'), label)
    pick.onchange = async () => {
      const file = pick.files[0]
      pick.value = ''
      if (!file) return
      // Checked before reading it, so a huge file never fills memory.
      if (file.size > maxAttachment()) return say(`${file.name} is too big: attachments can be up to 64 MB.`)
      busy(add, true)
      label.textContent = `Attaching ${file.name}…`
      try {
        // Something to say when it's attached only on this device: the file filled the account.
        const data = new Uint8Array(await file.arrayBuffer())
        // Locked meanwhile (a slow read): never onto the next unlock's session.
        if (gone()) return
        const only = await ask('attachFile', { ...s, name: file.name, data })
        if (gone()) return
        say(only ? `Attached ${file.name} on this device. ${only}` : `Attached ${file.name}.`)
        redraw()
      } catch (e) {
        if (gone()) return
        say(`Couldn’t attach ${file.name}. ${sentence(e)}`)
        redraw()
      }
    }
  }
  return el('div', { class: 'field-view' }, el('span', { class: 'label', id: 'files-label' }, 'Attachments'), files.length ? el('ul', { class: 'files', 'aria-labelledby': 'files-label' }, rows) : null, add, pick)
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

function valueRow(label, value) {
  return el('div', { class: 'field-view' }, el('span', { class: 'label' }, label), el('div', { class: 'value-row' }, el('span', { class: 'value' }, value), iconButton('copy', `Copy ${label.toLowerCase()}`, () => copy(value))))
}

function secretRow(label, value, multiline = false, mono = true) {
  const v = el('span', { class: `value${mono ? ' mono' : ''}${multiline ? ' multiline' : ''}` }, '••••••••••••')
  let shown = false
  const eye = iconButton('eye', `Show ${label.toLowerCase()}`, () => {
    shown = !shown
    v.textContent = shown ? value : '••••••••••••'
    eye.replaceChildren(icon(shown ? 'eye-off' : 'eye'))
    eye.setAttribute('aria-label', `${shown ? 'Hide' : 'Show'} ${label.toLowerCase()}`)
  })
  return el(
    'div',
    { class: 'field-view' },
    el('span', { class: 'label' }, label),
    el('div', { class: 'value-row' }, v, eye, !multiline && iconButton('keyboard', 'Large type', () => largeType(value)), iconButton('copy', `Copy ${label.toLowerCase()}`, () => copy(value))),
  )
}

function urlRow(url, label = 'Website') {
  const safe = /^https?:\/\//i.test(url)
  return el(
    'div',
    { class: 'field-view' },
    el('span', { class: 'label' }, label),
    el('div', { class: 'value-row' }, safe ? el('a', { href: url, target: '_blank', rel: 'noopener noreferrer', class: 'value' }, url) : el('span', { class: 'value' }, url), iconButton('copy', 'Copy website', () => copy(url))),
  )
}

function otpRow(spec) {
  const code = el('span', { class: 'value mono otp' })
  const left = el('span', { class: 'note otp-left' })
  const ring = el('span', { class: 'ring', 'aria-hidden': 'true' })
  let current = ''
  const tick = () => {
    const t = totp(spec, Date.now() / 1000)
    if (!t) return (code.textContent = 'This one-time code setting isn’t valid.')
    const [c, s] = JSON.parse(t)
    current = c
    code.textContent = `${c.slice(0, c.length / 2)} ${c.slice(c.length / 2)}`
    left.textContent = `${s} s`
    ring.style.setProperty('--left', s / 30)
  }
  tick()
  // Two views drawn at once (a refresh while one loads) keep one timer, never a stray one that outlives its view.
  clearInterval(otpTimer)
  otpTimer = setInterval(tick, 1000)
  return el('div', { class: 'field-view' }, el('span', { class: 'label' }, 'One-time code'), el('div', { class: 'value-row' }, code, ring, left, iconButton('copy', 'Copy one-time code', () => copy(current))))
}

async function trash(s) {
  try {
    await ask('setTrashed', { ...s, trashed: true })
  } catch (e) {
    return say(explain(e))
  }
  back()
  refresh()
  toast('Moved to Recently Deleted.', { label: 'Undo', run: () => ask('setTrashed', { ...s, trashed: false }).then(refresh, (e) => say(explain(e))) })
}

async function purge(s, it) {
  if (!confirm(`Delete “${it.title || 'Untitled'}” for good? This can’t be undone.`)) return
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
      say(`Moved to ${v.name || 'Unnamed vault'}.`)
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
    `Move “${it.title || 'Untitled'}”`,
    targets.length
      ? el('p', { class: 'note' }, several ? 'Everyone who shares the vault you pick sees it there. In another account’s vault it’s encrypted again for that account.' : 'Everyone who shares the vault you pick sees it there.')
      : el('p', { class: 'note' }, 'There’s no other vault you can move it to.'),
    el(
      'div',
      { class: 'stack targets' },
      targets.map((v) => {
        const b = el('button', { type: 'button', class: 'target', onclick: () => go(v, b) }, icon('folder'), el('span', {}, v.name || 'Unnamed vault', several && el('span', { class: 'note' }, v.account)))
        return b
      }),
    ),
    err,
    el('div', { class: 'actions' }, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Cancel')),
  )
}

// ---------- Add and edit ----------

function writableVaults() {
  return (ui.vaults ?? []).flatMap((a) => a.vaults.filter((v) => v.writable).map((v) => ({ ...v, key: a.key, account: `${a.username} on ${hostOf(a.server)}` })))
}

function newItem() {
  if (ui.editing && !confirmLeave()) return
  const vs = writableVaults()
  if (!vs.length) return say('None of your vaults can take new items here.')
  const into = vs.find((v) => v.key === ui.key && v.id === ui.vault) ?? vs.find((v) => v.default) ?? vs[0]
  const it = JSON.parse(itemTemplate('login'))
  it.password = quickPassword()
  // Its id now, so saving again after a save that was kept here edits it instead of adding another.
  ui.editing = { item: it, key: into.key, vault: into.id, id: newItemId(), fresh: true, dirty: false }
  ui.selected = null
  if (page()) ui.which = 'all'
  shell.classList.add('detail-open')
  refresh()
}

/** Edit what this device has now, never a copy drawn before a sync changed it: a save writes every field back. */
function editLatest(sel) {
  return ask('item', sel).then(
    (r) => (ui.selected !== sel || ui.editing ? null : r.writable && !(r.item.trashed > 0 && r.item.archived) ? edit(sel, r.item) : say('This item can’t be edited here.')),
    (e) => say(explain(e)),
  )
}

function edit(s, it) {
  // `was`: the item as the editor opened it, to tell at Save whether another device changed it meanwhile.
  ui.editing = { item: structuredClone(it), was: JSON.stringify(it), key: s.key, vault: s.vault, id: s.id, fresh: false, dirty: false }
  renderDetail()
}

function confirmLeave() {
  return !ui.editing?.dirty || confirm('Discard your changes to this item?')
}

/** The editor: built-in fields for the kind, its sections' fields, notes and tags. */
function editor(e) {
  const it = e.item
  const dirty = () => (e.dirty = true)
  const form = el('form', { class: 'item editor', oninput: dirty, onsubmit: (ev) => (ev.preventDefault(), save()) })
  const err = el('p', { class: 'error', role: 'alert' })
  const saveBtn = el('button', { class: 'primary', type: 'submit' }, 'Save')
  const title = input({ value: it.title, placeholder: 'Title', 'aria-label': 'Title', class: 'title-input', oninput: (x) => (it.title = x.target.value) })
  const parts = []
  let vaultSel
  if (e.fresh) {
    const vs = writableVaults()
    const several = new Set(vs.map((v) => v.key)).size > 1
    parts.push(
      el(
        'div',
        { class: 'two' },
        field(
          'Kind',
          el(
            'select',
            {
              onchange: (x) => {
                const next = JSON.parse(itemTemplate(x.target.value))
                for (const k of ['title', 'notes', 'conceal_notes', 'tags']) next[k] = it[k]
                if (['login', 'password'].includes(next.kind)) Object.assign(next, { username: it.username, password: it.password || quickPassword(), urls: it.urls, totp: it.totp })
                e.item = next
                renderDetail()
              },
            },
            [...KINDS].map(([id, name]) => el('option', { value: id, selected: id === it.kind }, name)),
          ),
        ),
        field(
          'Vault',
          (vaultSel = el(
            'select',
            // A save that failed still left the item in its vault here: saving it elsewhere would make a second copy.
            { disabled: e.kept, onchange: (x) => ([e.key, e.vault] = x.target.value.split(/\|(?=[^|]*$)/)) },
            vs.map((v) => el('option', { value: `${v.key}|${v.id}`, selected: v.key === e.key && v.id === e.vault }, several ? `${v.name} (${v.account})` : v.name || 'Unnamed vault')),
          )),
        ),
      ),
    )
  }
  if (e.change) {
    const site = (it.urls ?? []).find((u) => /^https?:\/\//i.test(u))
    parts.push(
      el(
        'div',
        { class: 'change-note', role: 'status' },
        el('p', {}, 'Here’s a new password. It’s already in this item’s password history, so it isn’t lost if you leave. Change it on the website, then save it here.'),
        // A link, not a tab opened for you: a browser blocks a page that opens tabs on its own.
        site && el('a', { href: site, target: '_blank', rel: 'noopener noreferrer' }, `Open ${hostOf(site)}`, icon('external-link')),
      ),
    )
  }
  parts.push(field('Title', title))
  const login = it.kind === 'login'
  if (login) parts.push(field('Username', input({ value: it.username ?? '', autocomplete: 'off', oninput: (x) => (it.username = x.target.value) })))
  if (login || it.kind === 'password' || it.password) {
    const pw = passwordField({ scope: 'item', value: it.password ?? '', autocomplete: 'new-password', onInput: (v) => (it.password = v) })
    pw.box.querySelector('.pw-row').append(iconButton('refresh-cw', 'New password', () => (pw.set(quickPassword()), dirty())))
    parts.push(field('Password', pw.box))
  }
  if (login || it.urls?.length) {
    it.urls = it.urls?.length ? it.urls : ['']
    const list = el('div', { class: 'stack' })
    const drawUrls = () =>
      list.replaceChildren(
        ...it.urls.map((u, i) => el('div', { class: 'inline' }, input({ type: 'url', value: u, placeholder: 'https://example.com', 'aria-label': `Website ${i + 1}`, oninput: (x) => (it.urls[i] = x.target.value) }), it.urls.length > 1 && iconButton('x', 'Remove this website', () => (it.urls.splice(i, 1), dirty(), drawUrls())))),
        el('button', { type: 'button', class: 'link', onclick: () => (it.urls.push(''), drawUrls()) }, icon('plus'), 'Add a website'),
      )
    drawUrls()
    parts.push(el('div', { class: 'field' }, el('span', { class: 'label' }, 'Websites'), list))
    parts.push(el('label', { class: 'check' }, el('input', { type: 'checkbox', checked: !!it.exact_host, onchange: (x) => (it.exact_host = x.target.checked) }), 'Fill only on these exact websites, not other subdomains of their sites'))
  }
  if (login || it.totp) parts.push(field('One-time code', input({ class: 'mono', value: it.totp ?? '', placeholder: 'otpauth:// link or secret', oninput: (x) => (it.totp = x.target.value) }), 'Paste the otpauth:// link or the secret the site shows when you turn on two-factor sign-in.'))
  const sections = el('div', { class: 'stack' })
  const drawSections = () => sections.replaceChildren(...(it.sections ?? []).map((sec, si) => sectionEditor(it, sec, si, drawSections, dirty)))
  drawSections()
  parts.push(sections)
  const addType = el('select', { 'aria-label': 'Type of the new field' }, FIELD_TYPES.map(([v, l]) => el('option', { value: v }, l)))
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
            dirty()
            drawSections()
            sections.querySelector('.field-edit:last-of-type input')?.focus()
          },
        },
        icon('plus'),
        'Add field',
      ),
    ),
  )
  parts.push(field('Notes', el('textarea', { rows: 5, oninput: (x) => (it.notes = x.target.value) }, it.notes ?? '')))
  parts.push(el('label', { class: 'check' }, el('input', { type: 'checkbox', checked: !!it.conceal_notes, onchange: (x) => (it.conceal_notes = x.target.checked) }), 'Hide notes until revealed'))
  parts.push(field('Tags', input({ value: (it.tags ?? []).join(', '), placeholder: 'work, family', oninput: (x) => (it.tags = x.target.value.split(',')) }), 'Separate tags with commas.'))

  async function save() {
    err.textContent = ''
    busy(saveBtn, true)
    const at = { key: e.key, vault: e.vault, id: e.id } // where this save went, should the picker change meanwhile
    try {
      it.urls = (it.urls ?? []).filter((u) => u.trim())
      // `was`: the core refuses it if a sync changed the item under the editor.
      const id = await ask('putItem', { ...at, fresh: e.fresh, item: it, was: e.fresh ? null : e.was })
      ui.selected = { key: at.key, vault: at.vault, id }
      ui.editing = null
      refresh()
    } catch (x) {
      // A save writes every field, so the other device's change would survive only in the item's history.
      if (x.name === 'changed') {
        if (!confirm('This item was changed on another device while you were editing it. Save your version over that change? It stays in the item’s history.')) return
        e.was = x.was
        return await save()
      }
      err.textContent = explain(x)
      // Off the screen (another tab took over meanwhile): said where it's still seen.
      if (!form.isConnected) say(explain(x))
      // A refusal may still have kept the change here: what to compare the next Save with (read by the core in the save's own turn).
      if (!e.fresh && x.was) e.was = x.was
      if (e.fresh && !e.kept && (await ask('item', at).then(() => true, () => false))) {
        Object.assign(e, at)
        vaultSel.value = `${at.key}|${at.vault}`
        e.kept = vaultSel.disabled = true
        // Redrawn meanwhile (the Kind changed): the picker on screen is a new one.
        if (ui.editing === e && !vaultSel.isConnected) renderDetail()
      }
    } finally {
      busy(saveBtn, false)
    }
  }
  const cancel = () => {
    if (!confirmLeave()) return
    ui.editing = null
    if (e.fresh) back()
    else renderDetail()
  }
  form.append(
    el('header', { class: 'item-head' }, el('h2', {}, e.fresh ? 'New item' : `Edit ${it.title || 'item'}`)),
    ...parts,
    el('div', { class: 'editor-foot' }, err, el('div', { class: 'actions' }, saveBtn, el('button', { type: 'button', onclick: cancel }, 'Cancel'))),
  )
  queueMicrotask(() => title.focus())
  return form
}

const FIELD_TYPES = [
  ['text', 'Text'],
  ['concealed', 'Password'],
  ['email', 'Email'],
  ['url', 'URL'],
  ['phone', 'Phone'],
  ['date', 'Date'],
  ['month_year', 'Month and year'],
  ['address', 'Address'],
  ['otp', 'One-time code'],
]

function sectionEditor(it, sec, si, redraw, dirty) {
  return el(
    'fieldset',
    { class: 'section-edit' },
    el('legend', {}, input({ value: sec.title ?? '', placeholder: 'Section (optional)', 'aria-label': 'Section name', oninput: (x) => (sec.title = x.target.value) })),
    sec.fields.map((f, fi) => {
      const kind = f.type
      const props = { value: f.value, 'aria-label': f.label || 'Value', oninput: (x) => (f.value = x.target.type === 'checkbox' ? String(x.target.checked) : x.target.value) }
      const control =
        kind === 'ssh_key' || kind === 'address'
          ? el('textarea', { rows: kind === 'ssh_key' ? 4 : 3, class: kind === 'ssh_key' ? 'mono' : '', 'aria-label': props['aria-label'], oninput: props.oninput }, f.value)
          : SECRET.has(kind)
            ? passwordField({ value: f.value, autocomplete: 'off', 'aria-label': props['aria-label'], onInput: (v) => (f.value = v) }).box
            : input({ ...props, type: { email: 'email', url: 'url', phone: 'tel', date: 'date', month_year: 'month' }[kind] ?? 'text' })
      return el(
        'div',
        { class: 'field-edit' },
        input({ class: 'label-input', value: f.label, 'aria-label': 'Field name', oninput: (x) => (f.label = x.target.value) }),
        el('div', { class: 'inline' }, control, iconButton('x', `Remove ${f.label || 'this field'}`, () => (sec.fields.splice(fi, 1), sec.fields.length || sec.title || it.sections.splice(si, 1), dirty(), redraw()))),
      )
    }),
  )
}

// ---------- Vaults and sharing (UI.md "Vaults and sharing") ----------

const ROLES = { reader: 'Can view', writer: 'Can edit', owner: 'Can manage' }
const day = (s) => new Date(s * 1000).toLocaleDateString(undefined, { dateStyle: 'medium' })
const cap = (t) => t.charAt(0).toUpperCase() + t.slice(1)
const EXPIRY = [['', 'Never'], ['86400', 'In a day'], ['604800', 'In a week'], ['2592000', 'In 30 days']]
const LINK_EXPIRY = [['3600', 'In an hour'], ['86400', 'In a day'], ['604800', 'In a week'], ['2592000', 'In 30 days']]
/** A `<select>` of `[value, label]` options. */
const choose = (opts, value, label) => el('select', { 'aria-label': label }, opts.map(([v, l]) => el('option', { value: v, selected: v === value }, l)))
/** Seconds since 1970 an expiry choice ends at, or null for never. */
const until = (sel) => (sel.value ? Math.floor(Date.now() / 1000) + +sel.value : null)
const verifiedBadge = () => el('span', { class: 'verified' }, icon('shield-check'), 'Verified')
/** A fingerprint in groups, large and monospace. */
const fingerprint = (fp) => el('p', { class: 'fingerprint mono' }, fp)
/** `replaceChildren`, leaving out false and null as `el` does (the DOM would write them out as text). */
const fill = (node, ...kids) => node.replaceChildren(...kids.flat().filter((k) => k != null && k !== false))
const vaultOf = (key, id) => ui.vaults?.find((a) => a.key === key)?.vaults.find((v) => v.id === id)
const members = (n) => `${n} member${n === 1 ? '' : 's'}`

/** What's above the list when one vault is picked: its name, your role and its people. */
function renderVaultBar() {
  if (!vaultBar) return
  const v = ui.which === 'all' && ui.vault && vaultOf(ui.key, ui.vault)
  vaultBar.hidden = !v
  if (!v) return vaultBar.replaceChildren()
  const shareable = v.role === 'owner' && !v.account
  fill(
    vaultBar,
    el('span', { class: 'row-text' }, el('span', { class: 'title' }, v.name || 'Unnamed vault'), el('span', { class: 'sub' }, `${ROLES[v.role] ?? 'No access'} · ${members(v.members)}`)),
    shareable && el('button', { type: 'button', onclick: () => shareSheet(ui.key, v.id) }, icon('user-plus'), 'Share'),
    el('button', { type: 'button', onclick: () => vaultSheet(ui.key, v.id) }, icon('users'), 'Members'),
  )
}

/** A name for a new vault or a vault's new name; `run(name)` saves it, and its error shows in the sheet. */
function nameSheet(title, value, go, run) {
  const name = input({ value, required: true, maxlength: 100 })
  formSheet(title, [field('Name', name)], go, () => {
    if (!name.value.trim()) throw new Error('Give it a name.')
    return run(name.value.trim())
  })
  name.select()
}

function newVault(a) {
  nameSheet(`New vault${ui.vaults?.length > 1 ? ` for ${a.username}` : ''}`, '', 'Create', async (name) => {
    const id = await ask('createVault', { key: a.key, name })
    Object.assign(ui, { which: 'all', key: a.key, vault: id, selected: null, editing: null })
    refresh()
    say(`Made ${name}.`)
  })
}

/** A vault's members, with Verify, Remove, Share, Rename and Leave. */
function vaultSheet(key, id) {
  const v = vaultOf(key, id)
  if (!v) return
  const owner = v.role === 'owner'
  const list = el('ul', { class: 'people' })
  const status = el('p', { class: 'note', role: 'status' })
  const err = el('p', { class: 'error', role: 'alert' })
  const title = el('span', {}, v.name || 'Unnamed vault')
  const draw = async () => {
    let ms
    try {
      ms = await ask('members', { key, vault: id })
    } catch (x) {
      return (err.textContent = explain(x))
    }
    if (d.isConnected) list.replaceChildren(...ms.map(row))
  }
  /** Nothing else in the sheet while a removal or leaving runs: one change to the vault at a time. */
  const freeze = (on) => {
    d.hold(on)
    for (const b of d.querySelectorAll('button')) b.disabled = on
  }
  const row = (m) => {
    const remove = owner && !m.me && el('button', { type: 'button', class: 'danger', 'aria-label': `Remove ${m.username}` }, 'Remove')
    if (remove)
      remove.onclick = async () => {
        if (!confirm(`Remove ${m.username} from ${v.name}? The vault gets a new key, so they can’t open anything added from now on. Anything they already saw may still be on their devices.`)) return
        freeze(true)
        busy(remove, true)
        err.textContent = ''
        status.textContent = `Removing ${m.username} and replacing the vault key…`
        try {
          await ask('revoke', { key, vault: id, username: m.username })
          await draw()
          renderSide()
          say(`Removed ${m.username}. The vault has a new key.`)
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
      el('span', { class: 'person' }, icon('user'), el('span', {}, el('strong', {}, m.username, m.me ? ' (you)' : ''), el('span', { class: 'note' }, [ROLES[m.role], m.expires && (m.expires > Date.now() / 1000 ? `until ${day(m.expires)}` : `expired ${day(m.expires)}`)].filter(Boolean).join(' · ')))),
      m.me ? null : m.verified ? verifiedBadge() : el('button', { type: 'button', class: 'warn', 'aria-label': `Verify ${m.username}`, onclick: () => verifySheet(key, m.username, draw) }, 'Verify'),
      remove,
    )
  }
  const rename = () =>
    nameSheet('Rename vault', v.name, 'Save', async (name) => {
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
    const warning = [
      `Leave ${c.name || v.name || 'this vault'}?`,
      'This takes you and your agents out of the vault. If nobody else uses it, it’s deleted with everything in it.',
      c.only_owner && 'You’re its only owner: the others keep it, but nobody can add people to it or replace its key any more.',
      c.may_delete && 'It counts against your storage: if none of the others has room for it, it’s deleted for everyone.',
      c.unsent && 'Changes to it that haven’t reached the server yet are lost.',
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
      say(`You left ${v.name || 'the vault'}.`)
    } catch (x) {
      err.textContent = explain(x)
    } finally {
      busy(b, false)
      freeze(false)
    }
  }
  const d = sheet(
    title,
    el('p', { class: 'note' }, `${ROLES[v.role] ?? 'No access'} · ${v.items} item${v.items === 1 ? '' : 's'}`),
    v.account && el('p', { class: 'note' }, 'This vault can’t be shared: it holds the login for your Plaintext account, with its Secret Key.'),
    el('h3', {}, 'Members'),
    list,
    status,
    err,
    el(
      'div',
      { class: 'actions' },
      owner && !v.account && el('button', { type: 'button', class: 'primary', onclick: () => shareSheet(key, id, { done: draw }) }, icon('user-plus'), 'Share vault'),
      owner && el('button', { type: 'button', onclick: rename }, icon('pen-line'), 'Rename'),
      !v.default && !v.account && el('button', { type: 'button', class: 'danger', onclick: (e) => leave(e.currentTarget) }, icon('log-out'), 'Leave vault'),
      el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Done'),
    ),
  )
  draw()
}

/** Find someone by exact username, as Share vault and Send to a person do: shows who was found and
 *  whether they're verified. `onFound(person or null)` runs whenever that changes. */
function finder(key, onFound, value = '') {
  const a = ui.accounts.find((x) => x.key === key)
  const name = input({ autocapitalize: 'none', placeholder: 'Their username', value })
  const who = el('div', { class: 'found', 'aria-live': 'polite' })
  const go = el('button', { type: 'button' }, icon('search'), 'Find')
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
      if (p.username === a?.username) return who.replaceChildren(el('p', { class: 'error' }, 'That’s you.'))
      const draw = () =>
        fill(
          who,
          el('p', { class: 'person' }, icon('user'), el('strong', {}, p.username), p.verified ? verifiedBadge() : el('span', { class: 'warn' }, 'Not verified')),
          !p.verified &&
            el(
              'p',
              { class: 'note' },
              'Verify them first if you can, so your server can’t swap their key for its own. ',
              el('button', { type: 'button', class: 'link', onclick: () => verifySheet(key, p.username, () => ((p.verified = true), draw())) }, `Verify ${p.username}`),
            ),
        )
      draw()
      set(p)
    } catch (x) {
      if (stale()) return
      fill(
        who,
        el('p', { class: 'error' }, x.name === 'not_found' ? `Nobody on ${hostOf(a?.server ?? '')} is called “${u}”. It has to be their exact username.` : cap(explain(x))),
        x.name === 'key_changed' && el('button', { type: 'button', class: 'link', onclick: () => verifySheet(key, u, () => look()) }, `Verify ${u} again`),
      )
    } finally {
      if (n === asked) busy(go, false)
    }
  }
  go.onclick = look
  name.oninput = () => (asked++, busy(go, false), box.found && set(null), who.replaceChildren())
  name.onkeydown = (e) => e.key === 'Enter' && (e.preventDefault(), look())
  const box = el('div', {}, field('Username', el('div', { class: 'inline' }, name, go), `People are found by their exact username on ${hostOf(a?.server ?? '')}.`), who)
  box.look = look
  box.input = name
  box.found = null
  return box
}

/** Share a vault (UI.md "Share vault"): find someone, or pick them from the people this account may
 *  browse, then a role and an optional expiry. `username`/`role`: what's filled in (an agent's request). */
function shareSheet(key, vault, { username = '', role = 'writer', done } = {}) {
  const v = vaultOf(key, vault)
  const me = ui.accounts.find((x) => x.key === key)?.username
  const share = el('button', { class: 'primary', type: 'submit', disabled: true }, 'Share')
  const f = finder(key, (p) => (share.disabled = !p), username)
  const roleSel = choose(Object.entries(ROLES), role, 'Access')
  const exp = choose(EXPIRY, '', 'Access ends')
  // An owner's access never ends (the roster refuses an expiring one).
  roleSel.onchange = () => (exp.disabled = roleSel.value === 'owner') && (exp.value = '')
  roleSel.onchange()
  const browse = el('div')
  const err = el('p', { class: 'error', role: 'alert' })
  ask('people', { key }).then(
    (ps) => {
      const pick = ps.filter((p) => p.username !== me && !p.disabled)
      if (!pick.length || !d.isConnected) return
      browse.replaceChildren(
        el(
          'details',
          { class: 'history' },
          el('summary', {}, 'People on this server'),
          el('div', { class: 'stack targets' }, pick.map((p) => el('button', { type: 'button', class: 'target', onclick: () => ((f.input.value = p.username), f.look()) }, icon(p.agent ? 'key-round' : 'user'), el('span', {}, p.username, p.agent && el('span', { class: 'note' }, `agent of ${p.owner}`))))),
        ),
      )
    },
    () => {},
  )
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        const p = f.found
        if (!p) return
        busy(share, true)
        d.hold(true)
        err.textContent = ''
        try {
          await ask('shareVault', { key, vault, username: p.username, role: roleSel.value, expires: until(exp) })
          d.hold(false)
          d.close()
          say(`${p.username} can ${{ reader: 'view', writer: 'edit', owner: 'manage' }[roleSel.value]} ${v?.name ?? 'the vault'} now.`)
          renderSide()
          done?.()
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          d.hold(false)
          busy(share, false)
          share.disabled = !f.found
        }
      },
    },
    f,
    browse,
    el('div', { class: 'two' }, field('Access', roleSel), field('Access ends', exp)),
    el('p', { class: 'note' }, 'Lowering someone’s access replaces the vault key, as removing them does.'),
    err,
    el('div', { class: 'actions' }, share, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Cancel')),
  )
  const d = sheet(`Share ${v?.name || 'vault'}`, form)
  f.input.focus()
  if (username) f.look()
}

/** Verify someone (UI.md "Verify"): both fingerprints and your code; scanning theirs, or saying the numbers
 *  match, marks them verified. `done` runs once they are. */
async function verifySheet(key, username, done) {
  const box = el('div', {}, el('p', { class: 'note' }, 'Looking them up…'))
  const err = el('p', { class: 'error', role: 'alert' })
  const cancel = el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Cancel')
  const actions = el('div', { class: 'actions' }, cancel)
  const d = sheet(`Verify ${username}`, el('p', { class: 'note' }, 'This makes sure your server can’t swap their key for its own. Compare the numbers in person or on a call, or scan each other’s code.'), box, err, actions)
  const verified = () => {
    const ok = el('button', { type: 'button', class: 'primary', onclick: () => d.close() }, 'Done')
    actions.replaceChildren(el('p', { class: 'verified big' }, icon('shield-check'), `${username} is verified`), ok)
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
    them && el('h3', {}, `${username}’s fingerprint`),
    them && fingerprint(them.fingerprint),
    el('h3', {}, 'Your fingerprint'),
    fingerprint(me.fingerprint),
    el('div', { class: 'verify-code' }, qr(me.code, 'Your verification code'), el('p', { class: 'note' }, `Let ${username} scan this.`)),
  )
  if (them?.verified) return verified()
  const scan = el('button', { type: 'button', class: 'primary' }, icon('scan-line'), 'Scan their code')
  scan.onclick = async () => {
    const code = await scanCode({ title: `Scan ${username}’s code`, note: `It’s on their Verify screen for you, next to their fingerprint.`, placeholder: 'plaintext:verify:…', ok: isVerifyCode, none: 'There’s no verification code in that picture. Try a sharper one, or paste the code.' })
    if (code == null) return
    busy(scan, true)
    err.textContent = ''
    try {
      const who = await ask('verifyScanned', { key, code })
      if (who !== username) return (err.textContent = `That code is ${who}’s, not ${username}’s. ${who} is verified now; scan ${username}’s code for them.`)
      verified()
    } catch (x) {
      err.textContent = cap(explain(x))
    } finally {
      busy(scan, false)
    }
  }
  const match = them && el('button', { type: 'button' }, 'The numbers match')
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
  const send = el('button', { class: 'primary', type: 'submit', disabled: true }, icon('send'), 'Send')
  const f = finder(s.key, (p) => (send.disabled = !p))
  const sendExp = choose(EXPIRY, '', 'It expires')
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
          say(`Sent to ${p.username}. It’s in their Inbox now.`)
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
    field('It expires', sendExp),
    el('p', { class: 'note' }, 'It lands in their Inbox, encrypted to their key. Attachments stay in your vault.'),
    el('div', { class: 'actions' }, send, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Cancel')),
  )
  // Create a link.
  const linkExp = choose(LINK_EXPIRY, '86400', 'The link expires')
  const once = el('input', { type: 'checkbox' })
  const out = el('div', { class: 'stack' })
  const create = el('button', { class: 'primary', type: 'submit' }, icon('link'), 'Create link')
  const link = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        busy(create, true)
        d.hold(true)
        err.textContent = ''
        try {
          const url = await ask('linkItem', { ...s, expiresIn: +linkExp.value, oneView: once.checked })
          if (!d.isConnected) return
          const shown = input({ class: 'mono', value: url, readonly: true, 'aria-label': 'Link' })
          out.replaceChildren(
            shown,
            el(
              'div',
              { class: 'actions' },
              el('button', { type: 'button', class: 'primary', onclick: () => copy(url) }, icon('copy'), 'Copy link'),
              navigator.share && el('button', { type: 'button', onclick: () => navigator.share({ url }).catch(() => {}) }, icon('share-2'), 'Share link'),
            ),
          )
          create.hidden = true
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          d.hold(false)
          busy(create, false)
        }
      },
    },
    field('The link expires', linkExp),
    el('label', { class: 'check' }, once, 'Only one view'),
    el('p', { class: 'note' }, 'Anyone with this link can see this item until it expires. The key is in the link itself, so the server can’t read it. Attachments and old passwords stay out of it.'),
    out,
    el('div', { class: 'actions' }, create, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Done')),
  )
  link.hidden = true
  const tab = (v, label, checked) => el('label', {}, el('input', { type: 'radio', name: 'share-how', value: v, checked, onchange: () => ((person.hidden = v !== 'person'), (link.hidden = v !== 'link'), err.replaceChildren()) }), label)
  const d = sheet(`Share “${it.title || 'Untitled'}”`, el('div', { class: 'segmented', role: 'radiogroup', 'aria-label': 'How to share' }, tab('person', 'Send to a person', true), tab('link', 'Create a link', false)), person, link, err)
  f.input.focus()
}

// ---------- Inbox (UI.md "Inbox") ----------

const TITLE = document.title
/** Messages saved or dismissed here: a fetch that started before that doesn't bring them back. */
const gone = new Set()
let inboxRun = 0
/** Fetch every unlocked account's Inbox, and show its count on the Inbox entry and the tab. */
async function loadInbox() {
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

function badge() {
  const n = ui.inbox.filter((m) => m.id).length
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
    el('header', { class: 'item-head' }, iconButton('arrow-left', 'Back', () => ((ui.which = 'all'), refresh()), 'icon-btn only-narrow'), el('h2', {}, 'Inbox')),
    ui.inbox.length ? el('ul', { class: 'messages' }, ui.inbox.map((m) => message(m, several))) : el('p', { class: 'note' }, 'Items people send you and your agents’ requests show up here.'),
  )
}

/** One message: who sent it (verified or not, your agent or not) and what you can do with it. */
function message(m, several) {
  const a = ui.accounts.find((x) => x.key === m.key)
  if (m.error) return el('li', {}, el('p', { class: 'note' }, `Couldn’t load the Inbox${several && a ? ` of ${a.username}` : ''}: ${m.error}`))
  const err = el('p', { class: 'error', role: 'alert' })
  const li = el('li', { 'aria-label': `From ${m.from}` })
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
  /** Gone from the server: off the list now, not after the next fetch. */
  const drop = () => {
    const at = ui.inbox.findIndex((x) => x.key === m.key && x.id === m.id)
    gone.add(`${m.key} ${m.id}`)
    ui.inbox = ui.inbox.filter((x) => !(x.key === m.key && x.id === m.id))
    badge()
    renderSide()
    renderDetail()
    // The focus goes to the next message (or the heading), not lost with this one.
    const next = document.querySelectorAll('.inbox .messages > li')[Math.min(at, ui.inbox.length - 1)]
    const h = document.querySelector('.inbox h2')
    h?.setAttribute('tabindex', '-1')
    ;(next?.querySelector('button, select') ?? h)?.focus()
  }
  const dismiss = m.id && el('button', { type: 'button', class: 'danger' }, 'Dismiss')
  if (dismiss) dismiss.onclick = () => run(dismiss, async () => (await ask('dismissMessage', { key: m.key, id: m.id }), drop()))
  const head = el(
    'p',
    { class: 'msg-head' },
    icon(m.agent ? 'key-round' : 'user'),
    el('strong', {}, m.from),
    m.verified && verifiedBadge(),
    m.agent && el('span', { class: 'note' }, 'your agent'),
    several && a && el('span', { class: 'note' }, `to ${a.username} on ${hostOf(a.server)}`),
    m.expires && el('span', { class: 'note' }, `until ${day(m.expires)}`),
  )
  let body
  if (m.unreadable != null) body = [el('p', { class: 'warn' }, cap(m.unreadable))]
  else if (m.item) {
    const vs = writableVaults().filter((v) => v.key === m.key)
    const to = choose(vs.map((v) => [v.id, v.name || 'Unnamed vault']), vs.find((v) => v.default)?.id, 'Vault to save it in')
    const save = el('button', { type: 'button', class: 'primary' }, 'Save to vault')
    save.onclick = () =>
      run(save, async () => {
        const name = vs.find((v) => v.id === to.value)?.name
        await ask('saveMessage', { key: m.key, id: m.id, vault: to.value })
        drop()
        renderList()
        say(`Saved to ${name || 'your vault'}.`)
      })
    body = [
      el('div', { class: 'msg-item' }, monogram(m.item.title), el('span', { class: 'row-text' }, el('span', { class: 'title' }, m.item.title || 'Untitled'), el('span', { class: 'sub' }, KINDS.get(m.item.kind) ?? m.item.kind ?? ''))),
      el('div', { class: 'actions' }, vs.length ? [to, save] : el('p', { class: 'note' }, 'None of this account’s vaults can take new items.'), dismiss),
    ]
  } else {
    const give = el('button', { type: 'button' }, icon('users'), 'Give access to a vault…')
    give.onclick = () => grantDialog(m, drop)
    const sendOne = el('button', { type: 'button' }, icon('send'), 'Send an item…')
    sendOne.onclick = () => pickItem(m)
    body = [
      el('p', { class: 'request' }, m.text),
      // Only your own agents ask for access; from anyone else it's a lure.
      m.agent ? el('div', { class: 'actions' }, give, sendOne, dismiss) : [el('p', { class: 'note' }, 'Only your own agents ask for access here, and this isn’t one of them. If you know them, answer outside Plaintext.'), el('div', { class: 'actions' }, dismiss)],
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
      say(`${m.from} can view ${v.name} now.`)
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
          if (!b.querySelector('.note')) b.append(el('span', { class: 'note' }, 'already has access'))
          return
        }
        delete b.dataset.has
        b.disabled = !!d.busy // a grant running for another vault turns it back on when it fails
      })
      .catch((x) => (err.textContent ||= explain(x))) // keeps a refusal shown above it
  const targets = vs.map((v) => {
    // Off until its members say the agent isn't one: giving it view access then would lower a writer and replace the vault key.
    const b = el('button', { type: 'button', class: 'target', disabled: true, 'data-has': '1', onclick: () => go(v, b) }, icon('folder'), el('span', {}, v.name || 'Unnamed vault'))
    mark(v, b)
    return b
  })
  const d = sheet(
    `Give ${m.from} access to`,
    vs.length ? el('p', { class: 'note' }, 'It can view the vault you pick. Change that, or take it back, from the vault’s Members.') : el('p', { class: 'note' }, 'You don’t manage a vault you can share. Make a new vault first: your Account vault holds your account’s own login, so it can’t be shared.'),
    el('div', { class: 'stack targets' }, targets),
    err,
    el('div', { class: 'actions' }, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Cancel')),
  )
}

/** Send the agent that asked one of this account's items. */
function pickItem(m) {
  const q = el('input', { type: 'search', placeholder: 'Search', 'aria-label': 'Search', autocomplete: 'off', spellcheck: 'false' })
  const list = el('div', { class: 'stack targets' })
  const err = el('p', { class: 'error', role: 'alert' })
  const draw = async () => {
    const rows = await ask('items', { query: q.value, which: 'all', key: m.key })
    if (!d.isConnected) return
    list.replaceChildren(
      ...rows.slice(0, 50).map((r) => {
        const b = el('button', { type: 'button', class: 'target' }, monogram(r.title), el('span', {}, r.title || 'Untitled', el('span', { class: 'note' }, r.subtitle || KINDS.get(r.kind) || '')))
        b.onclick = async () => {
          for (const x of list.querySelectorAll('button')) x.disabled = true
          busy(b, true)
          d.hold(true)
          err.textContent = ''
          try {
            await ask('sendItem', { key: m.key, vault: r.vault, id: r.id, to: m.from })
            d.hold(false)
            d.close()
            say(`Sent ${r.title || 'it'} to ${m.from}.`)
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
  const d = sheet(`Send to ${m.from}`, el('p', { class: 'note' }, 'It lands in its Inbox, encrypted to its key. Attachments stay in your vault.'), q, list, err, el('div', { class: 'actions' }, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Cancel')))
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
  let failed = null
  try {
    ;[list, live] = await Promise.all([ask('watchtower'), ask('items', { which: 'all' })])
  } catch (e) {
    failed = explain(e)
  }
  if (!detail || ui.which !== 'watchtower' || ui.editing) return
  const on = !!ui.settings?.breachCheck
  // Only what the check said of passwords still there and unchanged (an edit moves `updated`), not archived or deleted.
  const breached = (ui.breached ?? []).filter((b) => live.some((r) => r.vault === b.vault && r.id === b.id && r.updated === b.updated))
  const shown = JSON.stringify([list, breached, on, ui.checking, ui.breachError, failed])
  if (quiet && shown === drawnWatch) return
  drawnWatch = shown
  if (on && !ui.breached && !ui.checking && !ui.breachError) checkBreaches()
  const of = (f) => (list ?? []).filter((w) => w.findings.includes(f))
  const known = on && ui.breached
  const stat = (label, n) => el('li', n == null ? { 'aria-label': `${label}: not checked` } : {}, el('strong', { class: n ? 'warn' : '' }, n == null ? '–' : String(n)), el('span', {}, label))
  const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`
  const sub = (w) => (w.count ? `Seen in ${plural(w.count, 'breach', 'breaches')}` : w.reused_with ? `Used in ${plural(w.reused_with, 'other item', 'other items')}` : w.subtitle || '')
  const group = (title, rows, fixable) =>
    rows.length > 0 &&
    el(
      'section',
      { class: 'watch-group' },
      el('h3', {}, title),
      el(
        'ul',
        { class: 'watch-list' },
        rows.map((w) => {
          const fix = fixable && w.writable && el('button', { type: 'button', 'aria-label': `Change the password of ${w.title || 'Untitled'}`, 'data-k': `change ${title} ${w.vault} ${w.id}` }, 'Change')
          if (fix) fix.onclick = () => changeItemPassword(w, fix)
          return el(
            'li',
            {},
            el('button', { type: 'button', class: 'watch-open', 'data-k': `open ${title} ${w.vault} ${w.id}`, onclick: () => openFrom(w) }, monogram(w.title), el('span', { class: 'row-text' }, el('span', { class: 'title' }, w.title || 'Untitled'), el('span', { class: 'sub' }, sub(w)))),
            fix,
          )
        }),
      ),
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
      ? el('p', { class: 'note', role: 'status' }, 'Checking…')
      : ui.breachError && el('div', { role: 'alert' }, el('p', { class: 'error' }, ui.breachError), el('button', { type: 'button', 'data-k': 'retry', onclick: () => (ui.breachError = null, renderWatch()) }, 'Try again'))
  const clean = list && !list.length && !breached.length && !(on && (ui.checking || ui.breachError))
  // Drawn again under the person: their place and the focus stay (a control's `data-k` names it).
  const back = iconButton('arrow-left', 'Back', () => ((ui.which = 'all'), refresh()), 'icon-btn only-narrow')
  back.dataset.k = 'back'
  const focus = document.activeElement?.closest?.('.watchtower [data-k]')?.dataset.k
  const top = detail.scrollTop
  detail.replaceChildren(
    el(
      'article',
      { class: 'item watchtower' },
      el('header', { class: 'item-head' }, back, el('h2', {}, 'Watchtower')),
      el('ul', { class: 'stats', 'aria-label': 'Summary' }, stat('Weak', of('weak').length), stat('Reused', of('reused').length), stat('Breached', known ? breached.length : null), stat('Unsecured', of('unsecured').length), stat('No 2FA', of('no_two_factor').length)),
      el(
        'div',
        { class: 'breach-check' },
        el('label', { class: 'check' }, toggle, 'Check for breached passwords'),
        el('p', { class: 'note' }, 'Plaintext asks Have I Been Pwned about each password. Only the first 5 characters of its hash leave this browser, never the password.'),
        status,
      ),
      failed && el('p', { class: 'error', role: 'alert' }, `Watchtower couldn’t look at your items: ${failed}`),
      clean && el('p', { class: 'all-clear' }, icon('shield-check'), 'Nothing to fix. Nice.'),
      known && group('Breached', breached, true),
      group('Weak passwords', of('weak'), true),
      group('Reused passwords', of('reused'), true),
      group('Unsecured websites', of('unsecured'), false),
      group('Two-factor available', of('no_two_factor'), false),
    ),
  )
  detail.scrollTop = top
  if (focus) detail.querySelector(`[data-k="${CSS.escape(focus)}"]`)?.focus()
}

/** The opt-in breach check, on Watchtower's first showing once it's turned on. Its results stay until Plaintext locks. */
async function checkBreaches() {
  const run = ++breachRun
  Object.assign(ui, { checking: true, breached: null, breachError: null })
  try {
    const found = await ask('breaches')
    if (run === breachRun) ui.breached = found
  } catch (e) {
    // An account signed out meanwhile stopped it: the next showing checks the ones still open.
    if (run === breachRun && e.name !== 'stopped')
      ui.breachError =
        e.name === 'network' ? 'Couldn’t reach Have I Been Pwned, so the breach check didn’t finish. Check your connection and try again.'
        : e.name === 'server' ? 'Have I Been Pwned isn’t answering right now, so the breach check didn’t finish. Try again in a while.'
        : explain(e)
  }
  if (run !== breachRun) return
  ui.checking = false
  if (ui.which === 'watchtower') renderWatch()
}

/** An item from Watchtower, in the list of all items. */
function openFrom(w) {
  Object.assign(ui, { which: 'all', key: null, vault: null, query: '' })
  search.value = ''
  renderSide()
  select(w)
}

/** The notes on an item Watchtower flags (UI.md "Item detail"), with Change for its password. */
function watchNotes(s, writable, w, b) {
  // A vault two of your accounts share: Change goes through the one that may write to it.
  const through = writable ? s : [w, b].find((x) => x?.writable)
  const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`
  const lines = [
    b && `This password appeared in ${plural(b.count, 'data breach', 'data breaches')}. Change it.`,
    ...(w?.findings ?? []).map(
      (f) =>
        ({
          weak: 'This password is easy to guess. Change it.',
          reused: `This password is reused in ${plural(w.reused_with, 'other item', 'other items')}. Change it.`,
          unsecured: 'This website address doesn’t use https, so anyone on the network can see what you send it.',
          no_two_factor: 'If this site offers two-factor sign-in, add its one-time code here.',
        })[f],
    ),
  ].filter(Boolean)
  if (!lines.length) return null
  const fix = through && (b || w.findings.some((f) => f === 'weak' || f === 'reused')) && el('button', { type: 'button' }, icon('refresh-cw'), 'Change password')
  if (fix) fix.onclick = () => changeItemPassword(through, fix)
  return el('div', { class: 'watch-notes', role: 'note', 'aria-label': 'Watchtower' }, lines.map((t) => el('p', {}, icon('triangle-alert'), t)), fix)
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
  if (ui.editing !== at.editing || ui.selected !== at.selected || ui.which !== at.which) return say(`A new password for ${r.item.title || 'that item'} is in its password history.`)
  Object.assign(ui, { which: 'all', key: null, vault: null, query: '', selected: sel })
  search.value = ''
  ui.editing = { item: { ...structuredClone(r.item), password: pw }, was: JSON.stringify(r.item), ...sel, fresh: false, dirty: true, change: true }
  shell.classList.add('detail-open')
  refresh()
}

// ---------- Settings ----------

function settingsPage() {
  const lockSel = el(
    'select',
    { onchange: async (x) => (await ask('setSettings', { lockMinutes: +x.target.value }), say('Saved.')) },
    [1, 5, 10, 30, 60, 240].map((m) => el('option', { value: m, selected: m === ui.settings?.lockMinutes }, m < 60 ? `After ${m} minute${m > 1 ? 's' : ''}` : `After ${m / 60} hour${m > 60 ? 's' : ''}`)),
  )
  const keys = [
    [`${MOD}F`, 'Search'],
    ['↑ ↓', 'Move through the list'],
    [`${MOD}C`, 'Copy the password of the selected item'],
    [`${MOD}⇧C`, 'Copy its username'],
    [`${MOD}E`, 'Edit it'],
    ['N', 'New item'],
    ['Esc', 'Back'],
  ]
  return el(
    'article',
    { class: 'item settings' },
    el('header', { class: 'item-head' }, iconButton('arrow-left', 'Back', () => ((ui.which = 'all'), refresh()), 'icon-btn only-narrow'), el('h2', {}, 'Settings')),
    el('h3', {}, 'Accounts'),
    el(
      'ul',
      { class: 'accounts' },
      ui.accounts.map((a) =>
        el(
          'li',
          {},
          el(
            'button',
            { type: 'button', class: 'nav', onclick: () => ((ui.account = a.key), renderDetail()) },
            icon('user'),
            el('span', {}, el('strong', {}, a.username), el('span', { class: 'muted' }, ` on ${hostOf(a.server)}`), !a.unlocked && el('span', { class: 'muted' }, ' · Locked')),
          ),
          // Filled by renderPlans: only an unlocked account's plan is known.
          el('div', { class: 'plan', 'data-plan': a.key, hidden: true }),
        ),
      ),
    ),
    el('button', { type: 'button', onclick: () => welcome(true) }, icon('plus'), 'Add account'),
    el('h3', {}, 'Agents'),
    el('p', { class: 'note' }, 'Accounts for scripts and AI assistants, the vaults they reach, and what they did there.'),
    el('button', { type: 'button', onclick: () => ((ui.which = 'agents'), refresh()) }, icon('bot'), 'Open Agents'),
    el('h3', {}, 'Security'),
    field(
      'Lock Plaintext',
      lockSel,
      EXTENSION
        ? 'When you haven’t used it for this long, here or from the toolbar button. Locking it here locks the toolbar button too, and the other way round.'
        : 'When you haven’t used it for this long. Reloading or closing the page locks it too.',
    ),
    el('h3', {}, 'Import and export'),
    el('p', { class: 'note' }, 'Bring your items over from 1Password, Bitwarden, KeePass or a browser, or save them as a file another password manager can import.'),
    el('div', { class: 'actions' }, el('button', { type: 'button', onclick: importSheet }, 'Import…'), el('button', { type: 'button', onclick: exportSheet }, 'Export…')),
    el('h3', {}, 'Keyboard'),
    el('dl', { class: 'keys' }, keys.flatMap(([k, d]) => [el('dt', {}, el('kbd', {}, k)), el('dd', {}, d)])),
    el('h3', {}, 'About'),
    el(
      'p',
      { class: 'note' },
      'Plaintext uses post-quantum cryptography: ML-KEM-768 with X25519 to seal vault keys, and ML-DSA-65 with Ed25519 for signatures. Your server keeps the vaults only as ciphertext, so nobody who breaks in can read them or crack your password offline. It still sees usernames, device names, IP addresses, who shares which vault, item counts, sizes and timing.',
    ),
    el(
      'p',
      { class: 'note' },
      EXTENSION
        ? 'This is the same open-source code as Plaintext’s web app, packaged inside the extension, and it runs only in your browser. Copied secrets clear from the clipboard after '
        : 'This web app is the same open-source code on every server, built reproducibly from the Plaintext repository, and it runs only in your browser. Copied secrets clear from the clipboard after ',
      String(CLEAR_S),
      ' seconds.',
    ),
    el('div', { class: 'actions' }, el('button', { type: 'button', onclick: feedback }, icon('message-square'), 'Send feedback…')),
  )
}

/** An account's page (UI.md "Settings"): Add a device, the Emergency Kit, the password, devices, signing out and deleting. */
function accountPage(key) {
  const a = ui.accounts.find((x) => x.key === key)
  if (!a) return (ui.account = null), settingsPage()
  const who = `${a.username} on ${hostOf(a.server)}`
  const parts = []
  if (!a.unlocked) parts.push(el('p', { class: 'note' }, 'This account is locked. Lock Plaintext, then unlock it with this account’s password to change its settings.'))
  else {
    const code = el('div', { class: 'device-code' })
    const showCode = el('button', { type: 'button' }, icon('qr-code'), 'Show the code')
    showCode.onclick = async () => {
      const r = await withSecretKey(a, 'Show the sign-in code', 'Type your password to show the code. It holds your Secret Key.')
      if (!r || !code.isConnected) return
      hideCode?.()
      const hide = el('button', { type: 'button' }, 'Hide it now')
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
      code.replaceChildren(...[qr(deviceCode(r.server, r.username, r.secretKey), 'Sign-in code')].filter(Boolean), el('p', { class: 'note' }, 'It hides itself in a minute.'), hide)
      hide.focus()
    }
    const scanErr = el('p', { class: 'error', role: 'alert' })
    const scanNew = el('button', { type: 'button', class: 'primary' }, icon('scan-line'), 'Scan a code on the new device')
    scanNew.onclick = async () => {
      scanErr.textContent = ''
      const text = await scanCode({ title: 'Scan the new device’s code', note: 'On the new device, choose Sign in, then Show a code to scan.', placeholder: 'plaintext:pair:…', ok: isPairingCode, none: 'There’s no code from a new device in that picture. Try a sharper one, or paste the code.' })
      if (text == null || !scanNew.isConnected) return
      if (!isPairingCode(text)) return (scanErr.textContent = 'That isn’t a code from a new device. On the new device, choose Sign in, then Show a code to scan.')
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
        `Sign in ${who.device} as ${a.username}?`,
        `Only do this for a code on a screen in front of you. Someone who shows you a code, on a call say, is trying to get into your account. That device gets your username and Secret Key, and still needs your password.${who.ip ? ` It asked from ${who.ip}.` : ''}`,
        // The scanned code dropped meanwhile, or the server refused it (expired, used): no password helps, so the
        // sheet closes and says why under the button.
        (password) => ask('answerPairing', { key: a.key, password }).then(() => true, (x) => {
          if (x?.name !== 'expired' && x?.name !== 'refused') throw x
          if (scanNew.isConnected) scanErr.textContent = explain(x)
          return false
        }),
        'Sign it in',
      )
      if (done) toast(`${who.device} is signing in: type your password there.`)
      else ask('forgetPairing').catch(() => {})
    }
    const devices = el('div', { class: 'devices' })
    drawSessions(devices, a)
    const signinKeys = el('div', { class: 'signin-keys' })
    drawSigninKeys(signinKeys, a)
    const mine = el('div', {}, el('p', { class: 'note' }, 'Looking it up…'))
    const people = el('div', { class: 'people-box' })
    const team = el('div', { class: 'team-box' })
    drawTeam(team, a)
    parts.push(
      el('h3', {}, 'Add a device'),
      el('p', { class: 'note' }, 'On the new device, choose Sign in, then Show a code to scan, and scan it here.'),
      scanNew,
      scanErr,
      el('p', { class: 'note' }, 'Or show this device’s code for the new one to scan: choose Scan a sign-in code there. This code holds your Secret Key, so only show it to your own devices.'),
      showCode,
      code,
      el('h3', {}, 'Emergency Kit and password'),
      ui.changed === key && el('p', { class: 'warn' }, 'Your password changed. If your Account vault has a login for this Plaintext account, update its password there too.'),
      el(
        'div',
        { class: 'actions' },
        el('button', { type: 'button', onclick: async () => {
          const r = await withSecretKey(a, 'Emergency Kit', 'Type your password to see your Emergency Kit.')
          if (r) kitDialog(r)
        } }, icon('file-text'), 'Emergency Kit'),
        el('button', { type: 'button', onclick: () => changePassword(a) }, icon('key-round'), 'Change password'),
      ),
      ...(KEYS ? [el('h3', {}, 'Unlock with a passkey or security key'), unlockKeys(a)] : []),
      el('h3', {}, 'Security keys for signing in'),
      signinKeys,
      el('h3', {}, 'Devices'),
      devices,
      team,
      el('h3', {}, 'Your fingerprint'),
      mine,
      people,
    )
    drawPeople(mine, people, a)
  }
  return el(
    'article',
    { class: 'item settings' },
    el('header', { class: 'item-head' }, iconButton('arrow-left', 'Back to Settings', () => ((ui.account = null), renderDetail())), el('div', {}, el('h2', {}, a.username), el('p', { class: 'muted' }, `on ${hostOf(a.server)}`))),
    parts,
    el('h3', {}, 'Sign out'),
    el(
      'div',
      { class: 'actions' },
      el(
        'button',
        {
          type: 'button',
          class: 'danger',
          onclick: async () => {
            if (!confirm(`Sign out of ${who} in this browser? Changes that haven’t synced yet are lost. You’ll need your Emergency Kit to sign in again.`)) return
            ui.account = null
            forgetPasskeys(await ask('remove', { key: a.key }))
            route()
          },
        },
        icon('log-out'),
        'Sign out of this account',
      ),
      a.unlocked && el('button', { type: 'button', class: 'danger', onclick: () => deleteAccount(a) }, icon('user-x'), 'Delete account'),
    ),
  )
}

/** The account's password, before something that shows its Secret Key: `{secretKey, server, username}`, or null. */
const withSecretKey = (a, title, why) => withPassword(a, title, why, (password) => ask('secretKey', { key: a.key, password }))

/** Ask for the account's password and run `act` with it: what it gives, or null if the sheet was closed.
 *  A refusal shows in the sheet, which stays for another try. */
function withPassword(a, title, why, act, label = 'Continue') {
  return new Promise((resolve) => {
    const pw = passwordField({ autocomplete: 'current-password' })
    const err = el('p', { class: 'error', role: 'alert' })
    const go = el('button', { class: 'primary', type: 'submit' }, label)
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
      field(`Password for ${a.username}`, pw.box),
      err,
      el('div', { class: 'actions' }, go, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Cancel')),
    )
    const d = sheet(title, form)
    d.addEventListener('close', () => done || resolve(null))
    pw.input.focus()
  })
}

/** The Emergency Kit again (UI.md "Settings"): save as PDF, print, or copy as text. */
function kitDialog(r) {
  const d = sheet(
    'Emergency Kit',
    el('p', { class: 'note' }, 'Your Secret Key and your password together open your account, and nobody can recover them for you. Keep this kit somewhere safe outside Plaintext.'),
    kitSheet(r),
    el(
      'div',
      { class: 'actions' },
      el('button', { type: 'button', onclick: () => window.print() }, icon('printer'), 'Print or save as PDF'),
      // Never cleared later, as at signup: it's meant to be pasted somewhere safe.
      el('button', { type: 'button', onclick: () => copyToKeep(kitText(r)).then(() => say('Copied. Paste it somewhere safe outside Plaintext.'), () => say('Couldn’t copy. Select the text and copy it yourself.')) }, icon('copy'), 'Copy as text'),
      el('button', { type: 'button', onclick: () => largeType(r.secretKey) }, icon('keyboard'), 'Large type'),
      el('button', { class: 'primary', type: 'button', onclick: () => d.close() }, 'Done'),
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
            msg.textContent = kind === 'passkey' ? `Use ${PLATFORM.how ?? PLATFORM.name} when your browser asks. It asks twice.` : 'Type your security key’s PIN and touch it when your browser asks. It asks twice.'
            got = await makeKey(await ask('keyAdding', { key: a.key, name: name.value, kind }), kind)
            keptKeys.add(drop)
          }
          msg.textContent = 'Adding…'
          await ask('addKey', { key: a.key, name: name.value, kind, password: pw.input.value, ...got })
          // In use now: a redraw, or a lock, must not forget it.
          got = null
          keptKeys.delete(drop)
          say(`${name.value.trim()} unlocks ${a.username} in this browser now.`)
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
    field('Name for this key', name),
    field(`Password for ${a.username}`, pw.box),
    el('div', { class: 'actions' }, go, el('button', { type: 'button', onclick: () => (drop(), (form.hidden = true)) }, 'Cancel')),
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
    go.textContent = k === 'passkey' ? `Add ${PLATFORM.name}` : 'Add key'
    intro.textContent =
      k === 'passkey'
        ? `Your browser can save a passkey that unlocks ${a.username} here instead of your Plaintext password${PLATFORM.how ? `, with ${PLATFORM.how}` : ''}. It may sync to your other devices through your ${PLATFORM.sync}. Your Plaintext password still works, and it’s needed to sign in anywhere else.`
        : `Your security key can unlock ${a.username} here instead of the password, with its PIN and a touch. Your password still works, and it’s needed to sign in anywhere else.`
    form.hidden = false
    name.focus()
  }
  // Offered only where the browser has an authenticator of the computer's own.
  const addPasskey = el('button', { type: 'button', hidden: true, onclick: () => open('passkey') }, icon('key-round'), `Add ${PLATFORM.name}`)
  platformAuthenticator().then((ok) => (addPasskey.hidden = !ok))
  const remove = async (k, btn) => {
    const locks = k.now ? `, and since ${a.username} is unlocked with it, removing it locks ${a.username} now` : ''
    if (!confirm(`Remove ${k.name}? It won’t unlock ${a.username} in this browser any more${locks}.`)) return
    busy(btn, true)
    try {
      const gone = await ask('removeKey', { key: a.key, name: k.name })
      if (gone?.kind === 'passkey') forgetPasskey(gone.rpId, gone.cred)
      say(`Removed ${k.name}.`)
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
    !a.keys.length && el('p', { class: 'note' }, `A passkey or a security key can unlock ${a.username} in this browser instead of the password. ${EXTENSION ? 'It works only in this browser’s extension.' : `It works only here, on ${KEY_RP}.`}`),
    a.keys.length > 0 &&
      el(
        'ul',
        { class: 'accounts' },
        a.keys.map((k) =>
          el(
            'li',
            {},
            el('span', { class: 'device' }, icon('key-round'), el('span', {}, el('strong', {}, k.name), el('span', { class: 'note' }, `${cap(noun([k.kind]))} · added ${new Date(k.added).toLocaleDateString()}${k.now ? ' · unlocked with it now' : ''}`))),
            el('button', { type: 'button', class: 'danger', 'aria-label': `Remove ${noun([k.kind])} ${k.name}`, onclick: (e) => remove(k, e.currentTarget) }, 'Remove'),
          ),
        ),
      ),
    el('div', { class: 'actions' }, addPasskey, el('button', { type: 'button', onclick: () => open('key') }, icon('key-round'), 'Add a security key')),
    form,
    msg,
  )
}

/** The account's security keys for signing in (DESIGN "Signing in with a security key"), its recovery
 *  codes and whether it refuses the approval page. Every change is signed with the password. */
async function drawSigninKeys(box, a) {
  box.replaceChildren(el('p', { class: 'note' }, 'Looking up your security keys…'))
  let k
  try {
    k = await ask('signinKeys', { key: a.key })
  } catch (x) {
    return box.isConnected && box.replaceChildren(el('p', { class: 'note' }, explain(x)), el('button', { type: 'button', onclick: () => drawSigninKeys(box, a) }, 'Try again'))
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
  const add = here && el('button', { type: 'button', 'aria-label': 'Add a security key for signing in', onclick: () => addSigninKey(a, k.keys, redraw) }, icon('key-round'), 'Add a security key')
  const last = k.keys.length === 1 ? ' It’s the last one, so signing in won’t need a key any more, and the recovery codes stop working.' : ''
  const direct = el('input', {
    type: 'checkbox',
    checked: k.direct_only,
    onchange: () => {
      const on = direct.checked
      direct.checked = !on // until the server has it
      change(on ? 'Refuse the approval page' : 'Allow the approval page', `Type your password to ${on ? 'refuse' : 'allow'} sign-ins approved on ${hostOf(a.server)}’s page.`, { do: 'direct_only', on }, on ? 'Sign-ins approved on the server’s page are refused now.' : 'Sign-ins can be approved on the server’s page again.')
    },
  })
  const parts = [
    el('p', { class: 'note' }, k.keys.length ? 'Signing in on a new device needs one of these keys, besides the password and Secret Key.' : 'Signing in on a new device needs only the password and Secret Key. With a security key added, it needs the key too.'),
    k.keys.length > 0 &&
      el(
        'ul',
        { class: 'accounts' },
        k.keys.map((s) =>
          el(
            'li',
            {},
            el('span', { class: 'device' }, icon('key-round'), el('span', {}, el('strong', {}, s.name), el('span', { class: 'note' }, `For ${s.rp_id} · added ${new Date(s.added * 1000).toLocaleDateString()}`))),
            el('button', { type: 'button', class: 'danger', 'aria-label': `Remove sign-in key ${s.name}`, onclick: () => change(`Remove ${s.name}`, `Type your password to remove ${s.name}.${last}`, { do: 'remove', id: s.id }, `Removed ${s.name}.`) }, 'Remove'),
          ),
        ),
      ),
    add || el('p', { class: 'note' }, 'Add one with the Plaintext CLI: plaintext signin-key add NAME.'),
    k.keys.length > 0 && [
      el('p', { class: 'note' }, `${k.codes_left} recovery code${k.codes_left === 1 ? '' : 's'} left. Each one signs in once in place of a key.`),
      el('div', { class: 'actions' }, el('button', { type: 'button', onclick: () => change('New recovery codes', 'Type your password to make new recovery codes. The ones you have now stop working.', { do: 'codes' }, '') }, 'New recovery codes')),
      el('label', { class: 'check' }, direct, 'Refuse sign-ins approved on the server’s page'),
      el('p', { class: 'note' }, 'Then only a key asked by the device signing in, or a recovery code, finishes a sign-in, so nobody can trick you into approving theirs. An iPad away from Plaintext Cloud, and this web app away from your server’s own address, can then sign in only with a recovery code.'),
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
  const go = el('button', { class: 'primary', type: 'submit' }, 'Add key')
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        err.textContent = ''
        if (!name.value.trim()) return (err.textContent = 'Give the key a name.')
        busy(go, true)
        d.hold(true)
        try {
          const req = await ask('signinKeyChallenge', { key: a.key, password: pw.input.value })
          msg.textContent = 'Touch your security key when your browser asks. It asks twice.'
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
          msg.textContent = 'Adding…'
          const r = await ask('changeSigninKeys', { key: a.key, password: pw.input.value, ts: ch.ts, action: { do: 'add', name: name.value.trim(), rp_id: ch.rpId, registration: b64(c.response.getAuthenticatorData()), proof } })
          // Locked meanwhile: nothing shows over the unlock page (new codes can be made again).
          if (!detail) return
          d.hold(false)
          d.close()
          if (r.codes.length) recoveryCodes(r.codes)
          else say(`Added ${name.value.trim()}.`)
          done()
        } catch (x) {
          msg.textContent = ''
          err.textContent = x?.name === 'NotAllowedError' ? 'Your security key didn’t answer, or the request was cancelled. Try again.' : x?.name === 'InvalidStateError' ? 'This security key is already added.' : explain(x)
        } finally {
          d.hold(false)
          busy(go, false)
        }
      },
    },
    el('p', { class: 'note' }, `Signing in to ${a.username} on a new device will need this key or another one you add, besides the password and Secret Key.`),
    field('Name for this key', name),
    field(`Password for ${a.username}`, pw.box),
    msg,
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Cancel')),
  )
  const d = sheet('Add a security key for signing in', form)
  name.focus()
}

/** New recovery codes, shown this once. */
function recoveryCodes(codes) {
  const d = sheet(
    'Recovery codes',
    el('p', { class: 'note' }, 'Each code signs in once in place of your security key. Keep them somewhere safe outside Plaintext: they’re shown only now.'),
    el('ul', { class: 'codes mono' }, codes.map((c) => el('li', {}, c))),
    el(
      'div',
      { class: 'actions' },
      // Never cleared later, as the Emergency Kit: they're meant to be pasted somewhere safe.
      el('button', { type: 'button', onclick: () => copyToKeep(codes.join('\n')).then(() => say('Copied. Paste them somewhere safe outside Plaintext.'), () => say('Couldn’t copy. Select the codes and copy them yourself.')) }, icon('copy'), 'Copy'),
      el('button', { class: 'primary', type: 'button', onclick: () => d.close() }, 'Done'),
    ),
  )
}

/** Your fingerprint, and People (UI.md "Settings"): admins see everyone, with Disable, and invite; on open
 *  servers everyone can invite. */
async function drawPeople(mine, box, a) {
  let me, info
  try {
    ;[me, info] = await Promise.all([ask('me', { key: a.key }), ask('info', { server: a.server }).catch(() => ({}))])
  } catch (x) {
    return mine.isConnected && mine.replaceChildren(el('p', { class: 'note' }, explain(x)))
  }
  if (!mine.isConnected) return
  mine.replaceChildren(
    fingerprint(me.fingerprint),
    el('div', { class: 'verify-code' }, qr(me.code, 'Your verification code')),
    el('p', { class: 'note' }, 'People who verify you compare this with what their Plaintext shows for you, or scan this code from their Verify screen.'),
  )
  if (!me.admin && !info.open) return
  const inviteBtn = el('button', { type: 'button' }, icon('user-plus'), 'Invite someone')
  const shown = el('div', { class: 'device-code' })
  inviteBtn.onclick = async () => {
    busy(inviteBtn, true)
    try {
      const link = await ask('invite', { key: a.key })
      if (!shown.isConnected) return
      fill(
        shown,
        qr(link, 'Invite code'),
        el('code', { class: 'invite mono' }, link),
        el('div', { class: 'actions' }, el('button', { type: 'button', class: 'primary', onclick: () => copy(link) }, icon('copy'), 'Copy invite'), navigator.share && el('button', { type: 'button', onclick: () => navigator.share({ text: link }).catch(() => {}) }, icon('share-2'), 'Share invite')),
      )
    } catch (x) {
      say(explain(x))
    } finally {
      busy(inviteBtn, false)
    }
  }
  const list = el('ul', { class: 'accounts' })
  fill(box, el('h3', {}, 'People'), inviteBtn, shown, el('p', { class: 'note' }, 'An invite works once. It carries your fingerprint, so the person you invite and you are verified to each other.'), me.admin && list)
  if (!me.admin) return
  const draw = async () => {
    let ps
    try {
      ps = await ask('people', { key: a.key })
    } catch (x) {
      return list.replaceChildren(el('li', {}, el('p', { class: 'note' }, explain(x))))
    }
    if (!list.isConnected) return
    list.replaceChildren(
      ...ps
        .filter((p) => p.username !== me.username)
        .map((p) => {
          const off = !p.disabled && el('button', { type: 'button', class: 'danger', 'aria-label': `Disable ${p.username}` }, 'Disable')
          if (off)
            off.onclick = async () => {
              if (!confirm(`Disable ${p.username}? They can’t sign in or sync any more, on any device. Plaintext can’t undo this.`)) return
              busy(off, true)
              try {
                await ask('disableUser', { key: a.key, username: p.username })
                say(`Disabled ${p.username}.`)
                draw()
              } catch (x) {
                say(explain(x))
                busy(off, false)
              }
            }
          const about = [p.agent && `agent of ${p.owner}`, p.admin && 'admin', p.disabled && 'disabled'].filter(Boolean).join(' · ')
          return el('li', {}, el('span', { class: 'person' }, icon(p.agent ? 'key-round' : 'user'), el('span', {}, el('strong', {}, p.username), about && el('span', { class: 'note' }, cap(about)))), p.verified && verifiedBadge(), off)
        }),
    )
  }
  draw()
}

// ---------- Teams (UI.md "Team") ----------

/** `dayOf`, for a day a server sent that may be past what JavaScript holds. */
const dayOr = (s) => dayOf(s) ?? 'a day this browser can’t show'
const paidText = (t) => (t.until == null ? 'not paid for yet' : t.paid ? `paid until ${dayOr(t.until)}` : `its payment ran out on ${dayOr(t.until)}`)
const LEAVING = 'They keep the team’s cover for as long as they were in it, up to 30 days, then their own plan applies. Their items stay theirs.'

/** *Manage subscription* (Stripe's portal), for whoever bought the team's subscription, owner or not. */
function manageLink(t) {
  try {
    return t.manage && el('p', {}, el('a', { href: t.manage, target: '_blank', rel: 'noopener noreferrer' }, `Manage subscription at ${new URL(t.manage).host}`, icon('external-link')))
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
    el('div', { class: 'actions' }, ok, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Cancel')),
  )
  const d = sheet(title, form, ...after)
  return d
}

/** Account → Team: the owner's members, seats, invites and payment; a member's team and Leave; an invitee's
 *  Join and Decline. Nothing on a server without teams. Paying always shows here: the web app sells outside any store. */
async function drawTeam(box, a) {
  let v
  try {
    v = await ask('team', { key: a.key })
  } catch (x) {
    return box.isConnected && fill(box, el('h3', {}, 'Team'), el('p', { class: 'note' }, explain(x)), el('button', { type: 'button', onclick: () => drawTeam(box, a) }, 'Try again'))
  }
  if (!box.isConnected) return
  if (!v) return box.replaceChildren()
  const redraw = () => box.isConnected && drawTeam(box, a)
  const run = async (b, action, arg, done) => {
    busy(b, true)
    try {
      await ask('teamDo', { key: a.key, action, arg })
      if (done) say(done)
      redraw()
      return true
    } catch (x) {
      say(explain(x))
      busy(b, false)
    }
  }
  const btn = (label, ico, onclick, cls) => el('button', { type: 'button', class: cls, onclick: (e) => onclick(e.currentTarget) }, ico && icon(ico), label)
  const invites = v.invites.map((i) =>
    el(
      'div',
      { class: 'team-invite' },
      el('p', {}, `${i.owner}’s team `, el('strong', {}, i.name), ' invites you.'),
      el(
        'div',
        { class: 'actions' },
        btn('Join', 'users', async (b) => {
          if (!confirm(`Join ${i.owner}’s team ${i.name}? It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it.`)) return
          if (await run(b, 'join', i.team, `You’re in ${i.owner}’s team ${i.name} now.`)) syncNow()
        }, 'primary'),
        btn('Decline', null, (b) => run(b, 'decline', i.team, `Declined ${i.owner}’s team ${i.name}.`)),
      ),
    ),
  )
  const t = v.team
  if (!t) {
    return fill(
      box,
      el('h3', {}, 'Team'),
      invites,
      !invites.length && el('p', { class: 'note' }, 'Pay for your family or team: one person pays for everyone’s plan, and nobody can see anyone else’s items.'),
      !invites.length && btn('Make a team', 'users', () => newTeam(a, redraw)),
    )
  }
  if (!t.is_owner) {
    return fill(
      box,
      el('h3', {}, 'Team'),
      invites,
      el('p', {}, `You’re in ${t.owner}’s team `, el('strong', {}, t.name), `, ${paidText(t)}.`),
      // A former owner whose card still pays for it (a handover) manages that subscription, and leaving cancels it.
      manageLink(t),
      btn('Leave team', 'log-out', async (b) => {
        const paying = t.bought ? ' Your subscription for it is cancelled, so it runs out unless its owner subscribes.' : ''
        if (!confirm(`Leave ${t.owner}’s team ${t.name}? It keeps paying for your plan for as long as you were in it, up to 30 days, then your own plan applies. Your items stay yours.${paying}`)) return
        run(b, 'leave', '', `You’ve left ${t.name}.`)
      }, 'danger'),
    )
  }
  const others = t.members.filter((m) => !m.is_me)
  const seats = `${t.seats} seat${t.seats === 1 ? '' : 's'} paid for${t.asked !== t.seats ? ` (${t.asked} asked for)` : ''}`
  const member = (m) => {
    const seen = m.last_active ? `last signed in ${dayOr(m.last_active)}` : 'never signed in'
    const about = [m.is_me ? 'you, the owner' : `joined ${dayOr(m.joined)}`, !m.is_me && seen, !m.covered && 'No seat'].filter(Boolean).join(' · ')
    return el(
      'li',
      {},
      el('span', { class: 'person' }, icon('user'), el('span', {}, el('strong', {}, m.username), el('span', { class: 'note' }, cap(about)))),
      m.verified ? verifiedBadge() : el('button', { type: 'button', class: 'warn', 'aria-label': `Verify ${m.username}`, onclick: () => verifySheet(a.key, m.username, redraw) }, 'Verify'),
      !m.is_me && el('button', { type: 'button', class: 'danger', 'aria-label': `Remove ${m.username}`, onclick: () => removeFromTeam(a, m.username, redraw) }, 'Remove'),
    )
  }
  const invited = (u) =>
    el('li', {}, el('span', { class: 'person' }, icon('user'), el('span', {}, el('strong', {}, u), el('span', { class: 'note' }, 'Invited'))), btn('Cancel invite', null, (b) => run(b, 'uninvite', u, `${u} isn’t invited any more.`)))
  let pay = null
  try {
    if (t.checkout) pay = el('a', { href: t.checkout, target: '_blank', rel: 'noopener noreferrer' }, `Pay for ${t.asked} seat${t.asked === 1 ? '' : 's'} at ${new URL(t.checkout).host}`, icon('external-link'))
  } catch {}
  fill(
    box,
    el('h3', {}, 'Team'),
    invites,
    el('p', {}, el('strong', {}, t.name), `: ${seats}, ${paidText(t)}.`),
    pay && el('p', {}, pay),
    t.until == null && el('p', { class: 'note' }, 'Once it’s paid for, invite the people it pays for.'),
    manageLink(t),
    el('ul', { class: 'accounts team-members' }, t.members.map(member), t.invited.map(invited)),
    el(
      'div',
      { class: 'actions' },
      btn('Invite', 'user-plus', () => teamInvite(a, redraw), 'primary'),
      btn('Team vault', 'folder-plus', () => teamVault(a)),
      btn('Seats', 'credit-card', () => teamSeats(a, t, redraw)),
      others.length > 0 && btn('Hand over', 'users', () => teamOwner(a, t, others, redraw)),
      btn('Delete team', 'trash-2', async (b) => {
        if (!confirm(`Delete ${t.name}? Its subscription is cancelled, and everyone in it keeps its cover for as long as they were in it, up to 30 days. Nobody’s items or vaults change.`)) return
        run(b, 'delete', '', `${t.name} is deleted.`)
      }, 'danger'),
    ),
  )
}

/** Make a team: its name and how many people it pays for, the owner included. */
function newTeam(a, done) {
  const name = input({ required: true, maxlength: 64 })
  const seats = input({ type: 'number', min: 1, max: 100000, value: 2, required: true, inputmode: 'numeric' })
  formSheet(
    'Make a team',
    [
      el('p', { class: 'note' }, 'For your family or team. You pay for everyone’s plan, and nobody can see anyone else’s items.'),
      field('Name', name),
      field('People', seats, 'You count as one. On Plaintext Cloud each costs $0.99 a month or $3.49 a year.'),
    ],
    'Make team',
    async () => {
      await ask('teamDo', { key: a.key, action: 'create', arg: JSON.stringify({ name: name.value.trim(), seats: +seats.value }) })
      done()
    },
  )
  name.focus()
}

/** Invite someone to the team by username, or make an invite link that brings whoever signs up with it in. */
function teamInvite(a, done) {
  const name = input({ required: true, maxlength: 64, autocapitalize: 'none' })
  const shown = el('div', { class: 'device-code' })
  const linkBtn = el('button', { type: 'button' }, icon('link'), 'Make an invite link instead')
  linkBtn.onclick = async () => {
    busy(linkBtn, true)
    try {
      const link = await ask('teamDo', { key: a.key, action: 'invite_link' })
      if (!shown.isConnected) return
      fill(
        shown,
        qr(link, 'Invite code'),
        el('code', { class: 'invite mono' }, link),
        el('div', { class: 'actions' }, el('button', { type: 'button', class: 'primary', onclick: () => copy(link) }, icon('copy'), 'Copy invite'), navigator.share && el('button', { type: 'button', onclick: () => navigator.share({ text: link }).catch(() => {}) }, icon('share-2'), 'Share invite')),
        el('p', { class: 'note' }, 'It works once, for 7 days, for someone new to Plaintext: signing up with it invites them to your team, and verifies the two of you to each other.'),
      )
    } catch (x) {
      say(explain(x))
    } finally {
      busy(linkBtn, false)
    }
  }
  formSheet(
    'Invite to your team',
    [field('Username', name, 'They join from Team in their own Plaintext.')],
    'Invite',
    async () => {
      const u = name.value.trim().toLowerCase()
      await ask('teamDo', { key: a.key, action: 'invite', arg: u })
      say(`Invited ${u}.`)
      done()
    },
    linkBtn,
    shown,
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
  const vaults = ids.map((id) => ({ id, name: vaultOf(a.key, id)?.name || 'Unnamed vault' }))
  let removed = false
  const also = el('input', { type: 'checkbox', checked: true })
  const names = el('span', {}, vaults.map((v) => v.name).join(', '))
  formSheet(
    `Remove ${username}?`,
    [el('p', {}, LEAVING), vaults.length > 0 && el('label', { class: 'check' }, also, ' Also remove them from ', names, ' (each gets a new key)')],
    'Remove',
    async () => {
      if (!removed) {
        // Out already (they left, or another device removed them): the vaults are what's left.
        await ask('teamDo', { key: a.key, action: 'remove', arg: username }).catch((x) => {
          if (!/aren.t in the team/.test(x?.message)) throw x
        })
        removed = true
        done()
      }
      if (!also.checked || !vaults.length) return say(`${username} is out of your team.`)
      try {
        while (vaults.length) {
          await ask('revoke', { key: a.key, vault: vaults[0].id, username })
          vaults.shift()
          names.textContent = vaults.map((v) => v.name).join(', ')
        }
      } catch (x) {
        throw new Error(`${username} is out of your team, but still in ${names.textContent}: ${explain(x)}`)
      } finally {
        renderSide()
      }
      say(`${username} is out of your team and its vaults.`)
    },
  )
}

/** A vault for the team: made, then its Share sheet, to add members with a role. */
function teamVault(a) {
  nameSheet('New team vault', '', 'Create', async (name) => {
    const id = await ask('createVault', { key: a.key, name })
    ui.vaults = await ask('vaults')
    renderSide()
    shareSheet(a.key, id)
  })
}

/** How many people the team pays for. Once it pays, Stripe charges or credits the difference at once. */
function teamSeats(a, t, done) {
  const seats = input({ type: 'number', min: Math.max(1, t.members.length), max: 100000, value: Math.max(t.asked, t.seats), required: true, inputmode: 'numeric' })
  formSheet(
    'Seats',
    [field('People', seats, t.paid && t.bought ? 'Your card is charged or credited the difference right away. Remove someone first to go below the people in it.' : 'What paying for the team buys. Remove someone first to go below the people in it.')],
    'Save',
    async () => {
      await ask('teamDo', { key: a.key, action: 'seats', arg: String(+seats.value) })
      done()
    },
  )
  seats.select()
}

/** Hand the team to another member. */
function teamOwner(a, t, others, done) {
  const pick = el('select', {}, others.map((m) => el('option', { value: m.username }, m.username)))
  formSheet(
    'Hand over the team',
    [field('New owner', pick, `They manage it from then on.${t.bought ? ' Its subscription keeps billing your card until they subscribe themselves, and it’s cancelled then.' : ''}`)],
    'Hand over',
    async () => {
      await ask('teamDo', { key: a.key, action: 'owner', arg: pick.value })
      say(`${pick.value} owns the team now.`)
      done()
    },
  )
}

/** This account's devices, each but this browser with Sign out. */
async function drawSessions(box, a) {
  box.replaceChildren(el('p', { class: 'note' }, 'Looking up your devices…'))
  let list
  try {
    list = await ask('sessions', { key: a.key })
  } catch (x) {
    return box.isConnected && box.replaceChildren(el('p', { class: 'note' }, explain(x)), el('button', { type: 'button', onclick: () => drawSessions(box, a) }, 'Try again'))
  }
  if (!box.isConnected) return
  const out = (s, b) => {
    busy(b, true)
    ask('endSession', { key: a.key, id: s.id }).then(
      () => (drawSessions(box, a), say(`Signed out ${s.device}.`)),
      (x) => (busy(b, false), say(explain(x))),
    )
  }
  box.replaceChildren(
    el(
      'ul',
      { class: 'accounts' },
      list.map((s) => {
        const b = !s.current && el('button', { type: 'button', class: 'danger', 'aria-label': `Sign out ${s.device}`, onclick: () => out(s, b) }, 'Sign out')
        const note = s.current ? 'This browser' : s.key ? `${s.key} unlocks this browser with it` : `Since ${date(s.created * 1000)}`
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
  const go = el('button', { class: 'primary', type: 'submit' }, 'Change password')
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        err.textContent = ''
        if (strength(pw.input.value) < 50) return (err.textContent = 'That password is too easy to guess. Make it longer, or let the wand suggest one.')
        busy(go, true)
        d.hold(true)
        try {
          await ask('changePassword', { key: a.key, old: old.input.value, password: pw.input.value })
          d.hold(false)
          d.close()
          ui.changed = a.key
          renderDetail()
          say('Password changed. Your other devices sign in again with it.')
        } catch (x) {
          err.textContent = explain(x)
        } finally {
          d.hold(false)
          busy(go, false)
        }
      },
    },
    el('p', { class: 'muted' }, `${a.username} on ${hostOf(a.server)}`),
    field('Current password', old.box),
    field('New password', pw.box),
    el('p', { class: 'note' }, 'Your other devices sign in again with the new password. Your Secret Key stays the same.'),
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Cancel')),
  )
  const d = sheet('Change password', form)
  old.input.focus()
}

/** Delete the account for good, with its password and its username typed out, as the CLI asks. */
function deleteAccount(a) {
  const who = `${a.username} on ${hostOf(a.server)}`
  const pw = passwordField({ autocomplete: 'current-password' })
  const name = input({ autocapitalize: 'none' })
  const more = el('div')
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary danger-fill', type: 'submit' }, 'Delete account')
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        err.textContent = ''
        if (name.value.trim() !== a.username) return (err.textContent = `Type ${a.username} to confirm.`)
        busy(go, true)
        d.hold(true)
        try {
          forgetPasskeys(await ask('deleteAccount', { key: a.key, password: pw.input.value, username: name.value }))
          d.hold(false)
          d.close()
          ui.account = null
          say(`Deleted ${who}.`)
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
    el('p', {}, `This deletes ${who} for good, with its agents, inbox and share links, and every vault nobody else uses. Vaults you share stay with the other members. Nobody can undo this or recover the data.`),
    more,
    field('Password', pw.box),
    field(`Type ${a.username} to confirm`, name),
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Cancel')),
  )
  const d = sheet('Delete account', form)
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
                ? `Its plan ends with it, but its ${c.billed === 'play' ? 'Google Play' : 'App Store'} subscription doesn’t: cancel it first under Manage subscription, or it keeps renewing.`
                : 'Its plan ends with it, and a subscription is cancelled right away. On Plaintext Cloud, the paid time it had left is refunded if you write to support@borodutch.com from the email address you paid with.',
            ),
          c.limited && el('p', { class: 'note' }, 'A shared vault that counts against your storage is deleted for everyone if none of the others has room for it, unless you created it, still own it and this browser can open it: then your account can’t be deleted until one of them has room or you remove them.'),
        ].filter(Boolean),
      ),
    () => {},
  )
}

/** Each account's plan under Settings (UI.md "Plan"), as of its last sync. Accounts without one show nothing about plans. */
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
  return isNaN(d) ? null : d.toLocaleDateString(undefined, { dateStyle: 'medium' })
}

/** "Trial, until Dec 29, 2026" or "Personal, ended Dec 29, 2026", a trial's days left, the read-only
 *  note once it has lapsed, where to pay: only ever a Stripe page (the core drops any other), and where
 *  to manage the subscription: Stripe's portal or a store's page. */
function planLines(p) {
  const name = p.name.charAt(0).toUpperCase() + p.name.slice(1)
  // A date past what JavaScript holds (any server can send one) shows as no end at all.
  const end = p.until == null ? null : new Date(p.until * 1000)
  const day = end && dayOf(p.until)
  // Calendar days to the day shown, so the two agree.
  const midnight = (d) => new Date(d.getFullYear(), d.getMonth(), d.getDate())
  const days = day ? Math.round((midnight(end) - midnight(new Date())) / 86_400_000) : -1 // -1: no end to count to
  const left = p.name === 'trial' && !p.lapsed && days >= 0 ? (days ? ` · ${days} day${days > 1 ? 's' : ''} left` : ' · ends today') : ''
  let pay = null
  let manage = null
  try {
    if (p.checkout) pay = el('a', { href: p.checkout, target: '_blank', rel: 'noopener noreferrer' }, `Subscribe at ${new URL(p.checkout).host}`, icon('external-link'))
    if (p.manage) manage = el('a', { href: p.manage, target: '_blank', rel: 'noopener noreferrer' }, `Manage subscription at ${new URL(p.manage).host}`, icon('external-link'))
  } catch {}
  return [
    el('p', {}, el('span', { class: 'muted' }, 'Plan: '), day ? `${name}, ${p.lapsed ? 'ended' : 'until'} ${day}` : name, el('span', { class: 'muted' }, left)),
    p.lapsed &&
      el(
        'p',
        { class: 'note' },
        'This account is read-only until its plan is renewed. You can still read and export items and delete them for good, and new changes wait in this browser until then. If it stays read-only for 12 months with no sign-in, it may be deleted, along with the vaults nobody else uses.',
      ),
    pay && el('p', {}, pay),
    manage && el('p', {}, manage),
  ].filter(Boolean)
}

// ---------- Agents and the audit log (UI.md "Agents") ----------

/** A role mid-sentence ("Backups: can edit"). */
const ACCESS = { reader: 'can view', writer: 'can edit', owner: 'owner' }
const NO_SHAREABLE = 'Make another vault to share first, with New vault in the sidebar: the one made when you signed up can’t be shared, since it holds the login for your Plaintext account.'

/** Every unlocked account's agents, with their access, last activity and an off switch; New agent; and a vault's activity. */
function agentsPage() {
  const several = ui.accounts.length > 1
  const activity = el('div', {}, el('p', { class: 'note' }, 'Looking up your vaults…'))
  // The vaults as the client knows them now: the sidebar's copy may be from before a sync.
  ask('vaults')
    .catch(() => ui.vaults ?? [])
    .then((list) => {
      if (!activity.isConnected) return
      const owned = list.flatMap((a) => a.vaults.filter((v) => v.role === 'owner').map((v) => ({ ...v, key: a.key, label: several ? `${v.name} (${a.username} on ${hostOf(a.server)})` : v.name })))
      const timeline = el('div', { class: 'timeline-box' })
      // First a vault others (or agents) may use: not the one made at signup, nor the Account vault (never shared).
      const first = Math.max(0, owned.findIndex((v) => !v.default && !v.account))
      const pick = el(
        'select',
        { onchange: () => drawAudit(timeline, owned[pick.selectedIndex]) },
        owned.map((v, i) => el('option', { selected: i === first }, v.label || 'Unnamed vault')),
      )
      if (owned.length) drawAudit(timeline, owned[first])
      activity.replaceChildren(
        ...(owned.length
          ? [el('p', { class: 'note' }, 'What each member and agent did in a vault you own, newest first, as the server logs it: reads by agents, changes by everyone.'), field('Vault', pick), timeline]
          : [el('p', { class: 'note' }, 'Only a vault’s owners see its activity, and you don’t own a vault here.')]),
      )
    })
  return el(
    'article',
    { class: 'item settings agents' },
    el('header', { class: 'item-head' }, iconButton('arrow-left', 'Back', () => ((ui.which = 'all'), refresh()), 'icon-btn only-narrow'), el('h2', {}, 'Agents')),
    el('p', { class: 'note' }, 'An agent is an account for a script or an AI assistant. It reaches only the vaults you give it, until its access expires or you turn it off.'),
    ui.accounts.map((a) => {
      const box = el('div', { class: 'agents-box' })
      if (a.unlocked) drawAgents(box, a)
      else box.append(el('p', { class: 'note' }, 'This account is locked. Lock Plaintext, then unlock it with this account’s password to see its agents.'))
      return el('section', { 'aria-label': several ? `${a.username} on ${hostOf(a.server)}` : 'Your agents' }, el('h3', {}, several ? `${a.username} on ${hostOf(a.server)}` : 'Your agents'), box)
    }),
    el('h3', {}, 'Activity'),
    activity,
  )
}

/** Focus is nowhere else (on the page itself, or in `box`, which a redraw replaced): a slow redraw mustn't pull it away. */
const idle = (box) => document.activeElement === document.body || box.contains(document.activeElement)

/** One account's agents, each with its access, when it was last active and the off switch, then New agent. */
async function drawAgents(box, a) {
  box.replaceChildren(el('p', { class: 'note' }, 'Looking up your agents…'))
  let list
  try {
    list = await ask('agents', { key: a.key })
  } catch (x) {
    return box.isConnected && box.replaceChildren(el('p', { class: 'note' }, explain(x)), el('button', { type: 'button', onclick: () => drawAgents(box, a) }, 'Try again'))
  }
  if (!box.isConnected) return
  const day = (s) => new Date(s * 1000).toLocaleDateString(undefined, { dateStyle: 'medium' })
  const row = (ag) => {
    const sw = el('input', { type: 'checkbox', role: 'switch', class: 'switch', checked: !ag.disabled, disabled: ag.disabled, 'aria-label': ag.name })
    sw.onchange = async () => {
      sw.checked = true
      if (!confirm(`Turn off ${ag.name}? Its key stops working everywhere. This can’t be undone: make a new agent if you need one again.`)) return
      sw.disabled = true
      try {
        await ask('disableAgent', { key: a.key, name: ag.name })
        say(`Turned off ${ag.name}.`)
        // Its switch is off for good now, so focus goes to its row.
        drawAgents(box, a).then(() => idle(box) && [...box.querySelectorAll('.agent-list li')].find((li) => li.dataset.name === ag.name)?.focus())
      } catch (x) {
        sw.disabled = false
        say(explain(x))
      }
    }
    const now = Date.now() / 1000
    const access = ag.access.map((x) => el('span', { class: 'note' }, `${x.vault_name || 'Unnamed vault'}: ${ACCESS[x.role] ?? x.role}${x.expires == null ? '' : x.expires > now ? `, until ${day(x.expires)}` : `, expired ${day(x.expires)}`}`))
    return el(
      'li',
      { 'data-name': ag.name, tabindex: '-1' },
      el(
        'span',
        { class: 'device' },
        icon('bot'),
        el(
          'span',
          {},
          el('strong', {}, ag.name, ag.disabled && el('span', { class: 'muted' }, ' · Off')),
          access.length ? access : el('span', { class: 'note' }, 'No vaults'),
          el('span', { class: 'note' }, ag.last_active ? `Last active ${date(ag.last_active * 1000)}` : 'Not used yet'),
        ),
      ),
      sw,
    )
  }
  box.replaceChildren(
    list.length ? el('ul', { class: 'accounts agent-list' }, list.map(row)) : el('p', { class: 'note' }, 'No agents yet.'),
    el('button', { type: 'button', class: 'new-agent', onclick: (e) => newAgent(a, box, e.currentTarget, () => box.isConnected && drawAgents(box, a).then(() => idle(box) && box.querySelector('.new-agent')?.focus())) }, icon('plus'), 'New agent'),
  )
}

/** New agent (UI.md "Agents"): name, vault and role, expiry, then its key, shown once, with how to use it. */
async function newAgent(a, box, button, done) {
  // The vaults as the client knows them after its last sync (see agentsPage), and never the vault made at signup:
  // it holds this account's own login. A second click while they come opens no second sheet.
  if (button.disabled) return
  button.disabled = true
  const list = await ask('vaults')
    .catch(() => ui.vaults ?? [])
    .finally(() => (button.disabled = false))
  // Locked, or another page opened, meanwhile: the Agents page this opened from is gone.
  if (!box.isConnected) return
  const vs = list.find((x) => x.key === a.key)?.vaults.filter((v) => v.role === 'owner' && !v.account) ?? []
  const name = input({ autocapitalize: 'none', placeholder: 'deploy-bot', required: true })
  const vault = el('select', {}, vs.map((v) => el('option', { value: v.id }, v.name || 'Unnamed vault')))
  const role = el('select', {}, el('option', { value: 'reader' }, 'Can view'), el('option', { value: 'writer' }, 'Can edit'))
  const expires = el(
    'select',
    {},
    [['', 'Never'], [86_400, 'In a day'], [604_800, 'In a week'], [2_592_000, 'In 30 days']].map(([v, l]) => el('option', { value: v }, l)),
  )
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'submit', disabled: !vs.length }, 'Create')
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
        err.textContent = ''
        busy(go, true)
        d.hold(true)
        try {
          const made = await ask('createAgent', { key: a.key, name: name.value, vault: vault.value, role: role.value, expiresIn: expires.value ? +expires.value : null })
          // Locked meanwhile (another tab took over, say): the sheet went with it, and the key mustn't come back.
          if (!d.isConnected) return toast(`${name.value.trim().toLowerCase()} was made, but Plaintext locked before its key showed. Turn it off in Agents and make another.`, { label: 'OK', run: () => {} })
          showKey(made, name.value.trim().toLowerCase(), vault.selectedOptions[0].textContent)
        } catch (x) {
          // Locked while it was being made: it may exist, with a key nobody has.
          if (!d.isConnected) return toast(`Plaintext locked while ${name.value.trim().toLowerCase()} was being made. If it shows in Agents, turn it off and make another.`, { label: 'OK', run: () => {} })
          err.textContent = explain(x)
          d.hold(false)
          busy(go, false)
        }
      },
    },
    el('p', { class: 'muted' }, `${a.username} on ${hostOf(a.server)}`),
    field('Name', name, 'Lowercase letters, digits, dots, dashes or underscores. It signs in under this name.'),
    vs.length ? [field('Vault', vault), field('Role', role), field('Access expires', expires)] : el('p', { class: 'note' }, NO_SHAREABLE),
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Cancel')),
  )
  const d = sheet('New agent', form)
  d.addEventListener('close', done)
  name.focus()

  // The key, once: held open (Escape doesn't close it) until Done, so it isn't lost by accident.
  function showKey(made, who, vaultName) {
    const snippet = (text) => el('pre', { class: 'snippet' }, text)
    const fin = el('button', { class: 'primary', type: 'button', onclick: () => (d.hold(false), d.close()) }, 'Done')
    const once = `n${Math.random().toString(36).slice(2, 8)}`
    // Focus on Copy, never on Done, which a second Enter would press; it reads out the note too.
    const copyKey = el('button', { type: 'button', 'aria-describedby': `${once} ${once}-who`, onclick: () => copy(made.key) }, icon('copy'), 'Copy')
    form.replaceWith(
      el(
        'div',
        { class: 'agent-made' },
        made.warning && el('p', { class: 'warn', role: 'alert' }, made.warning),
        el('p', { class: 'note', id: once }, `This is the only time ${who}’s key is shown. Locking Plaintext takes it away too, so store it where the agent runs now.`),
        el('p', { class: 'note', id: `${once}-who` }, `Anyone with it acts as ${who}.`),
        el('div', { class: 'field-view' }, el('span', { class: 'label' }, 'Agent key'), el('code', { class: 'agent-key' }, made.key)),
        el('div', { class: 'actions' }, copyKey),
        el('h3', {}, 'Use it'),
        el('p', { class: 'note' }, 'Run a command with secrets from the vault, as pt:// references in its environment:'),
        snippet(`PLAINTEXT_SERVER=${a.server} PLAINTEXT_AGENT_KEY=… API_TOKEN="pt://${vaultName || 'Vault'}/Item/password" plaintext run -- ./deploy.sh`),
        el('p', { class: 'note' }, 'Or give an AI assistant the MCP server, which never hands it secret values:'),
        snippet(`{\n  "mcpServers": {\n    "plaintext": {\n      "command": "plaintext",\n      "args": ["mcp"],\n      "env": { "PLAINTEXT_SERVER": ${JSON.stringify(a.server)}, "PLAINTEXT_AGENT_KEY": "…" }\n    }\n  }\n}`),
        el('div', { class: 'actions' }, fin),
      ),
    )
    d.hold(true)
    copyKey.focus()
  }
}

/** A vault's activity (owners only), newest first: who did what, and when. */
async function drawAudit(box, v) {
  box.replaceChildren(el('p', { class: 'note' }, 'Looking up its activity…'))
  // A slower answer for a vault picked before mustn't replace this one's.
  const mine = (box.asking = {})
  let log
  try {
    log = await ask('audit', { key: v.key, vault: v.id })
  } catch (x) {
    return box.isConnected && box.asking === mine && box.replaceChildren(el('p', { class: 'note' }, explain(x)), el('button', { type: 'button', onclick: () => drawAudit(box, v) }, 'Try again'))
  }
  if (!box.isConnected || box.asking !== mine) return
  box.replaceChildren(
    log.length
      ? el('ol', { class: 'timeline', 'aria-label': `Activity in ${v.name || 'the vault'}` }, log.map((e) => el('li', {}, el('span', {}, el('strong', {}, e.username), ` ${e.action}`), el('time', { class: 'note', datetime: new Date(e.ts * 1000).toISOString() }, date(e.ts * 1000)))))
      : el('p', { class: 'note' }, 'Nothing yet.'),
  )
}

// ---------- Import and export (UI.md "Import / Export") ----------

const FORMATS = [
  // No `accept` for .1pux: iOS greys out files of a type it doesn't know.
  ['1pux', '1Password (.1pux)', ''],
  ['bitwarden', 'Bitwarden (.json)', '.json,application/json'],
  ['csv', 'CSV (Chrome, Firefox, Safari, KeePass, others)', '.csv,text/csv'],
]
/** A bigger file would take more of the browser's memory than importing here can count on. */
const IMPORT_MAX_MB = 256
const countItems = (n) => `${n.toLocaleString()} item${n === 1 ? '' : 's'}`

/** The unlocked accounts to choose from (none, if Plaintext locked meanwhile), and a picker when there are several. */
let choosing = false // an Import… or Export… click waiting for the vaults, so a second one opens no second sheet
async function accountChoice(onchange) {
  if (choosing) return { list: [] }
  choosing = true
  const list = await ask('vaults')
    .catch(() => [])
    .finally(() => (choosing = false))
  const pick = el('select', { onchange }, list.map((a, i) => el('option', { value: i }, `${a.username} on ${hostOf(a.server)}`)))
  return { list, pick, chosen: () => list[+pick.value || 0], field: list.length > 1 && field('Account', pick) }
}

/** Import: the format, the account and where the items go, then the file (UI.md "Import / Export"). */
async function importSheet() {
  const a = await accountChoice(() => fillInto())
  if (!a.list.length) return
  const format = el('select', { onchange: () => (file.accept = FORMATS.find((f) => f[0] === format.value)[2]) }, FORMATS.map(([v, label]) => el('option', { value: v }, label)))
  const into = el('select')
  const fillInto = () =>
    into.replaceChildren(el('option', { value: '' }, 'Vaults with the same names'), ...a.chosen().vaults.filter((v) => v.writable).map((v) => el('option', { value: v.id }, v.name || 'Unnamed vault')))
  fillInto()
  const file = el('input', { type: 'file', accept: FORMATS[0][2] })
  const err = el('p', { class: 'error', role: 'alert' })
  const done = el('div', { role: 'status' })
  const go = el('button', { class: 'primary', type: 'button', onclick: run }, 'Import')
  const close = el('button', { type: 'button', class: 'cancel', onclick: () => d.close() }, 'Cancel')
  const form = el(
    'div',
    {},
    field('From', format, 'From KeePass, KeePassXC, Dashlane, Keeper or LastPass, export a CSV file.'),
    a.field,
    field('Into', into),
    field('File', file),
    el('p', { class: 'note warn' }, 'Export unencrypted from your old password manager, import here, then delete the export file.'),
  )
  const d = sheet('Import', form, done, err, el('div', { class: 'actions' }, go, close))
  d.classList.add('port')

  async function run() {
    err.textContent = ''
    const f = file.files[0]
    if (!f) return (err.textContent = 'Choose the file to import.')
    if (f.size > IMPORT_MAX_MB << 20) return (err.textContent = `That file is over ${IMPORT_MAX_MB} MB, too big to import in a browser. Import it with the Plaintext app instead.`)
    const fmt = format.value
    d.hold(true)
    busy(go, true)
    for (const c of form.querySelectorAll('select, input')) c.disabled = true
    let data
    try {
      data = new Uint8Array(await f.arrayBuffer())
      if (!d.isConnected) return // locked while the file was read: nothing was imported
      const r = await ask('importItems', { key: a.chosen().key, format: fmt, data, vault: into.value || null })
      // Locked meanwhile: said on the unlock page, which names nothing from the vaults (the warning may name files).
      if (!d.isConnected)
        return say(
          `Plaintext imported ${countItems(r.items)} before it locked.` +
            (r.warning ? ' Some of it may not have reached the server. Check your items before importing that file again, and keep the file until then.' : ' Delete the export file now: it holds your passwords unencrypted.'),
        )
      form.hidden = go.hidden = true
      close.textContent = 'Done'
      done.replaceChildren(
        el('p', {}, icon('check'), ` Imported ${countItems(r.items)}.`),
        fmt === '1pux' && el('p', { class: 'note' }, '1Password’s export file doesn’t include passkeys. The Plaintext apps on iPhone, iPad and Android can take them straight from 1Password; otherwise create new ones on the sites where you used them.'),
        r.warning ? el('p', { class: 'warn import-warning' }, r.warning) : el('p', { class: 'note warn' }, 'Delete the export file now: it holds your passwords unencrypted.'),
      )
      d.hold(false)
      close.focus()
      refresh()
    } catch (x) {
      // Signed out before it started (a push that fails later is a warning, not an error): nothing came in.
      if (!d.isConnected)
        return say(
          x.name === 'busy' ? explain(x)
          : x.name === 'signed_out' ? 'Plaintext locked before the import started, so nothing was imported.'
          : 'Plaintext locked during the import, so some of it may be missing. Check your items before importing that file again, and keep the file until then.',
        )
      err.textContent = data ? explain(x) : 'Couldn’t read that file. Check that you can open it, then try again.'
      for (const c of form.querySelectorAll('select, input')) c.disabled = false
      d.hold(false)
      busy(go, false)
      go.focus()
    } finally {
      data?.fill(0)
      d.hold(false)
      busy(go, false)
    }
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
  const fillWhich = () => which.replaceChildren(el('option', { value: '' }, 'Every vault'), ...a.chosen().vaults.map((v) => el('option', { value: v.id }, v.name || 'Unnamed vault')))
  fillWhich()
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { class: 'primary', type: 'button', onclick: save }, 'Save file')
  const d = sheet(
    'Export',
    a.field,
    field('Export', which),
    el('p', { class: 'note' }, 'A Bitwarden JSON file, which most password managers can import. It leaves out attachments, passkeys, tags, password history, earlier versions and vault names. Archived items come out like the rest, and cards, identities and other kinds become logins that keep their fields but not their section headings.'),
    el('p', { class: 'note warn' }, 'The file isn’t encrypted: anyone who opens it can read every password in it. Import it where you need it, then delete it.'),
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', onclick: () => d.close() }, 'Cancel')),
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
      say('Exported. Delete the file once it’s imported where you need it.')
    } catch (x) {
      err.textContent = explain(x)
    } finally {
      busy(go, false)
    }
  }
}

// ---------- Keyboard (UI.md "Home") ----------

function listKeys(e) {
  if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
  e.preventDefault()
  const rows = [...listBox.querySelectorAll('.row')]
  if (!rows.length) return
  const at = rows.indexOf(document.activeElement)
  const next = rows[Math.max(0, Math.min(rows.length - 1, at < 0 ? 0 : at + (e.key === 'ArrowDown' ? 1 : -1)))]
  next.focus()
  next.click()
}

addEventListener('keydown', (e) => {
  if (!shell?.isConnected || document.querySelector('dialog[open]')) return
  const mod = MAC ? e.metaKey : e.ctrlKey
  const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement?.tagName)
  const k = e.key.toLowerCase()
  if (mod && k === 'f') {
    e.preventDefault()
    search.focus()
    search.select()
  } else if (mod && k === 'c' && !typing && !getSelection().toString() && ui.selected) {
    const r = ui.rows.find((x) => x.id === ui.selected.id && x.vault === ui.selected.vault)
    if (!r) return
    e.preventDefault()
    if (e.shiftKey) r.username && copy(r.username)
    else if (r.has_password) copySecret(r, 'password')
  } else if (mod && k === 'e' && ui.selected && !ui.editing) {
    e.preventDefault()
    editLatest(ui.selected)
  } else if ((mod && k === 'n') || (k === 'n' && !typing && !mod && !e.altKey)) {
    e.preventDefault()
    newItem()
  } else if (k === 'escape' && !typing) {
    if (ui.editing) {
      if (!confirmLeave()) return
      ui.editing = null
      return ui.selected ? renderDetail() : back()
    }
    if (shell.classList.contains('side-open')) return shell.classList.remove('side-open')
    // Esc leaves Settings, Watchtower, Agents and the Inbox too, as its keyboard list says.
    if (page()) {
      ui.which = 'all'
      refresh()
      return search.focus()
    }
    back()
    search.focus()
  }
})

// Leaving with an editor open would lose its changes.
addEventListener('beforeunload', (e) => {
  if (ui.editing?.dirty || (kit.open && !kit.saved)) e.preventDefault()
})

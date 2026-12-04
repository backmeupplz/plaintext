// The web app's pages (DESIGN "The web app", UI.md). Everything that touches a
// key happens in Plaintext's core through core.js; this file draws and asks.
import { CLEAR_S, copyToKeep, DEFAULT_SERVER, deviceCode, generate, holdTab, holding, itemKinds, itemTemplate, newItemId, parseDeviceCode, qrCode, readQr, ready, strength, totp, whenLocked } from './core.js'
import { ask, busy, copy as copyText, el, explain, icon, iconButton, keyStep, monogram, problemText } from './lib/ui.js'

const app = document.getElementById('app')
const toastBox = document.getElementById('toast')
const MAC = /^Mac|iPhone|iPad/.test(navigator.platform)
const MOD = MAC ? '⌘' : 'Ctrl+'
const KINDS = new Map()
const SECRET = new Set(['concealed', 'password', 'ssh_key', 'card_number', 'otp', 'pin'])

/** What the home page shows: which list, the search, the selected item, and sync problems. */
const ui = { accounts: [], which: 'all', key: null, vault: null, query: '', selected: null, rows: [], problems: [], editing: null, account: null, changed: null, breached: null, breachError: null, checking: false }
/** Settings, Watchtower and Agents: pages of their own, with no list beside them. */
const page = () => ui.which === 'settings' || ui.which === 'watchtower' || ui.which === 'agents'

/** What stops the camera (`scanCode`) and hides a sign-in code on screen (`accountPage`), which a lock does too. */
let stopCamera = null
let hideCode = null

const show = (...nodes) => app.replaceChildren(...nodes)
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

/** One step of signing up or in: a centered card. */
function step(title, subtitle, ...body) {
  return el('div', { class: 'step' }, el('div', { class: 'card' }, wordmark('small'), el('h1', {}, title), subtitle && el('p', { class: 'muted' }, subtitle), ...body))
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
  hideCode?.()
  stopCamera?.()
  // Sheets live outside the page, so a password in Large type mustn't outlast the lock.
  for (const d of document.querySelectorAll('dialog')) d.remove()
  dropExport()
  show()
  shell = side = listBox = detail = search = banner = drawn = drawnWatch = null
  breachRun++ // a breach check still running is dropped
  Object.assign(ui, { which: 'all', key: null, vault: null, query: '', selected: null, rows: [], vaults: null, problems: [], editing: null, account: null, changed: null, breached: null, breachError: null, checking: false })
}

start()

async function start() {
  // Never inside another page, which could cover or restyle what you type into.
  if (top !== self) return show(el('p', { class: 'center' }, "Plaintext doesn't open inside another page. Open getplaintext.org/app/ itself."))
  try {
    await ready
    KINDS.clear()
    for (const [id, name] of JSON.parse(itemKinds())) KINDS.set(id, name)
  } catch (e) {
    return show(step("Plaintext couldn't start", e.message))
  }
  if (!(await holdTab(otherTab))) return otherTab()
  route()
}

function otherTab() {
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
  const own = location.hostname !== 'getplaintext.org'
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
          const r = await ask('signup', { server: info.server, username: username.value, password: pw.input.value, invite: code.value })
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
      .then(() => (loginNote.textContent = 'Your password and Secret Key are also in a login in your Personal vault. Keep the kit outside the vault too: a copy inside can’t open it.'))
      .catch(() => (loginNote.textContent = 'Plaintext couldn’t save a login for this account in your Personal vault. Save the kit as usual; you can add the login yourself later.'))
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
    code ? el('p', { class: 'note' }, `The code is for ${code.username}. Type that account’s password.`) : el('button', { type: 'button', class: 'scan-btn', onclick: () => scanned(adding, err) }, icon('scan-line'), 'Scan a sign-in code'),
    field('Secret Key', sk, 'It starts with A1 and is on your Emergency Kit.'),
    field('Password', pw.box),
    err,
    el('div', { class: 'actions' }, go, el('button', { type: 'button', onclick: () => serverStep('signin', adding) }, 'Back')),
  )
  show(step('Sign in', `on ${hostOf(server)}`, form))
  ;(code ? pw.input : sk).focus()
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

/** Read a sign-in code from the camera, a picture of it, or pasted. Resolves to its text, or null. */
function scanCode() {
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
                if (t && parseDeviceCode(t)) finish(t)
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
        else err.textContent = 'There’s no sign-in code in that picture. Try a sharper one, or paste the code.'
      },
    })
    const pasted = input({ class: 'mono', placeholder: 'plaintext:device:…', 'aria-label': 'Or paste the code' })
    const d = sheet(
      'Scan a sign-in code',
      el('p', { class: 'note' }, 'Use the code on your Emergency Kit, or the one under Settings → Add a device on a device where you’re signed in.'),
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
  const form = el(
    'form',
    {
      onsubmit: async (e) => {
        e.preventDefault()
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

let shell, side, listBox, detail, search, banner
let syncTimer
function home() {
  search = el('input', { type: 'search', placeholder: 'Search', 'aria-label': 'Search', autocomplete: 'off', spellcheck: 'false', oninput: () => ((ui.query = search.value), renderList()), onkeydown: listKeys })
  search.value = ui.query
  side = el('nav', { class: 'side', 'aria-label': 'Vaults' })
  listBox = el('div', { class: 'list', role: 'listbox', 'aria-label': 'Items', onkeydown: listKeys })
  detail = el('section', { class: 'detail', 'aria-label': 'Item' })
  banner = el('div', { class: 'banner', role: 'alert' })
  shell = el(
    'div',
    { class: 'shell' },
    side,
    el(
      'section',
      { class: 'pane' },
      el('header', { class: 'bar' }, iconButton('menu', 'Vaults', () => shell.classList.toggle('side-open'), 'icon-btn only-narrow'), el('div', { class: 'search' }, icon('search'), search), iconButton('plus', `New item (${MOD}N)`, () => newItem())),
      banner,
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
    const entry = (label, ico, sel, extra) => {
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
          },
        },
        icon(ico),
        el('span', {}, label),
        extra != null && el('span', { class: 'count' }, extra),
      )
    }
    side.replaceChildren(
      wordmark('side-mark'),
      entry('All items', 'layers', { which: 'all' }),
      ...list.map((a) =>
        el(
          'div',
          { class: 'group' },
          several && el('p', { class: 'group-label' }, `${a.username} on ${hostOf(a.server)}`),
          a.vaults.map((v) => entry(v.name || 'Unnamed vault', 'folder', { which: 'all', key: a.key, vault: v.id }, v.items)),
        ),
      ),
      el('div', { class: 'group' }, entry('Watchtower', 'shield-check', { which: 'watchtower' }), entry('Archive', 'archive', { which: 'archive' }), entry('Recently Deleted', 'trash-2', { which: 'deleted' })),
      el('div', { class: 'side-foot' }, entry('Agents', 'bot', { which: 'agents' }), entry('Settings', 'settings', { which: 'settings' }), el('button', { type: 'button', class: 'nav', onclick: () => ask('lock') }, icon('lock'), el('span', {}, 'Lock'))),
    )
  })
}

async function renderList() {
  if (!listBox) return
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
    const quick = el(
      'span',
      { class: 'quick' },
      r.username && iconButton('user', 'Copy username', (e) => (e.stopPropagation(), copy(r.username))),
      r.has_password && iconButton('copy', 'Copy password', (e) => (e.stopPropagation(), copySecret(r, 'password'))),
      r.has_totp && iconButton('clock', 'Copy one-time code', (e) => (e.stopPropagation(), copySecret(r, 'totp'))),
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
  if (ui.which === 'watchtower' && !ui.editing) return renderWatch()
  if (ui.editing) return detail.replaceChildren(editor(ui.editing))
  if (!ui.selected) return detail.replaceChildren(el('div', { class: 'empty' }, el('p', { class: 'muted' }, ui.rows?.length ? 'Pick an item to see it here.' : '')))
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
  const actions = !writable
    ? [el('p', { class: 'note' }, 'You can only view this vault.')]
    : trashed
      ? [act('Restore', 'archive-restore', () => ask('setTrashed', { ...s, trashed: false }).then(refresh, (e) => say(explain(e)))), act('Delete for good', 'trash-2', () => purge(s, it), 'danger')]
      : [
          act('Edit', 'pen-line', () => editLatest(s)),
          act(it.favorite ? 'Unfavorite' : 'Favorite', 'star', () => flags({ favorite: !it.favorite })),
          act(it.archived ? 'Unarchive' : 'Archive', 'archive', () => flags({ archived: !it.archived })),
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
  if (it.notes) fields.push(el('div', { class: 'field-view' }, el('span', { class: 'label' }, 'Notes'), el('p', { class: 'notes' }, it.notes)))
  if (it.tags?.length) fields.push(el('div', { class: 'field-view' }, el('span', { class: 'label' }, 'Tags'), el('p', { class: 'tags' }, it.tags.map((t) => el('span', { class: 'tag' }, t)))))
  if (it.files?.length) fields.push(el('div', { class: 'field-view' }, el('span', { class: 'label' }, 'Attachments'), el('ul', { class: 'files' }, it.files.map((f) => el('li', {}, `${f.name} (${Math.ceil(f.size / 1024)} KB)`)))))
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

function valueRow(label, value) {
  return el('div', { class: 'field-view' }, el('span', { class: 'label' }, label), el('div', { class: 'value-row' }, el('span', { class: 'value' }, value), iconButton('copy', `Copy ${label.toLowerCase()}`, () => copy(value))))
}

function secretRow(label, value, multiline = false) {
  const v = el('span', { class: `value mono${multiline ? ' multiline' : ''}` }, '••••••••••••')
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
  const left = el('span', { class: 'note' })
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
                for (const k of ['title', 'notes', 'tags']) next[k] = it[k]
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
    field('Lock Plaintext', lockSel, 'When you haven’t used it for this long. Reloading or closing the page locks it too.'),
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
      'This web app is the same open-source code on every server, built reproducibly from the Plaintext repository, and it runs only in your browser. Copied secrets clear from the clipboard after ',
      String(CLEAR_S),
      ' seconds.',
    ),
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
    const devices = el('div', { class: 'devices' })
    drawSessions(devices, a)
    parts.push(
      el('h3', {}, 'Add a device'),
      el('p', { class: 'note' }, 'On the new device, choose Sign in, then Scan a sign-in code. This code holds your Secret Key, so only show it to your own devices.'),
      showCode,
      code,
      el('h3', {}, 'Emergency Kit and password'),
      ui.changed === key && el('p', { class: 'warn' }, 'Your password changed. If your Personal vault has a login for this Plaintext account, update its password there too.'),
      el(
        'div',
        { class: 'actions' },
        el('button', { type: 'button', onclick: async () => {
          const r = await withSecretKey(a, 'Emergency Kit', 'Type your password to see your Emergency Kit.')
          if (r) kitDialog(r)
        } }, icon('file-text'), 'Emergency Kit'),
        el('button', { type: 'button', onclick: () => changePassword(a) }, icon('key-round'), 'Change password'),
      ),
      el('h3', {}, 'Devices'),
      devices,
    )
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
            await ask('remove', { key: a.key })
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
function withSecretKey(a, title, why) {
  return new Promise((resolve) => {
    const pw = passwordField({ autocomplete: 'current-password' })
    const err = el('p', { class: 'error', role: 'alert' })
    let done = false
    const form = el(
      'form',
      {
        onsubmit: async (e) => {
          e.preventDefault()
          err.textContent = ''
          try {
            const r = await ask('secretKey', { key: a.key, password: pw.input.value })
            done = true
            d.close()
            resolve(r)
          } catch (x) {
            err.textContent = explain(x)
            pw.input.select()
          }
        },
      },
      el('p', { class: 'note' }, why),
      field(`Password for ${a.username}`, pw.box),
      err,
      el('div', { class: 'actions' }, el('button', { class: 'primary', type: 'submit' }, 'Continue'), el('button', { type: 'button', onclick: () => d.close() }, 'Cancel')),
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
        return el('li', {}, el('span', { class: 'device' }, icon(s.current ? 'monitor' : 'smartphone'), el('span', {}, el('strong', {}, s.device), el('span', { class: 'note' }, s.current ? 'This browser' : `Since ${date(s.created * 1000)}`))), b)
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
          await ask('deleteAccount', { key: a.key, password: pw.input.value, username: name.value })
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
          c.plan && el('p', {}, 'Its plan ends with it, and a subscription is cancelled right away. On Plaintext Cloud, the paid time it had left is refunded if you write to support@borodutch.com from the email address you paid with.'),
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

/** "Trial, until Dec 29, 2026" or "Personal, ended Dec 29, 2026", a trial's days left, the read-only
 *  note once it has lapsed, and where to pay: only ever a Stripe page (the core drops any other). */
function planLines(p) {
  const name = p.name.charAt(0).toUpperCase() + p.name.slice(1)
  // A date past what JavaScript holds (any server can send one) shows as no end at all.
  const end = p.until == null ? null : new Date(p.until * 1000)
  const day = end && !isNaN(end) ? end.toLocaleDateString(undefined, { dateStyle: 'medium' }) : null
  // Calendar days to the day shown, so the two agree.
  const midnight = (d) => new Date(d.getFullYear(), d.getMonth(), d.getDate())
  const days = day ? Math.round((midnight(end) - midnight(new Date())) / 86_400_000) : -1 // -1: no end to count to
  const left = p.name === 'trial' && !p.lapsed && days >= 0 ? (days ? ` · ${days} day${days > 1 ? 's' : ''} left` : ' · ends today') : ''
  let pay = null
  try {
    if (p.checkout) pay = el('a', { href: p.checkout, target: '_blank', rel: 'noopener noreferrer' }, `Subscribe at ${new URL(p.checkout).host}`, icon('external-link'))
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
  ].filter(Boolean)
}

// ---------- Agents and the audit log (UI.md "Agents") ----------

const ROLES = { reader: 'can view', writer: 'can edit', owner: 'owner' }
const NO_SHAREABLE = 'Make another vault to share first, in Plaintext on another device: the one made when you signed up can’t be shared, since it holds the login for your Plaintext account.'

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
      // First a vault others (or agents) may use: the one made at signup is the account's own.
      const first = Math.max(0, owned.findIndex((v) => !v.default))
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
    const access = ag.access.map((x) => el('span', { class: 'note' }, `${x.vault_name || 'Unnamed vault'}: ${ROLES[x.role] ?? x.role}${x.expires == null ? '' : x.expires > now ? `, until ${day(x.expires)}` : `, expired ${day(x.expires)}`}`))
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
  const vs = list.find((x) => x.key === a.key)?.vaults.filter((v) => v.role === 'owner' && !v.default) ?? []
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
    const copyKey = el('button', { type: 'button', 'aria-describedby': once, onclick: () => copy(made.key) }, icon('copy'), 'Copy')
    form.replaceWith(
      el(
        'div',
        { class: 'agent-made' },
        made.warning && el('p', { class: 'warn', role: 'alert' }, made.warning),
        el('p', { class: 'note', id: once }, `This is the only time ${who}’s key is shown, and locking Plaintext takes it away too, so store it where the agent runs now. Anyone with it acts as ${who}.`),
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

let exported = null // the last export's link, until the next export or Plaintext locks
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
    // Esc leaves Settings (and Watchtower and Agents) too, as its keyboard list says.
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

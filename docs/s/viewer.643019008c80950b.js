// Share-link viewer. The link is https://getplaintext.org/s/#<server>/<id>/<key>:
// the fragment never leaves this browser. We fetch the sealed blob from <server>
// and decrypt it with Plaintext's own core, compiled to WebAssembly.
import init, { notesBlocks, open_link, totp } from './plaintext_wasm.b19381cdeea384bb.js'
import { LANG, LOCALE, t } from './i18n.33f7f20b0e86daa2.js'

const main = document.getElementById('main')
const live = document.getElementById('live')
// The footer's sentence keeps its link wherever the language puts it.
const about = document.getElementById('about')
about.replaceChildren(...t('{link} is an open-source, self-hosted password manager.', { link: about.querySelector('a') }))
/** A label inside a sentence ("Copy password"). */
// A label inside a sentence ("Copy password"): lowercase, but German capitalizes nouns.
const lower = (s) => (LANG === 'de' ? s : s.replace(/\p{L}+/gu, (w) => (w.length > 1 && w === w.toLocaleUpperCase(LANG) ? w : w.toLocaleLowerCase(LANG)))) // and not PIN, URL

function el(tag, props = {}, ...kids) {
  const e = document.createElement(tag)
  for (const [k, v] of Object.entries(props)) {
    if (k === 'class') e.className = v
    else if (k.startsWith('on')) e.addEventListener(k.slice(2), v)
    else e.setAttribute(k, v)
  }
  e.append(...kids.filter((k) => k != null && k !== false))
  return e
}

const ICONS = {
  copy: ['M10 8h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H10a2 2 0 0 1-2-2V10a2 2 0 0 1 2-2z', 'M4 16a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2'],
  check: ['M20 6 9 17l-5-5'],
  eye: ['M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z', 'M9 12a3 3 0 1 0 6 0 3 3 0 1 0-6 0'],
  eyeOff: ['M10.7 5.1A10 10 0 0 1 12 5c6.4 0 10 7 10 7a17 17 0 0 1-2.2 3.1', 'M6.6 6.6C3.7 8.4 2 12 2 12s3.6 7 10 7a9.7 9.7 0 0 0 5.4-1.6', 'M9.9 9.9a3 3 0 0 0 4.2 4.2', 'M2 2l20 20'],
  open: ['M15 3h6v6', 'M10 14 21 3', 'M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6'],
}
const NS = 'http://www.w3.org/2000/svg'
function icon(name) {
  const svg = document.createElementNS(NS, 'svg')
  svg.setAttribute('viewBox', '0 0 24 24')
  svg.setAttribute('aria-hidden', 'true')
  for (const d of ICONS[name]) {
    const p = document.createElementNS(NS, 'path')
    p.setAttribute('d', d)
    svg.append(p)
  }
  return svg
}

function state(kind, title, ...lines) {
  const h = el('h1', { tabindex: '-1' }, title)
  main.replaceChildren(el('div', { class: `state ${kind}` }, h, ...lines.map((l) => (typeof l === 'string' ? el('p', {}, l) : l))))
  announce('') // the focused heading speaks for itself
  h.focus()
}
function loading() {
  main.replaceChildren(el('p', { class: 'loading' }, t('Opening the link…')))
  announce(t('Opening the link…'), true) // already on screen, so for screen readers only
}

// <server> may itself contain slashes, so the id and key are taken from the right.
function parseLink(hash) {
  const m = /^#(https?:\/\/.+?)\/+([0-9a-f]{32})\/([0-9a-f]{64})$/i.exec(hash)
  if (!m) return null
  try {
    const server = new URL(m[1])
    if (server.search || server.hash || server.username || server.password) return null
    const id = m[2].toLowerCase()
    return { server, id, key: m[3], api: `${server.origin}${server.pathname.replace(/\/+$/, '')}/v1/links/${id}` }
  } catch {
    return null
  }
}

async function start() {
  // Never inside another page, which could lay its own over this one and steer the clicks: GitHub Pages
  // can't send frame-ancestors, and a <meta> CSP can't carry it. Before the link is read, so nothing is used up.
  if (top !== self) return state('bad', t('Open this link on its own'), t("For your safety, a shared item doesn't open inside another page. Open the link in its own tab."))
  const hash = location.hash
  const link = parseLink(hash)
  // Keep the key out of back/forward history, tab restore and synced tabs: from here on it lives only
  // in `link`. (The browser's history list already recorded the full address at navigation.)
  // The state marks the entry so that a reload can tell what happened.
  if (hash) history.replaceState(link ? { opened: true } : null, '', location.pathname)
  if (!link && !hash && history.state?.opened) {
    return state('bad', t('Open the link again'), t("For your safety, this page doesn't keep the link after opening it, so reloading can't show the item. Open the link again from the message it came in. If it could be opened only once, ask the sender for a new link."))
  }
  if (!link) {
    return state('bad', t('This link is incomplete'), t('Everything after the # in the link is needed to open it. Ask the sender to send you the whole link again.'))
  }
  prepare(link)
}

async function prepare(link) {
  loading()
  if (typeof WebAssembly !== 'object') {
    return state('bad', t("This browser can't open the link"), t("Opening it takes WebAssembly, which this browser has turned off or doesn't support. Open the link again from the message it came in, in another browser."))
  }
  try {
    // The wasm's name, which wasm/build.sh rewrites to the hashed one it publishes.
    await init({ module_or_path: new URL('plaintext_wasm_bg.dc5b5c1d7ec94cea.wasm', import.meta.url) })
  } catch (e) {
    if (e instanceof WebAssembly.CompileError) {
      return state('bad', t("This browser can't open the link"), t('Opening it takes a newer browser. Update this one, or use another browser, then open the link again from the message it came in.'))
    }
    // Nothing has been fetched from the link's server yet, so trying again is safe. Not a reload:
    // the link is gone from the address bar.
    return state('bad', t("This page didn't load fully"), t('Part of it failed to download. Check your connection, then try again.'),
      el('button', { class: 'btn', type: 'button', onclick: () => prepare(link) }, t('Try again')))
  }
  const host = link.server.host
  const name = link.server.hostname
  // Browsers treat these as secure, so a secure page may fetch them over plain HTTP.
  const local = name === 'localhost' || name === '[::1]' || name.endsWith('.localhost') || /^127\.\d+\.\d+\.\d+$/.test(name)
  if (location.protocol === 'https:' && link.server.protocol === 'http:' && !local) {
    return state('bad', t("This link's server doesn't use HTTPS"), t("Browsers don't let a secure page fetch from {host} over plain HTTP. Ask the sender to put their Plaintext server behind HTTPS and make a new link.", { host }))
  }
  // Wait for a tap: link scanners and previews that run scripts would otherwise
  // use up a one-view link before its recipient sees it.
  state('ready', t('Someone shared an item with you'), t("It's stored encrypted on {host} and is decrypted here, in your browser. Some links open only once, so show it when you're ready to copy what you need.", { host }),
    el('button', { class: 'btn', type: 'button', onclick: () => show(link) }, t('Show the item')))
}

let busy = false
async function show(link) {
  if (busy) return
  busy = true
  loading()
  try {
    await fetchAndRender(link)
  } finally {
    busy = false
  }
}

async function fetchAndRender(link) {
  const host = link.server.host
  const retry = el('button', { class: 'btn', type: 'button', onclick: () => show(link) }, t('Try again'))
  // Each successful fetch uses up one view, so it happens only on a tap.
  let res, body
  try {
    res = await fetch(link.api, { cache: 'no-store', credentials: 'omit', signal: AbortSignal.timeout?.(30000) })
  } catch (e) {
    if (e?.name === 'TimeoutError') {
      return state('bad', t("The server didn't answer in time"), t('{host} took too long to answer. Try again; if the link could be opened only once, you may need a new one from the sender.', { host }), retry)
    }
    return state('bad', t("Couldn't reach the server"), t("{host} didn't answer. Check your connection, then try again.", { host }), retry)
  }
  if (res.status === 404) {
    return state('gone', t('This link has expired or was already used'), t('Links stop working at their expiry date, and some can be opened only once. Ask the sender for a new link.'))
  }
  if (!res.ok) {
    return state('bad', t("The server couldn't open this link"), t('{host} answered with an error ({status}). Try again in a moment, or ask the sender for a new link.', { host, status: res.status }), retry)
  }
  try {
    body = await res.text()
  } catch {
    return state('bad', t('The connection dropped'), t("{host} started answering, but the answer didn't arrive in full. Try again; if the link could be opened only once, you may need a new one from the sender.", { host }), retry)
  }
  let blob
  try {
    blob = JSON.parse(body)
  } catch {}
  if (typeof blob !== 'string') {
    return state('bad', t("The server's answer wasn't a shared item"), t('{host} answered with something else, perhaps a sign-in page on this network. Try again on another network, or ask the sender for a new link.', { host }), retry)
  }
  let item
  try {
    item = JSON.parse(open_link(link.id, blob, link.key))
  } catch (e) {
    if (e?.message === 'unreadable') return unreadable()
    return state('bad', t("This link couldn't be decrypted"), t("The key in the link doesn't match what the server sent, so the link was mistyped or the stored item was altered. Nothing is shown. Ask the sender for a new link."))
  }
  try {
    render(item)
  } catch {
    unreadable()
  }
}
const unreadable = () => state('bad', t("This item couldn't be shown"), t("It was decrypted, but this page couldn't display it. Ask the sender to share it another way."))

// ---------- The item ----------

const KINDS = {
  login: /* i18n */ 'Login', password: /* i18n */ 'Password', note: /* i18n */ 'Secure note', card: /* i18n */ 'Payment card', identity: /* i18n */ 'Identity', document: /* i18n */ 'Document',
  bank: /* i18n */ 'Bank account', database: /* i18n */ 'Database', server: /* i18n */ 'Server', ssh_key: /* i18n */ 'SSH key', api_credential: /* i18n */ 'API credential',
  wifi: /* i18n */ 'Wi-Fi', passport: /* i18n */ 'Passport', license: /* i18n */ "Driver's license", membership: /* i18n */ 'Membership', crypto_wallet: /* i18n */ 'Crypto wallet',
  // A 1Password import's kinds whose ids don't look like one (`core::template::own_kind`).
  ssn: 'Social Security Number', email: 'Email',
}
const kindName = (k) => (Object.prototype.hasOwnProperty.call(KINDS, k) ? t(KINDS[k]) : /^[a-z]+(_[a-z]+)+$/.test(k) ? k[0].toUpperCase() + k.slice(1).replaceAll('_', ' ') : k || t('Item'))

let liveTimer
function announce(text, quiet = false) {
  clearTimeout(liveTimer)
  live.classList.toggle('quiet', quiet)
  live.textContent = text
  liveTimer = setTimeout(() => (live.textContent = ''), 2500)
}

async function copy(text, button) {
  const left = clearTimer != null && clearAt - Date.now()
  clearTimeout(clearTimer) // an earlier copy's clear must not land after this write
  clearTimer = null
  let done = false
  let clears = false // the fallback below can't clear what it copied
  try {
    await navigator.clipboard.writeText(text)
    done = clears = true
  } catch {
    const t = el('textarea', { readonly: '', 'aria-hidden': 'true' })
    t.value = text
    document.body.append(t)
    t.select()
    try {
      done = document.execCommand('copy')
    } catch {}
    t.remove()
  }
  if (!done) {
    if (left !== false) clearSoon(left) // the earlier copy is still there: keep its deadline
    return announce(t("Couldn't copy. Show it if it's hidden, then select it and copy it by hand."))
  }
  if (clears) {
    clearSoon()
    announce(t('Copied: clears in 90 s'))
  } else {
    announce(t('Copied'))
  }
  button.classList.add('done')
  button.replaceChildren(icon('check'))
  setTimeout(() => {
    button.classList.remove('done')
    button.replaceChildren(icon('copy'))
  }, 1500)
}

// Copied secrets clear from the clipboard after 90 seconds (UI.md). Reading the clipboard to check it
// still holds our copy takes a permission prompt, so the clear is unconditional. Browsers refuse the
// write while the tab is in the background (Chrome) or without a fresh tap or key press (Safari,
// Firefox); a refused clear says so on the page and offers Clear it. No automatic retry later: by then
// the clipboard may hold something else.
let clearTimer
let clearAt
let clearPending = false
let clearNote
function clearSoon(ms = 90000) {
  clearTimeout(clearTimer)
  clearPending = false
  clearNote?.remove()
  clearAt = Date.now() + ms
  clearTimer = setTimeout(() => {
    clearTimer = null
    // A timer may fire long after its deadline when the page was frozen or the computer slept; by
    // then the clipboard may hold something the user copied elsewhere, so ask instead of erasing it.
    // The slack lets a merely throttled background timer still clear.
    if (Date.now() > clearAt + 10000) {
      clearPending = true
      return noteClearNeeded()
    }
    clearClipboard()
  }, Math.max(0, ms))
}
async function clearClipboard() {
  clearPending = true
  try {
    await navigator.clipboard.writeText('')
    clearPending = false
    if (clearNote?.isConnected) {
      if (clearNote.contains(document.activeElement)) main.querySelector('h1')?.focus()
      clearNote.remove()
      announce(t('Clipboard cleared'))
    }
  } catch {
    if (clearPending) noteClearNeeded()
  }
}
function noteClearNeeded() {
  if (clearNote?.isConnected) return
  clearNote = el('div', { class: 'notice' }, el('div', {}, t('Your clipboard may still hold what you copied.')),
    el('button', { class: 'btn', type: 'button', onclick: clearClipboard }, t('Clear it')))
  main.prepend(clearNote)
  announce(t('Your clipboard may still hold what you copied.'))
}

function copyButton(text, what) {
  const b = el('button', { class: 'icon', type: 'button', 'aria-label': t('Copy {what}', { what }), title: t('Copy {what}', { what }) }, icon('copy'))
  b.addEventListener('click', () => copy(typeof text === 'function' ? text() : text, b))
  return b
}

// A drag-select inside the value also fires click: let the reader copy just the selection.
function clickCopy(button) {
  return () => { if (!getSelection().toString()) button.click() }
}

// The rows take a label as the item stores it (English for the built-in ones) and show it in the page's language.
function row(label, value, ...actions) {
  return el('div', { class: 'row' }, el('div', { class: 'body' }, el('div', { class: 'label' }, typeof label === 'string' ? t(label) : label), value), ...actions)
}

function textRow(label, text) {
  const copyB = copyButton(text, lower(t(label)))
  const v = el('div', { class: 'value copyable', onclick: clickCopy(copyB) }, text)
  return row(label, v, copyB)
}

/** `view`: what draws the revealed value when it's more than its text (`notesView`). */
function secretRow(label, secret, view = null) {
  const dots = '•'.repeat(10) // the same for every secret, so it hides the length
  const v = el(view ? 'div' : 'span', { class: `value${view ? '' : ' mono copyable'} secret` }, dots)
  let shown = false
  // A toggle keeps one label; aria-pressed carries the state.
  const eye = el('button', { class: 'icon', type: 'button', 'aria-label': t('Show {what}', { what: lower(t(label)) }), title: t('Show {what}', { what: lower(t(label)) }) })
  const sync = () => {
    v.replaceChildren(shown ? (view?.(secret) ?? secret) : dots)
    eye.setAttribute('aria-pressed', String(shown))
    eye.replaceChildren(icon(shown ? 'eyeOff' : 'eye'))
  }
  eye.addEventListener('click', () => {
    shown = !shown
    sync()
  })
  sync()
  const copyB = copyButton(secret, lower(t(label)))
  if (!view) v.addEventListener('click', clickCopy(copyB)) // notes have links to press and text to select
  return row(label, v, eye, copyB)
}

// Notes with their Markdown shown, as the core reads it (DESIGN "Notes"): only text in elements made here, never
// HTML, since the sender wrote them. A link's address is always in the text. The web app has the same (web/app.js).
function notesView(notes) {
  const span = (s) => {
    let n = s.text
    if (s.code) n = el('code', {}, n)
    if (s.italic) n = el('em', {}, n)
    if (s.bold) n = el('strong', {}, n)
    return s.link ? el('a', { href: s.link, ...(!s.link.startsWith('mailto:') && { target: '_blank' }), rel: 'noopener noreferrer' }, n) : n
  }
  const box = el('div', { class: 'notes' })
  let list = null
  for (const b of JSON.parse(notesBlocks(notes))) {
    const kids = b.spans.map(span)
    if (b.kind === 'item') {
      if (!list) box.append((list = el('div', { role: 'list' })))
      list.append(el('div', { role: 'listitem', class: `depth-${b.level}` }, el('span', { class: 'marker' }, `${b.marker} `), ...kids))
      continue
    }
    list = null
    box.append(b.kind === 'heading' ? el('div', { role: 'heading', 'aria-level': String(Math.min(b.level + 2, 6)), class: `size-${Math.min(b.level, 3)}` }, ...kids) : el(b.kind === 'code' ? 'pre' : 'p', {}, ...kids))
  }
  return box
}

function urlRow(label, url) {
  const href = /^https?:\/\//i.test(url) ? url : /^[\w.-]+\.[a-z]{2,}([/:?#]|$)/i.test(url) ? `https://${url}` : null
  if (!href) return textRow(label, url)
  const open = { href, target: '_blank', rel: 'noopener noreferrer' }
  return row(label, el('a', { class: 'value', ...open }, url), el('a', { class: 'icon', ...open, 'aria-label': t('Open {url}', { url }), title: t('Open') }, icon('open')), copyButton(url, t('link')))
}

const otpRows = []
function otpRow(label, spec) {
  if (!totp(spec, Date.now() / 1000)) return secretRow(label, spec)
  const period = JSON.parse(totp(spec, 0))[1] // at t = 0 the whole period is left
  const C = 2 * Math.PI * 11
  const ring = document.createElementNS(NS, 'svg')
  ring.setAttribute('class', 'ring')
  ring.setAttribute('viewBox', '0 0 28 28')
  ring.setAttribute('aria-hidden', 'true')
  const circle = (cls) => {
    const c = document.createElementNS(NS, 'circle')
    for (const [k, v] of Object.entries({ class: cls, cx: 14, cy: 14, r: 11, 'stroke-dasharray': C })) c.setAttribute(k, v)
    ring.append(c)
    return c
  }
  circle('track')
  const left = circle('left')
  const code = el('span', { class: 'otp copyable' })
  const next = el('div', { class: 'next' })
  const secsLeft = el('span', {})
  const tick = () => {
    const now = Date.now() / 1000
    const [c, secs] = JSON.parse(totp(spec, now))
    code.textContent = c.length === 6 ? `${c.slice(0, 3)} ${c.slice(3)}` : c
    left.setAttribute('stroke-dashoffset', String(C * (1 - secs / period)))
    ring.classList.toggle('ending', secs <= 5)
    next.textContent = secs <= 5 ? t('Next: {code}', { code: JSON.parse(totp(spec, now + secs))[0] }) : ''
    secsLeft.textContent = t('{n}s left', { n: secs })
  }
  otpRows.push(tick)
  tick()
  // Fresh on copy: background tabs throttle the tick, so the shown code can be stale.
  const copyB = copyButton(() => JSON.parse(totp(spec, Date.now() / 1000))[0], lower(t('One-time code')))
  code.addEventListener('click', clickCopy(copyB))
  const out = document.createDocumentFragment()
  // The seed too, so the recipient can add it to their own authenticator.
  const [what, seed] = setupKey(spec)
  out.append(row(el('span', {}, `${t(label)} · `, secsLeft), el('div', {}, code, next), ring, copyB),
    secretRow(label === 'One-time code' ? what : t(what === 'Setup key' ? /* i18n */ '{label} setup key' : /* i18n */ '{label} setup link', { label: t(label) }), seed))
  return out
}

// Authenticators take a bare base32 secret as a "setup key"; an otpauth:// link
// is reduced to that unless it sets non-default digits, period or algorithm, or is Steam's.
function setupKey(spec) {
  if (!/^(otpauth|steam):/i.test(spec.trim())) return [/* i18n */ 'Setup key', spec]
  try {
    const p = new Map([...new URL(spec.trim()).searchParams].map(([k, v]) => [k.toLowerCase(), v]))
    const plain = (p.get('digits') || '6') === '6' && (p.get('period') || '30') === '30' && (p.get('algorithm') || 'SHA1').toUpperCase() === 'SHA1' && p.get('encoder')?.toLowerCase() !== 'steam'
    if (plain && p.get('secret')) return [/* i18n */ 'Setup key', p.get('secret')]
  } catch {}
  return [/* i18n */ 'Setup link', spec]
}

/** A `date` or `month_year` field's value in the browser's own regional format, not the language chosen here: the apps keep
 *  `YYYY-MM-DD` and `YYYY-MM`. Anything else, another field's value too, as it is. */
function dateText(type, value) {
  // An older Linux app's month: MM/YYYY.
  const iso = type === 'month_year' && value ? value.replace(/^(\d\d)\/(\d{4})$/, '$2-$1') : value
  const m = type === 'date' ? /^(\d{4})-(\d\d)-(\d\d)$/.exec(iso) : type === 'month_year' ? /^(\d{4})-(\d\d)$/.exec(iso) : null
  const d = m && new Date(Date.UTC(m[1], m[2] - 1, m[3] ?? 1))
  if (!d || d.toISOString().slice(0, iso.length) !== iso) return value
  return d.toLocaleDateString(undefined, { calendar: 'gregory', numberingSystem: 'latn', timeZone: 'UTC', year: 'numeric', month: '2-digit', day: m[3] && '2-digit' })
}

function fieldRow(f) {
  const label = f.label || /* i18n */ 'Field'
  switch (f.type) {
    case 'concealed': case 'card_number': case 'ssh_key': return secretRow(label, f.value)
    case 'url': return urlRow(label, f.value)
    case 'otp': return otpRow(label, f.value)
    default: return /^https?:\/\/\S+$/i.test(f.value) ? urlRow(label, f.value) : textRow(label, dateText(f.type, f.value))
  }
}

function monogram(title) {
  const tile = el('div', { class: 'tile', 'aria-hidden': 'true' }, (Array.from(title.trim())[0] || '?').toUpperCase())
  let h = 0
  for (const ch of title) h = (h * 31 + ch.codePointAt(0)) % 360
  tile.style.setProperty('--h', h)
  return tile
}

function render(it) {
  const title = it.title || t('Untitled')
  const main_ = [
    it.username && textRow('Username', it.username),
    it.password && secretRow('Password', it.password),
    it.totp && otpRow('One-time code', it.totp),
    ...(it.urls || []).filter(Boolean).map((u, i, all) => urlRow(all.length > 1 ? t('Website {number}', { number: i + 1 }) : /* i18n */ 'Website', u)),
  ].filter(Boolean)
  const group = (heading, rows) => (rows.length ? el('section', { class: 'group' }, heading && el('h2', {}, t(heading)), ...rows) : null)
  const updated = it.updated || it.created
  const h = el('h1', { tabindex: '-1' }, title)
  main.replaceChildren(...[
    el('div', { class: 'title' }, monogram(title), el('div', {}, h, el('div', { class: 'kind' }, kindName(it.kind)))),
    el('p', { class: 'notice' }, t('This link may open only once, so copy what you need now. Once you reload or leave this page, it might not open again.')),
    group(null, main_),
    ...(it.sections || []).map((s) => group(s.title, (s.fields || []).filter((f) => f.value).map(fieldRow))),
    it.notes && group(null, [it.conceal_notes ? secretRow(/* i18n */ 'Notes', it.notes, notesView) : row(/* i18n */ 'Notes', notesView(it.notes), copyButton(it.notes, lower(t('Notes'))))]),
    it.tags?.length ? el('p', { class: 'meta' }, t('Tags: {tags}', { tags: it.tags.join(', ') })) : null,
    updated ? el('p', { class: 'meta' }, t('Last changed {date}', { date: new Date(updated).toLocaleDateString(LOCALE, { dateStyle: 'long' }) })) : null,
  ].filter(Boolean))
  announce('')
  h.focus()
  if (otpRows.length) setInterval(() => otpRows.forEach((t) => t()), 1000)
}

// Pasting another link into this tab only changes the fragment; start over for it.
window.addEventListener('hashchange', () => location.reload())
start()

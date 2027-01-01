// Small helpers shared by the popup and the settings page.
import { icon } from './icons.js'
import { LOCALE, t } from './i18n.js'

export { icon }

let backend = null
/** Where `ask` goes instead of the background: the web app's own core (web/core.js). */
export function useBackend(f) {
  backend = f
}

/** Ask the background. Rejects with an Error whose name is the core's code. */
export async function ask(action, data = {}) {
  if (backend) return backend(action, data)
  // No answer, or none coming (the browser stopped the background meanwhile): not the browser's own words.
  const r = await chrome.runtime.sendMessage({ action, ...data }).catch(() => null)
  if (!r) throw Object.assign(new Error(t('Plaintext is restarting. Try again.')), { name: 'busy' })
  if (r.error) throw Object.assign(new Error(r.error.message), r.error) // `was` too, from putItem
  return r.ok
}

/** The rows whose title, username, address or tags say `query`: what a search shows while its answer, which looks in
 *  notes and fields too, waits behind a sync (one call at a time reaches the vaults). */
export function quickRows(rows, query) {
  const q = query.trim().toLowerCase()
  return rows.filter((r) => [r.title, r.username, r.subtitle, r.url, ...(r.tags ?? [])].some((s) => s?.toLowerCase().includes(q)))
}
/** How long (ms) a search's answer may take before `quickRows` show. */
export const QUICK_AFTER = 30

export function el(tag, props = {}, ...kids) {
  const e = document.createElement(tag)
  for (const [k, v] of Object.entries(props)) {
    if (v == null || v === false) continue
    if (k === 'class') e.className = v
    else if (k.startsWith('on')) e.addEventListener(k.slice(2), v)
    else e.setAttribute(k, v === true ? '' : v)
  }
  e.append(...kids.flat().filter((k) => k != null && k !== false))
  return e
}

/** Mark a button (or row) busy while what it started runs (UI.md "Loading"): disabled at once, and after 150 ms, so a
 *  quick answer shows nothing, three dots after its words at its exact size, with `doing` ("Saving") for its words
 *  when given. Everything comes back when it's done. */
export function busy(e, on, doing) {
  e.disabled = on
  clearTimeout(e.busyTimer)
  if (on) {
    e.setAttribute('aria-busy', 'true')
    if (e.localName !== 'button') return
    e.busyTimer = setTimeout(() => {
      e.style.setProperty('width', `${e.getBoundingClientRect().width}px`)
      const words = doing && [...e.childNodes].reverse().find((n) => n.nodeType === 3 || (n.localName === 'span' && !n.classList.contains('icon')))
      if (words) e.busyWords = [words, words.textContent]
      if (words) words.textContent = doing
      e.classList.add('working')
    }, 150)
    return
  }
  e.removeAttribute('aria-busy')
  if (!e.classList?.contains('working')) return
  e.classList.remove('working')
  e.style.removeProperty('width')
  if (e.busyWords) e.busyWords[0].textContent = e.busyWords[1]
  e.busyWords = null
}

/** The generator history's rows (UI.md "The generator"), latest first: a password as dots until its eye shows it, for
 *  the popup and the web app. `copy(g)` copies one. */
export function generatedRows(all, copy) {
  if (!all.length) return el('p', { class: 'pad muted' }, t('Nothing here yet. What you copy or use from the generator shows up here.'))
  return el(
    'ul',
    { class: 'generated-list' },
    all.map((g) => {
      const when = new Date(g.at * 1000).toLocaleString(LOCALE, { dateStyle: 'medium', timeStyle: 'short' })
      const value = el('span', { class: 'value mono', dir: 'ltr' }, g.username ? g.value : '••••••••••')
      let shown = false
      const eye = iconButton('eye', t('Show password'), () => {
        shown = !shown
        value.textContent = shown ? g.value : '••••••••••'
        eye.replaceChildren(icon(shown ? 'eye-off' : 'eye'))
        eye.title = shown ? t('Hide password') : t('Show password')
        eye.setAttribute('aria-label', eye.title)
      })
      return el(
        'li',
        {},
        el('div', { class: 'generated-text' }, value, el('span', { class: 'muted small-text' }, [g.site, g.username ? t('Username') : '', when].filter(Boolean).join(' · '))),
        g.username ? null : eye,
        iconButton('copy', g.username ? t('Copy username') : t('Copy password'), () => copy(g)),
      )
    }),
  )
}

/** An icon button; the label is what screen readers say. */
export const iconButton = (name, label, onclick, cls = 'icon-btn') => el('button', { class: cls, type: 'button', 'aria-label': label, title: label, onclick }, icon(name))

/** What this computer's own authenticator is called on buttons, how it checks that it's you
 *  (where that's known), and whose account its passkeys may sync through. Not "Touch ID" on a
 *  Mac: a Mac mini or Studio without a Touch ID keyboard asks for the Mac's password instead. */
export const PLATFORM = /^(iPhone|iPad)/.test(navigator.platform) || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1) // iPadOS says it's a Mac
  ? { name: 'a passkey', how: /* i18n */ 'Face ID or Touch ID', sync: /* i18n */ 'Apple account' }
  : /^Mac/.test(navigator.platform)
  ? { name: 'a passkey', how: /* i18n */ 'Touch ID or your Mac password', sync: /* i18n */ 'Apple or Google account' }
  : /^Win/.test(navigator.platform)
    ? { name: 'Windows Hello', how: /* i18n */ 'Windows Hello', sync: /* i18n */ 'Google or Microsoft account' }
    : { name: 'a passkey', sync: /* i18n */ 'Google account' }

/** *Send feedback…* (UI.md "Feedback"): the email core/src/feedback.rs writes for the apps and the CLI, word for
 *  word (their tests pin the same text). Only whether each server is Plaintext Cloud is written, never its address. */
export function feedbackMail({ platform, version = '', build = '', os = '', device = '', language = '', servers = [] }) {
  const v = version && ` ${version}`
  const subject = `Plaintext feedback (${platform}${v})`
  servers = servers.filter(Boolean) // a paired app's account row may carry no server
  const cloud = servers.filter((s) => s.trim().replace(/\/+$/, '').toLowerCase() === CLOUD).length
  const own = servers.length - cloud
  const server = !servers.length ? '' : !own ? 'Plaintext Cloud' : !cloud ? 'self-hosted' : 'Plaintext Cloud and self-hosted'
  const app = `Plaintext ${platform}${v}${build && ` (${build})`}`
  const details = [['App', app], ['System', os], ['Device', device], ['Language', language], ['Server', server]]
    .filter(([, x]) => x)
    .map(([k, x]) => `${k}: ${x}\n`)
    .join('')
  const body = `\n\n--\n${details}`
  // As Rust encodes: encodeURIComponent leaves !'()* alone.
  const enc = (s) => encodeURIComponent(s).replace(/[!'()*]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`)
  const url = `mailto:${SUPPORT}?subject=${enc(subject)}&body=${enc(body.replace(/\n/g, '\r\n'))}`
  return { subject, body, url, text: `To: ${SUPPORT}\nSubject: ${subject}\n\n${details}` }
}
export const SUPPORT = 'support@borodutch.com'
/** Plaintext Cloud, as core/src/feedback.rs's CLOUD (the test checks they match). */
export const CLOUD = 'https://vault.getplaintext.org'

/** This browser and system as the feedback email names them, e.g. "Chrome 131 on macOS". */
export function browserName(ua = navigator.userAgent) {
  const b = [['Edge', /Edg\/(\d+)/], ['Opera', /OPR\/(\d+)/], ['Firefox', /Firefox\/(\d+)/], ['Chrome', /Chrome\/(\d+)/], ['Safari', /Version\/(\d+)[.\d]* .*Safari/]]
    .map(([n, r]) => [n, ua.match(r)])
    .find(([, m]) => m)
  const os = [['Android', /Android/], ['iOS', /iPhone|iPad/], ['ChromeOS', /CrOS/], ['macOS', /Mac OS X/], ['Windows', /Windows/], ['Linux', /Linux/]].find(([, r]) => r.test(ua))
  return [b && `${b[0]} ${b[1][1]}`, os?.[0]].filter(Boolean).join(' on ')
}

/** Opens the feedback email, in a new tab so a web mail handler (Gmail) never replaces this page, which would lock it;
 *  `sameTab` (the extension's popup, which a new tab would close before its Copy offer shows, and which locks nothing)
 *  follows the link where it is. A page can't tell whether a mail app took it, so the toast offers the address and
 *  details to copy instead (a plain copy: nothing in them is secret). `keep` copies them so no clear still waiting
 *  from an earlier secret's copy wipes them: the web app passes its own (core.js `copyToKeep`); the extension's clear
 *  is its background's alarm, dropped here. */
export function sendFeedback(about, toast, sameTab = false, keep = (t) => navigator.clipboard.writeText(t)) {
  const f = feedbackMail({ os: browserName(), language: navigator.language, ...about })
  if (sameTab) el('a', { href: f.url }).click()
  else window.open(f.url, '_blank', 'noopener')
  toast(t('No email opened? Copy the address and details, then paste them into an email.'), {
    label: t('Copy'),
    run: () =>
      keep(f.text).then(() => (Promise.resolve(globalThis.chrome?.alarms?.clear('clear-clipboard')).catch(() => {}), toast(t('Copied. Send them to {email}.', { email: SUPPORT }))), () => toast(t('Write to {email}.', { email: SUPPORT }))),
  })
}

/** The button that unlocks with keys of these kinds ('key', 'passkey'): "Use Windows Hello", say. */
export function useKeys(kinds) {
  const passkey = kinds.includes('passkey')
  const key = kinds.includes('key')
  const hello = PLATFORM.name === 'Windows Hello'
  if (passkey && key) return hello ? t('Use Windows Hello or my security key') : t('Use a passkey or my security key')
  return passkey ? (hello ? t('Use Windows Hello') : t('Use a passkey')) : t('Use my security key')
}

/** People-facing wording for what went wrong. */
export function explain(e) {
  switch (e?.name) {
    case 'network':
      return t("Couldn't reach your Plaintext server. Check your connection, then try again.")
    case 'tampered':
      return e.message?.includes('match') ? t(e.message) : t("That password didn't match. Check it, then try again. If you changed your password on another device, add this account again in Settings.")
    case 'signed_out':
      return e.shown ? e.message : e.message?.startsWith('Your session ended') ? say(e) : t('Your session ended. Unlock Plaintext again.')
    case 'bad_secret_key':
      return t("That Secret Key doesn't look right. It starts with A1- and is on your Emergency Kit.")
    default:
      return e?.message ? say(e) : t('Something went wrong. Try again.')
  }
}

/** A sync problem for people: without the CLI hint it can end with (the
 *  popup has its own Leave). */
export function problemText(p) {
  return p.tpl ? say(p) : t(p.text.split(' (plaintext ')[0])
}
/** What dropping a vault's unsent changes would lose (the core's `unsentChanges`), for the popup's and the web
 *  app's review: `{lead, lines, after}`. */
export function unsentText(c) {
  const shown = c.changed.slice(0, 8)
  const lines = [
    shown.length && (c.changed.length > shown.length ? t('Added or edited: {items} and {n} more', { items: shown.join(', '), n: c.changed.length - shown.length }) : t('Added or edited: {items}', { items: shown.join(', ') })),
    c.deleted && t('{n} items deleted', { n: c.deleted }),
    c.renamed && t("The vault's name, description or templates changed"),
  ].filter(Boolean)
  const lead = c.unlisted
    ? lines.length
      ? t("{name} isn't shared with you any more, so these changes on this device can't be sent:", { name: c.name })
      : t("{name} isn't shared with you any more, so these changes on this device can't be sent.", { name: c.name })
    : lines.length
      ? t("You can only read {name} now, so these changes on this device can't be sent:", { name: c.name })
      : t("You can only read {name} now, so these changes on this device can't be sent.", { name: c.name })
  const after = c.unlisted ? t("This device has the only copy of these changes, so they can't be recovered once dropped.") : t('Dropping them downloads the vault again from the server. Copy out anything you want to keep first.')
  return { lead, lines, after }
}
/** A message the background made from a template (tabs.js fail, said) in this language; an `error` in it is the
 *  core's English, translated too. Else its English text, looked up. */
const say = (m) => (m.tpl ? t(m.tpl, m.vars?.error ? { ...m.vars, error: t(String(m.vars.error).split(' (plaintext ')[0]) } : m.vars) : t(m.message))

/** An item's tile (UI.md "Icons"): its brand's built-in logo when `brand` names one (a row's `brand`, or `{title,
 *  urls, kind, sections}` for a whole item), else the title's first letter on a tint from the title. Never a site's icon: a browser
 *  can't ask a site for one the way DESIGN "Website icons" requires. */
export function monogram(title, brand) {
  let h = 0
  for (const c of title || '?') h = (h * 31 + c.codePointAt(0)) % 360
  const t = el('span', { class: 'tile', 'aria-hidden': 'true' }, [...(title || '?').trim()][0]?.toUpperCase() ?? '?')
  t.style.setProperty('--hue', h) // CSSOM, which the strict CSP allows (style attributes it doesn't)
  if (brand) {
    const known = typeof brand === 'string' && tiles.get(brand)
    if (known && !(known instanceof Promise)) drawBrand(t, known)
    else
      brandTile(brand).then(
        (b) => b && drawBrand(t, b),
        () => {},
      )
  }
  return t
}

/** Brand tiles by slug, asked once (a promise while asked): the logos are in the core (`brandTile`). */
const tiles = new Map()
function brandTile(brand) {
  if (typeof brand !== 'string') return ask('brandTile', brand)
  if (!tiles.has(brand)) {
    tiles.set(brand, ask('brandTile', { slug: brand }).then((b) => (tiles.set(brand, b), b)))
    tiles.get(brand).catch(() => tiles.delete(brand))
  }
  return Promise.resolve(tiles.get(brand))
}

const SVG = 'http://www.w3.org/2000/svg'
/** The logo in `t` in place of its letter, on the brand's color for each mode (lib/style.css `.tile.brand`). */
function drawBrand(t, b) {
  const svg = document.createElementNS(SVG, 'svg')
  // Most of the tile, as the other apps draw it.
  const side = Math.max(b.w, b.h) / 0.56
  svg.setAttribute('viewBox', `${(b.w - side) / 2} ${(b.h - side) / 2} ${side} ${side}`)
  for (const l of b.layers.length ? b.layers : [{ path: b.path }]) {
    const p = document.createElementNS(SVG, 'path')
    p.setAttribute('d', l.path)
    p.setAttribute('fill', l.color ?? 'currentColor')
    svg.append(p)
  }
  for (const [mode, c] of Object.entries({ l: b.light, d: b.dark })) {
    t.style.setProperty(`--fill-${mode}`, c.fill)
    t.style.setProperty(`--glyph-${mode}`, c.glyph)
    t.style.setProperty(`--edge-${mode}`, c.border ?? 'transparent')
  }
  t.classList.add('brand')
  t.replaceChildren(svg)
}

const CLEAR_S = 90 // an older background's `true`
/** Copy, and have the background clear the clipboard (after the chosen time, or the desktop app's).
 *  `viaApp` (Safari): the Mac app copies, as it copies itself: to this Mac only (no Universal Clipboard) and
 *  hidden from clipboard managers. An older app can't, so then the page copies. */
export async function copy(text, say, viaApp = false) {
  let s
  let copied = false
  if (viaApp) {
    try {
      s = await ask('copy', { text })
      copied = true
    } catch (e) {
      // An older app refuses (or, locked, asks to unlock). Anything else may have copied already: the page
      // copying too would put it where the app keeps it from.
      if (e.name !== 'refused' && e.name !== 'locked') {
        say(explain(e), 'error')
        return false
      }
    }
  }
  if (!copied) {
    try {
      await navigator.clipboard.writeText(text)
    } catch {
      say(t("Couldn't copy. Select the text and copy it yourself."))
      return false
    }
    // Copied, but nothing will clear it: say so rather than that copying failed.
    s = await ask('copied').catch(() => null)
  }
  // 0: the app is set never to clear it.
  say(s == null ? t("Copied. Plaintext couldn't set it to clear, so clear the clipboard yourself.") : typeof s === 'string' ? t(s) : s === 0 ? t('Copied.') : t('Copied. Clears in {seconds} s.', { seconds: typeof s === 'number' ? s : CLEAR_S }))
  return true
}

/** A sign-in waiting for the account's security key (DESIGN "Signing in with a
 *  security key"). The extension asks the key itself, through WebAuthn for the
 *  server's own RP ID, so a look-alike site can't get its answer. Browsers that
 *  won't let it fall back to the server's approval page: touch the key there,
 *  then continue here. Or type a recovery code. `done(result)` runs once signed in. */
export function keyStep(w, done) {
  const host = new URL(w.server).host
  const code = el('input', { type: 'text', id: 'recovery', class: 'mono', autocomplete: 'off', spellcheck: 'false', placeholder: 'xxxxx-xxxxx-xxxxx-xxxxx' })
  const err = el('p', { class: 'error', role: 'alert' })
  const go = el('button', { type: 'submit' }, t('Continue'))
  const finish = async (data, btn) => {
    busy(btn, true)
    err.textContent = ''
    try {
      done(await ask('finishKey', { key: w.key, ...data }))
    } catch (x) {
      err.textContent = explain(x)
      // Not approved on the page yet, or the server refused the key's answer: the page is the way on.
      if (x?.name === 'not_approved' || x?.name === 'key_refused') page.hidden = false
    } finally {
      busy(btn, false)
    }
  }
  const page = el(
    'div',
    { hidden: true },
    el('button', { type: 'button', onclick: () => (globalThis.chrome?.tabs ? chrome.tabs.create({ url: w.page }) : open(w.page, '_blank', 'noopener')) }, t('Approve on my server’s page instead')),
    el('p', { class: 'muted small-text' }, t('That page asks your key on your server’s own site. Touch the key there, then come back here and continue. Only approve a sign-in you just started yourself.')),
  )
  const fallBack = (why) => {
    page.hidden = false
    err.textContent = why
  }
  const touch = el(
    'button',
    {
      class: 'primary',
      type: 'button',
      onclick: async () => {
        // A popup closes when the browser's security key prompt takes the focus: ask from a tab.
        if (location.pathname.endsWith('/popup.html')) {
          chrome.tabs.create({ url: chrome.runtime.getURL(`setup.html#signin=${encodeURIComponent(w.key)}`) })
          // A page's passkey request waits in this one (popup.js PASSKEY): closing it would be a no.
          return location.search.includes('passkey=') || window.close()
        }
        // Busy while the browser asks the key: a second click would only cancel the first.
        busy(touch, true)
        let assertion
        try {
          assertion = await touchKey(w.request)
        } catch (x) {
          busy(touch, false)
          return fallBack(x?.name === 'NotAllowedError' ? t('Your security key didn’t answer. Try again, or approve on your server’s page.') : t('This browser won’t ask your security key for this server here.'))
        }
        await finish({ assertion }, touch)
      },
    },
    icon('key-round'),
    t('Use my security key'),
  )
  const usable = w.request?.allow?.length > 0
  if (!usable) page.hidden = false
  return el(
    'form',
    { class: 'key-step', onsubmit: (e) => (e.preventDefault(), finish({ recovery: code.value.trim() }, go)) },
    el(
      'p',
      {},
      w.key.startsWith('new@')
        ? t('Your account on {server} needs your security key to sign in on this browser. After you use the key here, or a recovery code, this browser is remembered.', { server: host })
        : t('{name} on {server} needs your security key to sign in on this browser. After you use the key here, or a recovery code, this browser is remembered.', { name: w.key.split('@')[0], server: host }),
    ),
    usable && touch,
    page,
    el('label', { for: 'recovery' }, t('Or use a recovery code')),
    code,
    err,
    go,
  )
}

export const b64 = (buf) => btoa(String.fromCharCode(...new Uint8Array(buf)))
export const bytes = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0))

/** The key's answer to a sign-in's `request` ({rpId, challenge, allow}), as the server takes it. */
export async function touchKey(req) {
  const cred = await navigator.credentials.get({
    publicKey: {
      rpId: req.rpId,
      challenge: bytes(req.challenge),
      allowCredentials: req.allow.map((id) => ({ type: 'public-key', id: bytes(id) })),
      userVerification: 'discouraged',
      timeout: 120_000,
    },
  })
  const r = cred.response
  return { id: b64(cred.rawId), client_data: b64(r.clientDataJSON), auth_data: b64(r.authenticatorData), signature: b64(r.signature) }
}

// ---------- Unlocking with a security key or passkey (DESIGN "Security keys") ----------
// Shared by the extension's settings tab and the web app. A key's kind is 'key', a security
// key, or 'passkey', one the computer keeps itself (Touch ID, Windows Hello), which may sync
// through the user's account.

const random = (n) => crypto.getRandomValues(new Uint8Array(n))
const url64 = (s) => s.replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
export const named = (name, message) => Object.assign(new Error(message), { name })
/** What keys of these kinds are called in messages. */
export const noun = (kinds) => (kinds.includes('passkey') ? (kinds.includes('key') ? t('security key or passkey') : t('passkey')) : t('security key'))
/** Whether the browser has an authenticator of the computer's own. globalThis: a browser with
 *  WebAuthn turned off has no PublicKeyCredential, and the rest of the page must still work. */
export const platformAuthenticator = () => globalThis.PublicKeyCredential?.isUserVerifyingPlatformAuthenticatorAvailable?.().catch(() => false) ?? Promise.resolve(false)
/** Ask the password manager to delete a passkey nothing here uses (best effort: not every browser or manager does). */
export const forgetPasskey = (rpId, cred) => globalThis.PublicKeyCredential?.signalUnknownCredential?.({ rpId, credentialId: url64(cred) }).catch(() => {})

/** The key's PRF output for `salt`, with its PIN (or Touch ID…), from whichever credential in `allow`
 *  ({cred, salt, kind, transports}) it holds. */
export async function keySecret(rpId, allow) {
  const kinds = [...new Set(allow.map((x) => x.kind))]
  const a = await navigator.credentials.get({
    publicKey: {
      rpId,
      challenge: random(32),
      // The transports send the browser to the authenticator that holds each credential.
      allowCredentials: allow.map((x) => ({ type: 'public-key', id: bytes(x.cred), ...(x.transports && { transports: x.transports }) })),
      userVerification: 'required',
      // Only a hint: with both kinds, the browser picks.
      hints: kinds.length > 1 ? [] : kinds[0] === 'passkey' ? ['client-device'] : ['security-key'],
      timeout: 120_000,
      extensions: { prf: { evalByCredential: Object.fromEntries(allow.map((x) => [url64(x.cred), { first: bytes(x.salt) }])) } },
    },
  })
  const kind = allow.find((x) => x.cred === b64(a.rawId))?.kind
  const out = a.getClientExtensionResults().prf?.results?.first
  if (!out) throw named('no_prf', kind === 'passkey' ? t('This passkey can’t unlock Plaintext in this browser.') : t('This security key can’t unlock Plaintext. A FIDO2 key with a PIN, such as a YubiKey 5, can.'))
  // authenticatorData's flags byte: 0x04 is "user verified", the PIN (or Touch ID…).
  if (!(new Uint8Array(a.response.authenticatorData)[32] & 4))
    throw named('no_uv', kind === 'passkey' ? t('Your passkey didn’t check that it’s you, so it can’t unlock Plaintext.') : t('Your security key didn’t check its PIN, so it can’t unlock Plaintext.'))
  return { cred: b64(a.rawId), output: b64(out) }
}

/** A credential of `kind` for `req` ({rpId, user, salt, exclude}), then its output (two prompts).
 *  A security key's isn't stored on the key; a passkey is (the platform's managers keep only those). */
export async function makeKey(req, kind) {
  const passkey = kind === 'passkey'
  const c = await navigator.credentials.create({
    publicKey: {
      rp: { id: req.rpId, name: 'Plaintext' },
      user: { id: random(16), name: req.user, displayName: req.user },
      challenge: random(32),
      pubKeyCredParams: [
        { type: 'public-key', alg: -7 },
        { type: 'public-key', alg: -8 },
        // Some Windows Hello TPMs make only RS256; only the PRF output is used here.
        { type: 'public-key', alg: -257 },
      ],
      authenticatorSelection: {
        authenticatorAttachment: passkey ? 'platform' : 'cross-platform',
        residentKey: passkey ? 'required' : 'discouraged',
        userVerification: 'required',
      },
      excludeCredentials: req.exclude.map((id) => ({ type: 'public-key', id: bytes(id) })),
      hints: [passkey ? 'client-device' : 'security-key'],
      timeout: 120_000,
      extensions: { prf: {} },
    },
  })
  // Not a passkey: some browsers don't say it as one is made (Windows Hello's before Chrome 147), so its answer below
  // decides.
  if (!passkey && c.getClientExtensionResults().prf?.enabled !== true) throw named('no_prf', t('This security key can’t unlock Plaintext. A FIDO2 key with a PIN, such as a YubiKey 5, can.'))
  const cred = b64(c.rawId)
  const transports = c.response.getTransports?.()
  // Nothing here will use it if the second prompt fails, or the tab goes meanwhile: don't leave it syncing in the password manager.
  const leave = () => passkey && forgetPasskey(req.rpId, cred)
  addEventListener('pagehide', leave)
  try {
    return { ...(await keySecret(req.rpId, [{ cred, salt: req.salt, kind, transports }])), transports }
  } catch (x) {
    leave()
    if (!passkey || x?.name !== 'no_prf') throw x
    if (PLATFORM.name === 'Windows Hello') throw named('no_prf', t('Windows Hello couldn’t unlock Plaintext here. It can on Windows 11 24H2 or later, once the February 2026 update is installed. A security key works too.'))
    throw named('no_prf', t('Your browser saved a passkey that can’t unlock Plaintext. A security key can. If your password manager lists a passkey for {site}, you can delete it there.', { site: req.rpId }))
  } finally {
    removeEventListener('pagehide', leave)
  }
}

/** What went wrong asking a key of these kinds; `why`: what to say when the browser refuses to ask. */
export function keyError(x, kinds, why = '') {
  // Whole sentences for each kind, so each language words them its own way.
  const pick = (key, passkey, both) => (kinds.includes('passkey') ? (kinds.includes('key') ? both : passkey) : key)
  switch (x?.name) {
    case 'NotAllowedError':
      return pick(t('Your security key didn’t answer, or the request was cancelled. Try again.'), t('Your passkey didn’t answer, or the request was cancelled. Try again.'), t('Your security key or passkey didn’t answer, or the request was cancelled. Try again.'))
    case 'InvalidStateError':
      return pick(t('This security key already unlocks this account here.'), t('This passkey already unlocks this account here.'), t('This security key or passkey already unlocks this account here.'))
    case 'SecurityError':
    case 'NotSupportedError':
      return pick(t('This browser won’t let Plaintext use a security key.'), t('This browser won’t let Plaintext use a passkey.'), t('This browser won’t let Plaintext use a security key or passkey.')) + why
    default:
      return explain(x)
  }
}

/** Carries the background's messages to the app while it can't send them itself (background.js `native`), from one page
 *  at a time: two would ask the app twice. Resolves once this page does it, or needn't. */
export const relay = () =>
  new Promise((done) => {
    if (!chrome.runtime.sendNativeMessage || !navigator.locks) return done()
    navigator.locks
      .request('relay', { ifAvailable: true }, (lock) => {
        if (lock)
          chrome.runtime.onMessage.addListener((m, sender, reply) => {
            if (!m?.toHost || sender.id !== chrome.runtime.id || sender.tab) return false
            chrome.runtime.sendNativeMessage(m.toHost, m.msg).then((ok) => reply({ ok }), () => reply({}))
            return true
          })
        done()
        return lock && new Promise(() => {}) // until the page closes
      })
      .catch(done)
  })

/** A kind's list in the sidebar and the chips over the list, in the plural (the Linux app's words). */
export const KIND_LISTS = {
  login: /* i18n */ 'Logins',
  password: /* i18n */ 'Passwords',
  note: /* i18n */ 'Secure Notes',
  card: /* i18n */ 'Payment Cards',
  identity: /* i18n */ 'Identities',
  document: /* i18n */ 'Documents',
  ssh_key: /* i18n */ 'SSH Keys',
  api_credential: /* i18n */ 'API Credentials',
  bank: /* i18n */ 'Bank Accounts',
  database: /* i18n */ 'Databases',
  server: /* i18n */ 'Servers',
  wifi: /* i18n */ 'Wi-Fi Networks',
  passport: /* i18n */ 'Passports',
  driver_license: /* i18n */ 'Driver Licenses',
  membership: /* i18n */ 'Memberships',
  crypto_wallet: /* i18n */ 'Crypto Wallets',
  software_license: /* i18n */ 'Software Licenses',
}

/** The chips over a list (UI.md "Categories at the top"): `kinds` as `[[kind, name]…]`, after *All items*, `on` the one
 *  shown (null: all), and `pick(kind)`. Nothing with fewer than two. One row that scrolls sideways, and radio buttons
 *  under the chips, so it's one Tab stop with ← →. */
export function kindChips(kinds, on, pick) {
  if (kinds.length < 2) return null
  const box = el(
    'div',
    { class: 'kind-chips', role: 'radiogroup', 'aria-label': t('Categories'), onwheel: (e) => e.deltaX || e.shiftKey || ((box.scrollLeft += document.dir === 'rtl' ? -e.deltaY : e.deltaY), e.preventDefault()) },
    [[null, t('All items')], ...kinds].map(([k, name]) => el('label', {}, el('input', { type: 'radio', name: 'kind-chips', checked: k === on, onchange: () => (shown(), pick(k)) }), el('span', {}, name))),
  )
  // The one shown in view, without scrolling what's around the row.
  const shown = () => {
    const c = box.querySelector(':checked')?.parentElement
    if (c) box.scrollLeft = c.offsetLeft - (box.clientWidth - c.offsetWidth) / 2
  }
  requestAnimationFrame(shown)
  return box
}

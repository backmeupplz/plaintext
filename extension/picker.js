// The account picker: an extension page the content script puts in the page, in a frame, under the login field
// (DESIGN "Signing in by itself"). Being the extension's own origin, the page can't read, style or script what's
// drawn here, so the logins it lists are never drawn into the page itself. It talks only to the background, naming
// the nonce the content script was given (in its address's fragment), and the background answers only for the tab
// it's in: its page's logins (titles and usernames), and a pick, which the background fills and signs in with.
import { el, icon, iconButton, monogram } from './lib/ui.js'
import { t } from './lib/i18n.js'

const nonce = location.hash.slice(1)
const $ = (id) => document.getElementById(id)

async function ask(op, data = {}) {
  const r = await chrome.runtime.sendMessage({ action: 'picker', op, nonce, ...data }).catch(() => null)
  if (!r) throw Object.assign(new Error(t('Plaintext is restarting. Try again.')), { name: 'busy' })
  if (r.error) throw Object.assign(new Error(r.error.message), r.error)
  return r.ok
}

/** A row: its tile, two lines, and the arrow that shows on hover and focus. */
function row(tile, title, sub, label, onclick) {
  const b = el('button', { type: 'button', class: 'pick', 'aria-label': label, onclick }, tile, el('span', { class: 'text' }, el('span', { class: 'title' }, title), el('span', { class: 'sub' }, sub)), icon('log-in'))
  b.lastChild.classList.add('go')
  return el('li', {}, b)
}
const glyph = (name) => el('span', { class: 'tile glyph', 'aria-hidden': 'true' }, icon(name))

// Where the browser can say whether the list is really seen (Chrome's IntersectionObserver with trackVisibility: not
// covered, faded, filtered or transformed by anything, the page's own top-layer elements included), a pick counts
// only while it is, so a page can't lay something see-through over it and trick a click. Firefox can't tell.
let seen = true
if ('isVisible' in (globalThis.IntersectionObserverEntry?.prototype ?? {})) {
  seen = false
  new IntersectionObserver((es) => (seen = es.at(-1).isVisible), { trackVisibility: true, delay: 100 }).observe(document.documentElement)
}

/** Run what a row started: the row says what it's doing after 150 ms (UI.md "Loading"), the others grey out, and a
 *  failure puts it back with the reason. */
async function working(b, doing, run) {
  if (!seen) {
    $('msg').textContent = t('Something on the page is over this list, so Plaintext won’t act on it. Use Plaintext’s toolbar button.')
    return
  }
  const all = [...document.querySelectorAll('.pick')]
  for (const x of all) x.disabled = true
  b.setAttribute('aria-busy', 'true')
  const sub = b.querySelector('.sub')
  const was = sub.textContent
  const timer = setTimeout(() => sub.replaceChildren(doing, el('span', { class: 'dots', 'aria-hidden': 'true' }, el('span', {}, '.'), el('span', {}, '.'), el('span', {}, '.'))), 150)
  $('msg').textContent = ''
  try {
    await run()
  } catch (e) {
    $('msg').textContent = t(e.message)
    for (const x of all) x.disabled = false
  } finally {
    clearTimeout(timer)
    b.removeAttribute('aria-busy')
    sub.textContent = was
  }
}

async function load() {
  let r
  try {
    r = await ask('rows')
  } catch (e) {
    $('rows').replaceChildren()
    $('msg').textContent = t(e.message)
    return
  }
  $('host').textContent = r.host
  const items = []
  if (r.locked) {
    // Paired, the app's window comes up to be unlocked (which unlocks the browser too); otherwise the password goes into
    // the popup, never a page.
    items.push(
      row(glyph('lock'), t('Unlock Plaintext'), t('to sign in on {host}', { host: r.host }), t('Unlock Plaintext'), (e) => {
        const b = e.currentTarget
        if (!r.unlock) return chrome.action.openPopup().catch(() => ($('msg').textContent = t('Click Plaintext in the toolbar to unlock it.')))
        working(b, t('Unlocking'), async () => {
          await ask('unlock')
          await load()
        })
      }),
    )
  }
  for (const x of r.rows) {
    const sub = [x.username, x.account_name].filter(Boolean).join(' · ') || t('No username')
    items.push(row(monogram(x.title), x.title || x.username || t('Login'), sub, t('Sign in as {name}', { name: x.username || x.title }), (e) => working(e.currentTarget, t('Signing in'), () => ask('pick', { key: x.account, vault: x.vault, id: x.id }))))
  }
  if (r.google) {
    items.push(row(monogram('Google'), t('Continue with Google'), r.google.email ?? t('As you did on {host} before', { host: r.host }), t('Continue with Google'), (e) => working(e.currentTarget, t('Opening Google'), () => ask('google'))))
  }
  $('rows').replaceChildren(...items)
  if (!items.length) $('rows').replaceChildren(el('li', { class: 'empty' }, t('No logins saved for this site.')))
  return r
}
$('close').replaceWith(
  iconButton('x', t('Not now (Plaintext won’t offer this on the site again today)'), () => ask('quiet').catch(() => {})),
)

// The card's height, for the frame: the content script sizes it (through the background) and only then is it seen.
new ResizeObserver(() => ask('size', { h: Math.ceil($('card').getBoundingClientRect().height) + 32 }).catch(() => {})).observe($('card'))

// From the field with ↓: the first row. ↑ and ↓ move along, Escape goes back to the field.
addEventListener('focus', () => !document.activeElement?.closest?.('button') && document.querySelector('.pick:not(:disabled)')?.focus())
addEventListener('keydown', (e) => {
  const all = [...document.querySelectorAll('.pick:not(:disabled), .head button')]
  const i = all.indexOf(document.activeElement)
  if (e.key === 'Escape') ask('close').catch(() => {})
  else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') all[(i + (e.key === 'ArrowDown' ? 1 : all.length - 1)) % all.length]?.focus()
  else if (e.key === 'Home' || e.key === 'End') all[e.key === 'Home' ? 0 : all.length - 1]?.focus()
  else return
  e.preventDefault()
})

// What the background tells this frame, over a port (Firefox passes neither the background's messages nor
// storage.session's changes to an extension frame in a web page): ↑, ↓ and Enter typed in the field, where the
// browser keeps the focus out of this frame (Firefox), which mark a row (said through a status line) and pick it;
// and an unlock in the popup meanwhile, after which the page's logins show.
// The port goes when the background is suspended (Firefox's event page, Chrome's service worker): connecting again
// wakes it and names the nonce again.
function connect() {
  const port = chrome.runtime.connect({ name: 'picker' })
  port.postMessage({ nonce })
  port.onMessage.addListener(heard)
  port.onDisconnect.addListener(() => setTimeout(connect, 250))
}
function heard(msg) {
  if (msg.refresh) return load()
  const all = [...document.querySelectorAll('.pick:not(:disabled)')]
  const i = all.findIndex((b) => b.classList.contains('active'))
  if (msg.key === 'Enter') return all[i]?.click()
  if (msg.key !== 'ArrowDown' && msg.key !== 'ArrowUp') return
  const next = all[i < 0 ? (msg.key === 'ArrowDown' ? 0 : all.length - 1) : (i + (msg.key === 'ArrowDown' ? 1 : all.length - 1)) % all.length]
  for (const b of all) b.classList.toggle('active', b === next)
  next?.scrollIntoView({ block: 'nearest' })
  $('say').textContent = next?.getAttribute('aria-label') ?? ''
}
connect()

load()

// The account picker: an extension page the content script puts in the page, in a frame, under the login field, and
// under a card's or an identity's field with those instead, or under a new password's with one to use
// (DESIGN "Signing in by itself"). Being the extension's own origin, the page can't read, style or script what's
// drawn here, so the logins it lists are never drawn into the page itself. It talks only to the background, naming
// the nonce the content script was given (in its address's fragment), and the background answers only for the tab
// it's in: its page's logins (titles and usernames), and a pick, which the background fills and signs in with. It
// also asks for the built-in logos' tiles (lib/ui.js monogram), which are no secret.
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
// only while it is, so a page can't lay something see-through over it and trick a click. Firefox and Safari can't tell.
// (A passkey picked where it can't tell is always asked about: `seen` with the pick.)
const tells = 'isVisible' in (globalThis.IntersectionObserverEntry?.prototype ?? {})
let seen = true
if (tells) {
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
    // A no in Plaintext's own prompt needs no word here.
    $('msg').textContent = e.name === 'not_allowed' ? '' : t(e.message)
    for (const x of all) x.disabled = false
  } finally {
    clearTimeout(timer)
    b.removeAttribute('aria-busy')
    sub.textContent = was
  }
}

let typed = '' // what the person typed in the page's username field, which the list goes by
let list = null // the logins' (or cards') rows: { li, x, find }, `find` what the search looks for in it
let before = [] // the rows over them: Unlock, a new password
let after = [] // and under: Continue with Google
let empty = '' // what it says with nothing to list
let none = false // nothing fits what's typed
let site = null // what Never here covers: the page's site, its other subdomains included (none in a private window)

async function load() {
  let r
  try {
    r = await ask('rows')
  } catch (e) {
    none = false
    list ??= []
    $('rows').replaceChildren()
    $('msg').textContent = t(e.message)
    return
  }
  $('msg').textContent = ''
  $('host').textContent = r.host
  site = r.site
  $('never').hidden = !site
  typed = r.typed.trim().toLowerCase()
  ;[before, after] = [[], []]
  if (r.locked) {
    // Paired, the app's window comes up to be unlocked (which unlocks the browser too); otherwise the password goes into
    // the popup, never a page.
    const why = { card: t('Fill a card'), identity: t('Fill an identity'), new: t('Generate a password') }[r.kind] ?? t('to sign in on {host}', { host: r.host })
    before.push(
      row(glyph('lock'), t('Unlock Plaintext'), why, t('Unlock Plaintext'), (e) => {
        const b = e.currentTarget
        if (!r.unlock) return chrome.action.openPopup().catch(() => ($('msg').textContent = t('Click Plaintext in the toolbar to unlock it.')))
        working(b, t('Unlocking'), async () => {
          await ask('unlock')
          await load()
        })
      }),
    )
  } else if (r.kind === 'new') {
    before.push(row(glyph('wand-sparkles'), t('Use a generated password'), t('Plaintext then offers to save the login'), t('Use a generated password'), (e) => working(e.currentTarget, t('Filling'), () => ask('generate'))))
  }
  const login = !['card', 'identity', 'new'].includes(r.kind)
  list = r.rows.map((x) => {
    const pick = (doing) => (e) => working(e.currentTarget, doing, () => ask('pick', { key: x.account, vault: x.vault, id: x.id, credential: x.credential, way: x.way, seen: tells }))
    // Several with the same title (an import calls them all "github.com"): the username tells them apart, so it leads.
    const alike = login && x.username && r.rows.some((y) => y.title === x.title && y.username !== x.username)
    const [name, other] = alike ? [x.username, x.title] : [x.title || x.username, x.username]
    const sub = [x.credential && t('Passkey'), x.way && t('Sign in with {provider}', { provider: x.way }), other, x.account_name].filter(Boolean).join(' · ') || (login ? t('No username') : '')
    const who = x.username || x.title
    const label = !login || (r.fills && !x.credential && !x.way) ? t('Fill {title}', { title: [x.title, x.username].filter(Boolean).join(', ') }) : x.credential ? t('Sign in as {name} with a passkey', { name: who }) : x.way ? t('Sign in as {name} with {provider}', { name: who, provider: x.way }) : t('Sign in as {name}', { name: who })
    const li = row(monogram(x.title, x.brand), name || { card: t('Payment Card'), identity: t('Identity') }[r.kind] || t('Login'), sub, label, pick(!login || (r.fills && !x.credential && !x.way) ? t('Filling') : t('Signing in')))
    return { li, x, find: [x.title, x.username, x.way, x.account_name].join(' ').toLowerCase() }
  })
  if (r.google) {
    after.push(row(monogram('Google', 'google'), t('Continue with Google'), r.google.email ?? t('As you did on {host} before', { host: r.host }), t('Continue with Google'), (e) => working(e.currentTarget, t('Opening Google'), () => ask('google'))))
  }
  empty = { card: t('No cards are saved in Plaintext yet.'), identity: t('No identities are saved in Plaintext yet.') }[r.kind] ?? t('No logins saved for this site.')
  $('foot').hidden = r.locked || r.kind === 'card' || r.kind === 'identity'
  draw()
}

/** How many logins the list shows without scrolling: with more, there's a search over them. */
const FITS = 4
/** Draw the rows. With something typed in the page's field, only the logins with that very username, or else those that
 *  begin so; while there are none, the list is out of sight (`size`). */
function draw() {
  const has = (f) => list.filter(({ x }) => [x.username, x.title].some((s) => s && f(s.toLowerCase())))
  const same = has((s) => s === typed)
  const fits = !typed ? list : same.length ? same : has((s) => s.startsWith(typed))
  none = Boolean(typed) && !fits.length
  const items = [...(typed ? [] : before), ...fits.map((x) => x.li), ...(typed ? [] : after)]
  $('rows').style.minHeight = ''
  $('rows').replaceChildren(...(items.length ? items : [el('li', { class: 'empty' }, empty)]))
  $('find').hidden = Boolean(typed) || list.length <= FITS
  $('find').replaceChildren(...($('find').hidden ? [] : [icon('search'), search(items)]))
  size()
}

/** The search: the rows with every word typed in their title, username or account. The card keeps its height, so
 *  the list doesn't move under the pointer as it gets shorter. */
function search(items) {
  const find = new Map(list.map((x) => [x.li, x.find]))
  return el('input', {
    type: 'search',
    placeholder: t('Search'),
    'aria-label': t('Search'),
    autocomplete: 'off',
    spellcheck: 'false',
    oninput: (e) => {
      const words = e.currentTarget.value.toLowerCase().split(/\s+/).filter(Boolean)
      $('rows').style.minHeight ||= `${$('rows').offsetHeight}px`
      const hits = items.filter((li) => words.every((w) => (find.get(li) ?? li.textContent.toLowerCase()).includes(w)))
      $('rows').replaceChildren(...(hits.length ? hits : [el('li', { class: 'empty' }, t('No matches'))]))
    },
  })
}

/** The popup's generator or its New login, for this page: in the popup, since what's made or typed there must never
 *  be in a page. The background keeps which one for the popup; where it can't be opened from here, the toolbar button
 *  opens the same. (Not waited for: a browser opens it only right from the click.) */
function inPopup(view) {
  ask('open', { view }).catch((e) => ($('msg').textContent = t(e.message)))
  chrome.action.openPopup().catch(() => ($('msg').textContent = t('Click Plaintext in the toolbar to continue.')))
}
$('foot').append(
  el('button', { type: 'button', onclick: () => inPopup('generate') }, icon('wand-sparkles'), t('Generate a password')),
  el('button', { type: 'button', onclick: () => inPopup('new') }, icon('plus'), t('New login')),
)
$('close').replaceWith(
  iconButton('x', t('Not now (Plaintext won’t offer this on the site again today)'), () => ask('quiet').catch(() => {})),
)

/** Never here, for all the site's lists: asked first, as it stays so until the person undoes it in the settings. */
function askNever() {
  const no = el('button', { type: 'button', onclick: () => load() }, t('Cancel'))
  const yes = el('button', { type: 'button', class: 'primary', onclick: () => ask('never').catch((e) => ($('msg').textContent = t(e.message))) }, t('Never show it'))
  $('find').hidden = $('foot').hidden = true
  $('rows').replaceChildren(el('li', { class: 'never' }, el('p', {}, t('Never show Plaintext’s list on {site}?', { site })), el('p', { class: 'muted' }, t('You can bring it back in Plaintext’s settings.')), el('div', {}, no, yes)))
  no.focus()
}
$('never').append(iconButton('eye-off', t('Never show the list on this site'), askNever))

/** The card's height, for the frame: the content script sizes it (through the background) and only then is it seen, so
 *  not before its rows are drawn. Hidden meanwhile (kept for the next time), it has none to tell. */
function size() {
  const h = $('card').getBoundingClientRect().height
  if (h && list) ask('size', { h: none ? 0 : Math.ceil(h) + 32 }).catch(() => {})
}

// From the field with ↓: the first row. ↑ and ↓ move along, Escape goes back to the field. Not with a press of the mouse,
// whose click is on its way: the list would scroll under it. (Browsers give the frame the focus before the press or after.)
let pressed = 0
addEventListener('pointerdown', () => (pressed = Date.now()), true)
addEventListener('focus', () => {
  const first = () => Date.now() - pressed > 400 && !document.activeElement?.closest?.('button, input') && document.querySelector('.pick:not(:disabled)')?.focus()
  if (document.querySelector('.card:hover')) setTimeout(first, 60)
  else first()
})
addEventListener('keydown', (e) => {
  const typing = document.activeElement?.localName === 'input'
  const all = [...document.querySelectorAll('.find input, .pick:not(:disabled), .never button, .foot:not([hidden]) button, #never:not([hidden]) button, .head > button')]
  const i = all.indexOf(document.activeElement)
  if (e.isComposing) return
  if (e.key === 'Escape' && typing && document.activeElement.value) {
    document.activeElement.value = ''
    document.activeElement.dispatchEvent(new Event('input'))
  } else if (e.key === 'Escape') ask('close').catch(() => {})
  else if (e.key === 'Enter' && typing) document.querySelector('.pick:not(:disabled)')?.click()
  else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') all[(i + (e.key === 'ArrowDown' ? 1 : all.length - 1)) % all.length]?.focus()
  else if (!typing && (e.key === 'Home' || e.key === 'End')) all[e.key === 'Home' ? 0 : all.length - 1]?.focus()
  else {
    // Typing on a row goes to the search.
    if (!typing && e.key.length === 1 && e.key !== ' ' && !e.ctrlKey && !e.metaKey && !e.altKey) document.querySelector('.find input')?.focus()
    return
  }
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
  if (msg.typed != null) {
    typed = msg.typed.trim().toLowerCase()
    return list && draw()
  }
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

load().then(() => new ResizeObserver(size).observe($('card')))

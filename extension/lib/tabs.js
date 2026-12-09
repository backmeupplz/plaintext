// Filling a tab, for both backgrounds: background.js (Chrome and Firefox, the
// vaults in WebAssembly) and safari.js (the Plaintext app's vaults).

export function fail(name, message) {
  const e = new Error(message)
  e.name = name
  return e
}

/** The tab's address as the browser reports it, when it's a web page. */
export async function tabPage(tabId) {
  const tab = await chrome.tabs.get(tabId)
  return /^https?:/.test(tab.url ?? '') ? tab.url : null
}

export function hostOf(url) {
  try {
    return new URL(url).host
  } catch {
    return null
  }
}

const CONTENT = ['lib/fields.js', 'content.js']

/** Ask the content script in the tab's top frame. */
export async function fillTab(tabId, request) {
  const ask = () => chrome.tabs.sendMessage(tabId, request, { frameId: 0 })
  try {
    return await ask()
  } catch {
    // Opened before the extension was installed: no content script yet.
    // A page the browser keeps extensions out of (its own store, say) or a closed tab: not the browser's own words.
    const no = () => {
      throw fail('refused', 'The browser doesn’t let Plaintext into this page, so it can’t fill it.')
    }
    await chrome.scripting.executeScript({ target: { tabId, frameIds: [0] }, files: CONTENT }).catch(no)
    return ask().catch(no)
  }
}

/** Fill a login into the tab. `creds(page)` gives `{ username, password }` if
 *  the login is saved for `page`, and throws if it isn't. `code()` gives the
 *  login's one-time code (or null), asked only once the page has a field for
 *  it and `creds` has passed. */
export async function fillLogin(tabId, creds, code) {
  const page = await tabPage(tabId)
  if (!page) throw fail('refused', 'Plaintext fills only web pages (http and https).')
  const c = await creds(page)
  let r = await fillLoginIn(tabId, 0, page, c, creds, code)
  // No form in the page itself: a frame of the page's own origin, whose content is the site's whoever framed it.
  // Never another origin's, even one of the same site (a tenant's subdomain in an ad's frame, say).
  if (r?.result === 'no-form') {
    for (const f of await frames(tabId, page)) {
      const got = await fillLoginIn(tabId, f.frameId, f.url, c, creds, code)
      // A frame that went away or didn't answer hides none after it.
      if (!got) continue
      r = got
      if (r.result !== 'no-form') break
    }
  }
  if (r?.result === 'moved' || r?.needActions || r?.needCode) throw fail('refused', 'The page changed before Plaintext could fill it. Try again.')
  if (r?.result === 'no-code') throw fail('no_form', 'This login has no one-time code to fill.')
  if (r?.result !== 'filled') throw fail('no_form', "Plaintext couldn't find a login form on this page.")
}

/** One frame's fill: the form's destinations and the one-time code are asked about as that frame needs them. */
async function fillLoginIn(tabId, frameId, url, c, creds, code) {
  const req = { action: 'fill', username: c.username, password: c.password, origin: new URL(url).origin }
  const ask = () => (frameId === 0 ? fillTab(tabId, req) : chrome.tabs.sendMessage(tabId, req, { frameId }).catch(() => null))
  let r = await ask()
  // The form posts somewhere else: fill only if the login is saved for that site too.
  if (r?.needActions) {
    for (const action of r.needActions) {
      if (!/^https?:\/\//i.test(action)) throw fail('refused', "This form sends what you type somewhere other than a web page, so Plaintext won't fill it.")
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

/** The tab's other frames with `page`'s origin, `{ frameId, url }`, each now with the content script, which is put
 *  there only now that a fill needs it, and only there. The address is the frame's own document's, read in an
 *  extension world, where the page can't change what `location` says; a sandboxed frame (an opaque origin) and
 *  `about:blank` or `srcdoc` frames aren't listed. */
async function frames(tabId, page) {
  const origin = new URL(page).origin
  const found = await chrome.scripting
    .executeScript({ target: { tabId, allFrames: true }, func: () => (/^https?:$/.test(location.protocol) && window.origin === location.origin ? location.href : null) })
    .catch(() => [])
  const out = found.filter((f) => f.frameId !== 0 && typeof f.result === 'string' && new URL(f.result).origin === origin).map((f) => ({ frameId: f.frameId, url: f.result }))
  if (out.length) await chrome.scripting.executeScript({ target: { tabId, frameIds: out.map((f) => f.frameId) }, files: CONTENT }).catch(() => {})
  return out
}

/** A page that may take a card: https, or this computer (as browsers count a secure context). */
const secure = (url) => {
  const u = new URL(url)
  return u.protocol === 'https:' || ['localhost', '127.0.0.1', '[::1]'].includes(u.hostname) || u.hostname.endsWith('.localhost')
}

/** Fill a card's or an identity's fields (lib/fields.js `profile`): into the page, or else into a frame of the
 *  page's own origin. Never a frame from another origin, a payment provider's included. */
export async function fillForm(tabId, { kind, values }) {
  const page = await tabPage(tabId)
  if (!page) throw fail('refused', 'Plaintext fills only web pages (http and https).')
  if (kind === 'card' && !secure(page)) throw fail('refused', 'Plaintext fills cards only into secure (https) pages.')
  const req = { action: 'fillForm', kind, values, origin: new URL(page).origin }
  let r = await fillTab(tabId, req)
  if (r?.result === 'no-form') {
    for (const f of await frames(tabId, page)) {
      const got = await chrome.tabs.sendMessage(tabId, req, { frameId: f.frameId }).catch(() => null)
      if (!got) continue
      r = got
      if (r.result !== 'no-form') break
    }
  }
  if (r?.result === 'insecure') throw fail('refused', 'Plaintext fills cards only into secure (https) pages.')
  if (r?.result === 'moved') throw fail('refused', 'The page changed before Plaintext could fill it. Try again.')
  if (r?.result !== 'filled') throw fail('no_form', kind === 'card' ? "Plaintext couldn't find card fields on this page." : "Plaintext couldn't find name or address fields on this page.")
}

/** The kinds of item besides logins the tab's page has fields for ('card', 'identity'). */
export const formKinds = (tabId) => chrome.tabs.sendMessage(tabId, { action: 'formKinds' }, { frameId: 0 }).then((k) => (Array.isArray(k) ? k : []), () => [])

// The login last filled in each tab, so a one-time-code step after the
// password step offers that login's code first. Only an order (ids, no
// secrets): filling still checks the login is saved for the page, and a
// storage failure just leaves the order as it was.
const FILLED_FOR_MS = 10 * 60_000

export const rememberFill = (tabId, key, vault, id) => chrome.storage.session.set({ [`filled:${tabId}`]: { key, vault, id, at: Date.now() } }).catch(() => {})

/** The page's rows with the login just filled in this tab first, if it's one of them. */
export async function filledFirst(tabId, rows) {
  if (tabId == null) return rows
  const k = `filled:${tabId}`
  const f = (await chrome.storage.session.get(k).catch(() => ({})))[k]
  if (!f) return rows
  if (Date.now() - f.at > FILLED_FOR_MS) {
    chrome.storage.session.remove(k).catch(() => {})
    return rows
  }
  const i = rows.findIndex((r) => r.here && r.account === f.key && r.vault === f.vault && r.id === f.id)
  return i > 0 ? [rows[i], ...rows.slice(0, i), ...rows.slice(i + 1)] : rows
}

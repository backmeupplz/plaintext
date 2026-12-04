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

/** Ask the content script in the tab's top frame (never an iframe). */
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
    await chrome.scripting.executeScript({ target: { tabId, frameIds: [0] }, files: ['content.js'] }).catch(no)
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
  const req = { action: 'fill', username: c.username, password: c.password, origin: new URL(page).origin }
  let r = await fillTab(tabId, req)
  // The form posts somewhere else: fill only if the login is saved for that site too.
  if (r?.needActions) {
    for (const action of r.needActions) {
      if (!/^https?:\/\//i.test(action)) throw fail('refused', "This form sends what you type somewhere other than a web page, so Plaintext won't fill it.")
      await creds(action)
    }
    req.allowActions = r.needActions
    r = await fillTab(tabId, req)
  }
  if (r?.needCode) {
    req.code = (await code()) ?? ''
    r = await fillTab(tabId, req)
  }
  if (r?.result === 'moved' || r?.needActions || r?.needCode) throw fail('refused', 'The page changed before Plaintext could fill it. Try again.')
  if (r?.result === 'no-code') throw fail('no_form', 'This login has no one-time code to fill.')
  if (r?.result !== 'filled') throw fail('no_form', "Plaintext couldn't find a login form on this page.")
}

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

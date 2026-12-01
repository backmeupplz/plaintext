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
 *  the login is saved for `page`, and throws if it isn't. */
export async function fillLogin(tabId, creds) {
  const page = await tabPage(tabId)
  if (!page) throw fail('refused', 'Plaintext fills only web pages (http and https).')
  const c = await creds(page)
  const origin = new URL(page).origin
  let r = await fillTab(tabId, { action: 'fill', username: c.username, password: c.password, origin })
  // The form posts somewhere else: fill only if the login is saved for that site too.
  if (r?.needActions) {
    for (const action of r.needActions) {
      if (!/^https?:\/\//i.test(action)) throw fail('refused', "This form sends what you type somewhere other than a web page, so Plaintext won't fill it.")
      await creds(action)
    }
    r = await fillTab(tabId, { action: 'fill', username: c.username, password: c.password, origin, allowActions: r.needActions })
  }
  if (r?.result === 'moved') throw fail('refused', 'The page changed before Plaintext could fill it. Try again.')
  if (r?.result !== 'filled') throw fail('no_form', "Plaintext couldn't find a login form on this page.")
}

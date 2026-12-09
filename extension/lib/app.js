// The vaults of the Plaintext app on this computer, for both backgrounds that use
// them: safari.js (always) and background.js (once paired with the Windows app,
// DESIGN "Unlocking through the desktop app"). Every question goes to the app,
// which answers it; nothing is kept here, not even while unlocked. Signing in,
// syncing and saving logins happen in the app.
import { fail, filledFirst, fillLogin, fillTab, hostOf, rememberFill, tabPage } from './tabs.js'

/** The page messages answered by asking the app with `native(action, args)`;
 *  `copied()` arranges for a copied secret to be cleared. */
export function appMode(native, copied) {
  async function list(tabId, query) {
    const page = tabId == null ? null : await tabPage(tabId).catch(() => null)
    const { rows, several } = await native('list', { page, query })
    return { page: page && hostOf(page), rows: await filledFirst(tabId, rows), several }
  }

  async function fill(tabId, key, vault, id) {
    const code = async () => {
      const { totp: spec } = await native('item', { key, vault, id })
      return spec ? ((await native('totp', { spec }))?.[0] ?? null) : null
    }
    await fillLogin(tabId, (page) => native('fill', { key, vault, id, page }), code)
    await rememberFill(tabId, key, vault, id)
    return true
  }

  async function fromPage(msg) {
    switch (msg.action) {
      case 'status':
      case 'unlock':
      case 'lock':
      case 'item':
      case 'generate':
      case 'totp':
        return native(msg.action, msg)
      case 'copied':
        return copied()
      // The full view is the app's own window here.
      case 'openApp':
        return native('open')
      case 'list':
        return list(msg.tabId, msg.query ?? '')
      case 'fill':
        return fill(msg.tabId, msg.key, msg.vault, msg.id)
      case 'signupField':
        return chrome.tabs.sendMessage(msg.tabId, { action: 'signupField' }, { frameId: 0 }).then((r) => r === true, () => false)
      case 'fillPassword': {
        if (!(await tabPage(msg.tabId))) throw fail('refused', 'Plaintext fills only web pages (http and https).')
        const r = await fillTab(msg.tabId, { action: 'fillNew', password: msg.password })
        if (r?.result !== 'filled') throw fail('no_form', 'This page has no new-password field to fill.')
        return true
      }
      // The app syncs and saves logins; nothing waits for a security key here.
      case 'sync':
      case 'notices':
      case 'awaitingKey':
        return []
      case 'pending':
        return null
    }
    throw fail('refused', 'Do this in the Plaintext app.')
  }

  /** The keyboard shortcut: the page's best login, or the popup. */
  async function fillBest(tabId) {
    const { rows } = await list(tabId, '')
    const best = rows.find((r) => r.here && r.has_password)
    return best ? fill(tabId, best.account, best.vault, best.id) : chrome.action.openPopup()
  }

  return { fromPage, fillBest }
}

/** The 8 digits the extension and the app both show while pairing: the first 32
 *  bits of the SHA-256 of the secret (as hex text), as cli/src/app.rs makes them. */
export async function pairingCode(secret) {
  const h = new DataView(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(secret)))
  const n = String(h.getUint32(0) % 100_000_000).padStart(8, '0')
  return `${n.slice(0, 4)} ${n.slice(4)}`
}

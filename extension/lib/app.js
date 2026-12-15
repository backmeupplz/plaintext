// The vaults of the Plaintext app on this computer, for both backgrounds that use
// them: safari.js (always) and background.js (once paired with the Windows app,
// DESIGN "Unlocking through the desktop app"). Every question goes to the app,
// which answers it; nothing is kept here, not even while unlocked, except a
// login waiting to be saved (memory only, as in background.js). Signing in,
// syncing and saving logins happen in the app.
import { dropPending, fail, filledFirst, fillLogin, fillTab, hostOf, offerSave as keepOffer, pending, rememberFill, tabPage } from './tabs.js'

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

  /** What the app offers for a login on `page`. Locked (or not answering): kept, and asked again once the popup
   *  shows it, so a sign-up while the app is locked isn't lost. */
  const offerFor = (page) => async (username, password) => {
    try {
      const o = await native('saveOffer', { page, username, password })
      return o && { key: o.key, offer: o.offer, shown: o.username, vault: o.vault || null }
    } catch {
      return { offer: null }
    }
  }

  /** A login submitted on the tab, or a generated password filled there. */
  const offerSave = (tabId, page, username, password) => keepOffer(tabId, page, username, password, offerFor(page))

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
        // Offered now, not only after the page's submit, which a script-driven sign-up may never send.
        const page = await tabPage(msg.tabId)
        if (page) await offerSave(msg.tabId, page, r.username, msg.password)
        return true
      }
      // The app syncs and saves logins; nothing waits for a security key here.
      case 'sync':
      case 'notices':
      case 'awaitingKey':
        return []
      case 'pending': {
        let p = await pending(msg.tabId)
        if (p && !p.offer) {
          // Kept while the app was locked: ask now.
          const o = await offerFor(p.page)(p.username, p.password)
          if (!o?.offer) return dropPending(msg.tabId).then(() => null)
          p = { ...p, ...o }
          await chrome.storage.session.set({ [`pending:${msg.tabId}`]: p })
        }
        return p && { offer: p.offer, username: p.shown ?? p.username, host: hostOf(p.page), vault: p.vault ?? null }
      }
      case 'savePending': {
        const p = await pending(msg.tabId)
        if (!msg.save || !p?.offer) return dropPending(msg.tabId).then(() => null)
        // Kept until the app has it, so a failed save is offered again next time the popup opens.
        await native('saveLogin', { key: p.key, page: p.page, username: p.username, password: p.password })
        await dropPending(msg.tabId)
        return { saved: true }
      }
    }
    throw fail('refused', 'Do this in the Plaintext app.')
  }

  /** The keyboard shortcut: the page's best login, or the popup. */
  async function fillBest(tabId) {
    const { rows } = await list(tabId, '')
    const best = rows.find((r) => r.here && r.has_password)
    return best ? fill(tabId, best.account, best.vault, best.id) : chrome.action.openPopup()
  }

  return { fromPage, fillBest, offerSave }
}

/** The 8 digits the extension and the app both show while pairing: the first 32
 *  bits of the SHA-256 of the secret (as hex text), as cli/src/app.rs makes them. */
export async function pairingCode(secret) {
  const h = new DataView(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(secret)))
  const n = String(h.getUint32(0) % 100_000_000).padStart(8, '0')
  return `${n.slice(0, 4)} ${n.slice(4)}`
}

// The vaults of the Plaintext app on this computer, for both backgrounds that use
// them: safari.js (always) and background.js (once paired with the Windows app,
// DESIGN "Unlocking through the desktop app"). Every question goes to the app,
// which answers it; nothing is kept here, not even while unlocked, except a
// login waiting to be saved (memory only, as in background.js). Signing in,
// syncing and saving logins happen in the app.
import { best, fillAndGo, noteFill } from './auto.js'
import { dropPending, fail, filledFirst, fillLogin, fillTab, hostOf, offerSave as keepOffer, pending, rememberFill, shownPending, stale, tabPage, updates } from './tabs.js'

/** The page messages answered by asking the app with `native(action, args)`;
 *  `copied()` arranges for a copied secret to be cleared. */
export function appMode(native, copied) {
  async function list(tabId, query) {
    const page = tabId == null ? null : await tabPage(tabId).catch(() => null)
    const { rows, several } = await native('list', { page, query })
    return { page: page && hostOf(page), rows: await filledFirst(tabId, rows), several }
  }

  /** `opts`: lib/auto.js's (`submit`, `remember`); nothing here counts as activity anyway (the app keeps the time). */
  async function fill(tabId, key, vault, id, opts = {}) {
    // The login's own code, by its ids: on a code step on its own (Google's 2-Step Verification), the login chosen
    // on the step before, whose `fill` the app has just checked against this page.
    const code = async () => {
      const { totp: spec } = await native('item', { key, vault, id })
      return spec ? ((await native('totp', { spec }))?.[0] ?? null) : null
    }
    const { page, username } = await fillLogin(tabId, (page) => native('fill', { key, vault, id, page }), code, opts)
    await rememberFill(tabId, key, vault, id, { username, ...opts.remember })
    await noteFill(tabId, page, key, vault, id, username)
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

  /** A login submitted on the tab, or a generated password filled there (`typed`: see tabs.js `offerSave`). */
  const offerSave = (tabId, page, username, password, typed) => keepOffer(tabId, page, username, password, offerFor(page), typed)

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
        return fillAndGo(fill, msg.tabId, msg.key, msg.vault, msg.id)
      case 'signupField':
        return chrome.tabs.sendMessage(msg.tabId, { action: 'signupField' }, { frameId: 0 }).then((r) => r === true, () => false)
      case 'fillPassword': {
        if (!(await tabPage(msg.tabId))) throw fail('refused', /* i18n */ 'Plaintext fills only web pages (http and https).')
        const r = await fillTab(msg.tabId, { action: 'fillNew', password: msg.password })
        if (r?.result !== 'filled') throw fail('no_form', /* i18n */ 'This page has no new-password field to fill.')
        // Offered now, not only after the page's submit, which a script-driven sign-up may never send.
        const page = await tabPage(msg.tabId)
        if (page) await offerSave(msg.tabId, page, r.username, msg.password, true)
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
          if (!o?.offer || !updates(o, p.typed)) return dropPending(msg.tabId).then(() => null)
          p = { ...p, ...o }
          await chrome.storage.session.set({ [`pending:${msg.tabId}`]: p })
        }
        return p && shownPending(p)
      }
      case 'savePending': {
        const p = await pending(msg.tabId)
        if (!msg.save || !p?.offer) return dropPending(msg.tabId).then(() => null)
        // A password the person didn't make only ever saves a new login (background.js `savePending`): known by now,
        // nothing is saved; a login for it saved since, refused; the app not answering, kept for the next try.
        if (!p.typed) {
          const now = await offerFor(p.page)(p.username, p.password)
          if (now && now.offer == null) throw fail('locked', /* i18n */ 'Unlock the Plaintext app first, then save the login again.')
          if (!now || !updates(now, false)) await dropPending(msg.tabId)
          if (!now) return null
          if (!updates(now, false)) throw stale()
        }
        // Kept until the app has it, so a failed save is offered again next time the popup opens.
        await native('saveLogin', { key: p.key, page: p.page, username: p.username, password: p.password })
        await dropPending(msg.tabId)
        return { saved: true }
      }
    }
    throw fail('refused', /* i18n */ 'Do this in the Plaintext app.')
  }

  /** The keyboard shortcut: the page's best login, or the popup. */
  async function fillBest(tabId) {
    const { rows } = await list(tabId, '')
    const r = (await best(tabId, rows)) ?? rows.find((r) => r.here && r.has_password)
    return r ? fillAndGo(fill, tabId, r.account, r.vault, r.id) : chrome.action.openPopup()
  }

  /** What lib/auto.js signs in with. `unlock` asks the app, which asks the person (a finger, Windows Hello). */
  const ops = { list: (tabId) => list(tabId, ''), fill, unlock: () => native('unlock') }

  return { fromPage, fillBest, offerSave, ops }
}

/** The 8 digits the extension and the app both show while pairing: the first 32
 *  bits of the SHA-256 of the secret and then the app's nonce (as hex text), as
 *  cli/src/app.rs makes them. The nonce comes only once the secret is sent. */
export async function pairingCode(secret, nonce) {
  const h = new DataView(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(secret + nonce)))
  const n = String(h.getUint32(0) % 100_000_000).padStart(8, '0')
  return `${n.slice(0, 4)} ${n.slice(4)}`
}

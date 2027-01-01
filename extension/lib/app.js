// The vaults of the Plaintext app on this computer, for both backgrounds that use
// them: safari.js (always) and background.js (once paired with the Windows app,
// DESIGN "Unlocking through the desktop app"). Every question goes to the app,
// which answers it; nothing is kept here, not even while unlocked, except a
// login waiting to be saved (memory only, as in background.js). Signing in,
// syncing and editing happen in the app; the popup can add a login, and fills
// logins, cards and identities.
import { best, fillAndGo, noteFill, signInFromPopup } from './auto.js'
import { dropPending, fail, filledFirst, fillForm, fillLogin, fillTab, fillUsername, formKinds, hostOf, offerSave as keepOffer, pending, rememberFill, shownPending, signupField, siteFor, stale, tabPage, updates } from './tabs.js'

/** The page messages answered by asking the app with `native(action, args)`;
 *  `copied()` arranges for a copied secret to be cleared. */
export function appMode(native, copied) {
  /** `quiet`: a page's doing (lib/auto.js), not the person's, which the app doesn't count as use (its idle lock). */
  async function list(tabId, query, quiet = false) {
    const page = tabId == null ? null : await tabPage(tabId).catch(() => null)
    const { rows, several } = await native('list', { page, query, ...(quiet && { quiet }) })
    return { page: page && hostOf(page), rows: await filledFirst(tabId, rows), several }
  }

  /** The browser's own sign-in box (lib/auto.js `onBox`): the rows for `page`, which isn't the tab's yet, and the
   *  username and password of one of them, if it's saved for `page`. */
  const listFor = async (page) => (await native('list', { page, query: '', quiet: true })).rows
  const creds = (page, { key, vault, id }, quiet) => native('fill', { key, vault, id, page, ...(quiet && { quiet }) })

  /** `opts`: lib/auto.js's (`submit`, `quiet`, `remember`); the app keeps the idle time, and `quiet` (a page load's
   *  sign-in) tells it this isn't the person using it. */
  async function fill(tabId, key, vault, id, opts = {}) {
    const quiet = opts.quiet ? { quiet: true } : {}
    // The login's own code, by its ids: on a code step on its own (Google's 2-Step Verification), the login chosen
    // on the step before, whose `fill` the app has just checked against this page.
    const code = async () => {
      const { totp: spec } = await native('item', { key, vault, id, ...quiet })
      return spec ? ((await native('totp', { spec }))?.[0] ?? null) : null
    }
    const { page, username } = await fillLogin(tabId, (page) => native('fill', { key, vault, id, page, ...quiet }), code, opts)
    await rememberFill(tabId, key, vault, id, { username, ...opts.remember })
    await noteFill(tabId, page, key, vault, id, username)
    return true
  }

  /** A card or an identity, picked in the popup, or a card in the page's own list (`picked`, its name): the app's item,
   *  filled as background.js fills its own. */
  const fillItem = async (tabId, key, vault, id, picked, frame) => (await fillForm(tabId, await native('item', { key, vault, id }), picked, frame), true)

  /** What the app offers for a login on `page`. Locked (or not answering): kept, and asked again once the popup
   *  shows it, so a sign-up while the app is locked isn't lost. `quiet`: asked for the page's own submit. */
  const offerFor = (page, quiet = false) => async (username, password) => {
    try {
      const o = await native('saveOffer', { page, username, password, ...(quiet && { quiet }) })
      return o && { key: o.key, offer: o.offer, shown: o.username, vault: o.vault || null }
    } catch {
      return { offer: null }
    }
  }

  /** A login submitted on the tab (`typed`: see tabs.js `offerSave`): the page's doing, not the person using the app. */
  const offerSave = (tabId, page, username, password, typed) => keepOffer(tabId, page, username, password, offerFor(page, true), typed)

  /** A generated value was used: the app notes it in its history. One from before it had one refuses, which is no
   *  reason to fail what the person did. */
  const used = (value, username, page) => native('generated', { value, username: Boolean(username), page: page ?? '' }).then(() => true, () => false)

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
      case 'signInWith':
        return signInFromPopup((await list(msg.tabId, '')).rows, msg)
      case 'fillForm':
        return fillItem(msg.tabId, msg.key, msg.vault, msg.id)
      case 'formKinds':
        return formKinds(msg.tabId)
      case 'signupField':
        return signupField(msg.tabId)
      case 'fillUsername': {
        await fillUsername(msg.tabId, msg.username)
        if (msg.generated) await used(msg.username, true, await siteFor(msg.tabId))
        return true
      }
      // The app keeps the history, and shows it.
      case 'recordGenerated':
        return used(msg.value, msg.username, await siteFor(msg.tabId, msg.site))
      case 'ownNames':
        return native('ownNames')
      case 'fillPassword': {
        if (!(await tabPage(msg.tabId))) throw fail('refused', /* i18n */ 'Plaintext fills only web pages (http and https).')
        const r = await fillTab(msg.tabId, { action: 'fillNew', password: msg.password })
        if (r?.result !== 'filled') throw fail('no_form', /* i18n */ 'This page has no new-password field to fill.')
        // Offered now, not only after the page's submit, which a script-driven sign-up may never send.
        const page = await tabPage(msg.tabId)
        await used(msg.password, false, await siteFor(msg.tabId))
        if (page) await keepOffer(msg.tabId, page, r.username, msg.password, offerFor(page), true)
        return true
      }
      // The popup's New login (Edit stays in the app): the app makes the login's id and takes only these fields, so
      // this never changes another item. (On a 507 the Windows app keeps the login but answers 'refused', so the
      // popup turns its Save off; Safari's keeps nothing and answers 'server', and Save stays on. Safari's makes the id
      // when the editor opens (safari.js), so that Save again edits a login whose answer got lost.)
      case 'vaults':
        return native('vaults')
      case 'newItemId':
        return null
      case 'putItem': {
        if (!msg.fresh) break
        const it = msg.item ?? {}
        return native('addLogin', { key: msg.key, vault: msg.vault, ...(msg.id && { id: msg.id }), title: it.title ?? '', username: it.username ?? '', password: it.password ?? '', url: it.urls?.[0] ?? '', notes: it.notes ?? '', exact: Boolean(it.exact_host) })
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
  const ops = {
    list: (tabId) => list(tabId, '', true),
    fill,
    fillItem,
    listFor,
    creds,
    unlock: () => native('unlock'),
    newPassword: async (tabId, recipe) => fromPage({ action: 'fillPassword', tabId, password: (await native('generate', { recipe })).password }),
  }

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

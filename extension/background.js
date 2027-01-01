// The extension's background: it holds the unlocked accounts and is the only
// place that talks to Plaintext's core (Rust, as WebAssembly). Pages ask it
// things by message; it checks who is asking before answering.
//
// Storage:
//   local    accounts [{key, server, username, sealed, trust, seckeys}]  (Secret Key sealed under the password;
//            trust: the token that spares this browser the account's security key, if it needs one;
//            seckeys: {salt, account_id, keys: [{name, cred, session, sealed, added}]}, the security
//            keys that unlock it here, each sealing a session of its own (DESIGN "Security keys"))
//            local:<key>  this device's vault and keyring copies, sealed with the Account Key
//            settings {lockMinutes, clipboardSeconds, newExact, passkeys, passkeyPick}  passkeys: this browser's own
//            accounts answer pages' passkey calls; passkeyPick: one picked in the list on a page signs in without the
//            prompt (both off unless the person turns them on)
//            app {id, secret}  the pairing with the Plaintext app on this computer: while it's set, every page
//            question goes to the app instead (lib/app.js, DESIGN "Unlocking through the desktop app")
//            appPasskeys, appFrames  whether the app answers pages' passkey calls, and those of another site's frames
//            appVersion  the app's version when it last answered, for the popup to compare with this one's when it doesn't
//            pin {<key>: the PIN sealed under that account's key}  *Unlock with a PIN* is on (DESIGN)
//   session  session:<key>  token + Account Key while unlocked (memory only, gone when the browser closes)
//            lockAt, lastSync, pending:<tabId> (a submitted login waiting for the user to save it)
//            pushDue [{key, vault}] the vaults the popup's Saves kept changes in, for its quiet refresh (or the alarm) to push
//            signin:<key> a sign-in waiting for the account's security key (holds the Account Unlock Key)
//            pin {sealed, tries, ids: {<key>: session id}}  the sessions the PIN opens, sealed under it; locking leaves
//            this one. Without `sealed` it opens nothing, and `ids` says which sessions the next unlock ends
//            pairing {id, secret} a pairing with the app whose code is showing in Settings
//   local    rev:<key>  a new value with each write of local:<key>, here or by the full view (app.html, the web
//            app's pages), which opens the same accounts from session:<key> and keeps their copies too
import init, { Account, Generated, PendingSignIn, brandTile, checkPassword, generate, insecureUrl, itemBrand, newItemId, openForKey, passkeyAsked, passkeyOrder, pinArm, pinOpen, pinSet, sealForKey, setNewLoginsExact, shownSections, strength, totp } from './pkg/plaintext_wasm.js'
import { appMode, pairingCode } from './lib/app.js'
import { AUTO, best, boxAnswer, boxPick, boxQuiet, boxShows, boxWent, fillAndGo, fromLoginPage, fromPickerFrame, noteFill, onBox, onPasskeyWaiting, onPickerPort, pickerFrame, signInFromPopup } from './lib/auto.js'
import { send } from './lib/net.js'
import { generatedHistory } from './lib/generated.js'
import { badge, dropPending, fail, filledFirst, fillForm, fillLogin, fillTab, fillUsername, formKinds, hostOf, loginPage, offerSave, pending, rememberFill, said, shownPending, signupField, siteFor, stale, tabPage, updates, words } from './lib/tabs.js'

const ready = init({ module_or_path: chrome.runtime.getURL('pkg/plaintext_wasm_bg.wasm') })
const FIREFOX = chrome.runtime.getURL('').startsWith('moz-extension:')
const DEVICE = `${FIREFOX ? 'Firefox' : 'Chrome'} extension`
/** What the Plaintext app calls this browser in its prompts. */
const BRANDS = navigator.userAgentData?.brands ?? []
const BROWSER = FIREFOX ? 'Firefox' : BRANDS.some((b) => b.brand === 'Microsoft Edge') ? 'Edge' : BRANDS.some((b) => b.brand.startsWith('Opera')) ? 'Opera' : 'Chrome'
const HOST = 'com.borodutch.plaintext'
/** The server forgets a sign-in waiting for its security key after 5 minutes. */
const SIGNIN_FOR_MS = 5 * 60_000
/** The RP ID of the credentials that unlock: a host no web page can have (RFC 6761
 *  reserves .invalid), so no website can ask the key for their secret. */
const KEY_RP = 'plaintext.invalid'

chrome.storage.session.setAccessLevel?.({ accessLevel: 'TRUSTED_CONTEXTS' })
// Content scripts never read storage, so a page's compromised renderer gets nothing from `local` either: not the
// sealed Secret Key, the trust token or the app pairing. Chrome only; Firefox has no access levels (DESIGN).
chrome.storage.local.setAccessLevel?.({ accessLevel: 'TRUSTED_CONTEXTS' })?.catch?.((e) => console.warn('Plaintext: storage.local stays readable by content scripts', e))

const open = new Map() // key -> Account (wasm)
/** What this background last saw of each account in `open`: its session:<key> and the rev:<key> of its copies. */
const seen = new Map()
let chain = Promise.resolve()
/** One core call at a time: a Rust session can't serve two at once. Also one at a time with the full view's
 *  (web/core.js `shared`), whose changes this picks up first, so neither writes over the other's copies. */
function serial(fn) {
  const run = chain.then(() =>
    navigator.locks.request('plaintext-core', async () => {
      await dropChanged()
      return fn()
    }),
  )
  chain = run.catch(() => {})
  return run
}

/** Drop the open accounts the full view changed (a newer copy, or another session): `account` opens them again. */
async function dropChanged() {
  if (!open.size) return
  const keys = [...open.keys()]
  const s = await chrome.storage.session.get(keys.map((k) => `session:${k}`))
  const r = await chrome.storage.local.get(keys.map((k) => `rev:${k}`))
  for (const k of keys) {
    const w = seen.get(k)
    if (w && w.state === s[`session:${k}`] && w.rev === (r[`rev:${k}`] ?? null)) continue
    open.get(k).free()
    open.delete(k)
    seen.delete(k)
  }
}

const local = async (k) => (await chrome.storage.local.get(k))[k]
const session = async (k) => (await chrome.storage.session.get(k))[k]
const accounts = async () => (await local('accounts')) ?? []
/** The history of generated values, opened with the sessions the browser holds: never behind the core's queue. */
const history = generatedHistory({
  get: local,
  set: (k, v) => chrome.storage.local.set({ [k]: v }),
  del: (k) => chrome.storage.local.remove(k),
  keys: async () => (await accounts()).map((a) => a.key),
  // Opened for each question, so no key outlives a lock here.
  close: (all) => all.forEach(([, g]) => g.free()),
  open: async () => {
    await ready
    const s = await chrome.storage.session.get(null)
    return (await accounts()).flatMap((a) => (s[`session:${a.key}`] ? [[a.key, Generated.restore(s[`session:${a.key}`])]] : []))
  },
})
const settings = async () => ({ lockMinutes: 10, clipboardSeconds: 90, newExact: true, passkeys: false, passkeyPick: false, ...(await local('settings')) })
/** `lockMinutes` with no idle time: only when this device locks (where the browser says so) or the browser closes. */
const ON_DEVICE_LOCK = -1

async function save(key, acct) {
  const rev = crypto.randomUUID()
  await chrome.storage.local.set({ [`local:${key}`]: acct.localState(), [`rev:${key}`]: rev })
  if (open.get(key) === acct && seen.has(key)) seen.get(key).rev = rev
}

async function remember(a, acct) {
  const state = acct.sessionState()
  open.set(a.key, acct)
  seen.set(a.key, { state, rev: (await local(`rev:${a.key}`)) ?? null })
  await chrome.storage.session.set({ [`session:${a.key}`]: state })
}

/** The server's notice, until it's dismissed: said to be from the server, as plain text. No network. */
function notice(a, acct) {
  const n = JSON.parse(acct.notice())
  return n && { ...said(/* i18n */ 'A notice from {server}: {text}', { server: hostOf(a.server), text: n.text }), key: a.key, notice: n.id, url: n.url }
}

/** Sync, keep this device's copies, and return what the user should know:
 *  `{ text, key, vault, about, unsent }`, where `vault` is one the problem offers
 *  to leave, `about` the vault it's about, and `unsent` a vault whose changes
 *  here can't be sent. */
async function sync(a, acct) {
  let problems
  try {
    // The client's text starts lower case ("vault Team wasn't updated…"); other
    // problems (one starting with a username, say) are shown as they are.
    problems = JSON.parse(await acct.sync()).map((p) => ({ text: p.text.charAt(0).toUpperCase() + p.text.slice(1), key: a.key, vault: p.leave, about: p.vault, unsent: p.unsent }))
    const n = notice(a, acct)
    if (n) problems.unshift(n)
    // Kept for `notices`: an account picked up again after the browser suspended us has none until a sync.
    await chrome.storage.session.set({ [`notice:${a.key}`]: n })
  } catch (e) {
    // The server ended the session (expired, or signed out elsewhere): unlock again.
    if (e.name === 'signed_out') await forget(a.key)
    throw e
  }
  await save(a.key, acct)
  await chrome.storage.session.set({ lastSync: Date.now() })
  // It sent what the popup's Saves kept here too (`pushDue`).
  const due = (await session('pushDue')) ?? []
  if (due.some((d) => d.key === a.key)) await chrome.storage.session.set({ pushDue: due.filter((d) => d.key !== a.key) })
  return problems
}

/** End an account's session on the server too, so a copied token stops working. */
async function signOut(a) {
  const state = await session(`session:${a.key}`)
  if (state) await logout(a, JSON.parse(state).token)
  await forget(a.key)
}

/** Log a session out, unless a security key's copy holds it: that one outlives
 *  locking, or the key would stop working. Not waited for: an unreachable
 *  server mustn't hold anything up. */
async function logout(a, token) {
  const id = await sessionId(token)
  if (a.seckeys?.keys.some((k) => k.session === id)) return
  send('POST', `${a.server}/v1/logout`, token).catch(() => {})
}

/** Drop an account's unlocked session here (its local copies stay). */
async function forget(key) {
  open.get(key)?.free()
  open.delete(key)
  seen.delete(key)
  await chrome.storage.session.remove([`session:${key}`, `notice:${key}`])
  const p = await session('pin')
  // Sealed again for what's still open, or opened next (`armPin`).
  if (p?.ids[key]) await chrome.storage.session.set({ pin: { ...p, sealed: null } }).then(armSoon)
}

/** An unlocked account, picked up again if the browser suspended us: from
 *  this device's copies with no network, or from the server if there are none. */
async function account(a) {
  if (open.has(a.key)) return open.get(a.key)
  const state = await session(`session:${a.key}`)
  if (!state) return null
  await ready
  const { [`local:${a.key}`]: copies, [`rev:${a.key}`]: rev = null } = await chrome.storage.local.get([`local:${a.key}`, `rev:${a.key}`])
  let acct
  if (copies) {
    acct = Account.restore(send, a.server, state, copies)
  } else {
    try {
      acct = await Account.resume(send, a.server, state)
    } catch (e) {
      if (e.name === 'signed_out') await forget(a.key)
      throw e
    }
  }
  open.set(a.key, acct)
  seen.set(a.key, { state, rev })
  return acct
}

/** Every unlocked account; one that can't be picked up doesn't hide the others. */
async function unlocked() {
  const out = []
  for (const a of await accounts()) {
    const acct = await account(a).catch(() => null)
    if (acct) out.push([a, acct])
  }
  return out
}

/** `atLeast` ms: the full view's upload or import, whose next word may be a minute away in a hidden tab. */
async function touch(atLeast = 0) {
  const { lockMinutes } = await settings()
  await chrome.storage.session.set({ lockAt: lockMinutes === ON_DEVICE_LOCK ? Number.MAX_SAFE_INTEGER : Date.now() + Math.max(lockMinutes * 60_000, atLeast) })
  chrome.alarms.create('autolock', { periodInMinutes: 1 })
}

/** Lock at once: the sessions leave storage before anything else, so neither the full view nor a call still
 *  holding the core (an upload of the full view's, say) can pick them up again. The rest of locking waits its turn. */
async function lockNow() {
  const all = await chrome.storage.session.get(null)
  // What it read, not what an unlock wrote since: that one stays, as if it came after. So does what the PIN opens.
  await chrome.storage.session.remove(Object.keys(all).filter((k) => k !== 'pin' && !k.startsWith('passkey:')))
  chrome.alarms.clear('autolock')
  serial(() => lock(all)).catch(() => {})
}

/** `all`: what storage.session held, which `lockNow` took out already. */
async function lock(all = null) {
  for (const acct of open.values()) acct.free()
  open.clear()
  seen.clear()
  if (!all) {
    all = await chrome.storage.session.get(null)
    await chrome.storage.session.remove(Object.keys(all).filter((k) => k !== 'pin' && !k.startsWith('passkey:')))
    chrome.alarms.clear('autolock')
  }
  // Sign-ins the server finished hold sessions and trust: end them, not just forget them.
  for (const [k, p] of Object.entries(all)) {
    const done = k.startsWith('signin:') && p && JSON.parse(p.state).done
    if (done) await endSession(p.server, done[0])
  }
  // The save offers went with storage.session; so do their badges.
  for (const k of Object.keys(all)) if (k.startsWith('pending:')) await badge(Number(k.slice(8)), false)
  // End the sessions on the server too, so a copied token stops working. Not the ones the PIN opens again.
  const p = await session('pin')
  for (const a of await accounts()) {
    const state = all[`session:${a.key}`]
    if (!state) continue
    const { token } = JSON.parse(state)
    if (!p?.sealed || p.ids[a.key] !== (await sessionId(token))) await logout(a, token)
  }
}

/** Someone is using the full view (web/core.js `nudge`): the idle time starts again, while anything is unlocked. */
async function touchFromView(busy) {
  const s = await chrome.storage.session.get(null)
  if (s.lockAt && Date.now() > s.lockAt) await lockNow()
  else if (Object.keys(s).some((k) => k.startsWith('session:'))) await touch(busy ? 2 * 60_000 : 0)
  return true
}

/** `how`: `lockNow` outside the core's queue, where a call may still be using the accounts. */
async function lockIfIdle(how = lock) {
  const at = await session('lockAt')
  if (at && Date.now() > at) await how()
}

// Locking the screen locks Plaintext (UI.md "Settings"), where the browser says so: Chrome and Edge do, Firefox may not.
chrome.idle?.onStateChanged.addListener((state) => state === 'locked' && session('lockAt').then((at) => at && lockNow()))

chrome.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name === 'autolock') session('lockAt').then((at) => at && (Date.now() > at ? lockNow() : serial(pushLeft).catch(() => {})))
  if (alarm.name === 'signin-expire') serial(awaitingKey)
  if (alarm.name === 'clear-clipboard') clearClipboard()
})

// ---------- Clipboard ----------

// Clears unconditionally: checking that it still holds what we copied would
// need permission to read the clipboard. Chrome's background has no page, so
// it borrows an offscreen document; Firefox's background is a page.
async function clearClipboard() {
  if (globalThis.document) return wipe()
  try {
    await chrome.offscreen.createDocument({ url: 'offscreen.html', reasons: ['CLIPBOARD'], justification: 'Clear a copied password a while after the copy' })
  } catch {
    // Already open.
  }
  await chrome.runtime.sendMessage({ action: 'wipe-clipboard' })
  await chrome.offscreen.closeDocument().catch(() => {})
}

function wipe() {
  const onCopy = (e) => {
    e.clipboardData.setData('text/plain', '')
    e.preventDefault()
  }
  document.addEventListener('copy', onCopy)
  document.execCommand('copy')
  document.removeEventListener('copy', onCopy)
}

// ---------- Saving a submitted login ----------

/** What to offer for a login on `page`: the account that already has this login, otherwise the first one. */
async function offerFor(page, username, password) {
  let pick = null
  for (const [a, acct] of await unlocked()) {
    const offer = acct.saveOffer(page, username, password)
    if (offer === 'known') return null
    // `none`: no username, and no single login of this site it could be for.
    if (offer === 'none') continue
    if (!pick || offer === 'update') pick = { key: a.key, offer, shown: acct.saveTarget(page, username) ?? username, vault: acct.saveVault(page, username) ?? null }
  }
  return pick
}

async function savePending(tabId, yes) {
  const p = await pending(tabId)
  await dropPending(tabId)
  if (!yes || !p) return null
  const [a, acct] = (await unlocked()).find(([x]) => x.key === p.key) ?? []
  if (!acct) throw fail('locked', /* i18n */ 'Unlock Plaintext first, then sign in on the page again to save the login.')
  // A password the person didn't make was offered as a new login, and only ever saves one: should a login for it have
  // been saved since, it's refused, and should it be known by now (in any vault, a shared one's too), nothing is saved.
  if (!p.typed) {
    const now = acct.saveOffer(p.page, p.username, p.password)
    if (now === 'known') return null
    if (!updates({ offer: now }, false)) throw stale()
  }
  try {
    setNewLoginsExact((await settings()).newExact)
    await acct.saveLogin(p.page, p.username, p.password)
  } catch (e) {
    // Nothing was made (no vault to save into, say).
    if (e.name === 'refused' || e.name === 'not_found') throw e
    // Made here but not sent: kept on this device and sent at the next sync.
    await save(a.key, acct)
    if (e.name === 'network') return { queued: true }
    if (e.name === 'signed_out') {
      await forget(a.key)
      throw fail(e.name, /* i18n */ 'Your session ended. The login is kept on this device and sent after you unlock Plaintext again.')
    }
    throw fail(e.name, /* i18n */ '{error}. The login is kept on this device and Plaintext tries again at the next sync.', { error: e.message })
  }
  await save(a.key, acct)
  return { saved: true }
}

// ---------- Pages ----------

/** `opts`: lib/auto.js's (`submit`, `remember`, and `quiet` for a sign-in a page load started, which isn't someone
 *  using Plaintext, so the idle lock isn't put off). */
async function fill(tabId, key, vault, id, opts = {}) {
  const [, acct] = (await unlocked()).find(([a]) => a.key === key) ?? []
  if (!acct) throw fail('locked', /* i18n */ 'Unlock Plaintext first.')
  const code = () => {
    const spec = JSON.parse(acct.item(vault, id)).totp
    return spec ? (JSON.parse(totp(spec, Date.now() / 1000) ?? 'null')?.[0] ?? null) : null
  }
  const { page, username } = await fillLogin(tabId, (page) => JSON.parse(acct.fill(vault, id, page)), code, opts)
  await rememberFill(tabId, key, vault, id, { username, ...opts.remember })
  await noteFill(tabId, page, key, vault, id, username)
  if (!opts.quiet) await touch()
  return true
}

/** One item, for someone using Plaintext. */
async function itemOf(key, vault, id) {
  const [, acct] = (await unlocked()).find(([a]) => a.key === key) ?? []
  if (!acct) throw fail('locked', /* i18n */ 'Unlock Plaintext first.')
  await touch()
  return shown(JSON.parse(acct.item(vault, id)))
}

/** What lib/auto.js signs in with: this browser's own accounts, one core call at a time. A page load's checks
 *  never unlock, nor put off the idle lock. */
const own = {
  list: (tabId) =>
    serial(async () => {
      await lockIfIdle()
      if (!(await unlocked()).length) throw fail((await accounts()).length ? 'locked' : 'none', /* i18n */ 'Unlock Plaintext first.')
      return list(tabId, '')
    }),
  fill: (tabId, key, vault, id, opts) =>
    serial(async () => {
      await lockIfIdle()
      return fill(tabId, key, vault, id, opts)
    }),
  // Only the item from the core's queue: the browser may ask the person before it fills (content.js `sure`).
  fillItem: async (tabId, key, vault, id, picked, frame) => {
    const item = await serial(async () => {
      await lockIfIdle()
      return itemOf(key, vault, id)
    })
    return fillForm(tabId, item, picked, frame)
  },
  newPassword: (tabId, recipe) =>
    serial(async () => {
      await lockIfIdle()
      if (!(await unlocked()).length) throw fail('locked', /* i18n */ 'Unlock Plaintext first.')
      return fromPage({ action: 'fillPassword', tabId, password: (await fromPage({ action: 'generate', recipe })).password })
    }),
  listFor: (page) =>
    serial(async () => {
      await lockIfIdle()
      const on = await unlocked()
      if (!on.length) throw fail((await accounts()).length ? 'locked' : 'none', /* i18n */ 'Unlock Plaintext first.')
      return on.flatMap(([a, acct]) => JSON.parse(acct.list(page, '')).map((r) => ({ ...r, account: a.key })))
    }),
  creds: (page, { key, vault, id }, quiet) =>
    serial(async () => {
      await lockIfIdle()
      const [, acct] = (await unlocked()).find(([a]) => a.key === key) ?? []
      if (!acct) throw fail('locked', /* i18n */ 'Unlock Plaintext first.')
      if (!quiet) await touch()
      return JSON.parse(acct.fill(vault, id, page))
    }),
  // The password is typed into the popup, never into a page's frame.
  unlock: null,
}

/** The page's logins first; every unlocked account's items. */
async function list(tabId, query) {
  const page = tabId == null ? null : await tabPage(tabId).catch(() => null)
  const rows = []
  for (const [a, acct] of await unlocked()) {
    for (const r of JSON.parse(acct.list(page, query))) rows.push({ ...r, account: a.key })
  }
  rows.sort((x, y) => (y.here ? 1 : 0) - (x.here ? 1 : 0))
  return { page: page && hostOf(page), rows: await filledFirst(tabId, rows), several: (await accounts()).length > 1 }
}

// ---------- Messages from the extension's own pages ----------

async function fromPage(msg) {
  await lockIfIdle()
  switch (msg.action) {
    case 'status': {
      // Unlocked means usable: an account whose session can't be picked up
      // again shows as locked, with why, so it can be unlocked afresh.
      const list = []
      for (const a of await accounts()) {
        const row = { key: a.key, server: a.server, username: a.username, unlocked: false, keys: [] }
        try {
          row.unlocked = Boolean(await account(a))
        } catch (e) {
          row.error = { name: e.name, message: e.message, ...words(e) }
        }
        // `now`: the key this account is unlocked with, whose removal locks it.
        const state = row.unlocked && a.seckeys?.keys.length && (await session(`session:${a.key}`))
        const id = state && (await sessionId(JSON.parse(state).token))
        row.keys = (a.seckeys?.keys ?? []).map((k) => ({ name: k.name, added: k.added, kind: kind(k), now: k.session === id }))
        list.push(row)
      }
      return { accounts: list, ...(await settings()), pin: Boolean((await session('pin'))?.sealed), pinOn: Boolean(await local('pin')) }
    }
    case 'add':
      return add(msg)
    case 'unlock':
      return unlock(msg.password, msg.key)
    case 'unlockPin':
      return unlockPin(msg.pin)
    case 'setPin':
      return setPin(msg)
    case 'clearPin':
      await chrome.storage.local.remove('pin')
      await dropPin()
      return true
    case 'awaitingKey':
      return awaitingKey()
    case 'finishKey':
      return finishKey(msg)
    case 'lock':
      return lock()
    case 'keyAdding':
      return keyAdding(msg.key, msg.name, msg.kind)
    case 'addKey':
      return addKey(msg)
    case 'keyUnlocking':
      return keyUnlocking(msg.key)
    case 'unlockKey':
      return unlockKey(msg)
    case 'removeKey':
      return removeKey(msg)
    case 'remove': {
      const all = await accounts()
      const a = all.find((x) => x.key === msg.key)
      // So the tab can ask the password manager to delete its passkeys, which nothing here uses now.
      const passkeys = (a?.seckeys?.keys ?? []).filter((k) => kind(k) === 'passkey').map((k) => k.cred)
      if (a) {
        // Ending its session, not just logging out, revokes the trust that spares this browser the key.
        const state = await session(`session:${a.key}`)
        const token = state && JSON.parse(state).token
        // Locked, there's no session to end: the trust is revoked by value, which needs none
        // (the token goes along, and the session ends after, for servers from before that).
        // Not waited for, as `endSession`.
        const revoked = a.trust ? send('POST', `${a.server}/v1/account/trust/revoke`, token, JSON.stringify({ trust: a.trust })).catch(() => {}) : null
        // Its security keys' sessions too, while there's a session to end them with (locked,
        // their copies just go, and the sessions lapse within 30 days).
        const keys = (a.seckeys?.keys ?? []).map((k) => k.session)
        if (token) Promise.resolve(revoked).then(async () => {
          const own = await sessionId(token)
          for (const id of keys.filter((id) => id !== own)) await send('DELETE', `${a.server}/v1/sessions/${id}`, token).catch(() => {})
          endSession(a.server, token)
        })
        await forget(a.key)
      }
      await dropSignIn(`signin:${msg.key}`)
      const { [msg.key]: _, ...kept } = (await local('pin')) ?? {}
      if (Object.keys(kept).length) await chrome.storage.local.set({ pin: kept })
      else await chrome.storage.local.remove('pin')
      await chrome.storage.local.remove([`local:${msg.key}`, `rev:${msg.key}`])
      await chrome.storage.local.set({ accounts: all.filter((x) => x.key !== msg.key) })
      await history.forget(msg.key)
      // Its save offers have nowhere to go now.
      for (const [k, p] of Object.entries(await chrome.storage.session.get(null))) {
        if (k.startsWith('pending:') && p?.key === msg.key) {
          await chrome.storage.session.remove(k)
          await badge(Number(k.slice(8)), false)
        }
      }
      return { rpId: KEY_RP, passkeys }
    }
    case 'settings': {
      // Only what's given changes; the full view's own settings (the breach check) stay. Choices as the pages offer them.
      const now = { ...(await local('settings')) }
      if ('lockMinutes' in msg) now.lockMinutes = [1, 5, 10, 30, 60, 240, ON_DEVICE_LOCK].includes(Number(msg.lockMinutes)) ? Number(msg.lockMinutes) : 10
      if ('clipboardSeconds' in msg) now.clipboardSeconds = [30, 90, 300].includes(Number(msg.clipboardSeconds)) ? Number(msg.clipboardSeconds) : 90
      if ('newExact' in msg) now.newExact = Boolean(msg.newExact)
      if ('passkeys' in msg) now.passkeys = Boolean(msg.passkeys)
      if ('passkeyPick' in msg) now.passkeyPick = Boolean(msg.passkeyPick)
      await chrome.storage.local.set({ settings: now })
      // A new idle time counts from now (lockAt is set only while something is unlocked).
      if ('lockMinutes' in msg && (await session('lockAt'))) await touch()
      return true
    }
    case 'sync': {
      // `ifOlderThan`: the popup's quiet refresh when it opens.
      // Not due: only what a Save kept here goes (`pushDue`).
      if (msg.ifOlderThan && Date.now() - ((await session('lastSync')) ?? 0) < msg.ifOlderThan) return pushDue()
      const problems = []
      for (const [a, acct] of await unlocked()) {
        try {
          problems.push(...(await sync(a, acct)))
        } catch (e) {
          problems.push(said(/* i18n */ '{name} on {host}: {error}', { name: a.username, host: hostOf(a.server), error: e.name === 'network' ? /* i18n */ "couldn't reach the server" : e.message }))
        }
      }
      await touch()
      return problems
    }
    case 'unsentChanges':
      return JSON.parse(await withAccount(msg.key, (acct) => acct.unsentChanges(msg.vault)))
    case 'discardChanges': {
      let n
      const acct = await withAccount(msg.key, async (acct) => ((n = await acct.discardChanges(msg.vault)), acct))
      // Or a restored copy would bring the changes back.
      await save(msg.key, acct)
      return n
    }
    case 'notices': {
      // For a popup that opens between syncs: the notice stays until its OK.
      const out = []
      for (const [a, acct] of await unlocked()) {
        const n = notice(a, acct) ?? (await session(`notice:${a.key}`))
        if (n) out.push(n)
      }
      return out
    }
    case 'dismissNotice':
      await withAccount(msg.key, (acct) => acct.dismissNotice(msg.id))
      await chrome.storage.session.remove(`notice:${msg.key}`)
      return true
    case 'leaveCheck':
      return JSON.parse(await withAccount(msg.key, (acct) => acct.leaveCheck(msg.vault)))
    case 'leave': {
      const acct = await withAccount(msg.key, async (acct) => (await acct.leaveVault(msg.vault), acct))
      // The leave happened either way. If this save fails, the stored copy still
      // has the vault: after a restart it comes back until the next sync hides it
      // again, and if it had unsent changes, every sync reports it as no longer
      // listed for you.
      await save(msg.key, acct).catch(() => {})
      return true
    }
    case 'pending': {
      const p = await pending(msg.tabId)
      return p && shownPending(p)
    }
    case 'savePending':
      return savePending(msg.tabId, msg.save)
    case 'list':
      await touch()
      return list(msg.tabId, msg.query ?? '')
    case 'item':
      return itemOf(msg.key, msg.vault, msg.id)
    case 'fill':
      // The popup's Fill signs in: it presses the page's button and goes on through the next steps.
      return fillAndGo(fill, msg.tabId, msg.key, msg.vault, msg.id)
    case 'signInWith':
      return signInFromPopup((await list(msg.tabId, '')).rows, msg)
    case 'fillForm':
      // A card or an identity, picked in the popup: never the shortcut's or the page's doing.
      await fillForm(msg.tabId, await itemOf(msg.key, msg.vault, msg.id))
      return true
    case 'formKinds':
      return formKinds(msg.tabId)
    case 'setExactHost': {
      const [a, acct] = (await unlocked()).find(([x]) => x.key === msg.key) ?? []
      if (!acct) throw fail('locked', /* i18n */ 'Unlock Plaintext first.')
      try {
        await acct.setExactHost(msg.vault, msg.id, Boolean(msg.exact))
      } catch (e) {
        // Nothing changed (read-only vault, item gone).
        if (e.name === 'refused' || e.name === 'not_found') throw e
        // Changed here but not sent: kept on this device and sent at the next sync.
        await save(a.key, acct)
        if (e.name === 'network') return { queued: true }
        if (e.name === 'signed_out') {
          await forget(a.key)
          throw e
        }
        throw fail('not_sent', /* i18n */ '{error}. The change is kept on this device and Plaintext tries again at the next sync.', { error: e.message })
      }
      await save(a.key, acct)
      return { saved: true }
    }
    case 'signupField':
      return signupField(msg.tabId)
    case 'fillUsername': {
      await fillUsername(msg.tabId, msg.username)
      if (msg.generated) await history.record({ value: msg.username, username: true, site: await siteFor(msg.tabId) })
      return true
    }
    case 'ownNames': {
      const all = (await unlocked()).flatMap(([, acct]) => JSON.parse(acct.ownNames()))
      return all.filter((n, i) => all.findIndex((x) => x.value.toLowerCase() === n.value.toLowerCase()) === i)
    }
    case 'fillPassword': {
      if (!(await tabPage(msg.tabId))) throw fail('refused', /* i18n */ 'Plaintext fills only web pages (http and https).')
      const r = await fillTab(msg.tabId, { action: 'fillNew', password: msg.password })
      if (r?.result !== 'filled') throw fail('no_form', /* i18n */ "This page has no new-password field to fill.")
      // Offered now, not only after the page's submit, which a script-driven sign-up may never send.
      const page = await tabPage(msg.tabId)
      await history.record({ value: msg.password, site: await siteFor(msg.tabId) })
      if (page) await offerSave(msg.tabId, page, r.username, msg.password, (u, pw) => offerFor(page, u, pw), true)
      return true
    }
    case 'generate': {
      await ready
      const password = generate(JSON.stringify(msg.recipe))
      return { password, bits: strength(password) }
    }
    case 'totp': {
      await ready
      // [code, seconds left, the code after it]
      const now = Math.floor(Date.now() / 1000)
      const got = JSON.parse(totp(msg.spec, now) ?? 'null')
      return got && [...got, JSON.parse(totp(msg.spec, now + got[1]))[0]]
    }
    case 'copied': {
      // The seconds it clears in, for the page to say.
      const { clipboardSeconds } = await settings()
      chrome.alarms.create('clear-clipboard', { delayInMinutes: clipboardSeconds / 60 })
      return clipboardSeconds
    }
    case 'vaults': {
      // Where the popup can add a login: every unlocked account's vaults that take new items, its default first.
      const out = []
      for (const [a, acct] of await unlocked()) for (const v of JSON.parse(acct.vaults())) if (v.writable) out.push({ key: a.key, account: `${a.username} on ${hostOf(a.server)}`, id: v.id, name: v.name, default: v.default })
      await touch()
      return out
    }
    case 'putItem':
      return putItem(msg)
    case 'newItemId':
      await ready
      return newItemId()
  }
  throw fail('refused', `unknown action ${msg.action}`)
}

/** Save a login from the popup's editor: `item` whole, as `item` gave it (`was`, JSON, the copy the editor
 *  opened: refused if a sync changed it meanwhile), or a new one (`fresh`, its `id` from the first try, if
 *  any). Saved on this device only, with no request, so the popup closes at once; the popup's quiet sync sends it
 *  once its list is back (DESIGN "Saving an item", as the web app's editor does). Gives `{id}`. */
async function putItem({ key, vault, id, fresh, item, was }) {
  const [a, acct] = (await unlocked()).find(([x]) => x.key === key) ?? []
  if (!acct) throw fail('locked', /* i18n */ 'Unlock Plaintext first.')
  await touch()
  if (was && JSON.stringify(JSON.parse(acct.item(vault, id))) !== was) throw fail('changed', /* i18n */ 'This item was changed on another device while you were editing it. Open it again to see the change.')
  id ||= newItemId()
  try {
    acct.saveHere(vault, id, !!fresh, JSON.stringify(item))
  } catch (e) {
    // What the editor's next try may replace, read in this same turn, so a sync landing before that try still
    // counts as a change (web/core.js `putItem` does the same).
    if (was) try { e.was = JSON.stringify(JSON.parse(acct.item(vault, id))) } catch {}
    throw e
  }
  await save(a.key, acct)
  // The popup's quiet sync (`ifOlderThan`), asked once its list is drawn again, sends it (`pushDue`); should the
  // popup close first, the next one or the minute's alarm does.
  const due = (await session('pushDue')) ?? []
  if (!due.some((d) => d.key === a.key && d.vault === vault)) await chrome.storage.session.set({ pushDue: [...due, { key: a.key, vault }] })
  return { id }
}

/** Send what the popup's Saves kept here: those vaults alone (a pull, then a push each), not a whole sync, since every
 *  other call waits its turn behind it. Offline it waits for the next sync without a word. Gives `{ pushed }`, the
 *  problems to add to what the popup shows, or null with nothing due. */
async function pushDue() {
  const due = (await session('pushDue')) ?? []
  if (!due.length) return null
  const problems = []
  for (const [a, acct] of await unlocked()) {
    for (const { vault } of due.filter((d) => d.key === a.key)) {
      try {
        await acct.pushVault(vault)
      } catch (e) {
        problems.push(said(/* i18n */ '{name} on {host}: {error}', { name: a.username, host: hostOf(a.server), error: e.message }))
        // The server ended the session: kept as it is, then unlock again.
        if (e.name === 'signed_out') {
          await save(a.key, acct)
          await forget(a.key)
          break
        }
      }
      await save(a.key, acct)
    }
  }
  // Only now: should the browser stop this worker mid-push, the next one sends them. An account locked meanwhile sends
  // its vaults with the unlock's sync.
  await chrome.storage.session.remove('pushDue')
  return { pushed: problems }
}

/** The minute's alarm, while unlocked: what a popup's Save left when that popup closed too soon. A refusal has nowhere to
 *  show here, so the next popup's quiet refresh is a whole sync, which says it. */
async function pushLeft() {
  if ((await pushDue())?.pushed.length) await chrome.storage.session.remove('lastSync')
}

/** Run `f(acct, a)` on an unlocked account; an ended session locks it again. */
async function withAccount(key, f) {
  const [a, acct] = (await unlocked()).find(([x]) => x.key === key) ?? []
  if (!acct) throw fail('locked', /* i18n */ 'Unlock Plaintext first.')
  await touch()
  try {
    return await f(acct, a)
  } catch (e) {
    if (e.name === 'signed_out') await forget(a.key)
    throw e
  }
}

async function add({ server, secretKey, password }) {
  await ready
  const base = server.trim().replace(/\/+$/, '')
  if (insecureUrl(base)) {
    throw fail('refused', /* i18n */ "That address isn't https://. Plain http:// works only on this computer and private networks, because anyone on the way could take over the sign-in.")
  }
  let added
  try {
    // No trust token: which account the Secret Key names isn't known yet, and another
    // account's token mustn't reach the server (it would say they share this browser).
    added = await Account.add(send, base, password, secretKey, DEVICE)
  } catch (e) {
    // The account is found by the Secret Key alone, so a wrong password comes back as a 401.
    if (e.name === 'tampered' || e.name === 'signed_out') throw fail('tampered', /* i18n */ "That password and Secret Key don't match an account on this server. Check both, then try again.")
    throw e
  }
  const pending = added.pending()
  if (pending) return awaitKey(`new@${hostOf(base)}`, base, pending, { add: { sealed: added.sealedSecretKey() } })
  return addAccount(added.account(), base, added.sealedSecretKey())
}

async function addAccount(acct, base, sealed, trust) {
  const username = acct.username()
  const key = `${username}@${hostOf(base)}`
  const all = await accounts()
  const old = all.find((x) => x.key === key)
  trust ||= old?.trust
  // Added again (after a password change, say): its security keys stay, if it's the same account.
  const seckeys = old?.seckeys?.account_id === JSON.parse(acct.sessionState()).account_id ? old.seckeys : null
  const a = { key, server: base, username, sealed, ...(trust && { trust }), ...(seckeys && { seckeys }) }
  const rest = all.filter((x) => x.key !== a.key)
  await chrome.storage.local.set({ accounts: [...rest, a] })
  await signOut(a)
  const problems = await settle(a, acct)
  await touch()
  return { username, problems }
}

// ---------- Signing in with a security key (DESIGN "Signing in with a security key") ----------

/** Keep a sign-in waiting for the account's security key in memory-only storage
 *  (the browser may stop this background meanwhile), and tell the page to ask the
 *  key (`request`, for WebAuthn), or failing that to open the approval page. */
async function awaitKey(key, server, pending, extra = {}) {
  const page = pending.page()
  const request = JSON.parse(pending.request())
  // One the server already finished (opening the account failed) holds a session: end it first.
  await dropSignIn(`signin:${key}`)
  await chrome.storage.session.set({ [`signin:${key}`]: { server, state: pending.state(), page, request, at: Date.now(), ...extra } })
  pending.free()
  // It holds the Account Unlock Key: gone once the server has forgotten it too.
  chrome.alarms.create('signin-expire', { delayInMinutes: SIGNIN_FOR_MS / 60_000 + 0.1 })
  return { key, server, ok: false, error: 'key_needed', page, request, message: /* i18n */ 'This account needs your security key to sign in on this browser.' }
}

/** Sign-ins still waiting for a security key: [{key, page, request, server}]. */
async function awaitingKey() {
  const all = await chrome.storage.session.get(null)
  const out = []
  for (const [k, v] of Object.entries(all)) {
    if (!k.startsWith('signin:')) continue
    if (Date.now() - v.at > SIGNIN_FOR_MS) await dropSignIn(k)
    else out.push({ key: k.slice(7), page: v.page, request: v.request, server: v.server })
  }
  return out
}

const REMOVED = /* i18n */ 'That account was removed from this browser meanwhile.'

/** Forget a sign-in waiting for its key, ending its session if the server finished
 *  it already and only opening the account failed. */
async function dropSignIn(k) {
  const p = (await chrome.storage.session.get(k))[k]
  await chrome.storage.session.remove(k)
  const done = p && JSON.parse(p.state).done
  if (done) await endSession(p.server, done[0])
}

/** End a session with its own token. Unlike logging out, this revokes the trust it came with. */
async function endSession(server, token) {
  // Not waited for, as logging out isn't: an unreachable server mustn't hold anything up.
  send('DELETE', `${server}/v1/sessions/${await sessionId(token)}`, token).catch(() => {})
}

/** The id the server lists a session under. */
async function sessionId(token) {
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(token)))
  return Array.from(hash.slice(0, 8), (b) => b.toString(16).padStart(2, '0')).join('')
}

/** Finish with the key's answer (`assertion`), a recovery code, or neither once
 *  the approval page has the key's answer. */
async function finishKey({ key, recovery, assertion }) {
  await ready
  const k = `signin:${key}`
  const p = (await chrome.storage.session.get(k))[k]
  if (!p || Date.now() - p.at > SIGNIN_FOR_MS) {
    await dropSignIn(k)
    throw fail('expired', /* i18n */ 'This sign-in took too long. Unlock again to start over.')
  }
  // Checked first, so a sign-in for an account removed meanwhile makes no session or trust.
  if (!p.add && !(await accounts()).some((x) => x.key === key)) {
    await dropSignIn(k)
    throw fail('refused', REMOVED)
  }
  const pending = PendingSignIn.restore(send, p.server, p.state)
  let acct, trust
  try {
    acct = await pending.finish(recovery || undefined, assertion ? JSON.stringify(assertion) : undefined)
    trust = pending.trust()
  } catch (e) {
    if (e.name === 'expired') await chrome.storage.session.remove(k)
    // The server may have finished it before the account failed to load: keep that, so trying again doesn't ask the key twice.
    else await chrome.storage.session.set({ [k]: { ...p, state: pending.state() } })
    throw e
  } finally {
    pending.free()
  }
  await chrome.storage.session.remove(k)
  if (p.add) return addAccount(acct, p.server, p.add.sealed, trust)
  const all = await accounts()
  const a = all.find((x) => x.key === key)
  if (!a) {
    // Removed while the server finished it: end that session, and with it the trust it came with.
    await endSession(p.server, acct.token())
    acct.free()
    throw fail('refused', REMOVED)
  }
  if (trust) a.trust = trust
  await chrome.storage.local.set({ accounts: all })
  await signOut(a)
  const problems = await settle(a, acct)
  await touch()
  return { username: a.username, problems }
}

/** After signing in: this device's copies, then a sync. Neither failing undoes the sign-in. */
async function settle(a, acct) {
  const problems = []
  const copies = await local(`local:${a.key}`)
  if (copies) await acct.loadLocal(copies).catch((e) => problems.push(said(/* i18n */ "This device's saved copy couldn't be merged: {error}", { error: e.message })))
  await remember(a, acct)
  history.list().catch(() => {}) // what's too old goes from the storage
  // Kept now so a failed first sync can still be reopened offline; a copy that
  // didn't merge is left as it was.
  if (!problems.length) await save(a.key, acct)
  try {
    problems.push(...(await sync(a, acct)))
  } catch (e) {
    problems.push(e.name === 'network' ? { text: /* i18n */ "Couldn't reach the server to sync; showing what this device has." } : said(/* i18n */ "Couldn't sync: {error}", { error: e.message }))
  }
  return problems
}

/** Unlock every account this password opens, or just the one `key` names.
 *  The other way in is a security key (`unlockKey`). */
async function unlock(password, key) {
  await ready
  const results = []
  for (const a of await accounts()) {
    if (key && a.key !== key) continue
    // Open here already (the popup's status opens what it can).
    if (open.has(a.key)) {
      results.push({ key: a.key, ok: true })
      continue
    }
    // Locked, or its session couldn't be picked up again: sign in afresh, which
    // checks the password. Only then is an old session ended, so a wrong
    // password leaves one that still works alone.
    let acct
    try {
      const r = await unlockWith(a, password)
      const pending = r.pending()
      if (pending) {
        results.push(await awaitKey(a.key, a.server, pending))
        continue
      }
      acct = r.account()
    } catch (e) {
      results.push({ key: a.key, ok: false, error: e.name, message: e.message, ...words(e) })
      continue
    }
    await signOut(a)
    try {
      results.push({ key: a.key, ok: true, problems: await settle(a, acct) })
    } catch (e) {
      results.push({ key: a.key, ok: false, error: e.name, message: e.message, ...words(e) })
    }
  }
  if (results.some((r) => r.ok)) await touch()
  return results
}

/** Sign in with the account's sealed Secret Key, or, after a password change in the full view whose answer
 *  never came (web/core.js `changePassword`), with the copy sealed under the new password (`next`): whichever
 *  the server takes is kept from then on. */
async function unlockWith(a, password) {
  const go = (sealed) => Account.unlock(send, a.server, password, sealed, DEVICE, a.trust)
  let r, sealed = a.sealed
  try {
    r = await go(sealed)
  } catch (e) {
    if (!a.next) throw e
    r = await go((sealed = a.next)).catch((e2) => {
      throw e.name === 'tampered' ? e2 : e
    })
  }
  if (a.next) await chrome.storage.local.set({ accounts: (await accounts()).map((x) => (x.key === a.key ? { ...x, sealed, next: undefined } : x)) })
  return r
}

// ---------- Unlocking with a PIN (DESIGN "Unlocking with a PIN") ----------
//
// The PIN opens only what's sealed in storage.session, which is memory: once the browser closes, or after five wrong
// PINs, the password unlocks, and the sessions it opened are sealed again with the PIN the accounts keep (`armPin`).

const PIN_TRIES = 5

/** The PIN opens nothing until `armPin`; the next unlock ends the sessions it held. */
async function dropPin() {
  const p = await session('pin')
  if (p) await chrome.storage.session.set({ pin: { ...p, sealed: null } })
}

/** The open accounts' sessions, {key: session:<key>}. */
async function openSessions() {
  const s = await chrome.storage.session.get(null)
  return Object.fromEntries((await accounts()).flatMap((a) => (s[`session:${a.key}`] ? [[a.key, s[`session:${a.key}`]]] : [])))
}

/** Keep what the PIN sealed (`pinSet`, `pinArm`) of `states`, and end the sessions these replaced. */
async function keepPin(made, states) {
  const { kept, sealed } = JSON.parse(made)
  const was = (await session('pin'))?.ids ?? {}
  const ids = { ...was }
  for (const [key, state] of Object.entries(states)) ids[key] = await sessionId(JSON.parse(state).token)
  await chrome.storage.local.set({ pin: { ...(await local('pin')), ...kept } })
  await chrome.storage.session.set({ pin: { sealed, tries: 0, ids } })
  for (const a of await accounts()) {
    const old = was[a.key]
    // A security key's own session stays, as locking leaves it.
    if (!states[a.key] || !old || old === ids[a.key] || a.seckeys?.keys.some((k) => k.session === old)) continue
    send('DELETE', `${a.server}/v1/sessions/${old}?keep_trust=1`, JSON.parse(states[a.key]).token).catch(() => {})
  }
}

async function armPin() {
  const kept = await local('pin')
  const states = await openSessions()
  const keys = Object.keys(states)
  if (!kept || !keys.length) return
  const p = await session('pin')
  const ids = await Promise.all(keys.map((k) => sessionId(JSON.parse(states[k]).token)))
  if (p?.sealed && keys.every((k, i) => kept[k] && p.ids[k] === ids[i])) return
  await ready
  const made = pinArm(JSON.stringify(kept), JSON.stringify(states))
  if (made) await keepPin(made, states)
}

/** After the page that unlocked has its list: sealing holds this thread for a second. */
let arming
function armSoon() {
  clearTimeout(arming)
  arming = setTimeout(() => serial(armPin).catch((e) => console.warn('Plaintext: the PIN is not ready', e)), 1500)
}
// However an account was opened: here, or by the full view, which writes its session itself.
chrome.storage.onChanged.addListener((changes, area) => {
  if (area === 'session' && Object.keys(changes).some((k) => k.startsWith('session:') && changes[k].newValue)) armSoon()
})

/** Turn it on, or change it. The password first, as it opens the same accounts. */
async function setPin({ password, pin }) {
  await ready
  const on = await unlocked()
  if (!on.length) throw fail('locked', /* i18n */ 'Unlock Plaintext first.')
  let wrong
  for (const [a] of on) {
    try {
      checkPassword(password ?? '', a.sealed)
      wrong = null
      break
    } catch (e) {
      wrong = e
    }
  }
  if (wrong) throw wrong
  const states = await openSessions()
  const made = pinSet(String(pin ?? ''), JSON.stringify(states))
  // Another PIN's copies don't stay beside it.
  await chrome.storage.local.remove('pin')
  await keepPin(made, states)
  return true
}

/** Open what the PIN has sealed. */
async function unlockPin(pin) {
  await ready
  const gone = () => fail('pin_gone', /* i18n */ 'Too many wrong PINs. Use your password.')
  const p = await session('pin')
  if (!p?.sealed) throw gone()
  // Counted before it's tried: this background may be stopped meanwhile.
  const tries = p.tries + 1
  await chrome.storage.session.set({ pin: { ...p, tries } })
  let states
  try {
    states = JSON.parse(pinOpen(String(pin ?? ''), p.sealed))
  } catch (e) {
    if (e.name !== 'tampered') throw e
    if (tries < PIN_TRIES) throw fail('pin_wrong', /* i18n */ 'That PIN didn’t match. {n} tries left.', { n: PIN_TRIES - tries })
    await dropPin()
    throw gone()
  }
  await chrome.storage.session.set({ pin: { ...p, tries: 0 } })
  const problems = []
  for (const a of await accounts()) {
    if (!states[a.key] || (await session(`session:${a.key}`))) continue
    await chrome.storage.session.set({ [`session:${a.key}`]: states[a.key] })
    try {
      problems.push(...(await sync(a, await account(a))))
    } catch (e) {
      problems.push(e.name === 'network' ? { text: /* i18n */ "Couldn't reach the server to sync; showing what this device has." } : said(/* i18n */ '{name} on {host}: {error}', { name: a.username, host: hostOf(a.server), error: e.message }))
    }
  }
  await touch()
  return problems
}

// ---------- Unlocking with a security key (DESIGN "Security keys") ----------
//
// The settings tab asks the key (the popup closes when the browser's prompt
// takes the focus, and this background can't ask it): a credential for KEY_RP
// with the PIN required, and its PRF output for a salt random per browser and
// account. That output seals a session of the key's own, which locking leaves
// alone. The tab keeps the output until it's done, so a wrong or needed
// password doesn't ask the key again.

const b64 = (bytes) => btoa(String.fromCharCode(...bytes))

/** A key's kind: 'key' for a security key (keys added before passkeys have none), or
 *  'passkey' for one the computer itself keeps (Touch ID, Windows Hello), which may sync. */
const kind = (k) => (k.kind === 'passkey' ? 'passkey' : 'key')

/** The session name a key gets on the server, which refuses one over 200 bytes. */
const keyDevice = (name, k) => `${DEVICE} (${k === 'passkey' ? 'passkey' : 'security key'}: ${name})`

/** `name`, trimmed, if a new key of `a` can take it. */
function keyName(a, name, k) {
  name = String(name ?? '').trim()
  if (!name) throw fail('refused', /* i18n */ 'Give the key a name.')
  if (new TextEncoder().encode(keyDevice(name, k)).length > 200) throw fail('refused', /* i18n */ 'That name is too long. Pick a shorter one.')
  if (a.seckeys?.keys.some((k) => k.name === name)) throw fail('refused', /* i18n */ "There's already a key named {name} here. Pick another name.", { name })
  return name
}

/** What the tab needs to make a credential for `key`'s account, checked before the key is asked. */
async function keyAdding(key, name, k) {
  const all = await accounts()
  const a = all.find((x) => x.key === key)
  if (!a) throw fail('refused', REMOVED)
  keyName(a, name, k)
  if (!a.seckeys) {
    a.seckeys = { salt: b64(crypto.getRandomValues(new Uint8Array(32))), account_id: '', keys: [] }
    await chrome.storage.local.set({ accounts: all })
  }
  return { rpId: KEY_RP, salt: a.seckeys.salt, exclude: a.seckeys.keys.map((k) => k.cred), user: `${a.username}@${hostOf(a.server)}` }
}

/** A session of the key's own, named after it in the account's session list,
 *  sealed under its output. An account that needs its sign-in key here (this
 *  browser no longer remembered) is refused rather than asked. */
async function keySession(a, name, k, password, cred, output) {
  if (!password) throw fail('password_needed', /* i18n */ 'Type your password.')
  const r = await Account.unlock(send, a.server, password, a.sealed, keyDevice(name, k), a.trust)
  const pending = r.pending()
  if (pending) {
    pending.free()
    throw fail('refused', /* i18n */ '{name} needs its sign-in security key on this browser again. Unlock with your password first, then try this again.', { name: a.username })
  }
  const acct = r.account()
  const state = acct.sessionState()
  const { token, account_id } = JSON.parse(state)
  if (a.seckeys.account_id && account_id !== a.seckeys.account_id) {
    send('POST', `${a.server}/v1/logout`, token).catch(() => {})
    acct.free()
    throw fail('refused', /* i18n */ 'That password signs in to a different account.')
  }
  try {
    // `trust`: the token the session came with, which the full view checks before using it (web/core.js `unlockKey`).
    return { acct, token, account_id, session: await sessionId(token), sealed: sealForKey(state, output, cred), trust: a.trust ?? null }
  } catch (e) {
    send('POST', `${a.server}/v1/logout`, token).catch(() => {})
    acct.free()
    throw e
  }
}

async function addKey({ key, name, kind: k, transports, password, cred, output }) {
  await ready
  let a = (await accounts()).find((x) => x.key === key)
  if (!a?.seckeys) throw fail('refused', REMOVED)
  k = kind({ kind: k })
  name = keyName(a, name, k)
  const server = a.server
  const s = await keySession(a, name, k, password, cred, output)
  s.acct.free()
  // Read again: the account may have changed (or gone) while the server answered.
  const all = await accounts()
  a = all.find((x) => x.key === key)
  if (!a?.seckeys) {
    send('POST', `${server}/v1/logout`, s.token).catch(() => {})
    throw fail('refused', REMOVED)
  }
  a.seckeys.account_id = s.account_id
  const t = Array.isArray(transports) ? transports.filter((x) => typeof x === 'string').slice(0, 8) : []
  a.seckeys.keys.push({ name, cred, ...(k === 'passkey' && { kind: k }), ...(t.length && { transports: t }), session: s.session, sealed: s.sealed, trust: s.trust, added: Date.now() })
  await chrome.storage.local.set({ accounts: all })
  return { name }
}

/** What the tab asks the key to unlock: every locked account's credentials (or only
 *  account `key`'s), each with its account's salt. */
async function keyUnlocking(key) {
  const allow = []
  for (const a of await accounts()) {
    if (key && a.key !== key) continue
    // Unlocked counts as the popup counts it (this background may have restarted while the PIN was typed).
    if (!a.seckeys?.account_id || (await account(a).catch(() => null))) continue
    for (const k of a.seckeys.keys) allow.push({ cred: k.cred, salt: a.seckeys.salt, kind: kind(k), transports: k.transports })
  }
  return { rpId: KEY_RP, allow }
}

/** Unlock the account whose credential answered with its output. If the key's
 *  session has ended (30 days, or a password change ended it), `password`
 *  renews it under the same output. `renew` marks an answer the tab kept for
 *  that renewal: it only renews, so a tab left open can't unlock without the
 *  PIN once another tab has renewed the session. */
async function unlockKey({ cred, output, password, renew }) {
  await ready
  const all = await accounts()
  const a = all.find((x) => x.seckeys?.keys.some((k) => k.cred === cred))
  if (!a) throw fail('refused', /* i18n */ 'This key isn’t set up to unlock an account here.')
  if (await account(a).catch(() => null)) return { username: a.username, server: a.server, problems: [] }
  const k = a.seckeys.keys.find((k) => k.cred === cred)
  let acct, copy
  try {
    copy = openForKey(a.seckeys.account_id, output, cred, k.sealed)
  } catch (e) {
    if (e.name === 'tampered') throw fail('refused', /* i18n */ '{name} doesn’t open its copy here. Remove it in Settings and add it again.', { name: k.name })
    throw e
  }
  try {
    acct = await Account.resume(send, a.server, copy)
    if (renew) {
      acct.free()
      throw fail('stale', /* i18n */ 'This key’s session was renewed in another tab. Use the key again.')
    }
  } catch (e) {
    // The server's keyring didn't verify: not the key's fault, nor the password's.
    if (e.name === 'tampered') throw fail('server', /* i18n */ 'The server’s data for this account didn’t verify, so nothing was unlocked. Try again later.')
    if (e.name !== 'signed_out') throw e
    if (!password) throw fail('password_needed', /* i18n */ 'This key’s session for {name} on {server} has ended: they last 30 days, and changing the password ends them. Type the password for {name} to renew it.', { name: a.username, server: hostOf(a.server) })
    const s = await keySession(a, k.name, kind(k), password, cred, output)
    acct = s.acct
    const old = k.session
    Object.assign(k, { session: s.session, sealed: s.sealed, trust: s.trust })
    // Saved over a fresh read, in case another key was added or removed meanwhile.
    const now = await accounts()
    const n = now.find((x) => x.key === a.key)?.seckeys?.keys.find((x) => x.session === old)
    if (n) {
      Object.assign(n, { session: s.session, sealed: s.sealed, trust: s.trust })
      await chrome.storage.local.set({ accounts: now })
    }
  }
  // Whatever session this browser had for it before goes (a key's own stays).
  await signOut(a)
  const problems = await settle(a, acct)
  await touch()
  return { username: a.username, server: a.server, problems }
}

/** Delete a key's copy here and end its session, with the account's own
 *  (keeping the trust that spares this browser the sign-in key). */
async function removeKey({ key, name }) {
  const all = await accounts()
  const a = all.find((x) => x.key === key)
  const k = a?.seckeys?.keys.find((x) => x.name === name)
  if (!k) return true
  const state = (await account(a).catch(() => null)) && (await session(`session:${a.key}`))
  if (!state) throw fail('locked', /* i18n */ 'Unlock {name} first, so the key’s session on the server ends too.', { name: a.username })
  const token = JSON.parse(state).token
  // Kept here until the server has ended the session, as the CLI does: a copy deleted first
  // would leave a session nothing here can name again.
  const [status] = await send('DELETE', `${a.server}/v1/sessions/${k.session}?keep_trust=1`, token).catch(() => {
    throw fail('network', "Couldn't reach the server")
  })
  if (status === 401) {
    await forget(a.key)
    throw fail('signed_out', /* i18n */ 'Your session ended. Unlock {name} again, then remove the key.', { name: a.username })
  }
  if (status >= 300) throw fail('server', /* i18n */ 'The server didn’t end the key’s session (error {status}), so the key stays. Try again.', { status })
  a.seckeys.keys = a.seckeys.keys.filter((x) => x !== k)
  await chrome.storage.local.set({ accounts: all })
  // Unlocked with this very key: that session just ended.
  if ((await sessionId(token)) === k.session) await forget(a.key)
  // So the tab can ask the password manager to delete a passkey.
  return { rpId: KEY_RP, cred: k.cred, kind: kind(k) }
}

// ---------- Messages from content scripts (untrusted pages) ----------

async function fromContent(msg, sender) {
  // The page is whatever the browser says, not the message.
  const page = loginPage(sender)
  if (!page) return null
  const tabId = sender.tab.id
  await lockIfIdle()
  switch (msg.action) {
    case 'submitted':
      // Paired with the app: it says what to offer and saves it.
      if (await local('app')) return viaApp.offerSave(tabId, page, msg.username, msg.password, msg.typed)
      return offerSave(tabId, page, msg.username, msg.password, (u, pw) => offerFor(page, u, pw), msg.typed)
    case 'loaded':
      // Browsers clear a tab's badge when it navigates, which most sign-ins do.
      await badge(tabId, Boolean(await pending(tabId)))
      // A page is there now, not the browser's sign-in box.
      if (sender.frameId === 0) await chrome.storage.session.remove(`box:${tabId}`)
      return null
    case 'openPopup':
      try {
        await chrome.action.openPopup()
        return true
      } catch {
        // Firefox for Android: no toolbar button or shortcut, only the browser's menu.
        return chrome.commands ? false : 'menu'
      }
  }
  return null
}

// ---------- The Plaintext app on this computer ----------
// Paired, every page question goes to the app through its native-messaging host
// (the app answers them as Safari's handler does), so no token, key or vault copy
// is kept here. Not one at a time: the app answers in turn, and an unlock that
// waits for Windows Hello mustn't hold up the popup.

/** What the person asked for (opening the popup or the full view, Unlock): the host starts the app if it isn't running.
 *  Never a page load's questions. */
const LAUNCH = new Set(['status', 'unlock', 'open'])

/** To the app's host. Chrome gives a worker that was already running no sendNativeMessage when the permission is granted,
 *  so until it next starts it asks through a page opened since (lib/ui.js `relay`). */
async function native(msg) {
  if (chrome.runtime.sendNativeMessage) return chrome.runtime.sendNativeMessage(HOST, msg)
  const r = await chrome.runtime.sendMessage({ toHost: HOST, msg })
  if (!r?.ok) throw Error('no host')
  return r.ok
}

async function toApp(action, args = {}) {
  const client = await local('app')
  if (!client) throw fail('unpaired', /* i18n */ 'Plaintext is no longer paired with the app.')
  let r
  try {
    r = await native({ ...args, action, client, ...(LAUNCH.has(action) && args.launch !== false && { launch: true }) })
  } catch {
    // No host registered (the app isn't installed for this user), or the permission is gone.
    throw fail('no_app', /* i18n */ "Plaintext can't reach the Plaintext app on this computer. Open the app, or stop using it in Plaintext's settings.")
  }
  if (r?.error?.name === 'unpaired') {
    // Removed in the app's Settings: back to this browser's own accounts (unless it paired again meanwhile).
    if ((await local('app'))?.id === client.id) await chrome.storage.local.remove('app')
    throw fail('unpaired', /* i18n */ "The Plaintext app no longer knows this browser. Pair them again in Plaintext's settings.")
  }
  // Turned off in the app's settings since it last said.
  if (r?.error?.name === 'passkeys_off') await chrome.storage.local.set({ appPasskeys: false })
  if (r?.error) throw fail(r.error.name, r.error.message)
  if (action === 'status') askedPasskeys = true
  else if (!askedPasskeys) appPasskeys()
  if (action === 'status' && r?.ok?.version && r.ok.version !== (await local('appVersion'))) await chrome.storage.local.set({ appVersion: r.ok.version })
  if (action === 'status' && Boolean(r?.ok?.passkeys) !== Boolean(await local('appPasskeys'))) await chrome.storage.local.set({ appPasskeys: Boolean(r?.ok?.passkeys) })
  if (action === 'status' && Boolean(r?.ok?.passkeyFrames) !== Boolean(await local('appFrames'))) await chrome.storage.local.set({ appFrames: Boolean(r?.ok?.passkeyFrames) })
  return r?.ok
}

let askedPasskeys = false
/** Whether the app answers passkeys, and so may be brought up for one (an update or its settings change it), asked without starting it: as the browser
 *  starts, and with this worker's first question that it answers, since the popup may never open. */
async function appPasskeys() {
  askedPasskeys = true
  if (!['win', 'linux'].includes((await chrome.runtime.getPlatformInfo()).os)) return
  toApp('status', { launch: false }).catch(() => (askedPasskeys = false))
}

const viaApp = appMode(toApp, async () => {
  // The app keeps the time; the browser copied, so it clears.
  const { seconds } = await toApp('copied')
  if (seconds > 0) chrome.alarms.create('clear-clipboard', { delayInMinutes: seconds / 60 })
  return seconds
})

async function toHost(msg) {
  try {
    return await native(msg)
  } catch {
    throw fail('no_app', /* i18n */ "Plaintext couldn't find the Plaintext app on this computer. Install it and open it once, then try again.")
  }
}

/** Settings' "Use the Plaintext app": the code to compare with the app's, then the pairing itself. */
async function pairing(msg) {
  switch (msg.action) {
    case 'appState':
      return { paired: Boolean(await local('app')) }
    // The app shows its pairing prompt and answers with its nonce, which goes into the code both show.
    case 'pairCode': {
      const hex = (n) => [...crypto.getRandomValues(new Uint8Array(n))].map((b) => b.toString(16).padStart(2, '0')).join('')
      const client = { id: hex(16), secret: hex(32) }
      await chrome.storage.session.set({ pairing: client })
      const r = await toHost({ action: 'pairStart', name: BROWSER, kind: 'browser', client })
      // An app from before pairStart answers it as a message from a program it doesn't know.
      if (r?.error?.name === 'unpaired') throw fail('refused', /* i18n */ 'The Plaintext app on this computer is too old to pair with this browser. Update it, then try again.')
      if (r?.error) throw fail(r.error.name, r.error.message)
      if (!/^[0-9a-f]{32}$/i.test(r?.ok?.nonce ?? '')) throw fail('refused', /* i18n */ "The Plaintext app's answer is malformed.")
      return pairingCode(client.secret, r.ok.nonce)
    }
    case 'pairApp': {
      const client = await session('pairing')
      if (!client) throw fail('refused', /* i18n */ 'Start pairing again.')
      const r = await toHost({ action: 'pairWait', client })
      if (r?.error) throw fail(r.error.name, r.error.message)
      await chrome.storage.session.remove('pairing')
      // This browser's own accounts lock: from now on the app's vaults fill.
      await serial(lock)
      await chrome.storage.local.set({ app: client })
      // Whether it answers passkeys, before the popup next asks.
      await toApp('status').catch(() => {})
      return true
    }
    case 'unpairApp':
      await toApp('unpair').catch(() => {})
      await chrome.storage.local.remove('app')
      return true
  }
}

const PAIRING = new Set(['appState', 'pairCode', 'pairApp', 'unpairApp'])

// ---------- Passkeys (DESIGN "Passkeys in the browser") ----------
// Paired with the app on Linux, or with one on Windows that says so (Windows can't call the portable zip for passkeys),
// the app answers. Unpaired, this browser's own accounts do, only once the person turned
// that on in Settings. Otherwise no page is wrapped: the browser or the system's passkey provider answers, and no page
// can tell the extension is here.

const PASSKEY_PAGES = ['https://*/*', 'http://localhost/*', 'http://*.localhost/*']
const PASSKEY_SCRIPTS = [
  { id: 'passkeys-relay', js: ['passkeys-relay.js'], matches: PASSKEY_PAGES, runAt: 'document_start', allFrames: true },
  { id: 'passkeys', js: ['passkeys.js'], matches: PASSKEY_PAGES, runAt: 'document_start', allFrames: true, world: 'MAIN' },
]

let scriptsSynced = Promise.resolve()
/** One at a time: a quick unpair and pair again must end registered. */
function passkeyScripts() {
  const sync = () => syncPasskeyScripts().catch(() => {})
  return (scriptsSynced = scriptsSynced.then(sync, sync))
}

/** Whether pages' passkey calls come to Plaintext here. */
async function answersPasskeys() {
  const { os } = await chrome.runtime.getPlatformInfo()
  // Firefox for Android has no windows to ask in.
  return (await local('app')) ? os === 'linux' || (os === 'win' && Boolean(await local('appPasskeys'))) : os !== 'android' && (await settings()).passkeys
}

async function syncPasskeyScripts() {
  const want = await answersPasskeys()
  const have = await chrome.scripting.getRegisteredContentScripts({ ids: PASSKEY_SCRIPTS.map((s) => s.id) })
  if (want && have.length && have.every((s) => s.allFrames)) return
  // (Those of a version before frames too.)
  if (have.length) await chrome.scripting.unregisterContentScripts({ ids: have.map((s) => s.id) })
  if (want) await chrome.scripting.registerContentScripts(PASSKEY_SCRIPTS)
}
passkeyScripts()
// Also wakes Firefox's background at startup, so the scripts are there even if they didn't persist.
chrome.runtime.onStartup.addListener(() => (passkeyScripts(), appPasskeys()))
chrome.storage.onChanged.addListener((changes, area) => area === 'local' && ['app', 'appPasskeys', 'settings'].some((k) => k in changes) && passkeyScripts())

/** Tab → the request the app is asking about for it: one at a time, as the browser allows. */
const passkeyAsking = new Map()
/** `tab:id` of requests the page gave up on before they were asked (the two messages can cross). */
const passkeyGone = new Set()

const STOPPED = { error: 'AbortError', message: 'The page stopped asking.' }
const EXISTS = { error: 'InvalidStateError', message: 'The authenticator already holds a passkey for this account.' }

/** The page gave up (it aborted, closed or went elsewhere): the prompt closes and nothing is saved. `id`: the request's,
 *  with its frame before it, since each frame counts its own. */
function passkeyCancel(tabId, id, frame) {
  const a = passkeyAsking.get(tabId)
  if (a && (id == null || a.id === id)) {
    // A retry may start right away.
    passkeyAsking.delete(tabId)
    if (prompts.has(a.request)) endPrompt(a.request, STOPPED)
    else toApp('passkeyCancel', { request: a.request }).catch(() => {})
  } else if (id != null) {
    passkeyGone.add(`${tabId}:${id}`)
    // The latest few: a page can send any number.
    if (passkeyGone.size > 64) passkeyGone.delete(passkeyGone.values().next().value)
  }
  if (id != null) passkeyWaiting(tabId, frame).then((w) => w?.id === id && chrome.storage.session.remove(`passkey:${tabId}:${frame}`))
}

/** The sign-in in the tab's `frame` that waits for a passkey picked in the list under its login field (conditional mediation), its id
 *  and the request's fields, or null. Kept in storage.session, since the page may wait longer than this worker lives. */
const passkeyWaiting = async (tabId, frame) => (await session(`passkey:${tabId}:${frame}`)) ?? null
/** Tab → the passkey picked in the list there, for the page's next call: the one its own passkey button makes, which
 *  the pick pressed. */
const passkeyPicks = new Map()
const PICK_MS = 20_000
function takePick(tabId, frame, page) {
  const p = passkeyPicks.get(tabId)
  // Another frame's call leaves it for the one it's for.
  if (!p || p.frame !== frame) return null
  passkeyPicks.delete(tabId)
  return Date.now() - p.at < PICK_MS && new URL(page).origin === p.origin ? p.pick : null
}

/** What lib/auto.js's list does with passkeys. A `pick` is `{account, vault, id, credential, seen}`,
 *  `seen` when the browser vouches that nothing covered the list: only then may the second question be left out. */
const passkeyOps = {
  here: answersPasskeys,
  waiting: async (tabId, { frame, origin }) => {
    const w = await passkeyWaiting(tabId, frame)
    return w && new URL(w.page).origin === origin ? w : null
  },
  /** Sign in with `pick`: the page's waiting call, when it takes it (`waits`), else the one its button makes. */
  sign: async (tabId, { frame, origin }, pick, waits) => {
    if (!waits) {
      passkeyPicks.set(tabId, { pick, frame, origin, at: Date.now() })
      return chrome.tabs.sendMessage(tabId, { action: 'picker', op: 'clickPasskey' }, { frameId: frame }).catch(() => {})
    }
    const w = await passkeyWaiting(tabId, frame)
    const tab = await chrome.tabs.get(tabId)
    if (!w || passkeyAsking.has(tabId)) throw fail('refused', /* i18n */ 'The page changed before Plaintext could fill it. Try again.')
    const { id, page: url, top, ...fields } = w
    const answer = await askPasskey('get', fields, { url, top, tab, id, used: true, active: true }, pick)
    // A no, or the app's word that something else answers: the page goes on waiting, and the list stays.
    if (!answer?.credential) throw fail('not_allowed', 'Not signed in.')
    await chrome.tabs.sendMessage(tabId, { action: 'passkeyAnswer', id: id.slice(id.indexOf(':') + 1), answer, origin: new URL(url).origin }, { frameId: frame })
  },
}

/** Whether the app would answer: asked once for every page that wants to know within a few seconds. */
let availability = null
function passkeyAvailable() {
  if (!availability || Date.now() - availability.at > 5000) availability = { at: Date.now(), answer: toApp('passkeyAvailable').then((yes) => yes === true, () => false) }
  return availability.answer
}

/** A page's passkey call (passkeys.js), answered by the app or this browser's own accounts. Null lets the browser's own
 *  prompt answer: there's no passkey for the site here, say. The site is checked against `page`, which is the browser's
 *  word for the frame, never the page's. */
async function passkey(msg, sender) {
  const { tab, frameId: frame } = sender
  if (tab?.id == null || !/^https?:/.test(sender.url ?? '')) return null
  // A sandboxed page's origin is opaque, whatever its address (Chrome says; the relay checks in Firefox).
  if (sender.origin && sender.origin !== new URL(sender.url).origin) return null
  const id = `${frame}:${msg.id}`
  if (msg.op === 'cancel') {
    passkeyCancel(tab.id, id, frame)
    return null
  }
  // In a frame, the page around it, unless it's of the same origin (and `same`: all between them are): the prompt names
  // both, and what's signed says so, as the browser's would.
  const top = frame && !(msg.same === true && new URL(sender.url).origin === new URL(tab.url ?? sender.url).origin) ? (tab.url ?? '') : undefined
  if (top !== undefined && !/^https?:/.test(top)) return null
  // The page's own frame within another site's: the browser says no more of that one than this, so the prompt couldn't name it.
  if (top !== undefined && new URL(top).origin === new URL(sender.url).origin) return null
  const app = Boolean(await local('app'))
  // A page wrapped before the setting was turned off.
  if (!app && !(await settings()).passkeys) return null
  // An app from before it took these would say nothing of the page around the frame.
  if (app && top !== undefined && !(await local('appFrames'))) return null
  // Only the tab in front learns whether the app would answer, so a page left in the background can't watch it.
  // Locked, this browser's own accounts would too: the prompt unlocks them.
  if (msg.op === 'waiting') {
    // One that names the passkeys it takes is the browser's: from whether the list has one, the page would learn which are saved.
    if (msg.data?.allow?.length !== 0) return null
    // Nor is there a list in another site's frame.
    if (passkeyGone.delete(`${tab.id}:${id}`) || !loginPage(sender)) return null
    await chrome.storage.session.set({ [`passkey:${tab.id}:${frame}`]: { ...passkeyFields('get', msg.data), id, page: sender.url, ...(top && { top }) } })
    // Given up on meanwhile.
    if (passkeyGone.delete(`${tab.id}:${id}`)) await chrome.storage.session.remove(`passkey:${tab.id}:${frame}`)
    else await onPasskeyWaiting(tab.id, frame)
    return null
  }
  if (msg.op === 'available') return tab.active ? (app ? passkeyAvailable() : (await accounts()).length > 0) : false
  if ((msg.op !== 'get' && msg.op !== 'create') || !tab.active) return null
  // Only the page in front asks. A frame may do so while the focus is in the page around it.
  if (msg.front !== true && !(frame && (await chrome.windows.get(tab.windowId).then((w) => w.focused, () => false)))) return null
  // As the browser has it: another site's frame makes a new passkey only right after a click or a key there.
  if (msg.op === 'create' && top && msg.active !== true) return null
  if (passkeyGone.delete(`${tab.id}:${id}`)) return STOPPED
  if (passkeyAsking.has(tab.id)) return { error: 'NotAllowedError', message: 'A request is already pending.' }
  const chosen = msg.op === 'get' ? takePick(tab.id, frame, sender.url) : null
  return askPasskey(msg.op, passkeyFields(msg.op, msg.data), { url: sender.url, top, tab, id, used: msg.used, active: msg.active === true || Boolean(chosen) }, chosen)
}

/** Only the request's fields (passkeys.js `request`): nothing else the page adds goes on. */
function passkeyFields(op, d) {
  d ??= {}
  const str = (v) => (typeof v === 'string' ? v : '')
  const strs = (v) => (Array.isArray(v) ? v.filter((x) => typeof x === 'string') : [])
  const salts = (v) => ({ first: str(v?.first), ...(typeof v?.second === 'string' && { second: v.second }) })
  const prf = d.prf && { ...(d.prf.eval && { eval: salts(d.prf.eval) }), evalByCredential: Object.fromEntries(Object.entries(d.prf.evalByCredential ?? {}).map(([id, v]) => [id, salts(v)])) }
  return op === 'get'
    ? { rpId: str(d.rpId), challenge: str(d.challenge), allow: strs(d.allow), prf }
    : { rp: { id: str(d.rp?.id), name: str(d.rp?.name) }, user: { id: str(d.user?.id), name: str(d.user?.name), displayName: str(d.user?.displayName) }, challenge: str(d.challenge), algs: Array.isArray(d.algs) ? d.algs.filter(Number.isInteger) : [], attachment: typeof d.attachment === 'string' ? d.attachment : null, exclude: strs(d.exclude), prf }
}

/** The request `fields`, asked by the page at `from.url` in `from.tab` as `from.id` (`from.top`: the address of the page
 *  around it, for a frame in another site's), to the app or to this browser's own
 *  accounts. `chosen`: the passkey the person picked in the list on the page, the only one asked about then. */
async function askPasskey(op, fields, from, chosen) {
  const { tab, active, top } = from
  fields = { ...fields, ...(top && { top }) }
  const request = crypto.randomUUID()
  passkeyAsking.set(tab.id, { request, id: from.id })
  try {
    if (!(await local('app'))) return await ownPasskey(request, op, fields, from, chosen)
    // Right after a click or a key on the page, the app also comes up when it's locked or not running.
    const launch = active && Boolean(await local('appPasskeys'))
    return { credential: await toApp(op === 'get' ? 'passkeyGet' : 'passkeyCreate', { ...fields, page: from.url, request, active, ...(launch && { launch }), ...(chosen && { pick: chosen }) }) }
  } catch (e) {
    // Fixed words: the app's own may name a contact or quote the server, which the page mustn't read.
    if (e.name === 'not_allowed') return { error: 'NotAllowedError' }
    if (e.name === 'exists') return EXISTS
    return null
  } finally {
    if (passkeyAsking.get(tab.id)?.request === request) passkeyAsking.delete(tab.id)
  }
}

// This browser's own accounts (wasm/src/passkeys.rs) ask in a window of the extension's own (popup.html?passkey=<request>),
// which no page can draw over, press for the person, or tell from another site's: it names the site as the browser does.

/** (Those of `op` 'login' are the browser's own sign-in box's, below: {op, page, led, tab, from, windowId, answer, resolve}.)
 *  request → {op, r (the request, JSON), page, site, user, windowId, tab and from (the page's tab and window), rows, saving,
 *  resolve}. */
const prompts = new Map()
/** The tabs where the person last said no. */
const refused = new Set()
const PROMPT = { width: 380, height: 480 }

async function ownPasskey(request, op, fields, { url: page, top, tab, used, active }, chosen) {
  await ready
  const r = JSON.stringify(fields)
  let asked
  try {
    asked = JSON.parse(passkeyAsked(r, page))
  } catch {
    return null // One the browser would refuse, or that Plaintext can't make: the browser says so.
  }
  // A sync stuck on a server that doesn't answer mustn't hold every site's passkeys up: the browser answers then.
  let only // the picked one, while it's still there
  const rows = await Promise.race([
    serial(async () => {
      await lockIfIdle()
      const on = await unlocked()
      const all = on.length ? passkeyRows(on, r, page) : null
      const it = chosen && all?.find((x) => x.account === chosen.account && x.vault === chosen.vault && x.id === chosen.id && x.credential === chosen.credential)
      only = it?.credential
      return it ? [it] : all
    }),
    new Promise((resolve) => setTimeout(resolve, 3000)),
  ])
  if (rows === undefined || (op === 'get' && rows?.length === 0)) return null
  // Sites also call as they load, so for a new passkey, or while locked, when nobody knows whether there's one here (the
  // window asks to unlock first), the window opens only on a page the person has used; and after a no in this tab, only
  // right after a click or a key there, so a page can't keep bringing it up.
  if ((op === 'create' || !rows) && !used) return null
  if (refused.has(tab.id) && !active) return null
  refused.delete(tab.id)
  if (!rows && !(await accounts()).length) return null
  // (In another site's frame it's always asked, since the prompt says whose page that is.)
  const sure = !top && (await settings()).passkeyPick
  if (passkeyAsking.get(tab.id)?.request !== request) return STOPPED
  return new Promise((resolve) => {
    prompts.set(request, { op, r, page, ...asked, tab: tab.id, from: tab.windowId, rows, only, resolve })
    // Picked in the list just now, and the person turned the second question off.
    if (only && chosen.seen && sure) serial(() => OWN_PASSKEYS.passkeyAllow(request, 0)).catch(() => endPrompt(request, { error: 'NotAllowedError' }))
    else openPrompt(request, tab.windowId).catch(() => endPrompt(request, null))
  })
}

const passkeyRows = (on, r, page) => on.flatMap(([a, acct]) => JSON.parse(acct.passkeyRows(r, page)).map((x) => ({ ...x, account: a.key })))

/** Over the page's top right corner, where the toolbar's popup opens. */
async function openPrompt(request, from) {
  const at = await chrome.windows.get(from).catch(() => ({}))
  const make = (place) => chrome.windows.create({ url: prompts.get(request)?.op === 'login' ? `popup.html?login=${request}&site=${encodeURIComponent(hostOf(prompts.get(request).page))}` : `popup.html?passkey=${request}`, type: 'popup', focused: true, ...PROMPT, ...(prompts.get(request)?.op === 'create' && { height: 640 }), ...place })
  const place = Number.isInteger(at.left) && at.width ? { left: Math.max(0, at.left + at.width - PROMPT.width - 24), top: Math.max(0, at.top + 80) } : {}
  // Chrome refuses a place that's mostly off the screen.
  const w = await make(place).catch(() => make({}))
  const p = prompts.get(request)
  if (p) p.windowId = w.id
  // The page gave up as it opened.
  else await chrome.windows.remove(w.id).catch(() => {})
}

/** Answer the page and close the window. */
async function endPrompt(request, answer) {
  const p = prompts.get(request)
  if (!p) return
  prompts.delete(request)
  if (p.windowId != null) await chrome.windows.remove(p.windowId).catch(() => {})
  // The browser's own prompt answers only a page in front.
  if (!answer) await chrome.windows.update(p.from, { focused: true }).catch(() => {})
  p.resolve(answer)
}

const refuse = (request, p) => (refused.add(p.tab), endPrompt(request, { error: 'NotAllowedError' }))

// Closed by the person: a no, unless they had said yes to a new passkey. That one may be on the server already, so the
// page hears how it went, or the item would keep a passkey the site doesn't know.
chrome.windows?.onRemoved.addListener((id) => {
  for (const [request, p] of prompts) {
    if (p.windowId !== id) continue
    p.windowId = null
    if (p.op === 'login') boxWent(new URL(p.page).origin, 'closed').finally(() => endPrompt(request, null))
    else if (!p.saving) refuse(request, p)
  }
})

/** The prompt's questions, behind the core's queue. Null: it's over, and the window closes. */
const OWN_PASSKEYS = {
  /** What it asks, once unlocked: `rows` are the passkeys to choose from, or for a new passkey the ones the site has. */
  passkeyPrompt: async (request) => {
    const p = prompts.get(request)
    if (!p) return null
    p.rows = passkeyRows(await unlocked(), p.r, p.page).filter((x) => !p.only || x.credential === p.only)
    // Unlocked for nothing: the browser may have one.
    if (p.op === 'get' && !p.rows.length) return void (await endPrompt(request, null))
    return { op: p.op, site: p.site, user: p.user, framed: p.framed, rows: p.rows.map(({ title, user }) => ({ title, user })) }
  },
  /** Where a new passkey can go (DESIGN "Where it's saved"): this site's logins, or those matching `query`. */
  passkeyPlaces: async (request, query) => {
    const p = prompts.get(request)
    if (!p) return null
    const on = await unlocked()
    if (!on.length) throw fail('locked', /* i18n */ 'Unlock Plaintext first.')
    const places = on.flatMap(([a, acct]) => JSON.parse(acct.passkeyPlaces(p.r, p.page, query)).map((x) => ({ ...x, account: a.key })))
    return JSON.parse(passkeyOrder(JSON.stringify(places)))
  },
  /** Yes: with the passkey `pick` of `rows`, or for a new one in the place `pick` of `passkeyPlaces`. */
  passkeyAllow: async (request, pick) => {
    const p = prompts.get(request)
    if (!p) return null
    const on = await unlocked()
    if (!on.length) throw fail('locked', /* i18n */ 'Unlock Plaintext first.')
    await touch()
    // The site learns there's one here only now that the person saw it (WebAuthn asks for that consent).
    if (p.op === 'create' && p.rows?.length) return void (await endPrompt(request, EXISTS))
    const row = p.rows?.[pick ?? 0]
    const from = p.op === 'get' ? row?.account : pick?.account
    const [a, acct] = on.find(([x]) => x.key === from) ?? []
    if (!acct) throw fail('locked', /* i18n */ 'Unlock Plaintext first.')
    let credential
    p.saving = p.op === 'create'
    try {
      credential = JSON.parse(p.op === 'get' ? await acct.passkeySign(p.r, p.page, row.vault, row.id, row.credential) : await acct.passkeyMake(p.r, p.page, JSON.stringify(pick)))
    } catch (e) {
      p.saving = false
      if (p.windowId == null) refuse(request, p)
      // The login or its vault changed since the prompt: nothing was made, and what it pulled shows in the next list.
      if (e.name === 'place') throw (await save(a.key, acct).catch(() => {}), e)
      // What it changed here must never go out later, since the site hears of nothing: opened again from the copies kept.
      open.get(a.key)?.free()
      open.delete(a.key)
      seen.delete(a.key)
      if (e.name === 'signed_out') await forget(a.key)
      if (e.name === 'network') throw p.op === 'get' ? fail('offline', /* i18n */ "Couldn't reach your server. Try again when you're online.") : fail('offline', /* i18n */ "Couldn't reach your server, so the passkey wasn't saved. Try again when you're online.")
      throw e
    }
    // Its own copy failing to save (a full disk) changes nothing for the site: the server has it, and the next sync brings it.
    await save(a.key, acct).catch(() => {})
    await endPrompt(request, { credential })
    return true
  },
}

// ---------- The browser's own sign-in box (DESIGN "The browser's own sign-in box") ----------

/** Tab → its last request here, {key, ours}: answered with a login (`ours`), or left to the browser. Asked again, what
 *  answered didn't take, and the browser's box has it from then on. */
const answered = new Map()
/** A page waits blank meanwhile: should the core be held up (a sync, an upload), the browser's box it is. */
const soon = (p) => Promise.race([p, new Promise((resolve) => setTimeout(resolve, 3000, null))])

/** The username and password for a site that asks the tab to sign in over HTTP, or null: the browser shows its box. Only
 *  for the tab's own page, never what a page loads from elsewhere, nor a proxy. */
async function httpAuth({ requestId, url, tabId, isProxy, documentLifecycle, initiator, originUrl }) {
  if (isProxy || tabId < 0 || documentLifecycle === 'prerender') return null
  const { origin, hostname } = new URL(url)
  // Chrome's word, or Firefox's; neither for an address the person typed or a bookmark, and the browser's own pages and
  // extensions' aren't a site's.
  const from = initiator ?? originUrl
  const led = from != null && !/^(chrome|edge|opera|about|(chrome|moz)-extension):/.test(from) && !(URL.canParse(from) && new URL(from).hostname === hostname)
  const ops = await autoOps()
  const key = `${requestId} ${url}`
  const answer = (r, quiet) => (answered.set(tabId, { key, ours: true }), boxAnswer(ops, tabId, url, r, quiet))
  const leave = () => (answered.set(tabId, { key, ours: false }), boxShows(tabId, origin).then(() => null))
  const before = answered.get(tabId)
  if (before?.key === key) {
    if (before.ours) await boxWent(origin, 'failed')
    return leave()
  }
  try {
    const picked = await boxPick(tabId, origin)
    if (picked) return await answer(picked)
    const what = await soon(onBox(ops, tabId, url, led))
    if (what?.login) return (await soon(answer(what.login, true))) ?? (await leave())
    if (what && chrome.windows && (await chrome.tabs.get(tabId)).active) return (await askLogin(requestId, tabId, url, led, answer)) ?? (await leave())
  } catch (e) {
    console.warn('Plaintext: the sign-in box is left to the browser', e?.name)
  }
  return leave()
}

/** Ask which login, or to unlock first, in a window of the extension's own (popup.html?login=<request>). */
async function askLogin(requestId, tab, page, led, answer) {
  const request = crypto.randomUUID()
  const { windowId: from } = await chrome.tabs.get(tab)
  // Stopped, or the tab went elsewhere, where Firefox says nothing of this request. (Closed: `tabs.onRemoved`, below.)
  const where = { urls: ['https://*/*', 'http://*/*'], types: ['main_frame'], tabId: tab }
  const stopped = (d) => void (d.requestId === requestId && endPrompt(request, null))
  const left = (d) => void (d.requestId !== requestId && endPrompt(request, null))
  chrome.webRequest.onErrorOccurred.addListener(stopped, where)
  chrome.webRequest.onBeforeRequest.addListener(left, where)
  try {
    return await new Promise((resolve) => {
      prompts.set(request, { op: 'login', page, led, tab, from, answer, resolve })
      openPrompt(request, from).catch(() => endPrompt(request, null))
    })
  } finally {
    chrome.webRequest.onErrorOccurred.removeListener(stopped)
    chrome.webRequest.onBeforeRequest.removeListener(left)
  }
}

// (Safari has no such event.)
chrome.webRequest?.onAuthRequired?.addListener(
  (details, done) => void httpAuth(details).then((authCredentials) => done(authCredentials ? { authCredentials } : {}), () => done({})),
  { urls: ['https://*/*', 'http://*/*'], types: ['main_frame'] },
  ['asyncBlocking'],
)

/** That window's questions. */
const BOX = {
  // Every few seconds, which also keeps this background running while the page waits.
  boxOpen: async (p) => Boolean(p),
  /** The logins to choose from, once unlocked; null when it's over: one was clearly meant, or there's none. */
  boxLogins: async (p, { request }) => {
    if (!p) return null
    const what = await onBox(await autoOps(), p.tab, p.page, p.led)
    if (what?.locked) throw fail('locked', /* i18n */ 'Unlock Plaintext first.')
    if (what?.rows) return what.rows.map(({ account, vault, id, title, username }) => ({ account, vault, id, title, username }))
    await endPrompt(request, what?.login ? await p.answer(what.login, true) : null)
    return null
  },
  boxUse: async (p, { request, login }) => (p && (await endPrompt(request, await p.answer(login))), true),
  boxQuiet: async (p, { request }) => (p && (await boxQuiet(p.page), await endPrompt(request, null)), true),
}

/** The history's questions, not behind the core's queue either: a sync mustn't hold a copy's record up, nor a lock lose it. */
const HISTORY = {
  recordGenerated: async (msg) => (await history.record({ ...msg, site: await siteFor(msg.tabId, msg.site) }), true),
  generatedHistory: async () => {
    // Locked meanwhile: say so, not that there's nothing.
    if (!Object.keys(await chrome.storage.session.get(null)).some((k) => k.startsWith('session:'))) throw fail('locked', /* i18n */ 'Unlock Plaintext first.')
    return history.list()
  },
  clearGenerated: async () => (await history.clear(), true),
}

/** Who signs in from the content script's steps and the picker: the app's vaults once paired, else this browser's. */
const autoOps = async () => ({ ...((await local('app')) ? viaApp.ops : own), passkeys: passkeyOps })

/** An item as its page shows it: a card's Type says its number's network where nothing else is (DESIGN "Payment cards"). */
const shown = (it) => (it.kind === 'card' ? { ...it, sections: JSON.parse(shownSections(it.kind, JSON.stringify(it.sections ?? []))) } : it)

async function answer(msg, sender) {
  // A built-in logo's tile (lib/ui.js monogram) for the popup, the full view or the picker, paired or not: by a
  // row's slug or an item's title and websites. Nothing secret and nothing kept, so not behind the core's queue.
  if (msg?.action === 'brandTile') {
    await ready
    const tile = brandTile(msg.slug ?? itemBrand(JSON.stringify({ title: msg.title ?? '', urls: msg.urls ?? [] })))
    return tile ? JSON.parse(tile) : null
  }
  if (pickerFrame(sender)) return fromPickerFrame(await autoOps(), msg, sender)
  if (AUTO.has(msg?.action)) return fromLoginPage(await autoOps(), msg, sender)
  const mine = (sender.url ?? '').startsWith(chrome.runtime.getURL(''))
  if (mine && PAIRING.has(msg?.action)) return pairing(msg)
  if (mine && Object.hasOwn(BOX, msg?.action ?? '')) {
    const p = prompts.get(msg.request)
    return BOX[msg.action](p?.op === 'login' ? p : null, msg)
  }
  // Not one at a time: the app's prompt may wait for the person.
  if (!mine && msg?.action === 'passkey') return passkey(msg, sender)
  if (mine && (await local('app'))) return msg?.action === 'status' ? { ...(await viaApp.fromPage(msg)), app: true } : viaApp.fromPage(msg)
  // Not behind a call that holds the core, which may be the full view's upload for minutes.
  if (mine && msg?.action === 'lock') return lockNow().then(() => true)
  if (mine && HISTORY[msg?.action]) return lockIfIdle(lockNow).then(() => HISTORY[msg.action](msg))
  if (mine && msg?.action === 'touch') return touchFromView(!!msg.busy)
  // Every few seconds from an open prompt, which also keeps this background running while the page waits.
  if (mine && msg?.action === 'passkeyOpen') return prompts.has(msg.request)
  // The browser's own prompt instead.
  if (mine && msg?.action === 'passkeyOther') return prompts.get(msg.request)?.saving ? false : endPrompt(msg.request, null).then(() => true)
  if (mine && OWN_PASSKEYS[msg?.action]) {
    return serial(async () => {
      await lockIfIdle()
      return OWN_PASSKEYS[msg.action](msg.request, msg.pick ?? msg.query)
    })
  }
  return serial(() => (mine ? fromPage(msg) : fromContent(msg, sender)))
}

chrome.runtime.onConnect.addListener(onPickerPort)

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  if (sender.id !== chrome.runtime.id || msg?.action === 'wipe-clipboard') return false
  answer(msg, sender).then(
    (ok) => reply({ ok }),
    (e) => reply({ error: { name: e?.name ?? 'error', message: e?.message ?? String(e), ...words(e), ...(typeof e?.was === 'string' && { was: e.was }) } }),
  )
  return true
})

// ---------- Keyboard shortcut ----------

// Firefox for Android has no keyboard shortcuts (nor the toolbar button's menu below).
chrome.commands?.onCommand.addListener(async (command, tab) => {
  if (command !== 'fill' || !tab?.id) return
  if (await local('app')) return viaApp.fillBest(tab.id).catch(() => chrome.action.openPopup().catch(() => {}))
  serial(async () => {
    await lockIfIdle()
    const { rows } = await list(tab.id, '')
    // The login the page's step points at (the email it shows, the login of the step before), else its first.
    const r = (await best(tab.id, rows)) ?? rows.find((r) => r.here && r.has_password)
    if (!r) return chrome.action.openPopup().catch(() => {})
    return fillAndGo(fill, tab.id, r.account, r.vault, r.id)
  }).catch(() => {})
})

chrome.tabs.onRemoved.addListener((tabId) => {
  refused.delete(tabId)
  answered.delete(tabId)
  for (const [request, p] of prompts) if (p.op === 'login' && p.tab === tabId) endPrompt(request, null)
  chrome.storage.session.remove([`box:${tabId}`, `pending:${tabId}`, `filled:${tabId}`, `picker:${tabId}`, `idp:${tabId}`, `out:${tabId}`, `want:${tabId}`])
  chrome.storage.session.get(null).then((s) => chrome.storage.session.remove(Object.keys(s).filter((k) => k.startsWith(`passkey:${tabId}:`))))
  passkeyPicks.delete(tabId)
  passkeyCancel(tabId)
})

// First install: straight to adding an account.
chrome.runtime.onInstalled.addListener(({ reason }) => {
  if (reason === 'install') chrome.runtime.openOptionsPage()
  // The toolbar button's own menu (right-click): the full view.
  chrome.contextMenus?.create({ id: 'open-app', title: chrome.i18n?.getMessage?.('open') || 'Open Plaintext', contexts: ['action'] }, () => void chrome.runtime.lastError)
})
chrome.contextMenus?.onClicked.addListener(({ menuItemId }) => menuItemId === 'open-app' && chrome.tabs.create({ url: chrome.runtime.getURL('app.html') }))

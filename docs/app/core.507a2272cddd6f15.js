// The web app's core: the unlocked accounts, this browser's copies, locking.
// Plaintext's own code (Rust, as WebAssembly) does every key, seal, signature
// and sync decision, as in the extension; this file only keeps things and
// answers the page through `ask` (lib/ui.js), like the extension's background.
//
// Storage (IndexedDB, this origin only):
//   accounts  [{key, server, username, sealed, trust, next, seckeys}]  (the Secret Key sealed under the password;
//             trust: the token that spares this browser the account's security key, if it needs one,
//             which the server only takes with the account's password; next: sealed under a new
//             password while changing it, until an unlock shows which one the server has;
//             seckeys: {salt, account_id, keys: [{name, cred, kind, transports, session, sealed, trust, added}]},
//             the passkeys and security keys that unlock it here, each sealing a session of its own
//             under its PRF output, as the extension keeps them (DESIGN "Security keys"))
//   local:<key>  this device's vault and keyring copies, sealed with the Account Key
//   generated:<key>  the account's history of generated passwords and usernames, sealed the same way (lib/generated.js)
//   settings  {lockMinutes, clipboardSeconds, lockWithScreen, breachCheck, sortRecent, newExact}  (breachCheck: the person turned
//             the breach check on; lockWithScreen: lock when the screen locks, where the browser tells a page,
//             `IdleDetector`; sortRecent: the lists put the most recently changed items first;
//             newExact: new logins start with *Fill only on this subdomain* on; lockMinutes -1: `ON_DEVICE_LOCK`)
// Memory only: each unlocked account's session (token and Account Key, the key only inside the core), so reloading locks.
//
// Opened inside the browser extension (its full view, extension/package.py), the same pages keep nothing of
// their own: the accounts, settings and copies are the extension's (storage.local, as background.js keeps
// them), and the unlocked session is its `session:<key>` (storage.session), so one unlock serves the popup,
// filling and this page. Each call here picks the accounts up from there first, under a lock the background
// takes too (`shared`), locking and idling are the background's, and reloading or closing the page locks
// nothing. See DESIGN "The extension's full view".
import init, { Account, brandTile, BreachedSites, checkPassword, dateHint, dateRead, dateShown, deviceCode, fillCardType, generate, insecureUrl, isItemLink, isPairingCode, isVerifyCode, itemBrand, itemFromTemplate, itemKinds, itemLink, itemTemplate, locationLink, locationMoved, locationPlaced, maxAttachment, Merge, newItemId, notesBlocks, openForKey, openSecretKey, ownKind, Pairing, parseDeviceCode, pickTag, qrCode, readQr, resealSecretKey, sealForKey, setNewLoginsExact, shownSections as shownFor, signInProviders, sshFile, sshFill, sshGenerate, sshImport, sshShown, splitAddress, strength, suggestTags, templateFromItem, templateIcons, totp, Watchtower, wifiCode } from './pkg/plaintext_wasm.js'
import { generatedHistory } from './lib/generated.js'
import { send } from './lib/net.js'
import { b64, useBackend } from './lib/ui.js'
import { t } from './lib/i18n.js'

export { dateHint, dateRead, dateShown, deviceCode, fillCardType, generate, insecureUrl, isItemLink, isPairingCode, isVerifyCode, itemFromTemplate, itemKinds, itemLink, itemTemplate, locationLink, locationMoved, locationPlaced, maxAttachment, Merge, newItemId, notesBlocks, ownKind, parseDeviceCode, pickTag, qrCode, readQr, signInProviders, sshFile, sshFill, sshImport, sshShown, splitAddress, strength, suggestTags, templateFromItem, templateIcons, totp, wifiCode }
/** An item's sections as its page shows them: a card's Type says its number's network (DESIGN "Payment cards"). */
export const shownSections = (it) => (it.kind === 'card' ? JSON.parse(shownFor(it.kind, JSON.stringify(it.sections ?? []))) : (it.sections ?? []))

/** This page is the browser extension's full view, not the web app. */
export const EXTENSION = /^(chrome|moz)-extension:$/.test(location.protocol)
/** Plaintext Cloud, or the server this copy of the app came from (a self-hosted one). */
export const DEFAULT_SERVER = EXTENSION || location.hostname === 'getplaintext.org' ? 'https://vault.getplaintext.org' : location.origin
/** The browser tells a page when the screen locks (`IdleDetector`, Chromium): `lockWithScreen` can be offered. */
export const SCREEN_LOCK = !EXTENSION && 'IdleDetector' in globalThis
/** `lockMinutes` with no idle time: only when this device locks. Offered where the browser says so: Firefox and Safari
 *  don't, nor Chromium on a Linux desktop without a screensaver service; a web page, once the person allows it. */
export const ON_DEVICE_LOCK = -1
export const TELLS_LOCK = (SCREEN_LOCK || (EXTENSION && !/Firefox\//.test(navigator.userAgent))) && !/Linux/.test(navigator.userAgent)
let screenWatch = null // the running detector's AbortController (`watchScreen`)
/** How long a copied secret stays on the clipboard: the settings' `clipboardSeconds` choices. */
export const CLEAR_CHOICES = [30, 90, 300]
const BROWSER = /Firefox\//.test(navigator.userAgent) ? 'Firefox' : /Edg\//.test(navigator.userAgent) ? 'Edge' : /Chrome\//.test(navigator.userAgent) ? 'Chrome' : /Safari\//.test(navigator.userAgent) ? 'Safari' : 'a browser'
// The extension's sessions are named as its background names them.
const DEVICE = EXTENSION ? `${BROWSER === 'Firefox' ? 'Firefox' : 'Chrome'} extension` : `Web app in ${BROWSER}`
/** The RP ID of the passkeys and security keys that unlock accounts here: this page's own host, so
 *  they're this origin's alone, or in the extension `plaintext.invalid`, as its settings page uses
 *  (DESIGN "Security keys"). Never an IP address, which WebAuthn refuses, so there `KEYS` is false
 *  and nothing offers them. */
export const KEY_RP = EXTENSION ? 'plaintext.invalid' : location.hostname
export const KEYS = !!globalThis.PublicKeyCredential && !/^[\d.]+$|^\[/.test(KEY_RP)
/** Whether this page can ask a security key for `server`'s own RP ID (signing in with one, adding one): a web
 *  page only for its own host, the extension for any host it may reach (DESIGN "Signing in with a security key"). */
export const keysFor = (server) => KEYS && (EXTENSION ? !/^[\d.]+$|^\[/.test(new URL(server).hostname) : new URL(server).origin === location.origin)
/** The server forgets a sign-in waiting for its security key after 5 minutes. */
const SIGNIN_FOR_MS = 5 * 60_000

/** Load the core, after checking its bytes against the hash index.html pins. */
export const ready = (async () => {
  if (!crypto.subtle) throw new Error(/* i18n */ 'Plaintext needs a secure connection: open this page over https://.')
  // Packaged with the extension, whose store signs it: no hash to check, nor any cache to get around.
  if (EXTENSION) return void (await init({ module_or_path: new URL('pkg/plaintext_wasm_bg.wasm', import.meta.url) }))
  // Its file's name carries its hash (wasm/web.sh), so no cache can hand this page another build's.
  const { content: want, dataset } = document.querySelector('meta[name=plaintext-wasm]')
  const load = async (cache) => {
    const bytes = await (await fetch(new URL(dataset.src, import.meta.url), { cache })).arrayBuffer()
    const got = `sha256-${btoa(String.fromCharCode(...new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))))}`
    return got === want ? bytes : null
  }
  // A cache holding bad bytes under that name would outlive a reload, so ask the server itself once.
  const bytes = (await load('default')) ?? (await load('reload'))
  if (!bytes) throw new Error(/* i18n */ "Plaintext's code didn't match its published hash, so it wasn't started. Reload the page; if this keeps happening, tell us.")
  await init({ module_or_path: bytes })
})()

/** A new SSH key's private half as an OpenSSH file: Ed25519 from the core, or RSA with `bits`, which the browser makes off
 *  this thread (the core would hold the page up for seconds) and the core reads (DESIGN "SSH keys"). */
export async function newSshKey(bits) {
  if (!bits) return sshGenerate()
  const rsa = { name: 'RSASSA-PKCS1-v1_5', modulusLength: bits, publicExponent: new Uint8Array([1, 0, 1]), hash: 'SHA-256' }
  const { privateKey } = await crypto.subtle.generateKey(rsa, true, ['sign', 'verify'])
  const der = new Uint8Array(await crypto.subtle.exportKey('pkcs8', privateKey))
  const { key } = JSON.parse(sshImport(`-----BEGIN PRIVATE KEY-----\n${b64(der)}\n-----END PRIVATE KEY-----`, ''))
  der.fill(0)
  return key
}

// ---------- Storage ----------

const db = EXTENSION
  ? null
  : new Promise((resolve, reject) => {
      const r = indexedDB.open('plaintext', 1)
      r.onupgradeneeded = () => r.result.createObjectStore('kv')
      r.onsuccess = () => resolve(r.result)
      r.onerror = () => reject(r.error)
    })
function store(mode, f) {
  return db.then(
    (d) =>
      new Promise((resolve, reject) => {
        const t = d.transaction('kv', mode)
        const req = f(t.objectStore('kv'))
        t.oncomplete = () => resolve(req.result)
        t.onerror = t.onabort = () => reject(t.error)
      }),
  )
}
const get = EXTENSION ? async (k) => (await chrome.storage.local.get(k))[k] : (k) => store('readonly', (s) => s.get(k))
/** The accounts, kept in memory too for the calls that can't wait for storage. */
let accountsCache = []
// ponytail: in the extension the accounts list is written outside the `plaintext-core` lock (Web Locks don't nest, and
// some writes run inside a call), so a key added in the full view at the very moment Settings adds another could
// lose one; take that lock around each read-modify-write if that's ever seen.
async function saveAccounts(list) {
  if (!held) throw fail('busy', /* i18n */ 'Plaintext is open in another tab.')
  accountsCache = list
  await set('accounts', list)
}
const set = EXTENSION ? (k, v) => chrome.storage.local.set({ [k]: v }) : (k, v) => store('readwrite', (s) => s.put(v, k))
const del = EXTENSION ? (k) => chrome.storage.local.remove(k.startsWith('local:') ? [k, `rev:${k.slice(6)}`] : k) : (k) => store('readwrite', (s) => s.delete(k))

export const accounts = async () => (await get('accounts')) ?? []
/** The extension is paired with the desktop app, whose vaults it fills from instead (extension/lib/app.js). */
export const appPaired = async () => EXTENSION && !!(await get('app'))
export async function settings() {
  const s = { lockMinutes: 10, clipboardSeconds: 90, lockWithScreen: false, breachCheck: false, sortRecent: false, newExact: true, ...(await get('settings')) }
  lockMs = s.lockMinutes === ON_DEVICE_LOCK ? Infinity : s.lockMinutes * 60_000
  setNewLoginsExact(s.newExact)
  clearS = s.clipboardSeconds
  watchScreen(s.lockWithScreen)
  return s
}

/** Where the browser tells a page that the screen locked (`IdleDetector`, Chromium) and the person turned it on: lock
 *  then too. The permission is asked when they turn it on (app.js); a page that hasn't it watches nothing. In the
 *  extension the background watches (chrome.idle). */
let screenWanted = false // the latest `on`, which a call still asking for the permission checks again
async function watchScreen(on) {
  screenWanted = on
  if (!on || !SCREEN_LOCK) return screenWatch?.abort(), (screenWatch = null)
  if (screenWatch) return
  const granted = (await navigator.permissions.query({ name: 'idle-detection' }).catch(() => null))?.state === 'granted'
  if (!granted || screenWatch || !screenWanted) return
  const c = (screenWatch = new AbortController())
  try {
    const d = new IdleDetector()
    d.addEventListener('change', () => d.screenState === 'locked' && open.size && lock())
    await d.start({ threshold: 60_000, signal: c.signal })
  } catch {
    // Refused after all (the permission taken back): the next settings read tries again.
    if (screenWatch === c) screenWatch = null
  }
}

// ---------- Accounts ----------

const open = new Map() // key -> Account (wasm)
const histories = new Map() // key -> what opens its history of generated values (wasm `Generated`), so a sync never holds that up
const tokens = new Map() // key -> session token, so locking never has to ask an account that's busy
const sessionIds = new Map() // key -> the session id of the key it was unlocked with, if it was
const pending = new Map() // key -> {p: PendingSignIn, server, sealed, at}
let chain = Promise.resolve()
/** Aborted at every lock (and when another tab takes over), so an attachment still going up or down
 *  never holds the next unlock behind it, nor keeps a locked account's keys in memory meanwhile. It stays
 *  aborted until an unlock, sign-in or signup makes a new one (`fresh`, in its turn in the queue), so a call
 *  that outlives the lock between two files (a move taking its attachments along) sends no more of them. */
let cut = new AbortController()
const net = (method, url, token, body) => send(method, url, token, body, cut.signal)
const fresh = () => cut.signal.aborted && (cut = new AbortController())
/** Attachments going up or down: what the person started counts as use while it runs (see the 15 s check). */
let transfers = 0
/** One core call at a time: a Rust session can't serve two at once. */
function serial(fn) {
  const at = locks
  const go = () => ((turn = at), fn())
  const run = chain.then(EXTENSION ? () => locking.then(() => shared(go)) : go)
  chain = run.catch(() => {})
  return run
}

/** Titles A to Z, as `localeCompare` with base sensitivity sorts them, many times faster on a long list. */
const byTitle = new Intl.Collator(undefined, { sensitivity: 'base' }).compare
const fail = (name, message) => Object.assign(new Error(message), { name })
const hostOf = (url) => new URL(url).host
/** An account's key: its username at its server, so two servers on one host (another path,
 *  or http://) are two accounts. Never one of the `username@host` keys kept before, which have no `://`. */
function keyOf(username, server) {
  const u = new URL(server)
  // The extension's background keys them `username@host`, and so must this page in the extension.
  if (EXTENSION) return `${username}@${u.host}`
  return `${username}@${u.protocol}//${u.host}${u.pathname.replace(/\/+$/, '')}`
}
const TAKEN_OVER = /* i18n */ 'Plaintext was opened in another tab while this was saving, so the change may not have been kept. Check it there.'
const base = (server) => server.trim().replace(/\/+$/, '')
const cap = (t) => t.charAt(0).toUpperCase() + t.slice(1)

function checkServer(server) {
  let u
  try {
    u = new URL(server)
  } catch {
    throw fail('refused', /* i18n */ "That doesn't look like a server address. It looks like https://vault.example.com.")
  }
  if (u.protocol !== 'https:' && u.protocol !== 'http:') throw fail('refused', /* i18n */ 'A server address starts with https://.')
  // The extension's pages reach any server, as its background does, which takes the same addresses.
  if (EXTENSION && insecureUrl(server)) throw fail('refused', /* i18n */ "That address isn't https://. Plain http:// works only on this computer and private networks, because anyone on the way could take over the sign-in.")
  if (EXTENSION) return
  // Browsers let an https:// page reach plain http:// only on this computer.
  if (insecureUrl(server) || (u.protocol === 'http:' && !['localhost', '127.0.0.1'].includes(u.hostname))) {
    throw fail('refused', /* i18n */ "That address isn't https://. The web app reaches plain http:// only on this computer; for a server on your network, give it an https:// address (a Tailscale name gets one for free).")
  }
}

/** Accounts whose copies here couldn't be merged: never saved over, so what they hold isn't lost. */
const unmerged = new Set()
/** Keep this device's copies of an account, sealed with its Account Key: only
 *  while it's still signed in here, and never over copies that couldn't be merged. */
async function save(key, acct) {
  dropWatch()
  // A new `rev` with them, so the background (or another tab) picks these up before its next call (`pickUp`).
  if (EXTENSION && accountsCache.some((x) => x.key === key) && !unmerged.has(key)) {
    const rev = crypto.randomUUID()
    await chrome.storage.local.set({ [`local:${key}`]: acct.localState(), [`rev:${key}`]: rev })
    if (open.get(key) === acct && seen.has(key)) seen.get(key).rev = rev
    return
  }
  // A tab another one took over never writes: that tab keeps the copies now.
  if (held && accountsCache.some((x) => x.key === key) && !unmerged.has(key)) await set(`local:${key}`, acct.localState())
}

/** Sync, keep the copies, and say what the user should know: `[{text, key, unsent}]`, `unsent` a vault whose
 *  changes can't be sent (`unsentChanges`, `discardChanges`). */
async function syncOne(key, acct) {
  dropWatch() // a sync that fails partway may still have changed items
  let problems
  try {
    problems = JSON.parse(await acct.sync()).map((p) => ({ text: cap(p.text), key, unsent: p.unsent }))
    problems.unshift(...notice(key, acct))
  } catch (e) {
    // Not one this page locked meanwhile, whose logout is what the server answered.
    if (e.name === 'signed_out' && open.get(key) === acct) ended(key)
    throw e
  }
  await save(key, acct)
  return problems
}

/** A sign-in started when Plaintext had locked `at` times mustn't open its account if it
 *  has locked since, or another tab took over: its session ends instead. */
function stillOurs(at, server, account) {
  if (locks === at && held) return
  endSession(server, account.token())
  account.free()
  throw fail('signed_out', held ? /* i18n */ 'Plaintext locked meanwhile. Unlock it again.' : /* i18n */ 'Plaintext was opened in another tab meanwhile.')
}

/** The server's notice, until it's dismissed (`dismissNotice`): said to be from the server, as plain text. */
function notice(key, acct) {
  const n = JSON.parse(acct.notice())
  const server = accountsCache.find((a) => a.key === key)?.server
  if (!n) return []
  const text = server ? t('A notice from {server}: {text}', { server: hostOf(server), text: n.text }) : t('A notice from your server: {text}', { text: n.text })
  return [{ key, text, notice: n.id, url: n.url }]
}

/** A freshly signed-in account: merge this device's copies, then sync. */
async function settle(key, acct, at, server) {
  // Another unlock opened it meanwhile (the password while a key's session renewed, say): that one stays.
  if (open.has(key)) {
    endSession(server, acct.token())
    acct.free()
    return []
  }
  const problems = []
  const copies = await get(`local:${key}`)
  unmerged.delete(key)
  if (copies)
    await acct.loadLocal(copies).catch((e) => {
      unmerged.add(key)
      problems.push({ key, text: t("This device's saved copy couldn't be merged, so changes you make here aren't kept on this device: {error}", { error: t(e.message) }) })
    })
  // Once it's in `open`, a lock signs it out like any other.
  stillOurs(at, server, acct)
  // Signed out of here meanwhile (`remove`): it stays closed, and this session ends, a key's own too.
  if (!accountsCache.some((x) => x.key === key)) {
    endSession(server, acct.token(), true)
    acct.free()
    throw fail('signed_out', GONE)
  }
  open.set(key, acct)
  histories.set(key, acct.generated())
  tokens.set(key, acct.token())
  if (EXTENSION) await publish(key, acct)
  await save(key, acct)
  history.list().catch(() => {}) // what's too old goes from the storage
  try {
    problems.push(...(await syncOne(key, acct)))
  } catch (e) {
    problems.push({ key, text: e.name === 'network' ? t("Couldn't reach the server to sync; showing what this device has.") : t("Couldn't sync: {error}", { error: t(e.message) }) })
  }
  return problems
}

async function addAccount(acct, server, sealed, at, trust) {
  stillOurs(at, server, acct)
  const username = acct.username()
  const all = await accounts()
  // An account kept under an older key keeps it, and its copies here.
  const key = all.find((x) => keyOf(x.username, x.server) === keyOf(username, server))?.key ?? keyOf(username, server)
  stillOurs(at, server, acct) // again: no wait from here to the write
  const old = all.find((x) => x.key === key)
  trust ||= old?.trust
  // Added again (with the Emergency Kit, say): its keys stay, if it's the same account.
  const seckeys = old?.seckeys?.account_id && old.seckeys.account_id === acct.accountId() ? old.seckeys : null
  await saveAccounts([...all.filter((x) => x.key !== key), { key, server, username, sealed, ...(trust && { trust }), ...(seckeys && { seckeys }) }])
  signOut(key)
  const problems = await settle(key, acct, at, server)
  lastActive = Date.now()
  return { key, username, problems }
}

/** End an account's session on the server too, so a copied token stops
 *  working. Not waited for: an unreachable server mustn't hold anything up,
 *  and `keepalive` lets it go out while the tab closes. */
function signOut(key) {
  const token = tokens.get(key)
  const a = accountsCache.find((x) => x.key === key)
  if (token && a) endSession(a.server, token)
  forget(key)
}

/** Tokens of the open sessions a key's copy holds (opened or renewed with it here): locking leaves
 *  those alone, or the key would stop working. A set the logout as the page goes can check at once;
 *  each goes with its account's session here (`forget`). */
const keyTokens = new Map() // token -> how many holders (an unlock that outlived a lock, and the one after it)
const holdToken = (t) => keyTokens.set(t, (keyTokens.get(t) ?? 0) + 1)
function dropToken(t) {
  const n = keyTokens.get(t) ?? 0
  if (n > 1) keyTokens.set(t, n - 1)
  else keyTokens.delete(t)
}

/** `force`: even a key's own session (removing the account, or a session nothing will keep). */
function endSession(server, token, force = false) {
  if (!force && keyTokens.has(token)) return
  const headers = { 'content-type': 'application/json', authorization: `Bearer ${token}` }
  const logout = (keepalive) => fetch(`${server}/v1/logout`, { method: 'POST', headers, keepalive, redirect: 'error', credentials: 'omit', cache: 'no-store', referrerPolicy: 'no-referrer' })
  // A browser that can't keep a cross-origin request alive refuses it at once.
  logout(true).catch(() => logout(false)).catch(() => {})
}

/** Drop an account's session here. One still busy with a call is freed once that call ends. In the extension
 *  its session goes for the popup and the background too, unless `here` (they dropped it, or this page
 *  picks up a newer one). */
function forget(key, here = false) {
  handlers.stopBreaches() // its items go no further, to Have I Been Pwned either
  dropWatch()
  const acct = open.get(key)
  open.delete(key)
  histories.get(key)?.free()
  histories.delete(key)
  seen.delete(key)
  if (EXTENSION && !here) chrome.storage.session.remove([`session:${key}`, `notice:${key}`]).catch(() => {})
  if (sessionIds.has(key)) dropToken(tokens.get(key))
  tokens.delete(key)
  sessionIds.delete(key)
  // `unmerged` stays: a change still running saves after this, and settle() clears it at the next unlock.
  if (acct)
    chain
      .then(() => {
        if (lockedOut.get(key)?.acct === acct) lockedOut.delete(key)
        acct.free()
      })
      .catch(() => {})
}

/** A tab another one took over never writes: that tab keeps the copies now. */
const history = generatedHistory({ get, set, del, open: async () => (held ? [...histories] : []), keys: async () => (await accounts()).map((a) => a.key) })

accounts().then((a) => (accountsCache = a))

/** The server ended an account's session: lock it, and the page once none is left open. */
function ended(key) {
  forget(key)
  if (!open.size) lock()
}

/** The account `key` names, unlocked. */
function acct(key) {
  const a = open.get(key)
  if (!a) throw fail('signed_out', /* i18n */ 'That account is locked. Unlock Plaintext again.')
  return a
}

/** Run `f` on an unlocked account and keep its copies after. `edit`: an item's Save, kept even if a lock came while
 *  it waited its turn (`lockedOut`). */
async function change(key, f, edit = false) {
  // Taken over while this waited its turn.
  if (!held) throw fail('busy', TAKEN_OVER)
  const out = edit && lockedOut.get(key)
  const a = open.get(key) ?? (out && turn < out.at ? out.acct : acct(key))
  try {
    return await f(a)
  } catch (e) {
    // The server ended the session: keep the change here first (it goes out after
    // unlocking), then lock that account. Not one this page locked or removed meanwhile,
    // whose logout is what the server answered.
    if (e.name === 'signed_out' && open.get(key) === a) {
      await save(key, a)
      ended(key)
    }
    throw e
  } finally {
    // Also when it was locked meanwhile: the change is in this copy, which is freed only after this
    // (unless another tab took over, which keeps the copies from then on).
    await save(key, a)
    // Another tab took over meanwhile, so this copy wasn't kept here: unless the change reached the
    // server (which this can't tell), that tab doesn't have it. Said instead of whatever came back.
    if (!held) throw fail('busy', TAKEN_OVER)
  }
}

/** `items` (`[{key, …}]`) a batch per account, `f(key, list)` giving each one's result in its order: the results in
 *  the order given, where an account's whole batch failing (locked meanwhile, say) fails each of its items. */
async function batch(items, f) {
  const out = []
  for (const key of new Set(items.map((x) => x.key))) {
    const at = items.flatMap((x, i) => (x.key === key ? [i] : []))
    const r = await f(key, at.map((i) => items[i])).catch((e) => at.map(() => ({ message: e.message, name: e.name })))
    at.forEach((i, n) => (out[i] = r[n]))
  }
  return out
}

/** `f(merge, list)` with `items`' accounts in a `Merge`, and the items as it names them. */
async function merging(items, f, more = []) {
  const keys = [...new Set([...items.map((x) => x.key), ...more])]
  const m = new Merge()
  try {
    for (const k of keys) m.add(acct(k))
    return await f(m, JSON.stringify(items.map((x) => [keys.indexOf(x.key), x.vault, x.id])))
  } finally {
    m.free()
  }
}

/** `change` for a call that changes nothing here (a poll): its copies aren't kept again after it. */
async function peek(key, f) {
  if (!held) throw fail('busy', TAKEN_OVER)
  const a = acct(key)
  try {
    return await f(a)
  } catch (e) {
    if (e.name === 'signed_out' && open.get(key) === a) {
      await save(key, a)
      ended(key)
    }
    throw e
  }
}

/** Run an upload or download: Plaintext doesn't lock for idleness while it runs, as long as the page stays awake
 *  (the 15 s check). Locking by hand (or another tab) still cuts it off (`cut`). */
async function transfer(f) {
  transfers++
  try {
    return await f()
  } finally {
    transfers--
  }
}

/** Free the sign-ins waiting for a security key that the server has forgotten:
 *  each holds the Account Unlock Key. */
function dropExpired() {
  for (const [key, w] of pending) {
    if (Date.now() - w.at <= SIGNIN_FOR_MS) continue
    pending.delete(key)
    w.p.free()
  }
}

function keyStepFor(key, server, p, sealed) {
  pending.get(key)?.p.free()
  pending.set(key, { p, server, sealed, at: Date.now() })
  // A web page can ask a key only for its own host: a copy on the server's own address asks it here,
  // others go to the approval page or take a recovery code.
  const request = JSON.parse(p.request())
  return { key, server, page: p.page(), request: { ...request, allow: keysFor(server) && (EXTENSION || request.rpId === KEY_RP) ? request.allow : [] }, ok: false, error: 'key_needed' }
}

// ---------- Locking ----------

let lastActive = Date.now()
let importing = 0 // imports running: one the person started counts as use while it runs (see the 15 s check)
let lockMs = 10 * 60_000 // settings' lockMinutes, kept here for the checks that can't wait for storage
let clearS = 90 // and its clipboardSeconds
let onLock = () => {}
/** `f` runs whenever Plaintext locks (idle, another tab took over, or by hand). */
export const whenLocked = (f) => (onLock = f)

/** Lock if Plaintext has been left alone too long; says whether it did. Timers
 *  don't run in a frozen or background tab, or while the computer sleeps, so
 *  this also runs on the first touch and whenever the page comes back. */
function idleCheck() {
  dropExpired()
  // In the extension, the background keeps the time (`lockAt`), told of what people do here (`nudge`).
  // Only when this device locks, but nothing here hears of that (the permission was taken back): the default time.
  const ms = lockMs === Infinity && !screenWatch ? 10 * 60_000 : lockMs
  if (EXTENSION || !open.size || Date.now() - lastActive <= ms) return false
  lock()
  return true
}
/** Only what people do counts as use: a background sync mustn't keep Plaintext unlocked.
 *  A touch that locks goes no further: not to the view it was aimed at, nor (as the
 *  click a tap makes) to whatever the unlock page puts under the finger. */
function touch(e) {
  if (EXTENSION) nudge()
  if (!idleCheck()) return (lastActive = Date.now())
  e.stopPropagation()
  if (e.type !== 'pointerdown' && e.type !== 'touchstart') return
  const until = Date.now() + 1000
  addEventListener('click', function swallow(c) {
    removeEventListener('click', swallow, true)
    if (Date.now() < until) c.stopPropagation(), c.preventDefault()
  }, true)
}
for (const ev of ['pointerdown', 'keydown', 'wheel', 'touchstart']) addEventListener(ev, touch, { passive: true, capture: true })
for (const ev of ['focus', 'pageshow']) addEventListener(ev, idleCheck)
document.addEventListener('visibilitychange', idleCheck)
// The extension's idle time is the background's (`lockAt`), whose alarm may be a minute away: coming back to this
// tab after it shows nothing meanwhile.
if (EXTENSION)
  for (const [t, ev] of [[window, 'focus'], [window, 'pageshow'], [document, 'visibilitychange']])
    t.addEventListener(ev, async () => {
      const { lockAt } = await chrome.storage.session.get('lockAt')
      if (open.size && lockAt && Date.now() > lockAt) lock()
    })
// Reloading or closing the tab locks, and locking ends the server sessions; a page
// kept in the back/forward cache comes back locked.
// Not in the extension, whose session the popup and filling use too.
addEventListener('pagehide', () => !EXTENSION && (open.size || pending.size) && lock())

let locks = 0 // how many times Plaintext has locked, so a call that outlived a lock can tell
let turn = 0 // `locks` when the call running now was asked for (`serial`)
/** Accounts the last lock took, with how many locks that made: an item's Save asked for before it, still waiting its
 *  turn behind a sync then, is kept all the same (`change`), as it would have been a moment earlier, and goes out after
 *  unlocking. Each goes as its session is freed, after the calls that waited then (`forget`). Not in the extension,
 *  whose background keeps the copies. */
const lockedOut = new Map() // key -> {acct, at}
/** Lock every account; `quiet`: without showing the unlock page (another tab took over). In the extension the
 *  background locks them all, ending their sessions, unless `here`: it has (`pickUp`). */
export function lock(quiet = false, here = false) {
  locks++
  cut.abort()
  if (!EXTENSION) for (const [key, acct] of open) lockedOut.set(key, { acct, at: locks })
  handlers.stopBreaches()
  dropWatch()
  for (const key of [...open.keys()]) EXTENSION ? forget(key, true) : signOut(key)
  if (EXTENSION && !here) lockEverywhere()
  // Only a copy of ours that's still waiting to be cleared.
  if (clearTimer && document.hasFocus()) {
    navigator.clipboard.writeText('').catch(() => {})
    clearTimeout(clearTimer)
    clearTimer = null
  }
  for (const { p } of pending.values()) p.free()
  pending.clear()
  dropPairing()
  if (!quiet) onLock()
}

let lastTick = Date.now() // the 15 s check's last run: a much later one means the page was frozen or the computer slept
setInterval(async () => {
  const now = Date.now()
  const awake = now - lastTick < 90_000 // a hidden tab's timers may run only once a minute
  lastTick = now
  if (!open.size && !pending.size) return
  // An import or attachment the person started counts as use while it runs, so idle can't cut it short,
  // but never across a sleep or a frozen tab.
  if ((importing || transfers) && awake) EXTENSION ? tell('touch', { busy: true }) : (lastActive = now)
  if (EXTENSION) return
  await settings()
  idleCheck()
}, 15_000)

/** Only one tab at a time holds the accounts: two would overwrite each other's
 *  copies and lose changes. `onLost` runs if another tab takes over. */
let held = false
/** Whether this tab holds the accounts (no other tab took over). */
export const holding = () => held
export function holdTab(onLost, steal = false) {
  // The extension's tabs pick up each other's changes before each call instead (`shared`).
  if (EXTENSION || !navigator.locks) return Promise.resolve((held = true))
  return new Promise((resolve) => {
    navigator.locks
      .request('plaintext-app', steal ? { steal: true } : { ifAvailable: true }, (l) => {
        held = !!l
        resolve(held)
        return l ? new Promise(() => {}) : null
      })
      .catch(() => {
        held = false
        lock(true)
        onLost()
      })
  })
}

/** The code this tab shows for a signed-in phone to scan (DESIGN "Signing in by showing a code"), and the
 *  ones a wait still uses, which are freed once it's back. */
let pairing = null
const waiting = new Set()
/** Bumped by each start and stop: a start that comes back after a newer one, or after the page stopped, is dropped. */
let pairGen = 0
function dropPairing() {
  const p = pairing
  pairing = null
  if (p && !waiting.has(p)) p.free()
  dropAsk()
}
/** A new device's code scanned here (`pairingRequest`), until it's answered: `{key, ask}`. */
let pairingAsk = null
function dropAsk() {
  const p = pairingAsk
  pairingAsk = null
  // An answer still being sent holds it (a lock mid-answer): Rust frees it once that call ends.
  try {
    p?.ask.free()
  } catch {}
}

// ---------- In the extension: its accounts and session, shared with the background ----------

/** What this page last saw of each account it has open: the extension's `session:<key>`, and the `rev:<key>`
 *  written with its copies. A different one is someone else's (the popup's unlock, the background's save):
 *  this page opens the account afresh from them. */
const seen = new Map()

/** Tell the background something, never waiting for it: it answers in its turn under the lock `shared` holds. */
const tell = (action, data = {}) => chrome.runtime.sendMessage({ action, ...data }).catch(() => {})

/** The background's lock, once it has taken the sessions out of storage: until then no call here starts, or it
 *  would open them again (`pickUp`). Awaited before the Web Lock, which the background's lock needs too. */
let locking = Promise.resolve()
function lockEverywhere() {
  // The background gone (restarting): the sessions leave storage anyway, unended, as closing the browser leaves them.
  const gone = async () => {
    const s = await chrome.storage.session.get(null)
    await chrome.storage.session.remove(Object.keys(s).filter((k) => k.startsWith('session:')))
  }
  locking = chrome.runtime
    .sendMessage({ action: 'lock' })
    .then((r) => (r?.ok ? null : gone()))
    .catch(gone)
    .catch(() => {})
}

/** Run `fn` on the accounts as the extension has them now, under the lock the background's own calls
 *  take too (background.js `serial`), so neither writes over copies the other changed meanwhile. */
function shared(fn) {
  return navigator.locks.request('plaintext-core', async () => {
    await pickUp()
    return fn()
  })
}

/** Open here what the extension has unlocked, as it has it now, and drop what it has locked. */
async function pickUp() {
  // A lock while this waits (here, or elsewhere while nothing is open here) opens nothing: checked after each wait.
  const at = locks
  const s = await chrome.storage.session.get(null)
  accountsCache = await accounts()
  const had = open.size
  // Left alone too long: the background's lock ends the sessions, and its alarm may not have come yet.
  if (s.lockAt && Date.now() > s.lockAt) {
    if (had) lock()
    else tell('lock')
    return
  }
  const revs = await chrome.storage.local.get(accountsCache.map((a) => `rev:${a.key}`))
  let dropped = false
  for (const key of [...open.keys()])
    if (!s[`session:${key}`] || !accountsCache.some((a) => a.key === key)) {
      forget(key, true)
      dropped = true
    }
  for (const a of accountsCache) {
    const state = s[`session:${a.key}`]
    const rev = revs[`rev:${a.key}`] ?? null
    const was = seen.get(a.key)
    if (!state || (open.has(a.key) && was?.state === state && was.rev === rev)) continue
    if (open.has(a.key)) forget(a.key, true)
    const copies = await get(`local:${a.key}`)
    let acct
    try {
      // As the background picks one up after the browser suspended it: from the copies, with no network.
      acct = copies ? Account.restore(net, a.server, state, copies) : await Account.resume(net, a.server, state)
    } catch {
      continue // shown as locked; unlocking again opens it afresh
    }
    if (locks !== at || (await chrome.storage.session.get(`session:${a.key}`))[`session:${a.key}`] !== state) {
      acct.free()
      if (locks !== at) return
      continue
    }
    const token = JSON.parse(state).token
    fresh() // a lock here or elsewhere cut the last one's attachments
    open.set(a.key, acct)
    histories.set(a.key, acct.generated())
    tokens.set(a.key, token)
    seen.set(a.key, { state, rev })
    const id = await sessionId(token)
    if (locks !== at) return // its lock (`lock`) dropped it again, and anything opened before it
    // A key's own session, which no logout here may end (`endSession`), as locking leaves it.
    if (a.seckeys?.keys.some((k) => k.session === id)) {
      sessionIds.set(a.key, id)
      holdToken(token)
    }
  }
  // Locked elsewhere: this page shows it at once. Unlocked elsewhere while this page showed none: it opens.
  if (had && !open.size) lock(false, true)
  else if (dropped || (!had && open.size)) onLock()
}

/** An account this page opened is the extension's to use now: the popup, filling and the background's lock. */
async function publish(key, acct) {
  const state = acct.sessionState()
  const rev = (await chrome.storage.local.get(`rev:${key}`))[`rev:${key}`] ?? null
  // One this page couldn't open (no copies here, and no network) ends now, as the background's unlock ends it.
  const was = (await chrome.storage.session.get(`session:${key}`))[`session:${key}`]
  const old = was && JSON.parse(was).token
  const a = accountsCache.find((x) => x.key === key)
  if (old && old !== acct.token() && a) {
    const id = await sessionId(old)
    if (!a.seckeys?.keys.some((k) => k.session === id)) endSession(a.server, old)
  }
  // Locked meanwhile (the listener dropped it): not written back, so it ends here, where only this page has it
  // (a key's own session is held, and stays).
  if (open.get(key) !== acct) return void (a && endSession(a.server, acct.token()))
  await chrome.storage.session.set({ [`session:${key}`]: state })
  seen.set(key, { state, rev })
  tell('touch') // starts the idle time
}

/** What people do here keeps the extension unlocked, as using the popup does: told at most twice a minute. */
let nudged = 0
function nudge() {
  if (!open.size || Date.now() - nudged < 30_000) return
  nudged = Date.now()
  tell('touch')
}

// Locked or unlocked elsewhere (the popup, the idle time, another tab): this page follows at once, not at its next call.
if (EXTENSION)
  chrome.storage.onChanged.addListener((changes, area) => {
    // Paired with the desktop app meanwhile: the vaults are the app's now (app.js `start`).
    if (area === 'local' && 'app' in changes) return location.reload()
    if (area !== 'session') return
    // Gone: dropped here at once, not after a call that holds the core (an upload, say), which this cuts off.
    const gone = Object.keys(changes).filter((k) => k.startsWith('session:') && !changes[k].newValue && open.has(k.slice(8)))
    if (gone.length) {
      for (const k of gone) forget(k.slice(8), true)
      if (!open.size) lock(false, true)
      else onLock()
    }
    // New while this page has none open: opened.
    if (!open.size && Object.keys(changes).some((k) => k.startsWith('session:') && changes[k].newValue)) serial(() => {}).catch(() => {})
  })

// ---------- What the page asks (lib/ui.js `ask`) ----------

const handlers = {
  async state() {
    await ready
    // What the extension has unlocked now (`pickUp`).
    if (EXTENSION) await serial(() => {})
    accountsCache = await accounts()
    return {
      accounts: accountsCache.map((a) => ({
        key: a.key,
        server: a.server,
        username: a.username,
        unlocked: open.has(a.key),
        keys: (a.seckeys?.keys ?? []).map((k) => ({ name: k.name, added: k.added, kind: kind(k), now: k.session === sessionIds.get(a.key) })),
      })),
      settings: await settings(),
      // The extension's PIN opens what was open at the lock (background.js `unlockPin`).
      pin: EXTENSION && Boolean((await chrome.storage.session.get('pin')).pin?.sealed),
    }
  },

  /** The background opens what the PIN has sealed, for every page; this one then picks it up. */
  async unlockPin({ pin }) {
    const r = await chrome.runtime.sendMessage({ action: 'unlockPin', pin })
    if (r?.error) throw Object.assign(new Error(r.error.message), r.error)
    await serial(() => {})
    return r.ok
  },

  /** `GET /v1/info`, which also checks the server can be reached. */
  async info({ server }) {
    await ready
    server = base(server)
    checkServer(server)
    let r
    try {
      r = await send('GET', `${server}/v1/info`)
    } catch {
      throw fail('network', t("Couldn't reach {server}. Check the address and your connection. A server of your own needs a Plaintext release newer than 0.1.2 to work with the web app.", { server: hostOf(server) }))
    }
    if (r[0] !== 200) throw fail('server', t("{server} doesn't look like a Plaintext server.", { server: hostOf(server) }))
    return { ...JSON.parse(new TextDecoder().decode(r[1])), server }
  },

  async signup({ server, username, password, invite, campaign }) {
    await ready
    server = base(server)
    checkServer(server)
    const at = locks
    const code = invite?.trim().startsWith('plaintext:invite:') ? invite.trim().slice(17).split(':')[0] : invite
    // A campaign code rides on the sign-up request alone, where the server counts it and keeps it on the account (`/v1/stats`).
    const via = /^[\w-]{1,64}$/.test(campaign ?? '') ? (m, url, ...rest) => net(m, url.endsWith('/v1/signup') ? `${url}?c=${campaign}` : url, ...rest) : net
    const r = await serial(() => (fresh(), Account.signup(via, server, username, password, code || null, DEVICE)))
    const secretKey = r.secretKey()
    const account = r.account()
    let added = null
    let warning = r.warning() ?? null
    // The account exists now: whatever fails here, the Secret Key still reaches the kit.
    if (account) added = await serial(() => addAccount(account, server, r.sealedSecretKey(), at)).catch((e) => ((warning = t("Your account was created, but this browser couldn't keep it ({error}). Save your Emergency Kit, then sign in with it.", { error: t(e.message) })), null))
    return { secretKey, server, username: username.trim(), key: added?.key ?? null, problems: added?.problems ?? [], warning }
  },

  /** Right after signup, the account's own login in its Account vault (UI.md "First run"), with the
   *  kit's PDF attached. Gives whether the kit got attached. */
  saveAccountLogin({ key, password, secretKey }) {
    // As URL writes it: a host typed in another script in its ASCII form, which the kit's PDF can print.
    const server = new URL(accountsCache.find((x) => x.key === key).server).href.replace(/\/+$/, '')
    const date = new Date().toLocaleDateString('en-US', { month: 'long', day: 'numeric', year: 'numeric' })
    return serial(() => change(key, (acct) => acct.saveAccountLogin(server, password, secretKey, date)))
  },

  async signIn({ server, secretKey, password }) {
    await ready
    server = base(server)
    checkServer(server)
    const at = locks
    let added
    try {
      added = await serial(() => (fresh(), Account.add(net, server, password, secretKey, DEVICE)))
    } catch (e) {
      // The account is found by the Secret Key alone, so a wrong password comes back as a 401.
      if (e.name === 'tampered' || e.name === 'signed_out') throw fail('tampered', /* i18n */ "That password and Secret Key don't match an account on this server. Check both, then try again.")
      throw e
    }
    const p = added.pending()
    if (p && (locks !== at || !held)) {
      p.free()
      throw fail('signed_out', /* i18n */ 'Plaintext locked meanwhile. Unlock it again.')
    }
    if (p) return keyStepFor(keyOf('new', server), server, p, added.sealedSecretKey())
    return { ok: true, ...(await serial(() => addAccount(added.account(), server, added.sealedSecretKey(), at))) }
  },

  /** Show a code a signed-in phone scans to sign this browser in to `server`: gives the code. Any earlier one is dropped. */
  async startPairing({ server }) {
    await ready
    server = base(server)
    checkServer(server)
    const at = locks
    const g = ++pairGen
    const p = await Pairing.start(net, server, DEVICE)
    if (locks !== at || g !== pairGen) {
      p.free()
      throw fail('expired', /* i18n */ 'This code was replaced. Show a new one.')
    }
    dropPairing()
    pairing = p
    return p.code()
  },

  /** Waits about 20 seconds for the phone: `{server, username, secret_key}`, or null to wait again. Not in the
   *  queue, since it touches no account and would hold every other call back meanwhile. */
  async waitPairing() {
    const p = pairing
    if (!p) throw fail('expired', /* i18n */ 'This code expired: show a new one.')
    waiting.add(p)
    try {
      const r = await p.wait()
      // Dropped meanwhile (a lock, a new code): the answer goes nowhere.
      return r && p === pairing ? JSON.parse(r) : null
    } finally {
      waiting.delete(p)
      if (p !== pairing) p.free()
    }
  },

  /** The page stopped showing the code. */
  stopPairing() {
    pairGen++
    dropPairing()
  },

  /** Finish a sign-in that needed the account's security key: with its answer (`assertion`, on a copy
   *  the server serves itself), after its approval page, or with a recovery code. */
  async finishKey({ key, recovery, assertion }) {
    const w = pending.get(key)
    if (!w || Date.now() - w.at > SIGNIN_FOR_MS) throw fail('expired', /* i18n */ 'This sign-in took too long. Start over.')
    // Out of `pending` first: locking or expiring mustn't free it while `finish` still uses it.
    pending.delete(key)
    const at = locks
    let account, trust
    try {
      account = await serial(() => w.p.finish(recovery || null, assertion ? JSON.stringify(assertion) : null))
      trust = w.p.trust()
    } catch (e) {
      // Not approved yet, say: it waits again, for what's left of its time, unless Plaintext locked meanwhile.
      if (locks === at && e.name !== 'expired') pending.set(key, w)
      else w.p.free()
      throw e
    }
    w.p.free()
    stillOurs(at, w.server, account)
    if (!w.sealed) return { ok: true, ...(await serial(() => settleUnlocked(key, account, w.server, at, trust))) }
    return { ok: true, ...(await serial(() => addAccount(account, w.server, w.sealed, at, trust))) }
  },

  /** Give up on a sign-in waiting for its security key. */
  dropKey({ key }) {
    pending.get(key)?.p.free()
    pending.delete(key)
  },

  /** Unlock every account this password opens, or the one `key` names. */
  async unlock({ password, key }) {
    await ready
    const at = locks
    const results = []
    for (const a of await accounts()) {
      if (locks !== at || !held) break
      if (key && a.key !== key) continue
      if (open.has(a.key)) {
        results.push({ key: a.key, ok: true })
        continue
      }
      try {
        const r = await unlockWith(a, password)
        const p = r.pending()
        if (p) {
          results.push(keyStepFor(a.key, a.server, p, null))
          continue
        }
        results.push({ key: a.key, ok: true, problems: await serial(() => settle(a.key, r.account(), at, a.server)) })
      } catch (e) {
        results.push({ key: a.key, ok: false, error: e.name, message: e.message })
      }
    }
    // Locked meanwhile, or another tab took over: what opened is locked again, and nothing waits for a key.
    if (locks !== at || !held) {
      for (const r of results) if (r.error === 'key_needed') handlers.dropKey(r)
      throw fail('signed_out', /* i18n */ 'Plaintext locked meanwhile. Unlock it again.')
    }
    // Signed out of in another tab (the extension's), which this page still showed.
    if (key && !results.length) throw fail('refused', GONE)
    if (results.some((r) => r.ok)) lastActive = Date.now()
    return results
  },

  lock() {
    lock()
  },

  /** Sync every unlocked account. */
  async sync() {
    // A background sync that finds Plaintext left alone too long locks instead: no use of keys that should be gone.
    if (idleCheck()) return []
    const problems = []
    for (const key of [...open.keys()]) {
      try {
        problems.push(...(await serial(() => syncOne(key, acct(key)))))
      } catch (e) {
        problems.push({ key, text: e.name === 'network' ? t("Couldn't reach the server to sync; showing what this device has.") : t("Couldn't sync: {error}", { error: t(e.message) }) })
      }
    }
    return problems
  },

  /** The person read an account's notice: no device shows it again. */
  dismissNotice({ key, id }) {
    return serial(() => acct(key).dismissNotice(id))
  },

  // Reads wait their turn too: an account is busy (and can't answer) while a call runs.

  /** Every unlocked account's vaults: `[{key, username, server, vaults}]`. */
  vaults() {
    return serial(() => accountsCache.filter((a) => open.has(a.key)).map((a) => ({ key: a.key, username: a.username, server: a.server, vaults: JSON.parse(open.get(a.key).vaults()) })))
  },

  /** Each unlocked account's plan as of its last sync, by key (the core's `plan`): null for none. */
  plans() {
    return serial(() => Object.fromEntries([...open].map(([key, a]) => [key, JSON.parse(a.plan())])))
  },

  /** A built-in logo's tile (lib/ui.js monogram): by a row's `slug`, or for an item's `title`, `urls`, `kind` and
   *  `sections`; null when there's none. */
  async brandTile({ slug, title = '', urls = [], kind = '', sections = [] }) {
    await ready
    const tile = brandTile(slug ?? itemBrand(JSON.stringify({ title, urls, kind, sections })))
    return tile ? JSON.parse(tile) : null
  },

  /** Rows from every unlocked account (or one vault), each with its account's `key`. `which` is also `favorites`,
   *  `kind` or `tag` (with `kind` or `tag` naming which), all three outside Archive; `recent` sorts by the last change
   *  instead of the title, favorites first either way. `nearby` is what's within a kilometer of `near` (`{lat, lon,
   *  accuracy}`), the closest first, each row with its `meters`; nothing without one. */
  items({ query = '', which = 'all', key, vault, kind, tag, near, recent = false }) {
    return serial(() => {
      const rows = []
      if (which === 'nearby') {
        if (near) for (const [k, a] of open) rows.push(...JSON.parse(a.nearby(near.lat, near.lon, near.accuracy, query)).map((r) => ({ ...r, key: k })))
        return rows.sort((a, b) => a.meters - b.meters)
      }
      const keep = which === 'favorites' ? (r) => r.favorite : which === 'kind' ? (r) => r.kind === kind : which === 'tag' ? (r) => r.tags.includes(tag) : () => true
      const core = ['archive', 'deleted'].includes(which) ? which : 'all'
      for (const [k, a] of open) if (!key || k === key) rows.push(...JSON.parse(a.items(query, core, vault ?? null)).filter(keep).map((r) => ({ ...r, key: k })))
      if (which === 'deleted') rows.sort((a, b) => b.trashed - a.trashed)
      else rows.sort((a, b) => b.favorite - a.favorite || (recent ? b.updated - a.updated : 0) || byTitle(a.title, b.title))
      return rows
    })
  },

  /** Tag `from` renamed to `to` (or taken off, `to` null) on every item that has it, archived ones too, in every
   *  unlocked account, one vault at a time (`Session::retag`, as the Linux app's ffi `retag` does): `{items, not,
   *  failed}`, how many items changed, the names of the vaults with the tag that no account here may change, and of
   *  those whose change the server refused. A vault two of the accounts share changes once, through one that may edit
   *  it, and the other's copy catches up at once. Offline, a vault's change waits here for the next sync and counts. */
  async retag({ from, to = null }) {
    const vaults = new Map() // vault id -> {name, accounts: [{key, writable}]}
    for (const key of [...open.keys()]) {
      const [rows, names] = await serial(() => {
        const a = acct(key)
        return [[...JSON.parse(a.items('', 'all', null)), ...JSON.parse(a.items('', 'archive', null))], Object.fromEntries(JSON.parse(a.vaults()).map((v) => [v.id, v.name]))]
      })
      for (const r of rows.filter((r) => r.tags.includes(from))) {
        const v = vaults.get(r.vault) ?? vaults.set(r.vault, { name: names[r.vault], accounts: [] }).get(r.vault)
        if (!v.accounts.some((x) => x.key === key)) v.accounts.push({ key, writable: r.writable })
      }
    }
    let items = 0
    const not = []
    const failed = []
    const behind = new Set() // other accounts in a vault that changed, to catch up once each
    for (const [vault, v] of vaults) {
      let by = null
      try {
        // Through the first account that may edit it; one the server says may only view it now tries the next.
        for (const x of v.accounts.filter((x) => x.writable)) {
          const r = JSON.parse(await serial(() => change(x.key, (a) => a.retag(vault, from, to))))
          if (r.not.includes(vault)) continue
          items += r.changed.reduce((n, [, c]) => n + c, 0)
          by = x
          break
        }
      } catch (e) {
        // A lock, a sign-out or another tab ends it; another refusal leaves this vault as it is.
        if (['signed_out', 'busy'].includes(e.name)) throw e
        failed.push(v.name)
        continue
      }
      if (!by) not.push(v.name)
      else for (const o of v.accounts) if (o !== by) behind.add(o.key)
    }
    for (const key of behind) await serial(() => syncOne(key, acct(key))).catch(() => {})
    return { items, not, failed }
  },

  /** The history of generated values (lib/generated.js). None of it waits for the core's queue. */
  recordGenerated: (v) => history.record(v),
  generatedHistory: () => history.list(),
  clearGenerated: () => history.clear(),
  /** The usernames and email addresses in the person's Identity items, `[{value, title}]`, each once. */
  ownNames() {
    return serial(() => {
      const all = [...open.values()].flatMap((a) => JSON.parse(a.ownNames()))
      return all.filter((n, i) => all.findIndex((x) => x.value.toLowerCase() === n.value.toLowerCase()) === i)
    })
  },

  /** An item, with its vault's name and whether you may change it: `{item, vault_name, writable}`. With `page`, its
   *  History (`[{updated, version, changes}]`, each change `[template, name, value]` for the page to translate) and
   *  passkeys (`{passkeys: [{credential_id, rp_id, user_name, created}], unreadable}`, without their keys) too, read in
   *  the same turn. */
  item({ key, vault, id, page }) {
    return serial(() => {
      const a = acct(key)
      const v = JSON.parse(a.vaults()).find((x) => x.id === vault)
      const more = page ? { history: JSON.parse(a.history(vault, id)), passkeys: JSON.parse(a.passkeys(vault, id)) } : {}
      const related = JSON.parse(a.related(vault, id)).map((r) => ({ ...r, key }))
      return { item: JSON.parse(a.item(vault, id)), vault_name: v?.name ?? '', writable: !!v?.writable, related, ...more }
    })
  },
  /** The item a link names (`isItemLink`), as `items` gives it with `archived` and `deleted`, from whichever unlocked
   *  account has it (the one that may change it, when two share its vault), or null. */
  linked({ link }) {
    return serial(() => {
      const hits = [...open].map(([key, a]) => [key, a.linked(link)]).filter(([, r]) => r).map(([key, r]) => ({ ...JSON.parse(r), key }))
      return hits.find((r) => r.writable) ?? hits[0] ?? null
    })
  },
  /** Link items of the same vault to this one (`on`), or take the links off. */
  setRelated({ key, vault, id, others, on }) {
    return serial(() => change(key, (a) => a.setRelated(vault, id, others, on)))
  },
  /** `was`: the item as the editor opened it (as `item` gave it), if it may only replace that copy. Checked
   *  in the same turn as the write, so no sync gets in between. `here`: saved on this device only, with no request
   *  (the editor's Save, DESIGN "Saving an item"); `pushVault` sends it. */
  putItem({ key, vault, id, fresh, item, was, here = false }) {
    return serial(() =>
      change(key, async (a) => {
        const now = () => JSON.stringify(JSON.parse(a.item(vault, id)))
        // The refusal carries what the item is now: the copy a Save after the confirm may replace (a change after that asks again).
        const cur = was && now()
        // Not when Plaintext locked while it waited (`lockedOut`): no one is there to ask, so it's saved over that
        // change, which stays in the item's history.
        if (was && cur !== was && open.get(key) === a) throw Object.assign(fail('changed', /* i18n */ 'This item was changed on another device while you were editing it.'), { was: cur })
        try {
          return here ? a.saveHere(vault, id ?? null, !!fresh, JSON.stringify(item)) : await a.putItem(vault, id ?? null, !!fresh, JSON.stringify(item))
        } catch (x) {
          // What the next Save compares with (a refusal may still have kept the change here), read in
          // this turn too, so a sync can't slip another device's change in as already seen.
          if (!fresh && x instanceof Error)
            try {
              x.was = now()
            } catch {}
          throw x
        }
      }, true),
    )
  },
  /** Save an item template in a vault, or delete it (`template` null), on this device only; `pushVault` sends it. */
  saveTemplate({ key, vault, id, template }) {
    return serial(() => change(key, (a) => a.saveTemplate(vault, id, template ? JSON.stringify(template) : undefined), true))
  },
  /** Sync one vault, sending what a Save kept here (`putItem` with `here`): a pull, then a push. Offline it waits for
   *  the next sync. */
  pushVault({ key, vault }) {
    return serial(() => change(key, (a) => a.pushVault(vault)))
  },
  // ponytail: one queue for every account, so a long upload or download holds up everything behind it
  // (as a move does) until it ends or a lock cuts it off; per-account queues if that's ever felt.
  /** Attach `data` (a Uint8Array) as `name` to an item. */
  attachFile({ key, vault, id, name, data }) {
    return serial(() => transfer(() => change(key, (a) => a.attachFile(vault, id, name, data))))
  },
  removeFile({ key, vault, id, file }) {
    return serial(() => change(key, (a) => a.removeFile(vault, id, file)))
  },
  /** An attachment's contents, as a Uint8Array. Changes nothing, so nothing to keep after. */
  downloadFile({ key, vault, id, file }) {
    return serial(() =>
      transfer(async () => {
        const a = acct(key)
        try {
          return await a.downloadFile(vault, id, file)
        } catch (e) {
          if (e.name === 'signed_out' && open.get(key) === a) ended(key)
          throw e
        }
      }),
    )
  },
  setFlags({ key, vault, id, favorite, archived }) {
    return serial(() => change(key, (a) => a.setFlags(vault, id, favorite, archived)))
  },
  setTrashed({ key, vault, id, trashed }) {
    return serial(() => change(key, (a) => a.setTrashed(vault, id, trashed)))
  },
  purge({ key, vault, id }) {
    return serial(() => change(key, (a) => a.purge(vault, id)))
  },
  /** The earlier version of an item saved at `updated` (found in the same turn: a sync may have moved it), as `item`
   *  gives an item. */
  version({ key, vault, id, updated }) {
    return serial(() => {
      const a = acct(key)
      const i = JSON.parse(a.history(vault, id)).find((h) => h.updated === updated && h.version != null)
      if (!i) throw fail('not_found', /* i18n */ 'This item was changed on another device just now. Look at its versions again.')
      return JSON.parse(a.version(vault, id, i.version))
    })
  },
  /** Delete a passkey from an item, for good: passkeys aren't versioned. */
  removePasskey({ key, vault, id, credentialId }) {
    return serial(() => change(key, (a) => a.removePasskey(vault, id, credentialId)))
  },
  /** A Watchtower finding dismissed on items of one vault (`ids`: a group of copies, else one), or shown again, on
   *  every device, without a new version. */
  setDismissed({ key, vault, ids, finding, dismissed }) {
    return serial(() => change(key, (a) => a.setDismissed(vault, ids, finding, dismissed, sites?.list ?? new BreachedSites())))
  },
  /** What merging `items` (`[{key, vault, id}]`) would do, to ask which one to keep: `{items: [{at, title, subtitle,
   *  updated, readers}], passwords_differ}`, `at` each one's place in `items`. */
  mergePreview({ items }) {
    // With every unlocked account, so none of the person's own is named as someone new.
    return serial(() => merging(items, (m, list) => JSON.parse(m.preview(list)), open.keys()))
  },
  /** Make one item of several, of any unlocked accounts: `keep` gets everything the `others` (each `{key, vault, id}`)
   *  have that it doesn't, and they go to Recently Deleted. Gives `null` or `{message, name}` for each of the others,
   *  one that stayed where it was; when it throws, all of them did. */
  mergeItems({ keep, others }) {
    const keys = [...new Set([keep, ...others].map((x) => x.key))]
    let merged
    // As an upload: attachments may outlast the idle time.
    return serial(() => transfer(() => change(keep.key, async () => {
      try {
        const r = await merging([keep, ...others], async (m, list) => JSON.parse(await m.run(list)))
        // Across vaults it's on the server by now.
        if (others.some((o) => o.vault !== keep.vault)) merged = r
        return r
      } catch (e) {
        // Which account's session ended isn't said: the next sync finds out, and locks that one.
        throw e.name === 'signed_out' && keys.length > 1 ? fail('server', e.message) : e
      } finally {
        for (const k of keys.slice(1)) if (open.has(k)) await save(k, open.get(k))
      }
    }))).catch((e) => {
      // Merged there, but not kept here (no room, say): the next sync brings it.
      if (merged && e.name !== 'busy') return merged
      throw e
    })
  },
  /** Watchtower's Change: the new password at the top of the item's history first, the current one left as it is. */
  keepPassword({ key, vault, id, password }) {
    return serial(() => change(key, (a) => a.keepPassword(vault, id, password)))
  },

  /** Watchtower over every unlocked account (UI.md "Watchtower"): `{list, off, duplicates, reused, sites}` (wasm `watchtower`): what
   *  it flags, what was dismissed, the groups of copies, the reused passwords' items, and whether the breached sites are known. A vault two accounts share counts once. Kept until an
   *  account changes (`dropWatch`), so showing an item doesn't run it again. */
  watchtower() {
    return serial(watched)
  },

  /** The opt-in breach check: `[{key, vault, id, title, subtitle, count, writable, updated}]` for every
   *  password Have I Been Pwned has seen. Only the first 5 characters of each one's SHA-1 leave this
   *  browser. The requests wait outside the accounts' queue, so syncing and saving go on meanwhile;
   *  locking, turning it off (`stopBreaches`) or starting another stops it, mid-request too. */
  async breaches() {
    return stoppable(async (hibp) => {
      const w = await serial(watch)
      try {
        return JSON.parse(await w.breaches(hibp))
      } finally {
        w.free()
      }
    })
  },

  /** The breach check's other half, stopped the same way: the whole list of breached sites, at most once a day, for
   *  `watchtower`. */
  async breachedSites() {
    if (sites && Date.now() - sites.at < 86_400_000) return
    const list = await stoppable((hibp) => BreachedSites.load(hibp))
    sites = { list, at: Date.now() }
    dropWatch()
  },

  /** Stop a breach check that's running: nothing more goes to Have I Been Pwned. */
  stopBreaches() {
    breachCheck?.abort()
    breachCheck = null
  },

  // ---------- An account's settings (UI.md "Settings") ----------

  /** The account's devices: `[{id, device, created, current}]`. */
  sessions({ key }) {
    const keys = accountsCache.find((x) => x.key === key)?.seckeys?.keys ?? []
    return serial(() => change(key, (a) => a.sessions())).then((list) => JSON.parse(list).map((s) => ({ ...s, key: keys.find((k) => k.session === s.id)?.name })))
  },
  async endSession({ key, id }) {
    const a = accountsCache.find((x) => x.key === key)
    if (!a?.seckeys?.keys.some((k) => k.session === id)) return serial(() => change(key, (acc) => acc.endSession(id)))
    // One of this browser's keys: its session goes, and this browser's trust stays, as removing the key keeps it.
    const token = tokens.get(key)
    if (!token) throw fail('signed_out', /* i18n */ 'That account is locked. Unlock Plaintext again.')
    const [status] = await send('DELETE', `${a.server}/v1/sessions/${id}?keep_trust=1`, token).catch(() => {
      throw fail('network', /* i18n */ "Couldn't reach the server. Try again.")
    })
    if (status === 401) {
      if (tokens.get(key) === token) ended(key)
      throw fail('signed_out', /* i18n */ 'Your session ended. Unlock Plaintext again.')
    }
    if (status >= 300) throw fail('server', t('The server didn’t sign it out (error {status}). Try again.', { status }))
    // The one it's unlocked with: that session just ended.
    if (sessionIds.get(key) === id) ended(key)
  },

  // ---------- Agents and the audit log (UI.md "Agents") ----------

  /** The account's agents: `[{name, disabled, organizer, access: [{vault, vault_name, role, expires, policy}], last_active,
   *  activity: [{seq, ts, vault_name, action, text}], more_activity, children: [{name, items, level, ask, expires,
   *  last_active}]}]`, times in seconds, each event's `text` in `lang`. */
  agents({ key, lang }) {
    return serial(() => change(key, (a) => a.agents(lang ?? 'en'))).then(JSON.parse)
  },

  /** The page of agent `name`'s activity before event `before` (its `seq`): `{events, more}`. */
  agentActivity({ key, name, before, lang }) {
    return serial(() => change(key, (a) => a.agentActivity(name, before, lang ?? 'en'))).then(JSON.parse)
  },

  /** Delete agent `name`'s activity in the vaults the account owns (each vault's log says it was cleared). */
  clearAgentActivity({ key, name }) {
    return serial(() => change(key, (a) => a.clearAgentActivity(name)))
  },

  /** Remove child agent `name` (`PARENT.NAME`) of one of the account's agents for good, with its copies. */
  removeChild({ key, name }) {
    return serial(() => change(key, (a) => a.removeChild(name)))
  },

  /** Every unlocked account's agent sessions waiting to be let into a vault that asks first, oldest first:
   *  `[{key, id, agent, vault, vault_name, asked, session}]`, or `{key, error, name}` for an account that couldn't
   *  be asked. Read every 30 seconds, so nothing is kept after. */
  async approvals() {
    const out = []
    for (const key of [...open.keys()]) {
      try {
        out.push(...JSON.parse(await serial(() => peek(key, (a) => a.approvals()))).map((x) => ({ ...x, key })))
      } catch (e) {
        if (e.name === 'busy' && !held) throw e
        out.push({ key, error: e.message, name: e.name })
      }
    }
    return out.filter((x) => x.error || open.has(x.key))
  },

  /** Let an agent's session into the vault it waits for, or turn it down. False: it isn't waiting any more. */
  answerApproval({ key, id, allow }) {
    return serial(() => change(key, (a) => a.answerApproval(id, allow)))
  },

  /** Make an agent with `vaults` (`[{vault, policy: {contents, changes, tags, ask, compare}}]`): `{key, warning}`. Once
   *  the server has it, its key always comes back, whatever fails after. */
  createAgent({ key, name, vaults, expiresIn }) {
    return serial(async () => {
      let made = null
      try {
        await change(key, async (a) => (made = JSON.parse(await a.createAgent(name, JSON.stringify(vaults), expiresIn ?? null))))
      } catch (e) {
        if (!made) throw e
        // The server has it, but keeping the change here failed: the key still shows, with that said.
        const w = t('Saving it in this browser failed ({error}).', { error: t(e.message) })
        made.warning = made.warning ? `${t(made.warning)} ${w}` : `${t('{name} was made.', { name: name.trim().toLowerCase() })} ${w}`
      }
      return made
    })
  },

  /** Give one of the account's agents `vault`, or change what it may do there (`policy` as `createAgent`'s), until
   *  `expires` (seconds since 1970) or for good. */
  setAgentAccess({ key, vault, name, policy, expires }) {
    return serial(() => change(key, (a) => a.setAgentAccess(vault, name, JSON.stringify(policy), expires ?? null)))
  },

  /** Turn one of the account's agents off for good. */
  disableAgent({ key, name }) {
    return serial(() => change(key, (a) => a.disableAgent(name)))
  },

  /** A vault's activity, newest first (owners only): `[{ts, username, action, text}]`, `text` in `lang`. */
  audit({ key, vault, lang }) {
    return serial(() => change(key, (a) => a.audit(vault, lang ?? 'en'))).then(JSON.parse)
  },

  // ---------- Teams (UI.md "People") ----------

  /** One change to teams (the core's `teamDo`): what it gives. */
  teamDo({ key, action, arg = '' }) {
    return serial(() => change(key, (a) => a.teamDo(action, String(arg)))).then(JSON.parse)
  },

  /** A code a new device shows, scanned under Settings → Add a device (DESIGN "Signing in by showing a code"):
   *  checked against this account's server and what the code commits to, then who asks, `{device, ip}`. */
  pairingRequest({ key, code }) {
    const at = locks
    return serial(() =>
      change(key, async (a) => {
        const ask = await a.pairingRequest(code)
        dropAsk()
        // Locked while the server answered: nothing is kept past a lock. Not `signed_out`, which would end the
        // session an unlock opened meanwhile (in the extension, the popup's).
        if (at !== locks) {
          ask.free()
          throw fail('refused', /* i18n */ 'Plaintext locked meanwhile. Unlock it again.')
        }
        pairingAsk = { key, ask }
        return { device: ask.device(), ip: ask.ip() }
      }),
    )
  },
  /** Sign that device in: the Secret Key `password` opens is sealed to it in the core, never handed to this page. */
  answerPairing({ key, password }) {
    const a = accountsCache.find((x) => x.key === key)
    return serial(async () => {
      const p = pairingAsk
      if (!a || p?.key !== key) throw fail('expired', /* i18n */ 'Plaintext locked or moved meanwhile, so that code was dropped. Scan the new device’s code again.')
      await change(key, (acc) => acc.answerPairing(p.ask, password, sealedFor(a, password)))
      if (pairingAsk === p) dropAsk()
    })
  },
  /** The scanned code, once the person backs out of answering it. */
  forgetPairing() {
    dropAsk()
  },

  /** What the Emergency Kit and Add a device show, only for the account's own password. */
  secretKey({ key, password }) {
    acct(key)
    const a = accountsCache.find((x) => x.key === key)
    return { secretKey: openSecretKey(password, sealedFor(a, password)), server: a.server, username: a.username }
  },

  async changePassword({ key, old, password }) {
    if (strength(password) < 50) throw fail('refused', /* i18n */ 'That password is too easy to guess. Make it longer, or let the wand suggest one.')
    return serial(async () => {
      acct(key)
      const a = accountsCache.find((x) => x.key === key)
      // An earlier change whose answer never came: only an unlock tells which password the server has, and
      // another change now could leave this browser with neither.
      if (a.next) throw fail('refused', /* i18n */ 'Plaintext didn’t hear whether your last password change went through. Lock Plaintext and unlock it (with the new password, or the old one if that doesn’t work), then try again.')
      // Kept before the server has it, so whatever happens to the answer, the next unlock takes either password.
      // A wrong current password never gets this far: it doesn't open the Secret Key.
      const next = resealSecretKey(old, password, a.sealed)
      await saveAccounts(accountsCache.map((x) => (x.key === key ? { ...x, next } : x)))
      // Once it's gone out, only an unlock drops either copy: a refusal may come from a change that landed.
      await change(key, (acc) => acc.changePassword(old, password, a.sealed))
      await saveAccounts(accountsCache.map((x) => (x.key === key ? { ...x, sealed: next, next: undefined } : x)))
    })
  },

  /** `{limited, plan}`, for what deleting the account says first. */
  deleteCheck({ key }) {
    return serial(() => acct(key).deleteCheck()).then(JSON.parse)
  },

  /** Delete the account on its server for good, then forget it here as signing out does. */
  async deleteAccount({ key, password, username }) {
    await serial(async () => {
      if (!held) throw fail('busy', TAKEN_OVER)
      const a = acct(key)
      try {
        await a.deleteAccount(password, sealedFor(accountsCache.find((x) => x.key === key), password), username)
      } catch (e) {
        // What its sync pulled first is kept, as after any call; a session the server ended locks.
        await save(key, a)
        if (e.name === 'signed_out' && open.get(key) === a) ended(key)
        throw e
      }
    })
    // The server ended its sessions with it: nothing to log out.
    const gone = passkeysOf(accountsCache.find((a) => a.key === key))
    forget(key)
    // The background's own leftovers too: a sign-in waiting for its key, save offers and their badges.
    if (EXTENSION) await chrome.runtime.sendMessage({ action: 'remove', key }).catch(() => {})
    accountsCache = accountsCache.filter((a) => a.key !== key)
    // Gone on the server, so gone here even if another tab took over meanwhile.
    await set('accounts', (await accounts()).filter((a) => a.key !== key))
    await del(`local:${key}`)
    await history.forget(key)
    return gone
  },

  /** Bring back an earlier version (`index` into the item's `history`), only if the item is still as the
   *  page showed it (`was`, as `item` gave it): checked in the write's own turn, as `putItem` does. */
  restoreVersion({ key, vault, id, index, was }) {
    return serial(() =>
      change(key, async (a) => {
        if (JSON.stringify(JSON.parse(a.item(vault, id))) !== was) throw fail('changed', /* i18n */ 'This item was changed on another device just now. Look at its versions again.')
        await a.restoreVersion(vault, id, index)
      }),
    )
  },

  /** Move an item to a vault of this account or another unlocked one (`toKey`). Gives the new id. */
  moveItem({ key, vault, id, toKey, toVault }) {
    // As an upload: its attachments go up again, which may outlast the idle time.
    return serial(() => transfer(() => {
      const to = acct(toKey)
      return change(key, async (a) => {
        try {
          return await a.moveItem(vault, id, to, toVault)
        } catch (e) {
          // The other account's session ended, not this one's: that one locks.
          if (e.name === 'target_signed_out' && open.get(toKey) === to) {
            await save(toKey, to)
            ended(toKey)
          }
          throw e
        } finally {
          if (toKey !== key) await save(toKey, to)
        }
      })
    }))
  },

  /** Move many items (`[{key, vault, id}]`, of any unlocked accounts) to one vault (UI.md "Selecting many"): one batch
   *  per account they're in, as the apps' `move_items`. `progress` hears each step (`{step, done, total}`). Gives
   *  each item's `{id}` (its new id) or `{message, name}`, in the order given. */
  moveItems({ items, toKey, toVault, progress }) {
    // As an upload: a batch with attachments may outlast the idle time while someone watches its progress.
    return serial(() => transfer(() => batch(items, async (key, list) => {
      const to = acct(toKey)
      let from
      const r = await change(key, async (a) => {
        from = a
        try {
          return JSON.parse(await a.moveItems(JSON.stringify(list.map((x) => [x.vault, x.id])), to, toVault, (s) => progress?.(JSON.parse(s))))
        } finally {
          if (toKey !== key) await save(toKey, to)
        }
      })
      // The other account's session ended: that one locks. This one's: as `change` does for a thrown one.
      if (r.some((x) => x?.name === 'target_signed_out') && open.get(toKey) === to) ended(toKey)
      if (r.some((x) => x?.name === 'signed_out') && open.get(key) === from) ended(key)
      return r
    })))
  },
  /** Move many items (`[{key, vault, id}]`) to Recently Deleted (`trashed`), or back: one change per vault. Gives
   *  `null` or `{message, name}` for each, in the order given. */
  trashItems({ items, trashed }) {
    return serial(() => batch(items, async (key, list) => {
      let from
      const r = await change(key, async (a) => ((from = a), JSON.parse(await a.trashItems(JSON.stringify(list.map((x) => [x.vault, x.id])), trashed))))
      if (r.some((x) => x?.name === 'signed_out') && open.get(key) === from) ended(key)
      return r
    }))
  },

  // ---------- Vaults, people and the Inbox (UI.md "Vaults and sharing", "Inbox") ----------
  // Through `change` even when they only read: they can pin someone's keys, and a session the server
  // ended locks that account.

  createVault({ key, name }) {
    return serial(() => change(key, (a) => a.createVault(name)))
  },
  renameVault({ key, vault, name }) {
    return serial(() => change(key, (a) => a.renameVault(vault, name)))
  },
  /** `[{username, role, expires, verified, fingerprint, me}]`, you first. */
  members({ key, vault }) {
    return serial(() => JSON.parse(acct(key).members(vault)))
  },
  /** `role`: reader, writer or owner; `expires`: seconds since 1970, or null. */
  shareVault({ key, vault, username, role, expires }) {
    return serial(() => change(key, (a) => a.shareVault(vault, username, role, expires ?? null)))
  },
  /** `shareVault` that only adds: refused when the synced roster gives `username` access already. */
  addMember({ key, vault, username, role }) {
    return serial(() => change(key, (a) => a.addMember(vault, username, role)))
  },
  revoke({ key, vault, username }) {
    return serial(() => change(key, (a) => a.revoke(vault, username)))
  },
  /** What leaving says first: `{name, others, only_owner, unsent, may_delete, own_login}`. */
  leaveCheck({ key, vault }) {
    return serial(() => change(key, (a) => a.leaveCheck(vault))).then(JSON.parse)
  },
  leaveVault({ key, vault }) {
    return serial(() => change(key, (a) => a.leaveVault(vault)))
  },
  /** What a vault's changes that can't be sent are: `{name, changed, deleted, renamed, unlisted}`. */
  unsentChanges({ key, vault }) {
    // A read: nothing to keep afterwards.
    return serial(() => acct(key).unsentChanges(vault)).then(JSON.parse)
  },
  /** Drop them, downloading the vault again (`change` keeps the copy, so a restored one can't bring them back): how many went. */
  discardChanges({ key, vault }) {
    return serial(() => change(key, (a) => a.discardChanges(vault)))
  },
  /** Someone by exact username: `{username, fingerprint, verified}`. */
  findPerson({ key, username }) {
    return serial(() => change(key, (a) => a.findPerson(username))).then(JSON.parse)
  },
  markVerified({ key, username }) {
    return serial(() => change(key, (a) => a.markVerified(username)))
  },
  /** Someone's scanned verification code: gives their username once it matches. */
  verifyScanned({ key, code }) {
    return serial(() => change(key, (a) => a.verifyScanned(code)))
  },
  /** `{username, fingerprint, code, admin}`: what others compare and scan to verify you. */
  me({ key }) {
    return serial(() => JSON.parse(acct(key).me()))
  },
  /** The account's People page (the core's `people_page`). */
  peoplePage({ key }) {
    const server = accountsCache.find((x) => x.key === key)?.server ?? ''
    return serial(() => change(key, (a) => a.peoplePage(server))).then(JSON.parse)
  },
  /** Who to offer by name for a vault, as `people` lists them: whoever isn't in it yet, verified people first. */
  peopleToAdd({ key, vault }) {
    return serial(() => change(key, (a) => a.peopleToAdd(vault))).then(JSON.parse)
  },
  /** *Add people* (the core's `add_people`): the invite link, or null for someone added by username. */
  addPeople({ key, what }) {
    const server = accountsCache.find((x) => x.key === key)?.server
    return serial(() => change(key, (a) => a.addPeople(server, JSON.stringify(what))))
  },
  disableUser({ key, username }) {
    return serial(() => change(key, (a) => a.disableUser(username)))
  },
  enableUser({ key, username }) {
    return serial(() => change(key, (a) => a.enableUser(username)))
  },
  /** Delete someone's disabled account for good (admins); `password` is the admin's own. */
  deleteUser({ key, username, password }) {
    return serial(() => change(key, (a) => a.deleteUser(username, password, sealedFor(accountsCache.find((x) => x.key === key), password))))
  },
  sendItem({ key, vault, id, to, expires }) {
    return serial(() => change(key, (a) => a.sendItem(vault, id, to, expires ?? null)))
  },
  /** What a link to an item can carry, to pick from: `[{id, label, secret}]`. */
  shareParts({ key, vault, id }) {
    return serial(() => JSON.parse(acct(key).shareParts(vault, id)))
  },
  /** A link anyone can open for `expiresIn` seconds (at most 30 days), once if `oneView`, with only `parts` of the
   *  item (ids from `shareParts`). */
  linkItem({ key, vault, id, parts, expiresIn, oneView }) {
    const server = accountsCache.find((x) => x.key === key)?.server
    return serial(() => change(key, (a) => a.linkItem(server, vault, id, parts, expiresIn, !!oneView)))
  },
  /** The links the account made that still open, newest first: `[{id, title, shows, url, expires, views_left}]`
   *  (`title` and `url` null when an older version made it). */
  links({ key }) {
    return serial(() => change(key, (a) => a.links())).then(JSON.parse)
  },
  /** Stop one of the account's links from opening. */
  deleteLink({ key, id }) {
    return serial(() => change(key, (a) => a.deleteLink(id)))
  },
  /** Every unlocked account's Inbox, newest first, each entry with its account's `key`. An account
   *  whose Inbox couldn't be fetched adds `{key, error}` instead. */
  async inbox() {
    const out = []
    for (const key of [...open.keys()]) {
      try {
        out.push(...JSON.parse(await serial(() => change(key, (a) => a.inbox()))).map((m) => ({ ...m, key })))
      } catch (e) {
        if (e.name === 'busy' && !held) throw e
        out.push({ key, error: e.message, name: e.name })
      }
    }
    // Not the messages of an account whose session ended while the others were fetched.
    return out.filter((m) => m.error || open.has(m.key))
  },
  /** Save an inbox item into `vault` (null: the default one) and drop the message. Gives the new item's id. */
  saveMessage({ key, id, vault }) {
    return serial(() => change(key, (a) => a.saveMessage(id, vault ?? null)))
  },
  dismissMessage({ key, id }) {
    return serial(() => change(key, (a) => a.dismissMessage(id)))
  },
  /** What importing a file's bytes into an account would do, before anything is written: each vault in the file
   *  with its counts and where it goes (`{name, items, attachments, bytes, vault}`, the core's `import_preview`). */
  importPreview({ key, format, data }) {
    return serial(() => JSON.parse(acct(key).importPreview(format, data)))
  },
  /** Import a file's bytes into an account (UI.md "Import"): `{items, warning, incomplete, stopped, skipped}`. Its copies here
   *  are kept even when a push fails, so the items go out with the next sync. `progress(step)` hears how it goes
   *  (only to show it: the account is busy meanwhile) and stops it by returning false. */
  importItems({ key, format, data, vault, progress }) {
    importing++
    return serial(() => change(key, async (a) => JSON.parse(await a.importItems(format, data, vault ?? null, progress ?? null)))).finally(() => importing--)
  },
  /** An account's items, every vault's or one's, as unencrypted Bitwarden JSON. */
  exportItems({ key, vault }) {
    return serial(() => acct(key).exportItems(vault ?? null))
  },

  // ---------- Unlocking with a passkey or security key (DESIGN "The web app") ----------
  // The page asks the key (lib/ui.js makeKey, keySecret): a credential for KEY_RP with the PIN (or
  // Touch ID…) required, and its PRF output for a salt random per browser and account. That output
  // seals a session of the key's own, which locking leaves alone. The page keeps the output until
  // it's done, so a wrong or needed password doesn't ask the key again.

  /** What the page needs to make a credential for `key`'s account, checked before the key is asked. */
  async keyAdding({ key, name, kind: k }) {
    const all = await accounts()
    const a = all.find((x) => x.key === key)
    if (!a) throw fail('refused', GONE)
    keyName(a, name, kind({ kind: k }))
    if (!a.seckeys) {
      a.seckeys = { salt: b64(crypto.getRandomValues(new Uint8Array(32))), account_id: '', keys: [] }
      await saveAccounts(all)
    }
    return { rpId: KEY_RP, salt: a.seckeys.salt, exclude: a.seckeys.keys.map((x) => x.cred), user: `${a.username}@${hostOf(a.server)}` }
  },

  /** Sign in for the key's own session and keep it here, sealed under the key's output. */
  async addKey({ key, name, kind: k, transports, password, cred, output }) {
    await ready
    let a = (await accounts()).find((x) => x.key === key)
    if (!a?.seckeys) throw fail('refused', GONE)
    k = kind({ kind: k })
    name = keyName(a, name, k)
    const s = await keySession(a, name, k, password, cred, output)
    s.acct.free()
    try {
      // Read again: the account may have changed (or gone) while the server answered.
      const all = await accounts()
      a = all.find((x) => x.key === key)
      if (!a?.seckeys) throw fail('refused', GONE)
      a.seckeys.account_id = s.account_id
      const t = Array.isArray(transports) ? transports.filter((x) => typeof x === 'string').slice(0, 8) : []
      a.seckeys.keys.push({ name, cred, ...(k === 'passkey' && { kind: k }), ...(t.length && { transports: t }), session: s.session, sealed: s.sealed, trust: s.trust ?? null, added: Date.now() })
      await saveAccounts(all)
    } catch (e) {
      // Kept nowhere: a session nothing here can name again.
      endSession(a?.server ?? s.server, s.token, true)
      throw e
    }
    return { name }
  },

  /** What the page asks the key to unlock: every locked account's credentials (or only those of the one `key` names), each
   *  with its account's salt. */
  async keyUnlocking({ key }) {
    const allow = []
    for (const a of await accounts()) {
      if (!a.seckeys?.account_id || open.has(a.key) || (key && a.key !== key)) continue
      for (const k of a.seckeys.keys) allow.push({ cred: k.cred, salt: a.seckeys.salt, kind: kind(k), ...(k.transports && { transports: k.transports }) })
    }
    return { rpId: KEY_RP, allow }
  },

  /** Unlock the account whose credential answered with its output. If the key's session has ended
   *  (30 days, or a password change ended it), `password` renews it under the same output. `renew`
   *  marks an answer the page kept for that renewal: it only renews, so a page left open can't
   *  unlock without the PIN once the session was renewed meanwhile. */
  async unlockKey({ cred, output, password, renew }) {
    await ready
    const at = locks
    const a = (await accounts()).find((x) => x.seckeys?.keys.some((k) => k.cred === cred))
    if (!a) throw fail('refused', /* i18n */ 'This key isn’t set up to unlock an account here.')
    if (open.has(a.key)) return { key: a.key, username: a.username, server: a.server, problems: [] }
    const k = a.seckeys.keys.find((x) => x.cred === cred)
    let copy, acct, session = k.session
    try {
      copy = openForKey(a.seckeys.account_id, output, cred, k.sealed)
    } catch (e) {
      if (e.name === 'tampered') throw fail('refused', t('{name} doesn’t open its copy here. Remove it in Settings and add it again.', { name: k.name }))
      throw e
    }
    const mine = [JSON.parse(copy).token]
    holdToken(mine[0])
    try {
      // Its session came with another trust token than this browser holds now (none, before the account's
      // first sign-in key): the server would refuse it changes to the keys and the password. It ends, and
      // the password renews it under this browser's token.
      // In the extension, a key added before keys kept `trust` (null for none) has nothing to compare: it's tried as it is.
      if ((!EXTENSION || 'trust' in k) && (k.trust ?? null) !== (a.trust ?? null)) {
        endSession(a.server, mine[0], true)
        throw fail('signed_out', 'untrusted')
      }
      acct = await serial(() => (fresh(), Account.resume(net, a.server, copy)))
      if (renew) {
        acct.free()
        throw fail('stale', /* i18n */ 'This key’s session was renewed meanwhile. Use the key again.')
      }
    } catch (e) {
      dropToken(mine.shift())
      // The server's keyring didn't verify: not the key's fault, nor the password's.
      if (e.name === 'tampered') throw fail('server', /* i18n */ 'The server’s data for this account didn’t verify, so nothing was unlocked. Try again later.')
      if (e.name !== 'signed_out') throw e
      if (!password)
        throw fail(
          'password_needed',
          e.message === 'untrusted'
            ? t('This key needs your password once more, since this browser’s sign-in security key settings changed. Type the password for {name} to renew it.', { name: a.username })
            : t('This key’s session for {name} on {server} has ended: they last 30 days, and changing the password ends them. Type the password for {name} to renew it.', { name: a.username, server: hostOf(a.server) }),
        )
      const s = await keySession(a, k.name, kind(k), password, cred, output)
      acct = s.acct
      session = s.session
      // Saved over a fresh read, in case another key was added or removed meanwhile. Kept nowhere,
      // it's a session nothing here can name again.
      const now = await accounts()
      const n = now.find((x) => x.key === a.key)?.seckeys?.keys.find((x) => x.cred === cred)
      try {
        // (One being signed out of may still be in the storage, not in `accountsCache`.)
        if (!n || !accountsCache.some((x) => x.key === a.key)) throw fail('refused', GONE)
        Object.assign(n, { session: s.session, sealed: s.sealed, trust: s.trust ?? null })
        await saveAccounts(now)
      } catch (e) {
        acct.free()
        endSession(a.server, s.token, true)
        throw e
      }
      mine.push(s.token)
      holdToken(s.token)
    }
    let problems
    try {
      problems = await serial(() => settle(a.key, acct, at, a.server))
    } finally {
      // Not opened (locked meanwhile, say): the session stays the key's, and its token isn't kept here.
      if (open.get(a.key) !== acct) mine.forEach(dropToken)
      // Also when settling failed after opening it, so a lock or removing this key still finds its session.
      else sessionIds.set(a.key, session)
    }
    lastActive = Date.now()
    return { key: a.key, username: a.username, server: a.server, problems }
  },

  /** Delete a key's copy here and end its session (keeping the trust that spares this browser the
   *  sign-in key). Gives what the page needs to tell the password manager a passkey went. */
  async removeKey({ key, name }) {
    const a = accountsCache.find((x) => x.key === key)
    const k = a?.seckeys?.keys.find((x) => x.name === name)
    if (!k) return null
    const token = tokens.get(key)
    if (!token) throw fail('locked', t('Unlock {name} first, so the key’s session on the server ends too.', { name: a.username }))
    // Kept here until the server has ended the session: a copy deleted first would leave a session nothing here can name again.
    const [status] = await send('DELETE', `${a.server}/v1/sessions/${k.session}?keep_trust=1`, token).catch(() => {
      throw fail('network', /* i18n */ "Couldn't reach the server, so the key stays. Try again.")
    })
    if (status === 401) {
      if (tokens.get(key) === token) ended(key)
      throw Object.assign(fail('signed_out', t('Your session ended. Unlock {name} again, then remove the key.', { name: a.username })), { shown: true }) // translated already
    }
    if (status >= 300) throw fail('server', t('The server didn’t end the key’s session (error {status}), so the key stays. Try again.', { status }))
    const all = await accounts()
    const n = all.find((x) => x.key === key)
    if (n?.seckeys) n.seckeys.keys = n.seckeys.keys.filter((x) => x.cred !== k.cred)
    await saveAccounts(all)
    // Unlocked with this very key: that session just ended.
    if (sessionIds.get(key) === k.session) ended(key)
    return { rpId: KEY_RP, cred: k.cred, kind: kind(k) }
  },

  // ---------- Security keys for signing in (DESIGN "Signing in with a security key") ----------

  /** `{keys: [{id, name, rp_id, added}], codes_left, direct_only, let_in}`. */
  signinKeys({ key }) {
    return serial(() => change(key, (a) => a.signinKeys())).then(JSON.parse)
  },

  /** What a new sign-in key answers: `{rpId, ts, challenge, user}`, after checking `password` if given
   *  (before the key is asked). Asked again right before the proof, since the change must reach the
   *  server within 2 minutes of `ts`. */
  signinKeyChallenge({ key, password }) {
    const a = accountsCache.find((x) => x.key === key)
    acct(key)
    if (password !== undefined) checkPassword(password, sealedFor(a, password))
    return serial(() => ({ ...JSON.parse(acct(key).signinKeyChallenge()), user: `${a.username}@${hostOf(a.server)}` }))
  },

  /** Change the sign-in keys (`action`, a `SigninKeyAction`), signed with the password: the new
   *  recovery codes, if any, to show once. Adding a key keeps the token the server gives this browser. */
  changeSigninKeys({ key, password, ts, action }) {
    return serial(async () => {
      const a = accountsCache.find((x) => x.key === key)
      const cur = sessionIds.get(key) // before the wait: a lock meanwhile clears it
      if (action.do === 'add' && a?.trust) action = { ...action, trust: a.trust }
      let r
      try {
        r = JSON.parse(await change(key, (acc) => acc.changeSigninKeys(password, sealedFor(a, password), ts ?? Date.now(), JSON.stringify(action))))
      } catch (e) {
        if (action.do === 'add' && e.name === 'password_refused') throw fail('refused', /* i18n */ 'The server didn’t take it: using the key took over 2 minutes, this computer’s clock is off, or the password was changed on another device. Try again, or lock Plaintext and unlock it with the newest password.')
        throw e
      }
      if (r.trust) {
        // The server moved the sessions that came with the old token onto the new one, so the keys'
        // sessions that did come with it have the new one now. Not after the first key (new codes):
        // nothing had a live token, and those keys renew under the new one (`unlockKey`).
        // The session adding it gets the new one too, the key's own if it's unlocked with one.
        const moved = (k) => ((!r.codes.length && a?.trust && k.trust === a.trust) || k.session === cur ? { ...k, trust: r.trust } : k)
        await saveAccounts(accountsCache.map((x) => (x.key === key ? { ...x, trust: r.trust, ...(x.seckeys && { seckeys: { ...x.seckeys, keys: x.seckeys.keys.map(moved) } }) } : x)))
      }
      return { codes: r.codes }
    })
  },

  /** Sign out of an account on this browser: its session ends and its copies here go, with its keys'
   *  sessions while it's unlocked (locked, their copies just go, and the sessions lapse within 30 days).
   *  Gives its passkeys, for the page to tell the password manager nothing uses them now. */
  async remove({ key }) {
    // The background's, which also drops its waiting sign-ins and save offers; the session leaving storage drops it here.
    if (EXTENSION) {
      const r = await chrome.runtime.sendMessage({ action: 'remove', key }).catch(() => null)
      if (!r) throw fail('busy', /* i18n */ 'Plaintext is restarting. Try again.')
      if (r.error) throw fail(r.error.name, r.error.message)
      forget(key, true)
      accountsCache = accountsCache.filter((x) => x.key !== key)
      return r.ok
    }
    const a = accountsCache.find((x) => x.key === key)
    const token = tokens.get(key)
    forget(key)
    // Before any wait: a sync that ends meanwhile mustn't keep its copies again.
    accountsCache = accountsCache.filter((x) => x.key !== key)
    // Revoked by value, which needs no session (DESIGN "Trusted devices"), so this works locked too. Not waited for.
    if (a?.trust) send('POST', `${a.server}/v1/account/trust/revoke`, token ?? null, JSON.stringify({ trust: a.trust })).catch(() => {})
    if (a && token) {
      const own = await sessionId(token)
      const ends = (a.seckeys?.keys ?? []).filter((k) => k.session !== own).map((k) => send('DELETE', `${a.server}/v1/sessions/${k.session}`, token).catch(() => {}))
      // Not waited for, as a logout isn't; its own session last, since the others are ended with it.
      Promise.all(ends).then(() => endSession(a.server, token, true))
    }
    await saveAccounts((await accounts()).filter((x) => x.key !== key))
    await del(`local:${key}`)
    await history.forget(key)
    return passkeysOf(a)
  },

  async setSettings(s) {
    await set('settings', { ...(await settings()), ...s })
    await settings()
    // Off means off: nothing more is said of breached sites.
    if (s.breachCheck === false) (sites = null), dropWatch()
    // A new idle time counts from now, as the extension's own settings page has it.
    if (EXTENSION) tell('touch')
  },

  /** What to say after a copy (lib/ui.js `copy`). */
  async copied() {
    await settings()
    // The background clears it, even once this page is closed.
    if (EXTENSION) return tell('copied'), t('Copied. Clears in {seconds} s.', { seconds: clearS })
    clearLater()
    // Only Chromium lets a page write the clipboard later, without a click.
    return navigator.userAgentData
      ? t('Copied. Clears in {seconds} s, or when Plaintext locks, while this page stays open.', { seconds: clearS })
      : t("Copied. This browser doesn't let Plaintext clear it later, so clear the clipboard yourself when you're done.")
  },
}

/** Every unlocked account's items, for Watchtower (free it once done). */
function watch() {
  const w = new Watchtower()
  try {
    for (const [key, a] of open) w.add(key, a)
  } catch (e) {
    w.free()
    throw e
  }
  return w
}

let sites = null // the breached sites Watchtower goes by (`{list, at}`), while the breach check is on
let watchReport = null // the last Watchtower report, until an account changes
/** `watchReport`, made afresh if an account changed since. Only in the accounts' queue. */
function watched() {
  if (watchReport) return watchReport
  const w = watch()
  try {
    if (sites) w.breachedSites(sites.list)
    return (watchReport = { ...JSON.parse(w.report()), sites: !!sites })
  } finally {
    w.free()
  }
}
let breachCheck = null // the running breach check's AbortController
/** `ask`, handed a `fetch` to Have I Been Pwned that `stopBreaches`, or another of these, stops. */
async function stoppable(ask) {
  handlers.stopBreaches()
  const run = (breachCheck = new AbortController())
  const stopped = () => fail('stopped', /* i18n */ 'The breach check was stopped.')
  try {
    const r = await ask((method, url) => {
      if (run.signal.aborted) throw stopped()
      return pwned(url, run.signal)
    })
    if (run.signal.aborted) throw stopped()
    return r
  } catch (e) {
    // A stop reaches the core as a failed request (`network`): say what it was.
    throw run.signal.aborted ? stopped() : e
  } finally {
    if (breachCheck === run) breachCheck = null
  }
}
/** An account changed (a sync, a save, a lock): the next Watchtower report is made afresh. */
const dropWatch = () => (watchReport = null)

/** A range query to Have I Been Pwned, or its list of breached sites: a plain GET with no headers of ours (no preflight), no cookies, no referrer. */
async function pwned(url, signal) {
  const r = await fetch(url, { redirect: 'error', credentials: 'omit', cache: 'no-store', referrerPolicy: 'no-referrer', signal: AbortSignal.any?.([signal, AbortSignal.timeout(30_000)]) ?? signal }) // `any`: Safari 17.4 and later
  return [r.status, new Uint8Array(await r.arrayBuffer())]
}

/** The copy of the Secret Key `password` opens: the one kept, or the one sealed under the new password while
 *  a change waits for an unlock to settle it (`changePassword`). If neither opens, both refuse it alike. */
function sealedFor(a, password) {
  if (!a.next) return a.sealed
  try {
    checkPassword(password, a.sealed)
    return a.sealed
  } catch {
    return a.next
  }
}

// ---------- Keys that unlock (DESIGN "Security keys") ----------

const GONE = /* i18n */ 'This account was signed out of in this browser meanwhile.'
/** A key's kind: 'key' for a security key, or 'passkey' for one the computer keeps (Touch ID, Windows Hello), which may sync. */
const kind = (k) => (k.kind === 'passkey' ? 'passkey' : 'key')
/** The session name a key gets on the server, which refuses one over 200 bytes. */
const keyDevice = (name, k) => `${DEVICE} (${k === 'passkey' ? 'passkey' : 'security key'}: ${name})`
/** An account's passkeys, which nothing here uses once it goes: `{rpId, passkeys}`. */
const passkeysOf = (a) => ({ rpId: KEY_RP, passkeys: (a?.seckeys?.keys ?? []).filter((k) => kind(k) === 'passkey').map((k) => k.cred) })

/** The id the server lists a session under. */
async function sessionId(token) {
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(token)))
  return Array.from(hash.slice(0, 8), (b) => b.toString(16).padStart(2, '0')).join('')
}

/** `name`, trimmed, if a new key of `a` can take it. */
function keyName(a, name, k) {
  name = String(name ?? '').trim()
  if (!name) throw fail('refused', /* i18n */ 'Give the key a name.')
  if (new TextEncoder().encode(keyDevice(name, k)).length > 200) throw fail('refused', /* i18n */ 'That name is too long. Pick a shorter one.')
  if (a.seckeys?.keys.some((x) => x.name === name)) throw fail('refused', t("There's already a key named {name} here. Pick another name.", { name }))
  return name
}

/** A session of the key's own, named after it in the account's devices, sealed under its output.
 *  An account that needs its sign-in key on this browser is refused rather than asked. */
async function keySession(a, name, k, password, cred, output) {
  if (!password) throw fail('password_needed', /* i18n */ 'Type your password.')
  const r = await unlockWith(a, password, keyDevice(name, k))
  const p = r.pending()
  if (p) {
    p.free()
    throw fail('refused', t('{name} needs its security key to sign in on this browser again, and a sign-in approved on the server’s page isn’t remembered. Lock Plaintext, unlock with your password and finish with a recovery code (or with your key, where this page asks it itself), then try this again.', { name: a.username }))
  }
  const acct = r.account()
  const state = acct.sessionState()
  const token = acct.token()
  const account_id = acct.accountId()
  const bail = (e) => {
    endSession(a.server, token, true)
    acct.free()
    throw e
  }
  if (a.seckeys.account_id && account_id !== a.seckeys.account_id) bail(fail('refused', /* i18n */ 'That password signs in to a different account.'))
  try {
    return { acct, token, account_id, server: a.server, session: await sessionId(token), sealed: sealForKey(state, output, cred), trust: a.trust }
  } catch (e) {
    bail(e)
  }
}

/** Unlock an account with its sealed Secret Key, or, after a password change whose outcome this browser
 *  never heard (a lost answer, a lock, another tab), with the one sealed under the new password. Whichever
 *  the server took (it has checked the password even when a security key comes next) is kept from then on. */
async function unlockWith(a, password, device = DEVICE) {
  const go = (sealed) => serial(() => (fresh(), Account.unlock(net, a.server, password, sealed, device, a.trust ?? null)))
  let r, sealed = a.sealed
  try {
    r = await go(sealed)
  } catch (e) {
    if (!a.next) throw e
    r = await go((sealed = a.next)).catch((e2) => {
      // The old password, which the server no longer takes: the change went through.
      if (e.name === 'password_changed' && e2.name === 'tampered') throw fail('password_changed', /* i18n */ 'You changed this account’s password in this browser. Unlock with the new one. If neither password works, it was changed on another device: sign in again with your Emergency Kit (Settings → Add account, or Sign in with your Emergency Kit here) and the newest password.')
      // The new password, which the server never got: the change didn't go through.
      if (e.name === 'tampered' && e2.name === 'password_changed') throw fail('password_changed', /* i18n */ 'The server didn’t take this password: your last change in this browser didn’t go through. Unlock with the password from before it. If neither password works, it was changed on another device: sign in again with your Emergency Kit (Settings → Add account, or Sign in with your Emergency Kit here) and the newest password.')
      // The new one, which only the second copy opens: what went wrong with it (offline, say).
      throw e.name === 'tampered' ? e2 : e
    })
  }
  if (a.next && held) {
    const all = await accounts()
    // Not one signed out of meanwhile, which may still be in the storage: `settle` doesn't open it.
    if (accountsCache.some((x) => x.key === a.key)) await saveAccounts(all.map((x) => (x.key === a.key ? { ...x, sealed, next: undefined } : x))).catch(() => {})
  }
  return r
}

async function settleUnlocked(key, account, server, at, trust) {
  stillOurs(at, server, account)
  // The accounts as they are now, not read again: one just signed out of may still be in the storage.
  if (trust) await saveAccounts(accountsCache.map((a) => (a.key === key ? { ...a, trust } : a)))
  try {
    return { key, problems: await settle(key, account, at, server) }
  } catch (e) {
    // Signed out of here meanwhile, so nothing keeps the trust this sign-in made: it ends with the session (`remove`).
    if (trust && !accountsCache.some((a) => a.key === key)) send('POST', `${server}/v1/account/trust/revoke`, null, JSON.stringify({ trust })).catch(() => {})
    throw e
  }
}

let clearTimer
/** Clear the clipboard a while after a copy (`clipboardSeconds`). Browsers let a page write it only
 *  while it has the focus, so a clear that comes while it hasn't waits for it. */
function clearLater() {
  clearTimeout(clearTimer)
  removeEventListener('focus', clearNow) // an earlier copy's clear, waiting for the focus
  clearTimer = setTimeout(clearNow, clearS * 1000)
}
function clearNow() {
  if (!document.hasFocus()) return addEventListener('focus', clearNow, { once: true })
  navigator.clipboard.writeText('').catch(() => {})
  clearTimer = null
}
/** Copy what must stay on the clipboard (the Emergency Kit): no clear, and none still waiting from an earlier copy. */
export async function copyToKeep(text) {
  await navigator.clipboard.writeText(text)
  clearTimeout(clearTimer)
  removeEventListener('focus', clearNow)
  clearTimer = null
}

useBackend(async (action, data) => {
  const h = handlers[action]
  if (!h) throw fail('refused', `Unknown action ${action}`)
  // A tab that another one took over does nothing until it takes it back.
  if (!held && action !== 'state') throw fail('busy', /* i18n */ 'Plaintext is open in another tab.')
  return h(data)
})

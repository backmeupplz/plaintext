// The Safari extension's background (macOS). The Plaintext app on this Mac keeps
// the vaults: every question goes to the app's extension handler through native
// messaging, which opens the app's own copies after Touch ID. Nothing is kept
// here, not even while unlocked. Pages and content scripts send the same messages
// as in Chrome and Firefox (background.js), so popup.js, content.js and the
// account picker (picker.html) are shared, and so are signing in on pages by
// itself and the picker (lib/auto.js), whose two settings are the Mac app's;
// signing in to accounts, syncing and saving logins happen in the app.
import { appMode } from './lib/app.js'
import { AUTO, fromLoginPage, fromPickerFrame, onPickerPort, pickerFrame, settingsFrom } from './lib/auto.js'
import { badge, fail, loginPage, pending } from './lib/tabs.js'

async function native(action, args = {}) {
  const r = await chrome.runtime.sendNativeMessage('com.borodutch.plaintext', { action, ...args })
  if (r?.error) throw fail(r.error.name, r.error.message)
  return r?.ok
}

/** Cleared by the app after its time, unless something else was copied since. */
function clearLater({ count, seconds }) {
  chrome.alarms.create(`clear-clipboard:${count}`, { delayInMinutes: seconds / 60 })
  return seconds
}

const app = appMode(native, async () => clearLater(await native('copied')))
// Signing in (Sign in automatically, the picker): the Mac app's Settings, as Safari has no settings page. Without
// its answer, both off.
const OFF = { auto: false, picker: false, v: 2 }
settingsFrom(() => native('autofill').then((s) => (s && typeof s === 'object' ? s : OFF), () => OFF), (site) => native('neverHere', { site }))

/** The page messages, by who sends them. The picker's frame, which any page can load, first: it gets only its own
 *  answers. The popup's copies: the app copies, to this Mac only and hidden from clipboard managers. Content scripts
 *  (untrusted pages) only get to tell of the login step they're on (lib/auto.js), open the popup and tell of a
 *  submitted login, which the person then saves from the popup (top frames of web pages only, the page being
 *  whatever Safari says). */
async function answer(msg, sender) {
  // A built-in logo's tile (lib/ui.js), for the picker too, as background.js answers it: the app draws them, since
  // Safari's extension has no WebAssembly. Only these fields go on.
  if (msg?.action === 'brandTile') return native('brandTile', { slug: msg.slug, title: msg.title, urls: msg.urls })
  if (pickerFrame(sender)) return fromPickerFrame(app.ops, msg, sender)
  if (AUTO.has(msg?.action)) return fromLoginPage(app.ops, msg, sender)
  // An extension page framed in a tab (only the picker may be, and it's caught above) is never one of its own.
  const mine = (sender.url ?? '').startsWith(chrome.runtime.getURL('')) && !(sender.tab && sender.frameId > 0)
  if (!mine) return fromContent(msg, sender)
  if (msg?.action === 'copy') return native('copy', { text: String(msg.text ?? '') }).then(clearLater)
  // New login's id, from the app (the paired desktop apps make it themselves: lib/app.js).
  if (msg?.action === 'newItemId') return native('newItemId')
  return app.fromPage(msg)
}

chrome.runtime.onConnect.addListener(onPickerPort)

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  if (sender.id !== chrome.runtime.id) return false
  const run = answer(msg, sender)
  run.then(
    (ok) => reply({ ok }),
    (e) => reply({ error: { name: e?.name ?? 'error', message: e?.message ?? String(e) } }),
  )
  return true
})

async function fromContent(msg, sender) {
  if (msg?.action === 'openPopup') return chrome.action.openPopup().then(() => true, () => false)
  const page = loginPage(sender)
  if (!page) return null
  const tabId = sender.tab.id
  if (msg?.action === 'submitted') return app.offerSave(tabId, page, msg.username, msg.password, msg.typed)
  // Safari clears a tab's badge when it navigates, which most sign-ins do.
  if (msg?.action === 'loaded') return badge(tabId, Boolean(await pending(tabId))).then(() => null)
  return null
}

chrome.alarms.onAlarm.addListener(({ name }) => {
  if (name.startsWith('clear-clipboard:')) native('clearClipboard', { count: Number(name.slice(16)) }).catch(() => {})
})

chrome.commands.onCommand.addListener((command, tab) => {
  if (command !== 'fill' || !tab?.id) return
  app.fillBest(tab.id).catch(() => chrome.action.openPopup().catch(() => {}))
})

chrome.tabs.onRemoved.addListener((tabId) => chrome.storage.session.remove([`filled:${tabId}`, `pending:${tabId}`, `picker:${tabId}`, `idp:${tabId}`, `out:${tabId}`, `want:${tabId}`, `wait:${tabId}`]))

// The Safari extension's background (macOS). The Plaintext app on this Mac keeps
// the vaults: every question goes to the app's extension handler through native
// messaging, which opens the app's own copies after Touch ID. Nothing is kept
// here, not even while unlocked. Pages and content scripts send the same messages
// as in Chrome and Firefox (background.js), so popup.js and content.js are shared;
// signing in, syncing and saving logins happen in the app.
import { appMode } from './lib/app.js'
import { badge, fail, pending } from './lib/tabs.js'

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

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  if (sender.id !== chrome.runtime.id) return false
  const mine = (sender.url ?? '').startsWith(chrome.runtime.getURL(''))
  // The popup's copies: the app copies, to this Mac only and hidden from clipboard managers.
  // Content scripts (untrusted pages) only get to open the popup and tell of a submitted login, which the person
  // then saves from the popup (top frames of web pages only, the page being whatever Safari says).
  const run = mine ? (msg?.action === 'copy' ? native('copy', { text: String(msg.text ?? '') }).then(clearLater) : app.fromPage(msg)) : fromContent(msg, sender)
  run.then(
    (ok) => reply({ ok }),
    (e) => reply({ error: { name: e?.name ?? 'error', message: e?.message ?? String(e) } }),
  )
  return true
})

async function fromContent(msg, sender) {
  if (msg?.action === 'openPopup') return chrome.action.openPopup().then(() => true, () => false)
  const tabId = sender.tab?.id
  if (tabId == null || sender.frameId !== 0 || !/^https?:/.test(sender.url ?? '')) return null
  if (msg?.action === 'submitted') return app.offerSave(tabId, sender.url, msg.username, msg.password, msg.typed)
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

chrome.tabs.onRemoved.addListener((tabId) => chrome.storage.session.remove([`filled:${tabId}`, `pending:${tabId}`]))

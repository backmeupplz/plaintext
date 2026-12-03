// The Safari extension's background (macOS). The Plaintext app on this Mac keeps
// the vaults: every question goes to the app's extension handler through native
// messaging, which opens the app's own copies after Touch ID. Nothing is kept
// here, not even while unlocked. Pages and content scripts send the same messages
// as in Chrome and Firefox (background.js), so popup.js and content.js are shared;
// signing in, syncing and saving logins happen in the app.
import { fail, fillLogin, fillTab, hostOf, tabPage } from './lib/tabs.js'

async function native(action, args = {}) {
  const r = await chrome.runtime.sendNativeMessage('com.borodutch.plaintext', { action, ...args })
  if (r?.error) throw fail(r.error.name, r.error.message)
  return r?.ok
}

async function list(tabId, query) {
  const page = tabId == null ? null : await tabPage(tabId).catch(() => null)
  const { rows, several } = await native('list', { page, query })
  return { page: page && hostOf(page), rows, several }
}

const fill = (tabId, key, vault, id) => fillLogin(tabId, (page) => native('fill', { key, vault, id, page })).then(() => true)

async function fromPage(msg) {
  switch (msg.action) {
    case 'status':
    case 'unlock':
    case 'lock':
    case 'item':
    case 'generate':
    case 'totp':
      return native(msg.action, msg)
    case 'copied': {
      // Cleared by the app after its time, unless something else was copied since.
      const { count, seconds } = await native('copied')
      chrome.alarms.create(`clear-clipboard:${count}`, { delayInMinutes: seconds / 60 })
      return seconds
    }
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

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  if (sender.id !== chrome.runtime.id) return false
  const mine = (sender.url ?? '').startsWith(chrome.runtime.getURL(''))
  // Content scripts (untrusted pages) only get to open the popup.
  const run = mine ? fromPage(msg) : msg?.action === 'openPopup' ? chrome.action.openPopup().then(() => true, () => false) : Promise.resolve(null)
  run.then(
    (ok) => reply({ ok }),
    (e) => reply({ error: { name: e?.name ?? 'error', message: e?.message ?? String(e) } }),
  )
  return true
})

chrome.alarms.onAlarm.addListener(({ name }) => {
  if (name.startsWith('clear-clipboard:')) native('clearClipboard', { count: Number(name.slice(16)) }).catch(() => {})
})

chrome.commands.onCommand.addListener((command, tab) => {
  if (command !== 'fill' || !tab?.id) return
  list(tab.id, '')
    .then(({ rows }) => {
      const best = rows.find((r) => r.here && r.has_password)
      return best ? fill(tab.id, best.account, best.vault, best.id) : chrome.action.openPopup()
    })
    .catch(() => chrome.action.openPopup().catch(() => {}))
})

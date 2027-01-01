// The browser's own sign-in box (HTTP authentication, lib/auto.js `onBox`), end to end in Chrome or Firefox against
// site.mjs's /basic pages: one login answers by itself and a refused one leaves the box to the browser; the window that
// asks with several, from another site, or locked; Not now; and the popup's Fill once the box shows. Everything is driven
// from the settings page, an extension page, so both browsers run the same checks. With PAIRED=1 (Chrome) through the
// stand-in for the desktop app (fake-app.mjs), which needs no server.
//   node http-auth.mjs chrome|firefox <dist dir or xpi> <server> <secret key> <password> <shots dir>
// CHROME_PATH / FIREFOX_PATH: the browser; BOB_SK: bob's Secret Key (run.sh's seed).
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const [name, dist, server, secretKey, password, shots] = process.argv.slice(2)
const PAIRED = Boolean(process.env.PAIRED)
const SITE = 'http://localhost:8090'
const OTHER = 'http://127.0.0.1:8091'
mkdirSync(shots, { recursive: true })
let failures = 0
const check = (ok, what) => (ok ? console.log(`[${name}${PAIRED ? ' paired' : ''}]`, 'ok  ', what) : (failures++, console.log(`[${name}${PAIRED ? ' paired' : ''}]`, 'FAIL', what)))
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const tmp = mkdtempSync(join(tmpdir(), 'pt-http-auth-'))
process.on('exit', () => rmSync(tmp, { recursive: true, force: true }))
const [lockedFile, oneFile] = [join(tmp, 'locked'), join(tmp, 'one')]

const { ext, shot, quit } = await (name === 'firefox' ? firefox() : chrome())

async function chrome() {
  const { default: puppeteer } = await import('puppeteer-core')
  if (PAIRED) {
    const m = JSON.parse(readFileSync(join(dist, 'manifest.json'), 'utf8'))
    if (!m.permissions.includes('nativeMessaging')) m.permissions.push('nativeMessaging')
    writeFileSync(join(dist, 'manifest.json'), JSON.stringify(m))
  }
  const profile = join(tmp, 'profile')
  const browser = await puppeteer.launch({ executablePath: process.env.CHROME_PATH, headless: !process.env.HEADFUL, enableExtensions: true, pipe: true, userDataDir: profile, env: { ...process.env, FAKE_APP_LOG: join(tmp, 'app.log'), FAKE_APP_LOCKED: lockedFile, FAKE_APP_ONE: oneFile }, args: ['--window-size=1200,900', '--no-sandbox'] })
  const { id } = await browser.installExtension(dist)
  if (PAIRED) {
    const host = join(tmp, 'fake-app.sh')
    writeFileSync(host, `#!/bin/sh\nexec "${process.execPath}" "${join(import.meta.dirname, 'fake-app.mjs')}" "$@"\n`)
    chmodSync(host, 0o755)
    mkdirSync(join(profile, 'NativeMessagingHosts'), { recursive: true })
    writeFileSync(join(profile, 'NativeMessagingHosts', 'com.borodutch.plaintext.json'), JSON.stringify({ name: 'com.borodutch.plaintext', description: 'fake Plaintext app', path: host, type: 'stdio', allowed_origins: [`chrome-extension://${id}/`] }))
  }
  const setup = await (await browser.waitForTarget((t) => t.type() !== 'tab' && t.url().endsWith('/setup.html'), { timeout: 15000 })).asPage()
  return {
    ext: (fn, ...args) => setup.evaluate(fn, ...args),
    shot: async (file) => {
      const t = browser.targets().find((t) => t.type() === 'page' && t.url().includes('/popup.html?login='))
      if (t) await (await t.asPage()).screenshot({ path: join(shots, file) })
    },
    quit: () => browser.close(),
  }
}

async function firefox() {
  const { Builder } = await import('selenium-webdriver')
  const { default: ff } = await import('selenium-webdriver/firefox.js')
  const opts = new ff.Options().setBinary(process.env.FIREFOX_PATH)
  if (!process.env.HEADFUL) opts.addArguments('-headless')
  // The box stays up, as it does for a person.
  opts.setAlertBehavior('ignore')
  const d = await new Builder().forBrowser('firefox').setFirefoxOptions(opts).setFirefoxService(new ff.ServiceBuilder().addArguments('--allow-system-access')).build()
  await d.installAddon(dist, true)
  await d.wait(async () => {
    for (const h of await d.getAllWindowHandles()) {
      await d.switchTo().window(h)
      if ((await d.getCurrentUrl()).endsWith('/setup.html')) return true
    }
    return false
  }, 15000)
  return {
    ext: async (fn, ...args) => {
      const r = await d.executeAsyncScript(`const done = arguments[arguments.length - 1]; Promise.resolve((${fn})(...Array.from(arguments).slice(0, -1))).then((ok) => done({ ok }), (e) => done({ error: String(e) }))`, ...args)
      if (r.error) throw new Error(r.error)
      return r.ok
    },
    shot: async () => {},
    quit: () => d.quit(),
  }
}

const ask = (msg) => ext((msg) => chrome.runtime.sendMessage(msg), msg)
const prefs = (v) => ext((v) => chrome.storage.local.set({ autofill: { ...v, v: 2 } }), v)
const until = async (f, ms = 8000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(150)) {
    const r = await f().catch(() => null)
    if (r) return r
  }
  return null
}
/** A new tab in front, as an address the person typed. */
const open = async (url) => {
  await ext(async () => {
    for (const t of await chrome.tabs.query({})) if (/^(http|about:blank)/.test(t.url || t.pendingUrl || 'about:blank')) await chrome.tabs.remove(t.id)
  })
  return ext((url) => chrome.tabs.create({ url, active: true }).then((t) => t.id), url)
}
/** What the page says once it's there: the user signed in, or `no` after the box was cancelled. */
const got = (tab, ms) => until(() => ext((tabId) => chrome.scripting.executeScript({ target: { tabId }, func: () => document.getElementById('got')?.textContent }).then(([r]) => r.result), tab), ms)
/** Whether the browser's own box has it. */
const box = (tab, ms) => until(() => ext((t) => chrome.storage.session.get(`box:${t}`).then((s) => Boolean(s[`box:${t}`])), tab), ms)
/** In the window that asks: what it says, and a click on its button `text`. */
const win = (ms) => until(() => ext(() => {
  const w = chrome.extension.getViews().find((w) => w.location.search.startsWith('?login='))
  const q = w?.document.querySelector('.passkey-question')?.textContent
  return q && { q, rows: [...w.document.querySelectorAll('.passkey-rows label')].map((e) => e.textContent), buttons: [...w.document.querySelectorAll('form button, .center button')].map((b) => b.textContent.trim()) }
}), ms)
const click = (text, row) => ext((text, row) => {
  const { document } = chrome.extension.getViews().find((w) => w.location.search.startsWith('?login='))
  if (row) [...document.querySelectorAll('.passkey-rows label')].find((e) => e.textContent.includes(row)).querySelector('input').click()
  ;[...document.querySelectorAll('button')].find((b) => b.textContent.trim() === text).click()
}, text, row)
/** Nothing kept: the sites' answers so far, and the passwords the browser has for them. */
const forget = async () => {
  await ext(async () => {
    await chrome.storage.local.remove(['used', 'quiet', 'never'])
    await chrome.storage.session.remove('boxes')
  })
}
// The browser sends what a folder took to all of it, so each check has a folder of its own.
let n = 0
const path = (p = '/basic') => `${SITE}${p}/${++n}/`

try {
  if (PAIRED) {
    writeFileSync(oneFile, '')
    await ext(() => chrome.storage.local.set({ app: { id: '0'.repeat(32), secret: '1'.repeat(64) } }))
    await sleep(500)
  } else {
    const r = await ask({ action: 'add', server, secretKey, password })
    check(r?.ok?.username === 'alice', `alice signs in (${JSON.stringify(r?.error ?? r?.ok?.username)})`)
  }
  await prefs({ auto: true, picker: true })

  let tab = await open(path())
  check((await got(tab)) === 'alice@example.com', 'one login: signed in, no box')
  await forget()

  tab = await open(path('/basic-other'))
  check((await box(tab)) && !(await win(800)), "a login the site refuses: tried once, then the browser's box")
  tab = await open(path('/basic-other'))
  let w = await win()
  check(w?.q === 'Sign in to localhost:8090 as alice@example.com?', `and the next time it asks first (${JSON.stringify(w)})`)
  await sleep(700)
  await click('Not now')
  check(await box(tab), "Not now: the browser's box")
  tab = await open(path('/basic-other'))
  check((await box(tab)) && !(await win(800)), 'and no window there for a day')
  await forget()

  await prefs({ auto: false, picker: true })
  tab = await open(path())
  w = await win()
  check(w?.q === 'Sign in to localhost:8090 as alice@example.com?' && !(await box(tab, 300)), 'Sign in automatically off: it asks')
  await sleep(700)
  await click('Sign in')
  check((await got(tab)) === 'alice@example.com' && !(await win(300)), 'Sign in there signs in, and the window closes')
  await forget()
  await prefs({ auto: false, picker: false })
  tab = await open(path())
  check((await box(tab)) && !(await win(800)), "both switches off: the browser's box")

  // The popup's Fill, with the box up.
  const at = await ext((id) => chrome.tabs.get(id).then((t) => t.url), tab)
  check(at.startsWith(`${SITE}/basic/`), `the tab is at the page that asks (${at})`)
  const { rows } = (await ask({ action: 'list', tabId: tab, query: '' })).ok
  const r = rows.find((r) => r.here)
  const filled = r && (await ask({ action: 'fill', tabId: tab, key: r.account, vault: r.vault, id: r.id }))
  check(filled?.ok && (await got(tab)) === 'alice@example.com', `the popup's Fill signs in with the box up (${JSON.stringify(filled)})`)
  await prefs({ auto: true, picker: true })
  await forget()

  // Another site's link, and what it loads from here.
  tab = await open(`${OTHER}/to-basic`)
  await sleep(1500)
  check(!(await win(500)) && !(await box(tab, 300)), "another site's picture and frame from here: nothing")
  tab = await open(`${OTHER}/link-basic`)
  await sleep(1500)
  // (Not waited for: in Firefox it ends only with the page.)
  await ext(async (tabId) => void chrome.scripting.executeScript({ target: { tabId }, world: 'MAIN', func: () => document.getElementById('go').click() }), tab)
  w = await win()
  check(w?.q === 'Sign in to localhost:8090 as alice@example.com?' && !(await got(tab, 500)), `another site's link: it asks (${JSON.stringify(w)})`)
  await ext((id) => chrome.tabs.remove(id), tab)
  check(await until(async () => !(await win(100))), 'the tab closed: so does the window')
  await prefs({ auto: false, picker: true })
  tab = await open(path())
  await win()
  await ext((id, url) => void chrome.tabs.update(id, { url }), tab, `${SITE}/login`)
  check(await until(async () => !(await win(100))), 'the tab went elsewhere: so does the window')
  await prefs({ auto: true, picker: true })
  await forget()

  // Several.
  if (PAIRED) rmSync(oneFile)
  else check((await ask({ action: 'add', server, secretKey: process.env.BOB_SK, password: "bob's own password" }))?.ok, 'bob signs in too')
  tab = await open(path())
  w = await win()
  check(w?.rows.length === 2, `two logins: it asks which (${JSON.stringify(w)})`)
  await shot('several.png')
  await sleep(700)
  const second = w?.rows.find((r) => !r.includes('alice@'))
  if (second) await click('Sign in', second)
  const user = await got(tab)
  check(user && user !== 'no' && user !== 'alice@example.com', `the one picked signs in (${user})`)
  await forget()

  // Locked.
  if (PAIRED) writeFileSync(lockedFile, '')
  else await ask({ action: 'lock' })
  tab = await open(path())
  w = await win()
  check(w?.q === 'Sign in to localhost:8090?' && w.buttons.some((b) => b.startsWith('Unlock')) && w.buttons.includes('Not now'), `locked: it asks to unlock (${JSON.stringify(w)})`)
  await shot('locked.png')
  if (PAIRED) await click('Unlock with Touch ID')
  else await ext((password) => {
    const { document } = chrome.extension.getViews().find((w) => w.location.search.startsWith('?login='))
    document.getElementById('pw').value = password
    document.querySelector('form button.primary').click()
  }, password)
  if (PAIRED) check((await until(async () => (await win(100))?.rows.length === 2)) === true, 'unlocked, it asks which')
  else check((await got(tab, 15000)) === 'alice@example.com', "unlocked, the site's one login open signs in")
} catch (e) {
  check(false, e.stack)
} finally {
  await quit()
}
console.log(failures ? `${failures} failed` : 'all passed')
process.exit(failures ? 1 : 0)

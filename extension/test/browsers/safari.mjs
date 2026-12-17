// The Safari extension's own scripts (safari.js, lib/app.js, content.js, popup.js), as package.py builds them
// for Safari, run in Chrome for Testing against fake-app.mjs standing in for the Plaintext app. Safari itself
// can't be driven unattended (its extension lives in the signed Mac app and unlocks with Touch ID).
//   node safari.mjs <package.py safari output dir> <shots dir>
// CHROME_PATH: a Chrome for Testing binary.
import puppeteer from 'puppeteer-core'
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { codes } from './totp.mjs'

const [dist, shots] = process.argv.slice(2)
mkdirSync(shots, { recursive: true })
const SITE = 'http://localhost:8090'
const tmp = mkdtempSync(join(tmpdir(), 'pt-safari-'))
const appLog = join(tmp, 'app.log')
const oldApp = join(tmp, 'old-app')
writeFileSync(appLog, '')
const asked = () => readFileSync(appLog, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l))
// Chrome runs a module service worker where Safari runs the same script as a non-persistent background page.
const manifest = JSON.parse(readFileSync(join(dist, 'manifest.json'), 'utf8'))
manifest.background = { service_worker: 'safari.js', type: 'module' }
writeFileSync(join(dist, 'manifest.json'), JSON.stringify(manifest))

let failures = 0
function check(cond, what) {
  if (cond) console.log('[safari] ok  ', what)
  else {
    failures++
    console.log('[safari] FAIL', what)
  }
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

const profile = join(tmp, 'profile')
const browser = await puppeteer.launch({
  browser: 'chrome',
  executablePath: process.env.CHROME_PATH,
  headless: process.env.HEADFUL ? false : true,
  enableExtensions: true,
  pipe: true,
  userDataDir: profile,
  env: { ...process.env, FAKE_APP_LOG: appLog, FAKE_APP_OLD: oldApp },
  args: ['--window-size=1200,900'],
})
const { id } = await browser.installExtension(dist) // an Extension since puppeteer 26
// The app's native-messaging host, for this profile only.
const host = join(tmp, 'fake-app.sh')
writeFileSync(host, `#!/bin/sh\nexec "${process.execPath}" "${join(import.meta.dirname, 'fake-app.mjs')}" "$@"\n`)
chmodSync(host, 0o755)
mkdirSync(join(profile, 'NativeMessagingHosts'), { recursive: true })
writeFileSync(join(profile, 'NativeMessagingHosts', 'com.borodutch.plaintext.json'), JSON.stringify({ name: 'com.borodutch.plaintext', description: 'fake Plaintext app', path: host, type: 'stdio', allowed_origins: [`chrome-extension://${id}/`] }))
const worker = await (await browser.waitForTarget((t) => t.type() === 'service_worker' && t.url().startsWith(`chrome-extension://${id}`))).worker()

const site = await browser.newPage()
async function popup(ready = '.row') {
  await worker.evaluate(async () => {
    const [t] = await chrome.tabs.query({ url: ['http://localhost/*', 'http://127.0.0.1/*'] })
    await chrome.windows.create({ url: `popup.html?tab=${t.id}`, type: 'popup', width: 360, height: 600, focused: false })
  })
  const p = await (await browser.waitForTarget((t) => t.type() !== 'tab' && t.url().includes('/popup.html'), { timeout: 10000 })).asPage()
  await p.setViewport({ width: 360, height: 560 })
  await p.waitForSelector(ready, { timeout: 15000 })
  return p
}
/** Fill the login titled `title` from the popup: the first row's title, and what the popup said if it stayed open. */
async function popupFill(title) {
  const p = await popup()
  const first = await p.$eval('.row .title', (e) => e.textContent)
  // These checks read the fields after a fill: Sign in automatically off, so Fill doesn't also press Sign in.
  await p.evaluate(() => chrome.storage.local.set({ autofill: { auto: false, picker: true, v: 2 } }))
  await p.evaluate((title) => [...document.querySelectorAll('.row')].find((r) => r.querySelector('.title').textContent === title)?.querySelector('button.primary')?.click(), title)
  // Done when the popup closes (filled) or says why not; a loaded machine can take a while.
  for (let t = 0; t < 150 && !p.isClosed() && !(await p.$eval('#status', (e) => e.textContent).catch(() => '')); t++) await sleep(100)
  const said = await p.$eval('#status', (e) => e.textContent).catch(() => '')
  await p.close().catch(() => {})
  return { first, said }
}
const field = (name) => site.evaluate((name) => document.querySelector(`[name=${name}]`).value, name)
const codeAsks = () => asked().filter((a) => a.action === 'item' || a.action === 'totp').length

await site.goto(`${SITE}/login`)
await site.bringToFront()
let r = await popupFill('Second shop')
check((await field('password')) === 'second-demo', `fills a login through the app (${r.said})`)
check(codeAsks() === 0, 'a page without a code field asks the app for no code')
await site.goto(`${SITE}/otp`)
r = await popupFill('Second shop')
check(r.first === 'Second shop' && (await field('otp')) === '' && /no one-time code/.test(r.said), `the login just filled comes first on the code step; it has no code (${r.first}: ${r.said})`)
r = await popupFill('Demo shop')
check(codes().includes(await field('otp')), `fills the one-time code on a code step (${await field('otp')})`)
const order = asked().map((a) => a.action)
check(order.lastIndexOf('fill') < order.lastIndexOf('item') && order.lastIndexOf('item') < order.lastIndexOf('totp'), `the code is asked for only after the app agreed to fill this page (${order.slice(-4)})`)
await site.screenshot({ path: `${shots}/01-site-code-filled.png` })
await site.goto(`${SITE}/login-otp`)
await popupFill('Demo shop')
check((await field('password')) === 'hunter2-demo' && codes().includes(await field('totp')), 'fills the password and the code together')
await site.goto(`${SITE}/otp-offsite`)
r = await popupFill('Demo shop')
check((await field('otp')) === '', `no code into a form posting to another site (${r.said})`)

await site.goto('http://127.0.0.1:8091/otp')
const before = codeAsks()
const p = await popup()
const offsite = await p.evaluate(() => chrome.runtime.sendMessage({ action: 'fill', tabId: Number(new URLSearchParams(location.search).get('tab')), key: 'alice-account', vault: 'v', id: 'demo' }))
await p.close().catch(() => {})
check(offsite.error?.name === 'refused' && (await field('otp')) === '' && codeAsks() === before, `never fills, or even asks for, a code on another site (${offsite.error?.message})`)

// Safari's full view is the Mac app: Open Plaintext asks the app to come forward. Nothing to add or edit here.
{
  await site.goto(`${SITE}/login`)
  const p = await popup()
  check(!(await p.$('[aria-label="New login"]')), 'no adding logins in Safari’s popup: the app does that')
  await p.click('[aria-label="Open Plaintext"]')
  for (let t = 0; t < 50 && !asked().some((a) => a.action === 'open'); t++) await sleep(100)
  check(asked().some((a) => a.action === 'open'), 'Open Plaintext asks the app to open')
  await p.close().catch(() => {})
}

// A sign-up with a generated password is offered for saving as soon as it's filled (the page's own submit may
// never be seen), and again after the submit; the popup's Save has the app save it (#1574).
{
  await site.goto(`${SITE}/signup`)
  await site.type('[name=email]', 'new@example.com')
  await site.focus('[name=pw1]')
  let p = await popup('.generated')
  await p.waitForFunction(() => document.querySelector('.generated')?.textContent.length >= 20, { timeout: 15000 })
  const generated = await p.$eval('.generated', (e) => e.textContent)
  await p.click('.buttons .primary')
  for (let t = 0; t < 50 && !asked().some((a) => a.action === 'saveOffer'); t++) await sleep(100)
  await p.close().catch(() => {})
  check((await field('pw1')) === generated && asked().some((a) => a.action === 'saveOffer' && a.username === 'new@example.com'), 'a generated password is offered for saving once filled, before the submit')
  await site.bringToFront()
  await site.click('button[type=submit]')
  await site.waitForSelector('#got')
  p = await popup()
  await p.waitForSelector('.banner.offer', { timeout: 10000 })
  await p.screenshot({ path: `${shots}/02-popup-save-offer.png` })
  await p.click('.banner.offer button.primary')
  for (let t = 0; t < 50 && !asked().some((a) => a.action === 'saveLogin'); t++) await sleep(100)
  await sleep(300)
  check(asked().some((a) => a.action === 'saveLogin' && a.username === 'new@example.com'), 'the popup’s Save has the app save the new login')
  const left = await worker.evaluate(() => chrome.storage.session.get(null))
  check(!Object.keys(left).some((k) => k.startsWith('pending:')), 'nothing waits once saved')
  await p.close().catch(() => {})
}

// Copying a password: the app copies it (this Mac only, hidden from clipboard managers), never the page.
// An app from before the native copy can't, so then the page copies.
for (const old of [false, true]) {
  if (old) writeFileSync(oldApp, '')
  await site.goto(`${SITE}/login`)
  const p = await popup()
  await p.evaluate(() => {
    window.wrote = []
    navigator.clipboard.writeText = async (t) => void window.wrote.push(t)
  })
  const n = asked().length
  // A locator: the list can render again under a plain click (puppeteer 26 scrolls and checks first), detaching it.
  await p.locator('[aria-label="Copy password for Demo shop"]').click()
  for (let t = 0; t < 50 && !(await p.$eval('#status', (e) => e.textContent)); t++) await sleep(100)
  const said = await p.$eval('#status', (e) => e.textContent)
  const wrote = await p.evaluate(() => window.wrote)
  const copies = asked().slice(n).filter((a) => a.action === 'copy' || a.action === 'copied')
  const alarms = (await worker.evaluate(() => chrome.alarms.getAll())).map((a) => a.name)
  await p.close().catch(() => {})
  if (!old) check(wrote.length === 0 && copies.length === 1 && copies[0].text === 'hunter2-demo' && said === 'Copied. Clears in 60 s.' && alarms.includes('clear-clipboard:7'), `copies a password through the app's native copy, never navigator.clipboard (${said}; ${alarms})`)
  else check(wrote.join() === 'hunter2-demo' && copies.map((a) => a.action).join() === 'copy,copied' && said === 'Copied. Clears in 90 s.' && alarms.includes('clear-clipboard:0'), `an older app: the page copies, and the app's time clears it (${said}; ${alarms})`)
}
rmSync(oldApp)

await browser.close()
console.log(failures ? `[safari] ${failures} FAILED` : '[safari] all passed')
process.exit(failures ? 1 : 0)

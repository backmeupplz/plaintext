// The Safari extension's own scripts (safari.js, lib/app.js, lib/auto.js, content.js, popup.js, picker.js), as
// package.py builds them for Safari, run in Chrome for Testing against fake-app.mjs standing in for the Plaintext
// app. Safari itself can't be driven unattended (its extension lives in the signed Mac app and unlocks with Touch ID).
//   node safari.mjs <package.py safari output dir> <shots dir>
// CHROME_PATH: a Chrome for Testing binary.
import puppeteer from 'puppeteer-core'
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { codes } from './totp.mjs'

const [dist, shots] = process.argv.slice(2)
mkdirSync(shots, { recursive: true })
const SITE = 'http://localhost:8090'
const tmp = mkdtempSync(join(tmpdir(), 'pt-safari-'))
process.on('exit', () => rmSync(tmp, { recursive: true, force: true }))
process.env.MAC_CHROMIUM_TMPDIR = tmp // Chrome's own temp files go with it
const appLog = join(tmp, 'app.log')
const oldApp = join(tmp, 'old-app')
const lockedApp = join(tmp, 'locked-app')
// The Mac app's Signing in settings: both off until the sign-in checks below, so a fill leaves the page as it is.
const autofill = join(tmp, 'autofill.json')
const settings = (auto, picker) => writeFileSync(autofill, JSON.stringify({ auto, picker, v: 2 }))
settings(false, false)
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
  env: { ...process.env, FAKE_APP_LOG: appLog, FAKE_APP_OLD: oldApp, FAKE_APP_LOCKED: lockedApp, FAKE_APP_AUTOFILL: autofill },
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

// An item's page: its own code and one in a section, each counting down, never a setup.
{
  await site.goto(`${SITE}/login`)
  const p = await popup()
  await p.evaluate(() => [...document.querySelectorAll('.row')].find((r) => r.querySelector('.title').textContent === 'Demo shop').click())
  await p.waitForFunction(() => document.querySelectorAll('.fields .value.mono').length === 4 && [...document.querySelectorAll('.fields .value.mono')].every((v) => v.textContent.trim()))
  const rows = () => p.$$eval('.fields .field', (all) => all.map((f) => [f.querySelector('.label')?.textContent ?? '', f.querySelector('.value')?.textContent ?? '']))
  const now = await rows()
  const live = (label) => now.some(([l, v]) => l.startsWith(`${label} `) && codes().includes(v.replace(' ', '')))
  check(live('One-time code') && live('Second code') && now.some(([l, v]) => l === 'Broken code' && v === 'Unreadable one-time code') && !(await p.$('[aria-label="Show second code"]')), `a one-time code in a section shows its code (${JSON.stringify(now)})`)
  let went = false
  for (let t = 0; t < 100 && !went; t++) {
    await sleep(100)
    const later = await rows()
    went = ['One-time code', 'Second code'].every((n) => later.find(([l]) => l.startsWith(n))[0] !== now.find(([l]) => l.startsWith(n))[0])
  }
  check(went, 'and both go on counting down')
  await p.screenshot({ path: `${shots}/02-item-codes.png` })
  await p.click('[aria-label="Back"]')
  await p.waitForSelector('.row')
  // Left at once, before the first second is over, an item's codes aren't asked for any more either.
  await sleep(1200) // what was already asked for the first visit
  const asks = codeAsks()
  await p.evaluate(() => {
    new MutationObserver((_, o) => document.querySelector('.fields') && (o.disconnect(), document.querySelector('[aria-label="Back"]').click())).observe(document.body, { childList: true, subtree: true })
    ;[...document.querySelectorAll('.row')].find((r) => r.querySelector('.title').textContent === 'Demo shop').click()
  })
  for (let t = 0; t < 50 && codeAsks() < asks + 4; t++) await sleep(100) // the item, then its three codes
  await sleep(1200)
  const settled = codeAsks()
  await sleep(2500)
  check(settled >= asks + 4 && codeAsks() === settled && (await p.$('.row')), `Back stops asking for codes (${codeAsks() - settled} more)`)
  await p.close().catch(() => {})
}

// Safari's full view is the Mac app: Open Plaintext asks the app to come forward. New login saves through the app;
// editing stays there.
{
  await site.goto(`${SITE}/login`)
  let p = await popup()
  await p.click('[aria-label="New login"]')
  await p.waitForSelector('#e-title')
  check((await p.$eval('#e-pass', (e) => e.value)) === 'Generated-pw-1234567890!', 'New login starts with a password from the app')
  await p.$eval('#e-title', (e) => (e.value = ''))
  await p.type('#e-title', 'Typed shop')
  await p.type('#e-user', 'typed@example.com')
  await p.type('#e-notes', 'a note')
  await p.click('#e-exact')
  await p.click('.editor button[type=submit]')
  for (let t = 0; t < 50 && !asked().some((a) => a.action === 'addLogin'); t++) await sleep(100)
  await p.waitForSelector('.row', { timeout: 5000 })
  const add = asked().find((a) => a.action === 'addLogin')
  check(add?.title === 'Typed shop' && add.username === 'typed@example.com' && add.password === 'Generated-pw-1234567890!' && add.url === 'http://localhost:8090' && add.notes === 'a note' && add.exact === false && asked().some((a) => a.action === 'vaults'), 'New login saves through the app’s addLogin, into a vault it lists')
  await p.locator('.row').click()
  await p.waitForSelector('.item-head')
  check(!(await p.$('[aria-label="Edit"]')), 'no Edit on a login’s view: the app edits')
  await p.close().catch(() => {})
  // Refused (out of storage): the app keeps nothing, so Save stays on.
  p = await popup()
  await p.click('[aria-label="New login"]')
  await p.waitForSelector('#e-title')
  await p.$eval('#e-title', (e) => (e.value = ''))
  await p.type('#e-title', 'Full shop')
  const adds = asked().filter((a) => a.action === 'addLogin').length
  await p.click('.editor button[type=submit]')
  await p.waitForFunction(() => document.querySelector('.editor .error')?.textContent, { timeout: 5000 }).catch(() => {})
  check((await p.$eval('.editor .error', (e) => e.textContent)) === 'Your account is out of storage.' && !(await p.$eval('.editor button[type=submit]', (b) => b.disabled)) && asked().filter((a) => a.action === 'addLogin').length === adds + 1, 'a New login refused for storage keeps Save on, as the app kept nothing')
  await p.close().catch(() => {})
  // Not sent (an answer lost on the way back, say): Save stays on, and Save again goes under the same id, which the
  // app finds saved rather than adding a second login.
  p = await popup()
  await p.click('[aria-label="New login"]')
  await p.waitForSelector('#e-title')
  await p.$eval('#e-title', (e) => (e.value = ''))
  await p.type('#e-title', 'Lost shop')
  const lost = () => asked().filter((a) => a.action === 'addLogin' && a.title === 'Lost shop')
  for (const n of [1, 2]) {
    await p.click('.editor button[type=submit]')
    for (let t = 0; t < 50 && lost().length < n; t++) await sleep(100)
    await p.waitForFunction(() => !document.querySelector('.editor button[type=submit]')?.disabled, { timeout: 5000 }).catch(() => {})
  }
  const [first, again] = lost()
  check(first?.id && again?.id === first.id && !(await p.$eval('.editor button[type=submit]', (b) => b.disabled)), 'a New login that wasn’t sent saves again under the same id')
  await p.close().catch(() => {})
  // The generator's Words, kept for New login's password too.
  p = await popup()
  await p.click('[aria-label="Generate a password"]')
  await p.waitForSelector('.segmented')
  await p.click('.segmented label:nth-child(2)')
  await p.waitForFunction(() => document.querySelector('.generated')?.textContent === 'Correct-Horse-Battery-Staple', { timeout: 5000 }).catch(() => {})
  check((await p.$eval('.generated', (e) => e.textContent)) === 'Correct-Horse-Battery-Staple' && (await p.$('#separator')) && asked().some((a) => a.action === 'generate' && a.type === 'memorable'), 'the generator makes a passphrase through the app')
  await p.close().catch(() => {})
  p = await popup()
  await p.click('[aria-label="New login"]')
  await p.waitForSelector('#e-pass')
  check((await p.$eval('#e-pass', (e) => e.value)) === 'Correct-Horse-Battery-Staple', 'and New login uses the last kind')
  await p.close().catch(() => {})
  // An older app answers neither: no New login, and characters only.
  writeFileSync(oldApp, '')
  p = await popup()
  const plus = await p.$('[aria-label="New login"]')
  await p.click('[aria-label="Generate a password"]')
  await p.waitForSelector('.generated')
  await p.waitForFunction(() => document.querySelector('.generated')?.textContent.length > 0, { timeout: 5000 }).catch(() => {})
  check(!plus && !(await p.$('.segmented')) && (await p.$eval('.generated', (e) => e.textContent)) === 'Generated-pw-1234567890!', 'with an older app: no New login, and the generator makes characters')
  await p.close().catch(() => {})
  rmSync(oldApp)
  p = await popup()
  await p.click('[aria-label="Open Plaintext"]')
  for (let t = 0; t < 50 && !asked().some((a) => a.action === 'open'); t++) await sleep(100)
  check(asked().some((a) => a.action === 'open'), 'Open Plaintext asks the app to open')
  await p.close().catch(() => {})
}

// A sign-up with a generated password is offered for saving as soon as it's filled (the page's own submit may
// never be seen), and again after the submit; the popup's Save has the app save it (#1574).
{
  await site.goto(`${SITE}/signup-user`)
  // A username field opens a new username, with the Identity items' addresses under it; the app keeps the history.
  await site.focus('[name=username]')
  const names = await popup('.generated')
  await names.waitForFunction(() => document.querySelector('.generated')?.textContent === 'correcthorse42' && document.body.textContent.includes('Alice at home'), { timeout: 15000 })
  await names.click('[aria-label="Generator history"]')
  check(await names.waitForFunction(() => document.body.textContent.includes('The Plaintext app keeps the history'), { timeout: 5000 }).then(() => true, () => false), 'the popup says the app keeps the history')
  await names.click('.buttons .primary')
  for (let t = 0; t < 50 && !asked().some((a) => a.action === 'generated'); t++) await sleep(100)
  check((await field('username')) === 'correcthorse42' && asked().some((a) => a.action === 'generated' && a.value === 'correcthorse42' && a.username === true && a.page.startsWith(SITE)), 'a new username fills, and the app is told for its history')
  await names.close().catch(() => {})
  await site.goto(`${SITE}/signup`)
  await site.type('[name=email]', 'new@example.com')
  await site.focus('[name=pw1]')
  let p = await popup('.generated')
  await p.waitForFunction(() => document.querySelector('.generated')?.textContent.length >= 20, { timeout: 15000 })
  const generated = await p.$eval('.generated', (e) => e.textContent)
  await p.click('.buttons .primary')
  for (let t = 0; t < 50 && !asked().some((a) => a.action === 'saveOffer'); t++) await sleep(100)
  await p.close().catch(() => {})
  check(asked().some((a) => a.action === 'generated' && a.value === generated && a.username === false && a.page.startsWith(SITE)), 'and the app is told of a filled password')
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

// Copying a password or a one-time code from the list: the app copies it (this Mac only, hidden from clipboard
// managers), never the page, and works out the code.
// An app from before the native copy can't, so then the page copies.
for (const old of [false, true]) for (const what of ['password', 'code']) {
  if (old) writeFileSync(oldApp, '')
  await site.goto(`${SITE}/login`)
  const opened = asked().length
  const p = await popup()
  // The list draws again after its quiet refresh, which would drop the keyboard's place in it.
  for (let t = 0; t < 100 && asked().slice(opened).filter((a) => a.action === 'list').length < 2; t++) await sleep(100)
  await sleep(300)
  await p.evaluate(() => {
    window.wrote = []
    navigator.clipboard.writeText = async (t) => void window.wrote.push(t)
  })
  await worker.evaluate(() => chrome.alarms.clearAll())
  const n = asked().length
  const button = `[aria-label="${what === 'code' ? 'Copy the one-time code of' : 'Copy password for'} Demo shop"]`
  if (old) {
    // With the keyboard: from the row, Tab to the button.
    await (await p.createCDPSession()).send('Emulation.setFocusEmulationEnabled', { enabled: true })
    await p.focus('.row[aria-label^="Demo shop"]')
    for (let k = what === 'code' ? 3 : 2; k; k--) await p.keyboard.press('Tab')
    await p.keyboard.press('Enter')
  } else {
    // Locators: the list can render again under a plain click (puppeteer 26 scrolls and checks first), detaching it.
    await p.locator('.row[aria-label^="Demo shop"]').hover() // the copy buttons show only then
    await p.locator(button).click()
  }
  const right = (text) => (what === 'code' ? codes().includes(text) : text === 'hunter2-demo')
  for (let t = 0; t < 50 && !(await p.$eval('#status', (e) => e.textContent)); t++) await sleep(100)
  const said = await p.$eval('#status', (e) => e.textContent)
  const wrote = await p.evaluate(() => window.wrote)
  const copies = asked().slice(n).filter((a) => a.action === 'copy' || a.action === 'copied')
  if (old) check(await p.waitForFunction((b) => document.activeElement.matches(b), { timeout: 3000 }, button).then(() => true, () => false), `the keyboard stays on the ${what}'s copy button`)
  const alarms = (await worker.evaluate(() => chrome.alarms.getAll())).map((a) => a.name)
  await p.close().catch(() => {})
  if (!old) check(wrote.length === 0 && copies.length === 1 && right(copies[0].text) && said === 'Copied. Clears in 60 s.' && alarms.includes('clear-clipboard:7'), `copies a ${what} through the app's native copy, never navigator.clipboard (${said}; ${alarms})`)
  else check(wrote.length === 1 && right(wrote[0]) && copies.map((a) => a.action).join() === 'copy,copied' && said === 'Copied. Clears in 90 s.' && alarms.includes('clear-clipboard:0'), `an older app, a ${what}: the page copies, and the app's time clears it (${said}; ${alarms})`)
}
rmSync(oldApp)
// A code that can't be worked out, and an app that won't: the popup says so, and copies nothing.
for (const [answer, want] of [[{ ok: null }, 'That one-time code setting isn’t valid.'], [{ error: { name: 'refused', message: 'Do this in the Plaintext app.' } }, 'Do this in the Plaintext app.']]) {
  const p = await popup()
  await p.evaluate((answer) => {
    window.copies = 0
    const send = chrome.runtime.sendMessage.bind(chrome.runtime)
    chrome.runtime.sendMessage = async (m) => (m.action === 'totp' ? answer : (m.action === 'copy' && window.copies++, send(m)))
  }, answer)
  await p.locator('.row[aria-label^="Demo shop"]').hover()
  await p.locator('[aria-label="Copy the one-time code of Demo shop"]').click()
  for (let t = 0; t < 50 && !(await p.$eval('#status', (e) => e.textContent)); t++) await sleep(100)
  const said = await p.$eval('#status', (e) => e.textContent)
  check(said === want && (await p.evaluate(() => window.copies)) === 0, `no code to copy: says "${said}"`)
  await p.close().catch(() => {})
}
// A row with Fill and all three copy buttons, in every language, with a pointer on it and on a touch screen (where the
// buttons go under the text when it would get too little room): the text keeps room, nothing sticks out, and Fill
// doesn't move when the copy buttons come up.
{
  const tight = []
  for (const lang of ['en', ...readdirSync(join(dist, 'lib/i18n')).map((f) => f.slice(0, -3)).filter((l) => l !== 'en')]) {
    const p = await popup()
    await p.evaluate((l) => localStorage.setItem('plaintext-lang', l), lang)
    // Again if the background was asleep and the popup said to try again.
    for (let i = 0; i < 3; i++) if (await p.reload().then(() => p.waitForSelector('.row', { timeout: 10000 })).then(() => true, () => false)) break
    const at = () => p.evaluate(() => {
      const row = document.querySelector('.row')
      const box = (e) => e.getBoundingClientRect()
      const [r, text, ...b] = [row, row.querySelector('.row-text'), ...row.querySelectorAll('button')].map(box)
      return { text: Math.round(text.width), shown: b.filter((x) => x.width).length, fill: Math.round(b.at(-1).left), out: b.some((x) => x.width && (x.left < r.left || x.right > r.right || x.bottom > r.bottom)) }
    })
    for (const touch of [true, false]) {
      // Whatever this computer has plugged in (a container has no mouse), the styles for a pointer or for touch.
      await p.evaluate((touch) => {
        const rules = (window.hovers ??= [...document.styleSheets].flatMap((s) => [...s.cssRules]).filter((r) => /hover/.test(r.media?.mediaText)).map((r) => [r.media, /none/.test(r.media.mediaText)]))
        for (const [media, none] of rules) media.mediaText = none === touch ? 'all' : 'not all'
      }, touch)
      const idle = await at()
      if (!touch) await p.locator('.row .title').hover()
      let now = await at()
      // The list may draw again meanwhile, and the browser sees the pointer over the new row a moment later.
      for (let i = 0; i < 30 && now.shown !== 4; i++) await sleep(100), (now = await at())
      if (now.shown !== 4 || now.out || now.text < 80 || (!touch && (idle.shown !== 1 || idle.text < 170 || idle.fill !== now.fill))) tight.push(`${lang}${touch ? ' touch' : ''} ${JSON.stringify({ idle, now })}`)
      if (['en', 'de', 'ar', 'uk'].includes(lang)) await p.screenshot({ path: `${shots}/row-${lang}${touch ? '-touch' : ''}.png` })
    }
    await p.evaluate(() => localStorage.removeItem('plaintext-lang'))
    await p.close().catch(() => {})
  }
  check(!tight.length, `the list's rows are readable in every language ${tight.join('; ')}`)
}

// Cards and identities fill through the app as well (#1774): offered on a checkout page, the card never with its PIN.
// In a page tall enough to show the whole form, since only what's in view fills.
{
  const view = site.viewport()
  await site.setViewport({ width: 1200, height: 2400 })
  await site.goto(`${SITE}/checkout`)
  const p = await popup('.row button.primary')
  const offered = await p.$$eval('.row', (rows) => rows.filter((r) => r.querySelector('button.primary')).map((r) => r.querySelector('.title').textContent))
  await p.close().catch(() => {})
  check(offered.includes('Demo Visa') && offered.includes('Alice at home'), `checkout offers the card and the identity through the app (${offered})`)
  const said = [(await popupFill('Alice at home')).said, (await popupFill('Demo Visa')).said]
  const form = await site.evaluate(() => Object.fromEntries([...document.querySelectorAll('input, select')].map((e) => [e.name, e.value])))
  check(form.fn === 'Alice' && form.ln === 'Example' && form.em === 'alice@example.com' && form.street === '1 Main St' && form.town === 'Springfield' && form.zip === '62701' && form.country === 'DE', `identity filled through the app (${said}; ${JSON.stringify(form)})`)
  check(form.cardnumber === '4111111111111111' && form.exp_month === '7' && form.exp_year === '2029' && form.cvc === '123', 'card filled through the app')
  check(form.cardpin === '' && !Object.values(form).includes('9876'), "the card's PIN goes nowhere, not even into the page's PIN field")
  await site.screenshot({ path: `${shots}/03-checkout-filled.png` })
  await site.setViewport(view)
}

// Signing in (#1774), with the Mac app's settings: the picker over a login page, a pick that signs in, the picker
// again the next time, the popup's Fill going on through a sign-in's later steps, the prompt on a
// login page while the app is locked, the picker alone with Sign in automatically off, and nothing at all with both
// settings off or when the app doesn't say.
{
  /** The picker's frame in the site's page, once it lists something, or null. */
  async function picker(timeout = 8000) {
    for (const end = Date.now() + timeout; Date.now() < end; await sleep(200)) {
      const f = (await ownBox((n) => n.attributes?.[n.attributes.indexOf('class') + 1] === 'picker')) && site.frames().find((f) => f.url().includes('/picker.html'))
      if (f && (await f.$('.pick, .empty').catch(() => null))) return sleep(300).then(() => f)
    }
    return null
  }
  const titles = (f) => f.$$eval('.pick .title', (e) => e.map((x) => x.textContent))
  const waitUrl = (re, timeout = 10000) => site.waitForFunction((re) => new RegExp(re).test(location.href), { timeout }, re.source).then(() => true, () => false)
  const got = () => site.$eval('#got', (e) => e.textContent).catch(() => '')
  /** Each tab's sign-in forgotten (else the loop guard takes a new one for the form coming back), and with `all` the
   *  sites' last-used logins too. */
  const forget = (all) =>
    worker.evaluate(async (all) => {
      if (all) await chrome.storage.local.remove(['used', 'quiet', 'google'])
      const s = await chrome.storage.session.get(null)
      await chrome.storage.session.remove(Object.keys(s).filter((k) => /^(filled|picker|idp|out|wait):/.test(k)))
    }, all)
  const ownButton = (text) => ownBox((n) => n.nodeName === 'BUTTON' && n.children?.some((t) => t.nodeValue === text))
  /** The middle of Plaintext's own element that `match` picks in the page (in a closed shadow root, which the DevTools
   *  protocol sees into), or null while it isn't drawn. */
  async function ownBox(match) {
    const c = await site.createCDPSession()
    try {
      const { root } = await c.send('DOM.getDocument', { depth: -1, pierce: true })
      const walk = (n) => (match(n) ? n : [...(n.shadowRoots ?? []), ...(n.children ?? [])].map(walk).find(Boolean))
      const n = walk(root)
      const q = n && (await c.send('DOM.getBoxModel', { backendNodeId: n.backendNodeId }).catch(() => null))?.model?.border
      return q ? { x: (q[0] + q[2]) / 2, y: (q[1] + q[5]) / 2 } : null
    } finally {
      await c.detach().catch(() => {})
    }
  }

  await forget(true)
  settings(true, true)
  const signingIn = asked().length
  await site.goto(`${SITE}/login`)
  let f = await picker()
  check(f && (await titles(f)).join() === 'Demo shop,Second shop', `the picker offers the site's logins (${f && (await titles(f))})`)
  await site.screenshot({ path: `${shots}/04-picker.png` })
  if (f) for (const b of await f.$$('.pick')) if ((await b.$eval('.title', (e) => e.textContent)) === 'Demo shop') await b.click()
  check((await waitUrl(/\/welcome/)) && (await got()) === 'alice@example.com', 'a pick in the picker fills and signs in')
  await forget(false)
  await site.goto(`${SITE}/login`)
  check((await picker()) && site.url().endsWith('/login'), 'Sign in automatically with two logins: the picker asks again')
  // A page that names the account signs in as it opens.
  await forget(false)
  await site.goto(`${SITE}/steps/password?u=alice@example.com`)
  check((await waitUrl(/\/steps\/done/)) && (await got()).startsWith('alice@example.com'), `Sign in automatically: the login the page names (${await got()})`)
  const fills = asked().filter((a) => a.action === 'fill')
  const offers = asked().slice(signingIn).filter((a) => a.action === 'saveOffer')
  // (Its password and code, then before them the pick.)
  check(fills.at(-1)?.quiet === true && fills.at(-2)?.quiet === true && !fills.at(-3)?.quiet && !fills[0]?.quiet && offers.length > 0 && offers.every((a) => a.quiet), `the app hears that a sign-in as the page opened, and the page's submits (${offers.length}), aren't the person using it (its idle lock), and that a pick and the popup's Fill are`)

  // A sign-in in steps from the popup's Fill: username, Next, then the password and code steps by themselves.
  await forget(true)
  await site.goto(`${SITE}/steps/user`)
  await picker()
  const before = asked().filter((a) => a.action === 'fill').length
  await popupFill('Demo shop')
  const done = await waitUrl(/\/steps\/done/, 15000)
  const g = await got()
  check(done && g.startsWith('alice@example.com') && codes().some((c) => g.includes(c)) && asked().filter((a) => a.action === 'fill').length - before >= 3, `the popup's Fill goes on through the password and code steps (${g})`)

  // Locked: the page asks in its corner; Unlock has the app unlock (Touch ID), and the picker then asks which login.
  await forget(false)
  writeFileSync(lockedApp, '')
  await site.goto(`${SITE}/login`)
  let unlock = null
  for (let t = 0; t < 40 && !unlock; t++) unlock = await sleep(200).then(() => ownButton('Unlock'))
  check(unlock && !(await picker(1000)) && site.url().endsWith('/login'), 'locked: the page asks to sign in with Plaintext, and nothing opens or signs in by itself')
  await site.screenshot({ path: `${shots}/05-locked-prompt.png` })
  if (unlock) await site.mouse.click(unlock.x, unlock.y)
  f = await picker()
  check(f && (await titles(f)).length === 2 && !existsSync(lockedApp), `Unlock in the prompt: the app unlocks, then the picker asks which login (${f && (await titles(f))})`)
  rmSync(lockedApp, { force: true })

  // The picker on and Sign in automatically off: the picker asks, though a login was used there last.
  await forget(false)
  settings(false, true)
  await site.goto(`${SITE}/login`)
  check((await picker()) && site.url().endsWith('/login'), 'Sign in automatically off: the picker asks, and nothing signs in by itself')
  // Never on this site: the app keeps it, with its settings, and says so with them.
  await forget(false)
  await site.goto(`${SITE}/login`)
  f = await picker()
  await (await f.$('#never button')).click()
  await f.evaluate(() => document.querySelector('.never .primary').click())
  await sleep(700)
  check(JSON.parse(readFileSync(autofill, 'utf8')).never?.join() === 'localhost', 'never on this site: the app keeps it')
  await site.goto(`${SITE}/login`)
  check(!(await picker(2500)), 'and no list there')
  settings(false, true)
  await site.goto(`${SITE}/login`)
  check(await picker(), 'Show again in the app: the list is back')
  // The app not answering for its settings: both off, rather than on.
  await forget(false)
  writeFileSync(autofill, 'fail')
  await site.goto(`${SITE}/login`)
  await sleep(2500)
  check(!(await picker(500)) && site.url().endsWith('/login'), "the app's settings unanswered: no picker and no sign-in")
  // A reply with no answer in it, or an empty one, counts as none: both off too.
  for (const reply of ['absent', 'null']) {
    await forget(false)
    writeFileSync(autofill, reply)
    await site.goto(`${SITE}/login`)
    await sleep(2500)
    check(!(await picker(500)) && site.url().endsWith('/login'), `the app's settings answered ${reply}: no picker and no sign-in`)
  }

  // Both settings off in the app: nothing on the page.
  await forget(false)
  settings(false, false)
  await site.goto(`${SITE}/login`)
  await sleep(2500)
  check(!(await picker(500)) && site.url().endsWith('/login') && (await field('password')) === '', 'both settings off: no picker and no sign-in')
}

await browser.close()
console.log(failures ? `[safari] ${failures} FAILED` : '[safari] all passed')
process.exit(failures ? 1 : 0)

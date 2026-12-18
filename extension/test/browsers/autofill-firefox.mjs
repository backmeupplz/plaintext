// autofill.mjs's sign-ins in Firefox, through geckodriver with --allow-system-access (Firefox keeps extension pages
// away from WebDriver otherwise, and its WebDriver BiDi can't open them): the picker and a pick, Sign in
// automatically and its loop guard, a sign-in in steps from one pick, a Google-style code step by itself and from the
// popup's Fill, two accounts' logins (the picker, the keyboard, then the last used), and "Sign in with Google".
//   node autofill-firefox.mjs <xpi> <server> <secret key> <password> <shots dir>
// FIREFOX_PATH: a Firefox binary; BOB_SK: bob's Secret Key; DARK=1 for dark screenshots.
import { Builder, By, Key } from 'selenium-webdriver'
import firefox from 'selenium-webdriver/firefox.js'
import { mkdirSync, writeFileSync } from 'node:fs'
import { codes } from './totp.mjs'

const [xpi, server, secretKey, password, shots] = process.argv.slice(2)
mkdirSync(shots, { recursive: true })
const UUID = 'b7d3f0a2-1c4e-4f5a-9b8c-0d1e2f3a4b5c'
const SITE = 'http://localhost:8090'
const OTHER = 'http://127.0.0.1:8091'
const theme = process.env.DARK ? 'dark' : 'light'
const opts = new firefox.Options()
opts.setBinary(process.env.FIREFOX_PATH)
if (!process.env.HEADFUL) opts.addArguments('-headless')
opts.setPreference('extensions.webextensions.uuids', JSON.stringify({ 'plaintext@getplaintext.org': UUID }))
opts.setPreference('ui.systemUsesDarkTheme', theme === 'dark' ? 1 : 0)
opts.setPreference('layout.css.prefers-color-scheme.content-override', theme === 'dark' ? 0 : 1)
opts.windowSize({ width: 1000, height: 800 })
const d = await new Builder().forBrowser('firefox').setFirefoxOptions(opts).setFirefoxService(new firefox.ServiceBuilder().addArguments('--allow-system-access')).build()
await d.installAddon(xpi, true)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
let failures = 0
const check = (ok, what) => (ok ? console.log('[firefox]', 'ok  ', what) : (failures++, console.log('[firefox]', 'FAIL', what)))
const codeOk = (text) => codes().some((c) => String(text).includes(c))

let setupHandle
await d.wait(async () => {
  for (const h of await d.getAllWindowHandles()) {
    await d.switchTo().window(h)
    if ((await d.getCurrentUrl()).endsWith('/setup.html')) return (setupHandle = h)
  }
  return false
}, 15000)
/** Run `fn` in the settings page (an extension page, with the background's storage). */
async function ext(fn, ...args) {
  await d.switchTo().window(setupHandle)
  return d.executeAsyncScript(`const done = arguments[arguments.length - 1]; (${fn})(...Array.from(arguments).slice(0, -1)).then(done, (e) => done('ERR ' + e))`, ...args)
}
const ask = (msg) => ext((msg) => browser.runtime.sendMessage(msg), msg)
const prefs = (v) => ext((v) => browser.storage.local.set({ autofill: { ...v, v: 2 } }), v)
/** Every tab's sign-in forgotten: a new one in the same tab within 2 minutes would otherwise be taken for the page
 *  coming back to its form (the loop guard). */
const fresh = () =>
  ext(async () => {
    const s = await browser.storage.session.get(null)
    await browser.storage.session.remove(Object.keys(s).filter((k) => /^(filled|picker|idp|out):/.test(k)))
  })
/** That, and the sites' last-used logins, Not now and Google. */
const forget = async () => {
  await ext(() => browser.storage.local.remove(['used', 'quiet', 'google']))
  await fresh()
}

const r = await ask({ action: 'add', server, secretKey, password })
check(r?.ok?.username === 'alice', `alice signs in (${JSON.stringify(r?.error ?? r?.ok?.username)})`)

await d.switchTo().newWindow('window')
const siteHandle = await d.getWindowHandle()
async function go(url) {
  await d.switchTo().window(siteHandle)
  await d.get(url)
}
const shot = async (name) => {
  await d.switchTo().window(siteHandle)
  await d.switchTo().defaultContent()
  writeFileSync(`${shots}/${name}-${theme}.png`, await d.takeScreenshot(), 'base64')
}
// WebDriver can't enter a frame in a closed shadow root, so the picker is checked through what the background
// offered the tab (`picker:<tabId>`, which the content script shows at once; the screenshots show it), and its rows
// are clicked where the card draws them: offered as the page loads, its frame sits in the page's top right corner (4px
// down, 2px in, 364px wide), the first row's middle 88px down and 114px in, 54px apart.
async function picker(timeout = 8000) {
  for (const end = Date.now() + timeout; Date.now() < end; await sleep(250)) {
    const offered = await ext(async () => {
      const [t] = await browser.tabs.query({ url: ['http://localhost/*', 'http://127.0.0.1/*'] })
      return Boolean((await browser.storage.session.get(`picker:${t.id}`))[`picker:${t.id}`])
    })
    if (offered === true) {
      await d.switchTo().window(siteHandle)
      await sleep(800)
      return true
    }
  }
  await d.switchTo().window(siteHandle)
  return false
}
/** Click row `n` of the picker offered on the page (`css`: the field it's for, which no longer places it). */
async function pickRow(n, css) {
  await d.switchTo().window(siteHandle)
  const w = await d.executeScript(`return document.querySelector(${JSON.stringify(css)}) && innerWidth`)
  await d.actions().move({ x: Math.round(w - 366 + 114), y: Math.round(4 + 84 + 54 * n), origin: 'viewport' }).click().perform()
}
async function waitUrl(re, timeout = 10000) {
  await d.switchTo().window(siteHandle)
  await d.switchTo().defaultContent()
  for (const end = Date.now() + timeout; Date.now() < end; await sleep(200)) {
    if (re.test(await d.getCurrentUrl().catch(() => ''))) return true
  }
  return false
}
const got = () => d.findElement(By.css('#got')).getText().catch(() => '')

// One login: the picker and a pick, then Sign in automatically.
await prefs({ auto: false, picker: true })
await go(`${SITE}/login`)
check(await picker(), 'the picker offers the site\'s login')
await shot('02-picker-one')
await pickRow(0, '[name=email]')
check((await waitUrl(/\/welcome/)) && (await got()) === 'alice@example.com', 'a pick fills and signs in')
// The same tab, moments later: the loop guard takes it for the form coming back, so the picker asks.
await prefs({ auto: true, picker: true })
await go(`${SITE}/login`)
check((await picker()) && (await d.getCurrentUrl()).endsWith('/login'), 'the same step again within 2 minutes: no sign-in by itself, the picker asks')
await fresh()
await go(`${SITE}/login`)
check((await waitUrl(/\/welcome/)) && (await got()) === 'alice@example.com', 'Sign in automatically: one login, signed in as the page opens')
// Signing out: nothing signs in by itself on the site in this tab for a while.
await fresh()
await d.switchTo().window(siteHandle)
await d.findElement(By.css('#out')).click()
await waitUrl(/\/login/)
check((await picker()) && (await d.getCurrentUrl()).endsWith('/login'), 'after Sign out: no sign-in by itself, the picker asks')

// The loop guard.
await forget()
await go(`${SITE}/steps/password?u=alice@example.com&fail=1`)
await sleep(4000)
const tries = await d.executeScript('return Number(sessionStorage.tries ?? 0)')
check(tries === 1 && (await picker(4000)), `the loop guard: submitted once (${tries}), then the picker asks`)
await d.switchTo().defaultContent()
await d.executeScript('sessionStorage.clear()')

// Steps from one pick.
await forget()
await prefs({ auto: false, picker: true })
await go(`${SITE}/steps/user`)
check(await picker(), 'the picker on a username-first page')
await pickRow(0, '#u')
check((await waitUrl(/\/steps\/done/, 15000)) && codeOk(await got()), `one pick: username, password, code (${await got()})`)

// A code step on its own, by itself and from the popup.
await forget()
await prefs({ auto: true, picker: true })
await go(`${SITE}/steps/code?u=alice@example.com`)
check((await waitUrl(/\/steps\/done/)) && codeOk(await got()), `Google-style code step: the named login's code, and Next (${await got()})`)
await forget()
await prefs({ auto: false, picker: false })
await go(`${SITE}/steps/code?u=alice@example.com`)
// Sign in automatically on only now, so the page didn't sign in as it loaded: the popup's Fill then signs in too.
await sleep(1000)
await prefs({ auto: true, picker: false })
await ext(async () => {
  const [t] = await browser.tabs.query({ url: ['http://localhost/*'] })
  await browser.windows.create({ url: `popup.html?tab=${t.id}`, type: 'popup', width: 360, height: 600, focused: false })
})
let popupHandle
await d.wait(async () => {
  for (const h of await d.getAllWindowHandles()) {
    await d.switchTo().window(h)
    if ((await d.getCurrentUrl()).includes('/popup.html')) return (popupHandle = h)
  }
  return false
}, 10000)
await d.wait(async () => (await d.findElements(By.css('.row'))).length > 0, 15000)
await d.executeScript(`[...document.querySelectorAll('.row')].find((r) => r.querySelector('.title').textContent === 'Demo shop')?.querySelector('button.primary')?.click()`)
await sleep(1500)
// (The popup closes itself after a fill.)
if ((await d.getAllWindowHandles()).includes(popupHandle)) await d.switchTo().window(popupHandle).then(() => d.close()).catch(() => {})
await d.switchTo().window(siteHandle)
check((await waitUrl(/\/steps\/done/)) && codeOk(await got()), `the popup's Fill on the code step fills the code and presses Next (${await got()})`)

// Two accounts' logins for the site.
if (process.env.BOB_SK) {
  const b = await ask({ action: 'add', server, secretKey: process.env.BOB_SK, password: "bob's own password" })
  check(b?.ok?.username === 'bob', 'bob signs in too')
  await forget()
  await prefs({ auto: true, picker: true })
  await go(`${SITE}/login`)
  check((await picker()) && (await d.getCurrentUrl()).endsWith('/login'), 'two logins: no sign-in by itself, the picker asks')
  await shot('04-picker-two')
  await d.switchTo().defaultContent()
  await d.findElement(By.css('[name=email]')).click()
  await d.actions().sendKeys(Key.ARROW_DOWN).perform()
  await sleep(300)
  await d.actions().sendKeys(Key.ARROW_DOWN).perform()
  await sleep(200)
  await shot('05-picker-keyboard')
  await d.actions().sendKeys(Key.ENTER).perform()
  check((await waitUrl(/\/welcome/)) && (await got()) === 'bob@example.com', `keyboard pick of the second login (${await got()})`)
  await fresh()
  await go(`${SITE}/login`)
  check((await waitUrl(/\/welcome/)) && (await got()) === 'bob@example.com', 'then the last used signs in by itself')
}

// Sign in with Google, on another site.
await forget()
await prefs({ auto: false, picker: true })
await go(`${OTHER}/gsite`)
check(!(await picker(2000)), 'no picker for a Google button never used here')
await d.findElement(By.css('#g')).click()
await sleep(1000)
await d.findElement(By.css('[data-identifier="alice@example.com"]')).click()
await sleep(1000)
check(await picker(), 'the picker on the Google-style password step')
await pickRow(0, '#p')
check((await waitUrl(/127\.0\.0\.1:8091\/steps\/done/, 15000)) && codeOk(await got()), `through Google's steps from a pick (${await got()})`)
await fresh()
await go(`${OTHER}/gsite`)
check(await picker(), 'next time: the picker offers Continue with Google')
await shot('06-picker-google')
await pickRow(0, '#g')
check((await waitUrl(/127\.0\.0\.1:8091\/steps\/done/, 20000)) && codeOk(await got()), `Continue with Google, all the way (${(await got()) || (await d.getCurrentUrl())})`)

console.log('[firefox]', failures ? `${failures} failed` : 'all passed')
await d.quit()
process.exit(failures ? 1 : 0)

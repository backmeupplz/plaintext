// The extension's full view in Firefox (its background an event page, not a service worker), through
// geckodriver as firefox.mjs drives it: signing up there, then the session it shares with the popup and filling.
// full.mjs does every screen in Chrome.
//   node full-firefox.mjs <xpi> <server> <test site> <shots dir>
// FIREFOX_PATH: a Firefox binary.
import { Builder, By, until } from 'selenium-webdriver'
import firefox from 'selenium-webdriver/firefox.js'
import { mkdirSync, writeFileSync } from 'node:fs'

const [xpi, server, SITE, shots] = process.argv.slice(2)
mkdirSync(shots, { recursive: true })
const PASSWORD = 'correct horse battery staple'
const UUID = 'b7d3f0a2-1c4e-4f5a-9b8c-0d1e2f3a4b5c'
const opts = new firefox.Options()
opts.setBinary(process.env.FIREFOX_PATH)
if (!process.env.HEADFUL) opts.addArguments('-headless')
opts.setPreference('extensions.webextensions.uuids', JSON.stringify({ 'plaintext@getplaintext.org': UUID }))
opts.windowSize({ width: 1280, height: 820 })
const d = await new Builder().forBrowser('firefox').setFirefoxOptions(opts).setFirefoxService(new firefox.ServiceBuilder().addArguments('--allow-system-access')).build()
await d.installAddon(xpi, true)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
let failures = 0
const check = (ok, what) => (ok ? console.log('[firefox-full] ok  ', what) : (failures++, console.log('[firefox-full] FAIL', what)))
const shot = async (name) => writeFileSync(`${shots}/${name}.png`, await d.takeScreenshot(), 'base64')
const js = (fn, ...args) => d.executeScript(`return (${fn})(...arguments)`, ...args)
const jsAsync = (fn, ...args) => d.executeAsyncScript(`const done = arguments[arguments.length - 1]; (${fn})(...Array.from(arguments).slice(0, -1)).then(done, (e) => done('ERR ' + e))`, ...args)
const text = (t) => `normalize-space()=${JSON.stringify(t)}`
const button = (t) => d.wait(until.elementLocated(By.xpath(`//button[${text(t)} or @aria-label=${JSON.stringify(t)}]`)), 20000)
const heading = (t) => d.wait(until.elementLocated(By.xpath(`//*[self::h1 or self::h2][${text(t)}]`)), 20000)
/** The input a label names, as people find it. */
async function field(label) {
  const l = await d.wait(until.elementLocated(By.xpath(`//label[${text(label)}]`)), 20000)
  return d.findElement(By.id(await l.getAttribute('for')))
}
const type = async (label, value) => {
  const f = await field(label)
  await f.clear()
  await f.sendKeys(value)
}
const row = (t) => d.wait(until.elementLocated(By.xpath(`//*[contains(@class,'row')][.//*[${text(t)}]]`)), 20000)

try {
  // The settings tab the extension opens on install: from there, the extension's own pages can be opened.
  let setup
  await d.wait(async () => {
    for (const h of await d.getAllWindowHandles()) {
      await d.switchTo().window(h)
      if ((await d.getCurrentUrl()).endsWith('/setup.html')) return (setup = h)
    }
    return false
  }, 15000)
  const openFromSetup = async (url) => {
    const before = await d.getAllWindowHandles()
    await d.switchTo().window(setup)
    await jsAsync(async (url) => {
      const [t] = await chrome.tabs.query({ url: ['http://localhost/*', 'http://127.0.0.1/*'] })
      await chrome.windows.create({ url: url.replace('TAB', t?.id), width: url.startsWith('popup') ? 360 : 1280, height: url.startsWith('popup') ? 620 : 820 })
    }, url)
    let h
    await d.wait(async () => (h = (await d.getAllWindowHandles()).find((x) => !before.includes(x))), 10000)
    await d.switchTo().window(h)
    await d.wait(until.elementLocated(By.css('main > *')), 15000)
    return h
  }
  await d.switchTo().newWindow('window')
  const siteWin = await d.getWindowHandle()
  await d.get(`${SITE}/login`)
  const popup = async () => {
    const h = await openFromSetup('popup.html?tab=TAB')
    await sleep(500)
    return h
  }

  // ---------- Signing up in the full view ----------
  const app = await openFromSetup('app.html')
  await heading('Welcome to Plaintext')
  await (await button('Create account')).click()
  await d.findElement(By.xpath(`//label[contains(@class,'choice')][.//strong[${text('My own server')}]]`)).click()
  await type('Server address', server)
  await (await button('Continue')).click()
  await heading('Create your account')
  await type('Username', 'alice')
  await type('Password', PASSWORD)
  await (await button('Create account')).click()
  await heading('Save your Emergency Kit')
  check(/^A1-/.test(await d.findElement(By.css('.secret-key')).getText()), 'signing up in the full view shows the Emergency Kit')
  await js(() => (window.print = () => {}))
  await (await button('Print or save as PDF')).click()
  await (await button('I’ve saved it')).click()
  await d.wait(until.elementLocated(By.css('.row')), 20000)
  await shot('01-full-view')
  check(true, 'the full view opens the new account')

  // ---------- The popup shares its session; add and edit there ----------
  let p = await popup()
  await d.wait(until.elementLocated(By.css('.row')), 15000)
  check(!(await d.findElements(By.css('#pw'))).length, 'the popup is unlocked by the full view’s sign-up')
  await (await button('New login')).click()
  await d.wait(until.elementLocated(By.css('#e-title')), 10000)
  check((await d.findElement(By.css('#e-url')).getAttribute('value')) === new URL(SITE).origin, 'a new login starts with the page’s address')
  await d.findElement(By.css('#e-title')).clear()
  await d.findElement(By.css('#e-title')).sendKeys('Demo site')
  await d.findElement(By.css('#e-user')).sendKeys('alice@example.com')
  await d.findElement(By.css('#e-pass')).clear()
  await d.findElement(By.css('#e-pass')).sendKeys('site-pass-1')
  await shot('02-popup-new-login')
  await (await button('Save')).click()
  await (await row('Demo site')).findElement(By.css('.row-text')).click()
  await (await button('Edit')).click()
  await d.wait(until.elementLocated(By.css('#e-pass')), 10000)
  await d.findElement(By.css('#e-pass')).clear()
  await d.findElement(By.css('#e-pass')).sendKeys('site-pass-2')
  await (await button('Save')).click()
  await row('Demo site')
  check(true, 'the popup adds a login and edits it')
  await d.close()

  // The full view has both, and reloading it doesn't lock.
  await d.switchTo().window(app)
  await js(() => location.reload())
  await sleep(1000)
  await row('Demo site')
  check(!(await d.findElements(By.xpath(`//h1[${text('Unlock Plaintext')}]`))).length, 'the full view has the popup’s login, and reloading it doesn’t lock')

  // ---------- Fill ----------
  p = await popup()
  await (await row('Demo site')).findElement(By.css('button.primary')).click()
  await sleep(1200)
  await d.switchTo().window(siteWin)
  const filled = await js(() => [document.querySelector('[name=email]').value, document.querySelector('[name=password]').value])
  check(filled[0] === 'alice@example.com' && filled[1] === 'site-pass-2', `the popup fills the login made and edited there (${filled})`)
  for (const h of await d.getAllWindowHandles()) if (h === p) await d.switchTo().window(h).then(() => d.close())

  // ---------- Locking anywhere locks everywhere ----------
  p = await popup()
  await (await button('Lock')).click()
  await d.wait(until.elementLocated(By.css('#pw')), 10000)
  await d.close()
  await d.switchTo().window(app)
  await heading('Unlock Plaintext')
  check(true, 'locking in the popup locks the full view at once')
  await type('Password', PASSWORD)
  await (await button('Unlock')).click()
  await row('Demo site')
  p = await popup()
  await d.wait(until.elementLocated(By.css('.row')), 15000)
  check(!(await d.findElements(By.css('#pw'))).length, 'unlocking in the full view unlocks the popup')
  await d.close()
  await d.switchTo().window(app)
  await (await button('Lock')).click()
  await heading('Unlock Plaintext')
  p = await popup()
  check((await d.findElements(By.css('#pw'))).length === 1, 'locking in the full view locks the popup')
  await d.findElement(By.css('#pw')).sendKeys(PASSWORD)
  await (await button('Unlock')).click()
  await d.wait(until.elementLocated(By.css('.row')), 15000)
  await d.close()
  await d.switchTo().window(app)
  await row('Demo site')
  check(true, 'unlocking in the popup opens the full view at once')
  await shot('03-full-view-unlocked-by-popup')
} catch (e) {
  failures++
  console.log('[firefox-full] FAIL', e.stack ?? e)
  await shot('zz-failed').catch(() => {})
}
await d.quit()
console.log(`[firefox-full] ${failures ? `${failures} failed` : 'all passed'}`)
process.exit(failures ? 1 : 0)

// autofill.mjs's sign-ins in Firefox, through geckodriver with --allow-system-access (Firefox keeps extension pages
// away from WebDriver otherwise, and its WebDriver BiDi can't open them): the picker and a pick, Sign in
// automatically and its loop guard, a sign-in in steps from one pick, a Google-style code step by itself and from the
// popup's Fill, two accounts' logins (the picker, the keyboard, then the picker again), and "Sign in with Google".
//   node autofill-firefox.mjs <xpi> <server> <secret key> <password> <shots dir>
// FIREFOX_PATH: a Firefox binary; BOB_SK: bob's Secret Key; DARK=1 for dark screenshots.
import { Builder, By, Key } from 'selenium-webdriver'
import firefox from 'selenium-webdriver/firefox.js'
import { mkdirSync, writeFileSync } from 'node:fs'
import { providers } from './providers.mjs'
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
// The payment providers' stand-ins (providers.mjs).
opts.setPreference('network.proxy.type', 1)
opts.setPreference('network.proxy.ssl', '127.0.0.1')
opts.setPreference('network.proxy.ssl_port', await providers())
opts.setAcceptInsecureCerts(true)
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
/** That, and the sites' last-used logins, Not now, never here and Google. */
const forget = async () => {
  await ext(() => browser.storage.local.remove(['used', 'quiet', 'never', 'google']))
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
      const [t] = await browser.tabs.query({ url: ['http://localhost/*', 'http://127.0.0.1/*', 'https://*/*'] })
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
/** A pick that signs in: with Sign in automatically on, off till then so that the page waits for it. */
async function signIn(n, css) {
  await prefs({ auto: true, picker: true })
  return pickRow(n, css)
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
// Sign in automatically off: a pick fills, and the person presses the page's button.
await pickRow(0, '[name=email]')
await sleep(1500)
const filledIn = await d.executeScript(`return [...document.querySelectorAll('input')].map((e) => e.value).join()`)
check((await d.getCurrentUrl()).endsWith('/login') && filledIn === 'alice@example.com,hunter2-demo', `Sign in automatically off: a pick only fills (${filledIn})`)
await forget()
await go(`${SITE}/login`)
await picker()
await signIn(0, '[name=email]')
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
await signIn(0, '#u')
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
  check((await picker()) && (await d.getCurrentUrl()).endsWith('/login'), 'then the picker asks again')
  await d.switchTo().defaultContent()
}

// A card, in the page's own card field: nothing by itself, the list under the field on a click, and since Firefox can't
// tell the list whether it's covered, the browser's own dialog before anything fills.
await forget()
await prefs({ auto: true, picker: true })
await go(`${SITE}/card-only`)
await d.executeScript(`document.querySelector('[name=cardnumber]').focus()`)
check(!(await picker(2000)), 'cards: nothing opens by itself')
const cardList = async () => {
  await go(`${SITE}/card-only`)
  await fresh()
  await d.switchTo().window(siteHandle)
  await d.findElement(By.css('[name=cardnumber]')).click()
  return picker()
}
const cardForm = () => d.executeScript(`return Object.fromEntries([...document.querySelectorAll('input, select')].map((e) => [e.name, e.value]))`)
/** Answer the browser's dialog, after picking the first row with the mouse or the keyboard: what it asked. */
const pickCard = async (yes, keys) => {
  if (keys) await d.actions().sendKeys(Key.ARROW_DOWN).pause(300).sendKeys(Key.ENTER).perform()
  else {
    const r = await d.executeScript(`return document.querySelector('[name=cardnumber]').getBoundingClientRect().toJSON()`)
    await d.actions().move({ x: Math.round(r.left + 100), y: Math.round(r.bottom + 76), origin: 'viewport' }).click().perform()
  }
  const a = await d.wait(async () => d.switchTo().alert().then((a) => a, () => false), 5000).catch(() => null)
  const said = await a?.getText()
  await (yes ? a?.accept() : a?.dismiss())
  await sleep(800)
  return said
}
check(await cardList(), 'a click into a card field offers the cards')
await shot('11-picker-card')
let said = await pickCard(false)
check(/Demo Visa, Visa •••• 1111/.test(said) && Object.values(await cardForm()).every((x) => !x), `the browser asks, and a no fills nothing (${said})`)
for (const keys of [false, true]) {
  await cardList()
  said = await pickCard(true, keys)
  const v = await cardForm()
  check(said && v.cardnumber === '4111111111111111' && v.exp_month === '7' && v.exp_year === '2029' && v.cvc === '123' && v.cardpin === '', `a yes fills the card, never its PIN, by the ${keys ? 'keyboard' : 'mouse'} (${JSON.stringify(v)})`)
}

// In payment providers' frames: a click offers the cards, the browser asks, and a yes fills that form's frames and the
// page's own name on the card, nothing else of the card in the page.
const inFrames = async () => {
  const out = {}
  for (const f of await d.findElements(By.css('iframe'))) {
    const host = new URL(await f.getAttribute('src')).host
    await d.switchTo().frame(f)
    Object.assign((out[host] ??= {}), await cardForm())
    await d.switchTo().defaultContent()
  }
  return out
}
for (const keys of [false, true]) {
  await go(`${SITE}/pay-split`)
  await fresh()
  await d.switchTo().window(siteHandle)
  await sleep(1000)
  const at = await d.executeScript(`return document.querySelector('#number').getBoundingClientRect().toJSON()`)
  // (WebDriver's pointer reaches another process's frame only from within it.)
  await d.switchTo().frame(await d.findElement(By.css('#number')))
  await d.findElement(By.css('input')).click()
  await d.switchTo().defaultContent()
  check(await picker(), "a click into a provider's frame offers the cards")
  await sleep(500)
  if (!keys) await shot('12-picker-frame')
  if (keys) {
    await d.switchTo().frame(await d.findElement(By.css('#number')))
    await d.actions().sendKeys(Key.ARROW_DOWN).pause(500).sendKeys(Key.ENTER).perform()
  } else await d.actions().move({ x: Math.round(at.left + 100), y: Math.round(at.top + 40 + 76), origin: 'viewport' }).click().perform()
  const a = await d.wait(async () => d.switchTo().alert().then((a) => a, () => false), 5000).catch(() => null)
  said = await a?.getText()
  await a?.accept()
  await d.switchTo().defaultContent()
  await sleep(1500)
  const mine = await cardForm()
  const v = await inFrames()
  const got = v['checkoutshopper-live.adyen.com']
  check(/Demo Visa/.test(said) && got.number === '4111111111111111' && got.expiry === '07 / 29' && got.cvc === '123', `a yes fills the provider's frames, by the ${keys ? 'keyboard' : 'mouse'} (${JSON.stringify([said, got])})`)
  check(mine.holder === 'Alice Example' && !mine.cvv && !mine.cardnumber && !v['js.stripe.com'].number && !v['ads.example'].number, `and only them and the page's name on the card (${JSON.stringify([mine, v])})`)
}

// A provider's address form in a frame of its own (Stripe's): the cards from there too, and one yes fills both frames,
// with the boxes that show only once the street is in.
await go(`${SITE}/pay-address`)
await fresh()
await d.switchTo().window(siteHandle)
await sleep(1000)
const top = await d.executeScript(`return document.querySelector('#address').getBoundingClientRect().toJSON()`)
await d.switchTo().frame(await d.findElement(By.css('#address')))
const street = await d.executeScript(`return document.querySelector('[name=line1]').getBoundingClientRect().toJSON()`)
await d.findElement(By.css('[name=line1]')).click()
await d.switchTo().defaultContent()
check(await picker(), "a provider's address form offers the cards")
await sleep(500)
await d.actions().move({ x: Math.round(top.left + 100), y: Math.round(top.top + street.bottom + 76), origin: 'viewport' }).click().perform()
const sure = await d.wait(async () => d.switchTo().alert().then((a) => a, () => false), 5000).catch(() => null)
await sure?.accept()
await d.switchTo().defaultContent()
await sleep(4000)
const both = (await inFrames())['js.stripe.com']
check(sure && [both.country, both.line1, both.city, both.postal, both.number].join('|') === 'DE|1 Main St|Springfield|62701|4111111111111111', `and a yes, asked once, fills both, and what shows after the street (${JSON.stringify(both)})`)

// A provider's frames within another frame, as Proton's are.
await go('https://account.proton.me/pay')
await fresh()
await d.switchTo().window(siteHandle)
await sleep(1000)
const form = await d.executeScript(`return document.querySelector('#form').getBoundingClientRect().toJSON()`)
const within = async (name, then) => {
  await d.switchTo().frame(await d.findElement(By.css('#form')))
  await d.switchTo().frame(await d.findElement(By.css(`#${name}`)))
  const r = await then()
  await d.switchTo().defaultContent()
  return r
}
await within('number', () => d.findElement(By.css('input')).click())
check(await picker(), 'frames within a frame: a click offers the cards')
await sleep(500)
await shot('13-picker-within')
await d.actions().move({ x: Math.round(form.left + 108), y: Math.round(form.top + 48 + 76), origin: 'viewport' }).click().perform()
const asks = await d.wait(async () => d.switchTo().alert().then((a) => a, () => false), 5000).catch(() => null)
await asks?.accept()
await d.switchTo().defaultContent()
await sleep(1500)
const filled = Object.assign({}, ...[await within('number', cardForm), await within('expiry', cardForm), await within('cvc', cardForm)])
check(asks && filled.number === '4111111111111111' && filled.expiry === '07 / 29' && filled.cvc === '123' && (await cardForm()).holder === 'Alice Example', `and a yes fills them all (${JSON.stringify(filled)})`)
await go('https://shop.example/pay')
await fresh()
await d.switchTo().window(siteHandle)
await sleep(1000)
await within('number', () => d.findElement(By.css('input')).click())
check(!(await picker(2000)), "and none in another site's frame")

// A login in a frame of the page's own: the list, over the page, whose pick signs in there. Not in a frame of the page's
// own inside another site's.
await forget()
await prefs({ auto: false, picker: true })
await go(`${SITE}/framed-short`)
check(await picker(), "a login in a frame of the page's own offers the list")
await shot('13-framed')
await signIn(0, '#in')
await sleep(2000)
await d.switchTo().frame(await d.findElement(By.css('#in')))
check((await got()) === 'alice@example.com', `a pick signs in there (${await got()})`)
await forget()
await go(`${SITE}/framed-through`)
check(!(await picker(2500)), "not in one inside another site's frame")

// Never on this site, from the crossed-out eye, and Show again in the settings.
await prefs({ auto: false, picker: true })
await go(`${SITE}/login`)
await picker()
await shot('14-list')
const press = async (right, y) => {
  await d.switchTo().window(siteHandle)
  const w = await d.executeScript('return innerWidth')
  await d.actions().move({ x: w - right, y, origin: 'viewport' }).click().perform()
  await sleep(600)
}
await press(73, 37)
await shot('14-never')
await press(94, 142)
check((await ext(async () => Object.keys((await browser.storage.local.get('never')).never ?? {}).join())) === 'localhost', 'never on this site: kept')
await go(`${SITE}/login`)
check(!(await picker(2500)), 'and no list there')
await d.switchTo().window(setupHandle)
await d.findElement(By.css('#never-sites button')).click()
await sleep(500)
await go(`${SITE}/login`)
check(await picker(), 'Show again in the settings: the list is back')
await forget()

// Passkeys, in frames too: Plaintext answers one in another site's page only where that page lets it, and names both.
// (Firefox doesn't tell a frame whether it may ask, so passkeys-relay.js finds out.)
await ext(async () => browser.storage.local.set({ settings: { ...(await browser.storage.local.get('settings')).settings, passkeys: true } }))
await sleep(1000)
/** A passkey call where the driver is, its outcome left in `window.out`. */
const call = (op) =>
  d.executeScript(
    (op) => {
      window.out = null
      const b = new Uint8Array(16)
      const publicKey = op === 'get' ? { challenge: b } : { challenge: b, rp: { name: 'Test' }, user: { id: b, name: 'fox@example.com', displayName: 'fox' }, pubKeyCredParams: [{ type: 'public-key', alg: -7 }], authenticatorSelection: { residentKey: 'required' } }
      const stop = new AbortController()
      setTimeout(() => stop.abort(), 15000)
      navigator.credentials[op]({ publicKey, signal: stop.signal }).then((c) => (window.out = new TextDecoder().decode(c.response.clientDataJSON)), (e) => (window.out = e.name))
    },
    op,
  )
/** What Plaintext's prompt says, once its main button is pressed; null without one. */
async function prompted() {
  for (let i = 0; i < 25; i++, await sleep(200)) {
    for (const h of await d.getAllWindowHandles()) {
      await d.switchTo().window(h).catch(() => {})
      if (!(await d.getCurrentUrl().catch(() => '')).includes('popup.html?passkey=')) continue
      await sleep(1500)
      const says = await d.findElement(By.css('main form')).getText()
      writeFileSync(`${shots}/15-passkey-${theme}.png`, await d.takeScreenshot(), 'base64')
      await d.findElement(By.css('main form button.primary')).click()
      await sleep(1500)
      return says
    }
  }
  return null
}
const inFrame = async (path) => {
  await go(`http://other.localhost:8091${path}`)
  await sleep(1000)
  await d.switchTo().frame(await d.findElement(By.css('iframe')))
  await d.findElement(By.css('h1')).click()
}
await go(`${SITE}/login`)
await d.findElement(By.css('h1')).click()
await call('create')
let says = await prompted()
await d.switchTo().window(siteHandle)
let out = await d.executeScript('return window.out')
check(/Save a passkey/.test(says) && /"crossOrigin":false/.test(out), `a passkey made on the page (${says}, ${out})`)
await inFrame('/frame-allowed')
await call('get')
says = await prompted()
await d.switchTo().window(siteHandle)
await d.switchTo().frame(await d.findElement(By.css('iframe')))
out = await d.executeScript('return window.out')
check(says?.includes('localhost is asking from inside a page on other.localhost.') && /"crossOrigin":true,"topOrigin":"http:\/\/other\.localhost:8091"/.test(out), `a frame its page lets: the prompt names both, and so does what's signed (${says}, ${out})`)
await inFrame('/frame')
await call('get')
says = await prompted()
await d.switchTo().window(siteHandle)
await d.switchTo().frame(await d.findElement(By.css('iframe')))
out = await d.executeScript('return window.out')
check(says === null && out === 'NotAllowedError', `one it doesn't: none (${says}, ${out})`)
await ext(async () => browser.storage.local.set({ settings: { ...(await browser.storage.local.get('settings')).settings, passkeys: false } }))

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
await signIn(0, '#p')
check((await waitUrl(/127\.0\.0\.1:8091\/steps\/done/, 15000)) && codeOk(await got()), `through Google's steps from a pick (${await got()})`)
await fresh()
await prefs({ auto: false, picker: true })
await go(`${OTHER}/gsite`)
check(await picker(), 'next time: the picker offers Continue with Google')
await shot('06-picker-google')
await pickRow(0, '#g')
check((await waitUrl(/127\.0\.0\.1:8091\/steps\/done/, 20000)) && codeOk(await got()), `Continue with Google, all the way (${(await got()) || (await d.getCurrentUrl())})`)

console.log('[firefox]', failures ? `${failures} failed` : 'all passed')
await d.quit()
process.exit(failures ? 1 : 0)

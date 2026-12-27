// The packaged Firefox extension end to end against a local server (see run.sh),
// through geckodriver with --allow-system-access: Firefox keeps extension pages
// away from WebDriver otherwise.
//   node firefox.mjs <xpi> <server> <secret key> <password> <shots dir>
// FIREFOX_PATH: a Firefox binary.
import { Builder, By, until } from 'selenium-webdriver'
import firefox from 'selenium-webdriver/firefox.js'
import { mkdirSync, writeFileSync } from 'node:fs'
import { codes } from './totp.mjs'

const [xpi, server, secretKey, password, shots] = process.argv.slice(2)
mkdirSync(shots, { recursive: true })
const UUID = 'b7d3f0a2-1c4e-4f5a-9b8c-0d1e2f3a4b5c'
const EXT = `moz-extension://${UUID}`
const SITE = 'http://localhost:8090'
const theme = process.env.DARK ? 'dark' : 'light'
const opts = new firefox.Options()
opts.setBinary(process.env.FIREFOX_PATH)
if (!process.env.HEADFUL) opts.addArguments('-headless')
opts.setPreference('extensions.webextensions.uuids', JSON.stringify({ 'plaintext@getplaintext.org': UUID }))
opts.setPreference('ui.systemUsesDarkTheme', theme === 'dark' ? 1 : 0)
opts.setPreference('layout.css.prefers-color-scheme.content-override', theme === 'dark' ? 0 : 1)
opts.windowSize({ width: 1000, height: 800 })
// WebDriver's emulated security keys answer only through the soft token.
opts.setPreference('security.webauth.webauthn_enable_softtoken', true)
opts.setPreference('security.webauth.webauthn_enable_usbtoken', false)
const d = await new Builder().forBrowser('firefox').setFirefoxOptions(opts).setFirefoxService(new firefox.ServiceBuilder().addArguments('--allow-system-access')).build()
await d.installAddon(xpi, true)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
let failures = 0
const check = (ok, what) => (ok ? console.log('[firefox] ok  ', what) : (failures++, console.log('[firefox] FAIL', what)))
const shot = async (name) => {
  const popupPage = (await d.getCurrentUrl()).includes('/popup.html')
  const png = popupPage ? await d.findElement(By.css('body')).takeScreenshot() : await d.takeScreenshot()
  writeFileSync(`${shots}/${name}-${theme}.png`, png, 'base64')
}
const $ = (css) => d.findElement(By.css(css))
const js = (fn, ...args) => d.executeScript(`return (${fn})(...arguments)`, ...args)
const jsAsync = (fn, ...args) => d.executeAsyncScript(`const done = arguments[arguments.length - 1]; (${fn})(...Array.from(arguments).slice(0, -1)).then(done, (e) => done('ERR ' + e))`, ...args)

// Settings: the extension opens it on install (automation may not navigate to extension pages).
let setupHandle
await d.wait(async () => {
  for (const h of await d.getAllWindowHandles()) {
    await d.switchTo().window(h)
    if ((await d.getCurrentUrl()).endsWith('/setup.html')) return (setupHandle = h)
  }
  return false
}, 15000)
// These checks fill without pressing the page's button: Sign in automatically off (autofill-firefox.mjs covers it).
// A click before setup.js has run saves nothing (and its first read turns the switch back on): click until it's saved.
await d.wait(async () => {
  await d.executeScript("const e = document.getElementById('auto'); if (e.checked) e.click()")
  return (await jsAsync(async () => (await chrome.storage.local.get('autofill')).autofill?.auto === false && !document.getElementById('auto').checked)) === true
}, 15000)
await $('#server').sendKeys(server)
await $('#sk').sendKeys(secretKey)
await $('#pw').sendKeys(password)
await shot('01-settings-add')
await $('#add-btn').click()
await d.wait(async () => /Signed in|error|match|reach/i.test(await $('#add-msg').getText()) && (await $('#add-btn').isEnabled()), 60000).catch(() => {})
const added = await $('#add-msg').getText()
check(/Signed in as alice/.test(added), `sign in (${added})`)
await shot('02-settings-signed-in')

// The site, in its own window, so the popup has a page to work on.
await d.switchTo().newWindow('window')
const siteHandle = await d.getWindowHandle()
async function site(path) {
  await d.switchTo().window(siteHandle)
  if (path) await d.get(`${path.startsWith('http') ? '' : SITE}${path}`)
}
async function popup() {
  await site()
  const before = await d.getAllWindowHandles()
  await d.switchTo().window(setupHandle)
  // Focus the site's window first, as when the toolbar button is clicked over it.
  await jsAsync(async () => {
    const [t] = await chrome.tabs.query({ url: ['http://localhost/*', 'http://127.0.0.1/*'] })
    await chrome.windows.create({ url: `popup.html?tab=${t.id}`, type: 'popup', width: 360, height: 620 })
  })
  let handle
  await d.wait(async () => (handle = (await d.getAllWindowHandles()).find((h) => !before.includes(h))), 10000)
  await d.switchTo().window(handle)
  await d.wait(until.elementLocated(By.css('main > *')), 15000)
  await sleep(500)
  return handle
}
const closePopup = async () => {
  await d.close()
  await site()
}

await site('/login')
await js(() => document.querySelector('[name=password]').focus())
await popup()
await d.wait(until.elementLocated(By.css('.row')), 15000)
check((await d.findElements(By.css('.generated'))).length === 0, "a login page's password field opens the list, not the generator")
await shot('03-popup-site-first')
check((await $('.list h2').getText()).toLowerCase() === 'on localhost:8090', "site's logins first")
check((await js(() => document.activeElement?.id)) === 'search', 'search is focused')
await $('.row button.primary').click()
await sleep(1200)
await site()
const filled = await js(() => [document.querySelector('[name=email]').value, document.querySelector('[name=password]').value])
check(filled[0] === 'alice@example.com' && filled[1] === 'hunter2-demo', 'one-click fill')
await shot('04-site-filled')

// The code step after it, and a form that asks for both.
for (const [path, name] of [['/otp', 'otp'], ['/login-otp', 'totp']]) {
  await site(path)
  await popup()
  await d.wait(until.elementLocated(By.css('.row button.primary')), 15000)
  await $('.row button.primary').click()
  await sleep(1200)
  await site()
  const code = await js((name) => document.querySelector(`[name=${name}]`).value, name)
  check(codes().includes(code), `fills the one-time code (${path}: ${code})`)
}
await shot('04a-site-code-filled')

await popup()
await d.wait(until.elementLocated(By.css('.row')), 15000)
// The code, copied from the list (the copy buttons show with the pointer on the row).
await d.actions().move({ origin: await $('.row .title') }).perform()
await shot('04b-popup-row')
await js(() => {
  window.wrote = []
  const write = navigator.clipboard.writeText.bind(navigator.clipboard)
  navigator.clipboard.writeText = (t) => write(t).then(() => void window.wrote.push(t))
})
await $('[aria-label="Copy the one-time code of Demo shop"]').click()
await d.wait(async () => /^Copied/.test(await $('#status').getText()), 5000).catch(() => {})
const copied = (await js(() => window.wrote)).join()
check(codes().includes(copied), `copies the one-time code from the list (${copied})`)
await $('.row .row-text').click()
await d.wait(() => js(() => document.querySelector('.fields .label .small-text')?.textContent), 5000) // its code came
await shot('05-popup-item')
await closePopup()

await site('/signup')
await $('[name=email]').sendKeys('new@example.com')
await popup()
check((await d.findElements(By.css('.list'))).length === 1, 'the list on a signup page while the email field is focused')
await closePopup()
await js(() => document.querySelector('[name=pw1]').focus())
await popup()
await d.wait(async () => (await $('.generated').getText()).length >= 20, 5000)
await shot('07-popup-generator')
const generated = await $('.generated').getText()
await $('.buttons .primary').click()
await sleep(1000)
await site()
const pw = await js(() => [document.querySelector('[name=pw1]').value, document.querySelector('[name=pw2]').value])
check(pw[0] === generated && pw[1] === generated, 'generated password filled')
await $('button[type=submit]').click()
await d.wait(until.elementLocated(By.css('#got')), 10000)
await sleep(1500)
await shot('08-site-after-signup')
check((await js(() => document.querySelector('plaintext-ui'))) === null, 'the save offer adds nothing to the page')
await popup()
await d.wait(until.elementLocated(By.css('.banner.offer')), 10000)
await shot('09-popup-save-offer')
await $('.banner.offer button.primary').click()
await sleep(2000)
await shot('10-popup-saved')
await closePopup()

await popup()
await d.wait(until.elementLocated(By.css('.row')), 15000)
await $('#search').sendKeys('new@example.com')
await sleep(500)
const saved = await Promise.all((await d.findElements(By.css('.row .title'))).map((e) => e.getText()))
check(saved.includes('localhost'), `new login saved (${saved})`)
await closePopup()

// An update of that login is offered only for a password the person typed (#1609): never one the page's script put
// in the field, by setting it or with execCommand, before the person's click on its button.
async function updateOffer(put, path = '/login') {
  await site(path)
  await $('[name=email]').sendKeys('new@example.com')
  await put()
  await $('button[type=submit]').click()
  await d.wait(until.elementLocated(By.css('#got')), 10000)
  await sleep(1000)
  await popup()
  await sleep(800)
  const offers = await d.findElements(By.css('.banner.offer'))
  const said = offers.length ? await offers[0].getText() : null
  if (said) await $('.banner.offer button:not(.primary)').click()
  await sleep(300)
  await closePopup()
  return said
}
const planted = await updateOffer(() => js(() => (document.querySelector('[name=password]').value = 'page-chosen-pw')))
check(planted === null, `no update offered for a password the page set (${planted})`)
const execd = await updateOffer(() => js(() => (document.querySelector('[name=password]').focus(), document.execCommand('insertText', false, 'page-chosen-pw'))))
check(execd === null, `no update offered for a password the page typed with execCommand (${execd})`)
const swapped = await updateOffer(() => $('[name=password]').sendKeys('d'), '/login-rewrite')
check(swapped === null, `no update offered when the page's listener swaps what the person types (${swapped})`)
const reversed = await updateOffer(() => $('[name=password]').sendKeys('mysecret1'), '/login-caret')
check(reversed === null, `no update offered when the page moves the caret so the typing lands back to front (${reversed})`)
const dropped = await updateOffer(() => $('[name=password]').sendKeys('mysecret1'), '/login-drop')
check(dropped === null, `no update offered when the page drops one of the person's keystrokes (${dropped})`)
const typedOffer = await updateOffer(() => $('[name=password]').sendKeys('typed-new-pass-1x', '\uE003'))
check(/Update the saved password for new@example\.com/.test(typedOffer) && /New password: \u2068?t••••••1\u2069?, 16 characters/.test(typedOffer), `an update is offered for a typed password, with its first and last characters and length (${typedOffer})`)

await site('/offsite')
await popup()
await d.wait(until.elementLocated(By.css('.row button.primary')), 15000)
await $('.row button.primary').click()
await sleep(1200)
const msg = await $('#status').getText()
await site()
check((await js(() => document.querySelector('[name=password]').value)) === '', `no fill into a form posting elsewhere (${msg})`)

for (const path of ['/formaction', '/outside', '/mailto', '/image']) {
  await site(path)
  await popup()
  await d.wait(until.elementLocated(By.css('.row button.primary')), 15000)
  await $('.row button.primary').click()
  await sleep(1200)
  await closePopup().catch(() => site())
  check((await js(() => document.querySelector('[name=password]').value)) === '', `no fill when the form can go elsewhere (${path})`)
}

await site('/scripted')
await popup()
await d.wait(until.elementLocated(By.css('.row button.primary')), 15000)
await $('.row button.primary').click()
await sleep(1200)
await site()
check((await js(() => document.querySelector('[name=password]').value)) === 'hunter2-demo', 'fills a form its own script submits (javascript: action)')

await site('http://127.0.0.1:8091/frame')
await popup()
await sleep(800)
check((await d.findElements(By.css('.row button.primary'))).length === 0, 'no fill for a login framed by another site')
await closePopup()

// A login framed by its own site fills into the frame; the same address in a sandboxed frame doesn't.
async function framedFill(path) {
  await site(path)
  await sleep(800)
  await popup()
  await d.wait(until.elementLocated(By.css('.row button.primary')), 15000)
  await $('.row button.primary').click()
  await sleep(1500)
  await site()
  await d.switchTo().frame(0)
  const got = await js(() => document.querySelector('[name=password]').value)
  await d.switchTo().defaultContent()
  return got
}
check((await framedFill('/framed')) === 'hunter2-demo', 'fills a login framed by its own site')
check((await framedFill('/framed-sandbox')) === '', 'no fill into a sandboxed frame')

// A page of the site served under a CSP sandbox (an opaque origin): no fill.
await site('/csp-sandbox')
await popup()
await d.wait(until.elementLocated(By.css('.row button.primary')), 15000)
await $('.row button.primary').click()
await sleep(1200)
await closePopup().catch(() => site())
check((await js(() => document.querySelector('[name=password]').value)) === '', 'no fill into a CSP-sandboxed page')

// A card and an identity on a checkout page, never into hidden fields.
async function fillTitled(title) {
  await popup()
  await d.wait(until.elementLocated(By.css('.row button.primary')), 15000)
  for (const r of await d.findElements(By.css('.row'))) {
    if ((await r.findElement(By.css('.title')).getText()) === title) {
      await r.findElement(By.css('button.primary')).click()
      break
    }
  }
  await sleep(1500)
  await site()
}
// In a window tall enough to show the whole form, since only what's in view fills (out of view: /checkout-more below).
await site()
await d.manage().window().setRect({ width: 1000, height: 2400 })
await site('/checkout')
const inView = await js(() => ['phone8', 'phone13', 'phone17', 'phone18', 'phone19', 'phone21', 'wphone', 'mobile'].every((n) => document.querySelector(`[name=${n}]`).getBoundingClientRect().bottom < innerHeight))
check(inView, 'the covered fields and floating labels are in view, where covers are checked')
await fillTitled('Alice at home')
await fillTitled('Demo Visa')
const form = await js(() => Object.fromEntries([...document.querySelectorAll('input, select')].map((e) => [e.name, e.value])))
check(form.fn === 'Alice' && form.ln === 'Example' && form.em === 'alice@example.com' && form.street === '1 Main St' && form.town === 'Springfield' && form.zip === '62701' && form.country === 'DE', `identity filled (${JSON.stringify(form)})`)
check(['phone', 'phone2', 'phone3', 'phone4', 'phone5', 'phone6', 'phone7', 'phone8', 'phone9', 'phone10', 'phone11', 'phone12', 'phone13', 'phone14', 'phone15', 'phone16', 'phone17', 'phone18', 'phone19', 'phone20', 'phone21'].every((n) => !form[n]), `nothing into transparent, off-page, tiny, hidden, clipped, faded, covered, far-off, filtered, masked or see-through fields (${Object.keys(form).filter((n) => /^phone/.test(n) && form[n])})`)
check([form.tel, form.mobile, form.wphone].every((v) => v === '+1 555 0100'), `the visible phone fields filled, under a see-through or small floating label too (${[form.tel, form.mobile, form.wphone]})`)
check(form.cardnumber === '4111111111111111' && form.exp_month === '7' && form.exp_year === '2029' && form.cvc === '123', 'card filled')
check(!Object.values(form).includes('9876'), "the card's PIN goes nowhere")
await shot('11c-checkout-filled')
// An identity as the Identity template keeps it: one Address field, on several lines.
await site('/checkout')
await fillTitled('Alice at work')
await sleep(1500) // the address after the country
const work = await js(() => Object.fromEntries([...document.querySelectorAll('input, select')].map((e) => [e.name, e.value])))
check(work.street === '2 Work Rd' && work.town === 'Springfield' && work.zip === '62702' && work.country === 'DE', `a multi-line address fills street, town, postcode and country (${JSON.stringify(work)})`)
await d.manage().window().setRect({ width: 1000, height: 800 })

// Only what shows, in the form the person is in (#1609): the identity fills the focused form's visible fields, not
// text of no size, scaled down or the colour of its background (rgb or oklch), nor a field further down, nor the
// other form's.
await site('/checkout-more')
await js(() => document.querySelector('[name=fn]').focus())
await fillTitled('Alice at home')
const more = await js(() => Object.fromEntries([...document.querySelectorAll('input')].map((e) => [e.name, e.value])))
check(more.fn === 'Alice' && more.tel === '+1 555 0100' && more.dark === '+1 555 0100', `the focused form's visible fields filled, white text over a dark backdrop too (${JSON.stringify(more)})`)
check(['p1', 'p2', 'p3', 'p4', 'p5', 'p6', 'p7', 'p8', 'p9', 'p10', 'p11', 'street', 'em', 'cardnumber'].every((n) => !more[n]), `nothing into unreadable or out-of-view fields, nor the other form (${Object.keys(more).filter((n) => !['fn', 'ln', 'tel', 'dark'].includes(n) && more[n])})`)

// Card fields in frames: the page's own origin's frame gets the card; another origin's (a payment provider) doesn't,
// nor do frames of the page's own origin that it fades, clips, moves away, shrinks, scales down or covers, nor fields
// below a frame's view. Each gives the popup's status and each frame's [src, number, CVC, expiry month, expiry year].
async function cardIntoFrames(path) {
  await site(path)
  await sleep(800)
  const pop = await popup()
  await $('#search').sendKeys('Visa')
  // The list redraws after the search: wait for the card's row to lead it, not a fixed time.
  await d.wait(async () => (await d.findElements(By.css('.row .title'))).length > 0 && (await $('.row .title').getText()) === 'Demo Visa', 10000)
  await $('.row .row-text').click()
  await d.wait(until.elementLocated(By.css('.fields')), 10000)
  await $('.bar button.primary').click()
  await sleep(1500)
  let status = ''
  if ((await d.getAllWindowHandles()).includes(pop)) {
    status = await $('#status').getText().catch(() => '')
    await closePopup()
  }
  await site()
  const got = []
  for (const f of await d.findElements(By.css('iframe'))) {
    const src = await f.getAttribute('src')
    await d.switchTo().frame(f)
    got.push([src, ...(await js(() => ['cardnumber', 'cvc', 'exp_month', 'exp_year'].map((n) => document.querySelector(`[name=${n}]`).value)).catch(() => ['unreadable']))])
    await d.switchTo().defaultContent()
  }
  return [status, got]
}
const [, paid] = await cardIntoFrames('/pay')
const [own, other] = [`${SITE}/card-only`, 'http://127.0.0.1:8091/card-only'].map((u) => paid.find(([src]) => src === u)?.[1])
check(own === '4111111111111111', `a card into a frame of the page's own origin (${own})`)
check(other === '', `no card into a frame from another origin (${other})`)
const [hiddenSaid, hidden] = await cardIntoFrames('/pay-hidden')
check(hidden.length === 7 && hidden.every(([, ...v]) => v.every((x) => x === '')) && /couldn.t find card fields/.test(hiddenSaid), `no card into faded, clipped, off-page, speck, scaled, mirrored or covered frames of the page's own origin (${hiddenSaid}; ${hidden.map(([, ...v]) => JSON.stringify(v))})`)
const [, [[, shortNumber, shortCvc, shortMonth] = []]] = await cardIntoFrames('/pay-short')
check(shortNumber === '4111111111111111' && shortCvc === '' && shortMonth === '', `a frame cut short: its number in view fills, the fields below its view don't (${shortNumber}, ${shortCvc}, ${shortMonth})`)
await popup()
await $('[aria-label="Lock"]').click()
await d.wait(until.elementLocated(By.css('#pw')), 10000)
await shot('12-popup-locked')
await $('#pw').sendKeys(password)
await $('button[type=submit]').click()
await d.wait(until.elementLocated(By.css('#search')), 30000)
check(true, 'unlock with the password only')
await shot('14-popup-unlocked-other-site')
await closePopup()

// A second account with another password: unlocked on its own from the list.
await d.switchTo().window(setupHandle)
await $('#server').clear()
await $('#server').sendKeys(server)
await $('#sk').sendKeys(process.env.BOB_SK)
await $('#pw').sendKeys("bob's own password")
await $('#add-btn').click()
await d.wait(async () => /Signed in as bob/.test(await $('#add-msg').getText()), 60000).catch(() => {})
await popup()
await $('[aria-label="Lock"]').click()
await d.wait(until.elementLocated(By.css('#pw')), 10000)
await $('#pw').sendKeys(password)
await $('button[type=submit]').click()
await d.wait(until.elementLocated(By.css('.locked-account')), 30000)
await sleep(300)
await shot('15-popup-one-locked')
check(/bob on localhost:8080 is locked/.test(await $('.locked-account').getText()), 'the account with another password stays locked and says so')
await $('.locked-account button.small:not(.primary)').click()
await $('.locked-account input[type=password]').sendKeys("bob's own password")
await $('.locked-account button.primary').click()
const titles = async () => Promise.all((await d.findElements(By.css('.row .title'))).map((e) => e.getText()))
await d.wait(async () => (await d.findElements(By.css('.locked-account'))).length === 0 && (await titles()).includes("Bob's shop"), 30000).catch(() => {})
check((await d.findElements(By.css('.locked-account'))).length === 0 && (await titles()).includes("Bob's shop"), 'unlock the second account with its own password')
await shot('16-popup-both-unlocked')
await closePopup()

// Unlocking with a security key (DESIGN "Security keys"), on an emulated CTAP 2.1
// key with a PIN, in the settings tab. Renewal, a kept answer, a wrong key's output and
// removal are checked in Chrome's run.
await d.switchTo().window(setupHandle)
const { VirtualAuthenticatorOptions } = await import('selenium-webdriver/lib/virtual_authenticator.js')
const vo = new VirtualAuthenticatorOptions()
vo.setProtocol('ctap2_1')
vo.setTransport('usb')
vo.setHasUserVerification(true)
vo.setIsUserVerified(true)
await d.addVirtualAuthenticator(vo)
const reload = async (hash) => {
  // A mark on the old page tells it from the new one.
  await js((h) => void ((window.old = true), setTimeout(() => ((location.hash = h), location.reload()), 50)), hash)
  await d.wait(() => js(() => !window.old && document.readyState === 'complete').catch(() => false), 10000)
  await d.wait(until.elementLocated(By.css('.accounts li .add-key')), 10000)
}
await reload('')
const alice = '.accounts li:first-child'
await $(`${alice} .add-key`).click()
await $('#key-name-0').sendKeys('Blue')
await $('#key-pw-0').sendKeys(password)
await $(`${alice} .key-add button.primary`).click()
await d.wait(until.elementLocated(By.css(`${alice} .key`)), 30000).catch(() => {})
check(/Blue/.test(await $(alice).getText()), `add a security key (${await $(`${alice} .keys > p`).getText()})`)
await shot('17-settings-key-added')
const unlocked = async () => (await jsAsync(() => chrome.runtime.sendMessage({ action: 'status' }))).ok.accounts.filter((a) => a.unlocked).map((a) => a.username)
for (const round of [1, 2]) {
  await popup()
  await $('[aria-label="Lock"]').click()
  await d.wait(until.elementLocated(By.css('#pw')), 10000)
  const labels = await Promise.all((await d.findElements(By.css('button'))).map((b) => b.getText()))
  check(labels.includes('Use my security key'), `the locked popup offers the security key (round ${round})`)
  if (round === 1) await shot('18-popup-locked-key')
  await closePopup()
  await d.switchTo().window(setupHandle)
  await reload('#unlock')
  await $('#unlock-btn').click()
  await d.wait(async () => /Unlocked|error/.test((await $('#unlock-msg').getText()) + (await $('#unlock-msg').getAttribute('class'))), 30000).catch(() => {})
  const said = await $('#unlock-msg').getText()
  check(/Unlocked alice/.test(said) && (await unlocked()).join() === 'alice', `unlock with the security key (round ${round}: ${said})`)
  if (round === 1) await shot('19-settings-unlocked-with-key')
}

await d.quit()
console.log(failures ? `[firefox] ${failures} FAILED` : '[firefox] all passed')
process.exit(failures ? 1 : 0)

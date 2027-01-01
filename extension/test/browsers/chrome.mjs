// The packaged Chrome extension end to end against a local server (see run.sh).
//   node chrome.mjs chrome <dist dir> <server> <secret key> <password> <shots dir>
// CHROME_PATH: a Chrome for Testing binary (branded Chrome can't load unpacked extensions from automation).
import puppeteer from 'puppeteer-core'
import { mkdirSync } from 'node:fs'
import { codes } from './totp.mjs'

const [browserName, dist, server, secretKey, password, shots] = process.argv.slice(2)
mkdirSync(shots, { recursive: true })
const SITE = 'http://localhost:8090'
const log = (...a) => console.log(`[${browserName}]`, ...a)
const browser = await puppeteer.launch({
  browser: browserName,
  executablePath: process.env.CHROME_PATH,
  headless: process.env.HEADFUL ? false : true,
  enableExtensions: true,
  pipe: browserName === 'chrome',
  args: browserName === 'chrome' ? ['--window-size=1200,900'] : [],
  extraPrefsFirefox: { 'extensions.webextensions.uuids': JSON.stringify({ 'plaintext@getplaintext.org': 'b7d3f0a2-1c4e-4f5a-9b8c-0d1e2f3a4b5c' }), 'extensions.openPopupWithoutUserGesture.enabled': true, 'ui.systemUsesDarkTheme': process.env.DARK ? 1 : 0 },
})
const { id } = await browser.installExtension(dist) // an Extension since puppeteer 26
const base = browserName === 'chrome' ? `chrome-extension://${id}` : 'moz-extension://b7d3f0a2-1c4e-4f5a-9b8c-0d1e2f3a4b5c'
log('installed', id)


let failures = 0
function check(cond, what) {
  if (cond) log('ok  ', what)
  else {
    failures++
    log('FAIL', what)
  }
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const theme = process.env.DARK ? 'dark' : 'light'

// Settings page (opens itself in Firefox via the extension's own URL).
// The extension opens its settings on install.
const setupTarget = await browser.waitForTarget((t) => t.type() !== 'tab' && t.url().endsWith('/setup.html'), { timeout: 15000 })
const setup = await setupTarget.asPage()
log('extension base', base)
await setup.setViewport({ width: 800, height: 900 })
await setup.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: theme }])
// These checks fill without pressing the page's button: Sign in automatically off (autofill.mjs covers it).
// A click before setup.js has run saves nothing (and its first read turns the switch back on): click until it's saved.
await setup.waitForFunction(async () => {
  const e = document.querySelector('#auto')
  if (e.checked) e.click()
  return (await chrome.storage.local.get('autofill')).autofill?.auto === false && !e.checked
}, { polling: 200, timeout: 15000 })
await setup.type('#server', server)
await setup.type('#sk', secretKey)
await setup.type('#pw', password)
await setup.screenshot({ path: `${shots}/01-settings-add-${theme}.png` })
await setup.click('#add-btn')
await setup.waitForFunction(() => /Signed in|error|permission|match|reach/i.test(document.querySelector('#add-msg').textContent) && !document.querySelector('#add-btn').disabled, { timeout: 60000 }).catch(() => {})
const added = await setup.$eval('#add-msg', (e) => e.textContent)
log('add:', added)
check(/Signed in as alice/.test(added), 'sign in with server, Secret Key and password')
await setup.screenshot({ path: `${shots}/02-settings-signed-in-${theme}.png` })

async function popup() {
  await setup.evaluate(async () => { const [t] = await chrome.tabs.query({ url: ['http://localhost/*', 'http://127.0.0.1/*'] }); await chrome.windows.create({ url: `popup.html?tab=${t.id}`, type: 'popup', width: 360, height: 600, focused: false }) })
  const t = await browser.waitForTarget((t) => t.type() !== 'tab' && t.url().includes('/popup.html'), { timeout: 10000 })
  const p = await t.asPage()
  await p.setViewport({ width: 360, height: 560 })
  await p.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: theme }])
  await p.waitForSelector('main > *', { timeout: 15000 })
  return p
}

// Fill on the login page.
const site = await browser.newPage()
await site.goto(`${SITE}/login`)
await site.bringToFront()
await site.focus('[name=password]')
let p = await popup()
await p.waitForSelector('.row', { timeout: 15000 })
await sleep(300)
await p.screenshot({ path: `${shots}/03-popup-site-first-${theme}.png` })
const heading = await p.$eval('.list h2', (e) => e.textContent)
check(heading === 'On localhost:8090', `site's logins first ("${heading}")`)
const focused = await p.evaluate(() => document.activeElement?.id)
check(focused === 'search', 'search is focused')
check(!(await p.$('.generated')), 'a login page\'s password field opens the list, not the generator')
await p.click('.row button.primary')
await sleep(1000)
const filled = await site.evaluate(() => [document.querySelector('[name=email]').value, document.querySelector('[name=password]').value])
check(filled[0] === 'alice@example.com' && filled[1] === 'hunter2-demo', 'one-click fill')
await site.screenshot({ path: `${shots}/04-site-filled-${theme}.png` })

// Item view, from a fresh popup.
p = await popup()
await p.waitForSelector('.row')
await p.click('.row .row-text')
await p.waitForFunction(() => document.querySelector('.fields .label .small-text')?.textContent) // its code came
await p.screenshot({ path: `${shots}/05-popup-item-${theme}.png` })

// Copy, then the clear (its alarm fired now instead of in 90 s) empties the clipboard.
await browser.defaultBrowserContext().overridePermissions(base, ['clipboard-read', 'clipboard-sanitized-write'])
await (await p.createCDPSession()).send('Emulation.setFocusEmulationEnabled', { enabled: true })
const clipboard = () => p.evaluate(() => navigator.clipboard.readText())
await p.click('[aria-label="Copy password"]')
await sleep(300)
check((await clipboard()) === 'hunter2-demo', 'copy a password')
const worker = await (await browser.waitForTarget((t) => t.type() === 'service_worker' && t.url().startsWith(base))).worker()
await worker.evaluate(() => chrome.alarms.create('clear-clipboard', { when: Date.now() }))
await sleep(2000)
check((await clipboard()) === '', 'the copied password is cleared from the clipboard')
await p.close().catch(() => {})

// The same for the one-time code, from the list.
p = await popup()
await p.waitForSelector('.row')
await (await p.createCDPSession()).send('Emulation.setFocusEmulationEnabled', { enabled: true })
await p.locator('.row[aria-label^="Demo shop"]').hover()
await p.screenshot({ path: `${shots}/05a-popup-row-${theme}.png` })
await p.locator('[aria-label="Copy the one-time code of Demo shop"]').click()
await p.waitForFunction(() => /^Copied/.test(document.querySelector('#status').textContent), { timeout: 5000 }).catch(() => {})
const copiedCode = await clipboard()
check(codes().includes(copiedCode), `copy a one-time code from the list (${copiedCode})`)
await p.close().catch(() => {})

// Search and the generator.
p = await popup()
await p.waitForSelector('.row')
await p.type('#search', 'goo')
await sleep(400)
await p.screenshot({ path: `${shots}/06-popup-search-${theme}.png` })
const results = await p.$$eval('.row .title', (e) => e.map((x) => x.textContent))
check(results.length === 1 && results[0] === 'Google', `search ("goo" → ${results})`)
// The kinds as chips (UI.md "Categories at the top"): one narrows the list, the search too, and its cards fill from the
// list on a page that has no card fields of its own.
const listed = () => p.$$eval('.row', (rows) => rows.map((r) => r.querySelector('.title').textContent + (r.querySelector('button.primary') ? ' Fill' : '')))
const chip = async (name) => (await p.evaluate((n) => [...document.querySelectorAll('.kind-chips label')].find((l) => l.textContent === n).click(), name), sleep(400))
const chipNames = await p.$$eval('.kind-chips label', (e) => e.map((x) => x.textContent))
check(chipNames.slice(0, 2).join() === 'All items,Logins' && chipNames.includes('Payment Cards') && chipNames.includes('Identities'), `a chip for each kind (${chipNames})`)
await chip('Payment Cards')
check(!(await listed()).length && /Nothing matches/.test(await p.$eval('.empty', (e) => e.textContent)), 'a chip narrows the search')
await p.$eval('#search', (e) => ((e.value = ''), e.dispatchEvent(new Event('input'))))
await sleep(400)
const cards = await listed()
check(cards.includes('Demo Visa Fill') && !cards.some((c) => /Google|Alice/.test(c)), `the cards, each with Fill (${cards})`)
await p.screenshot({ path: `${shots}/06b-popup-chips-${theme}.png` })
await chip('All items')
check((await listed()).some((c) => c.startsWith('Google')) && (await listed()).includes('Demo Visa'), 'and all of them again')
await p.close().catch(() => {})

// Signup: a new-password field opens the generator, then save after submit.
await site.goto(`${SITE}/signup`)
await site.type('[name=email]', 'new@example.com')
p = await popup()
check(Boolean(await p.$('.list')), 'the list on a signup page while the email field is focused')
await p.close().catch(() => {})
await site.focus('[name=pw1]')
p = await popup()
await p.waitForFunction(() => document.querySelector('.generated')?.textContent.length >= 20)
await p.screenshot({ path: `${shots}/07-popup-generator-${theme}.png` })
const generated = await p.$eval('.generated', (e) => e.textContent)
await p.click('.buttons .primary')
await sleep(800)
const pw = await site.evaluate(() => [document.querySelector('[name=pw1]').value, document.querySelector('[name=pw2]').value])
check(pw[0] === generated && pw[1] === generated, 'generated password filled into both new-password fields')
// Offered as soon as it's filled: a script-driven sign-up may never show its submit (#1574).
const badgeNow = await worker.evaluate(async () => chrome.action.getBadgeText({ tabId: (await chrome.tabs.query({ url: 'http://localhost/*' }))[0].id }))
check(badgeNow === '1', `the generated login waits to be saved before the submit (badge ${JSON.stringify(badgeNow)})`)
await site.bringToFront()
await site.click('button[type=submit]')
await site.waitForSelector('#got')
await sleep(1500)
await site.screenshot({ path: `${shots}/08-site-after-signup-${theme}.png` })
check((await site.evaluate(() => document.querySelector('plaintext-ui'))) === null, 'the save offer adds nothing to the page')
p = await popup()
await p.waitForSelector('.banner.offer', { timeout: 10000 })
await p.screenshot({ path: `${shots}/09-popup-save-offer-${theme}.png` })
await p.click('.banner.offer button.primary')
await sleep(2000)
await p.screenshot({ path: `${shots}/10-popup-saved-${theme}.png` })
await p.close().catch(() => {})

p = await popup()
await p.waitForSelector('.row')
await p.type('#search', 'new@example.com')
await sleep(500)
const saved = await p.$$eval('.row .title', (e) => e.map((x) => x.textContent))
check(saved.includes('localhost'), `new login saved (${saved})`)
await p.close().catch(() => {})

// An update of that login is offered only for a password the person typed (#1609): never one the page's script put
// in the field, by setting it or with execCommand, before the person's click on its button.
const updateOffer = async (put, path = '/login') => {
  await site.goto(`${SITE}${path}`)
  await site.bringToFront()
  await site.type('[name=email]', 'new@example.com')
  await put()
  // The list, which offers the login typed above, off the button.
  await site.keyboard.press('Escape')
  await site.click('button[type=submit]')
  await site.waitForSelector('#got')
  await sleep(1000)
  const q = await popup()
  await q.waitForSelector('.list, .banner.offer', { timeout: 10000 })
  await sleep(500)
  const said = await q.$eval('.banner.offer', (e) => e.textContent).catch(() => null)
  if (said) await q.click('.banner.offer button:not(.primary)')
  await sleep(300)
  await q.close().catch(() => {})
  return said
}
const planted = await updateOffer(() => site.evaluate(() => (document.querySelector('[name=password]').value = 'page-chosen-pw')))
check(planted === null, `no update offered for a password the page set (${planted})`)
const execd = await updateOffer(() => site.evaluate(() => (document.querySelector('[name=password]').focus(), document.execCommand('insertText', false, 'page-chosen-pw'))))
check(execd === null, `no update offered for a password the page typed with execCommand (${execd})`)
const onTop = await updateOffer(async () => {
  await site.evaluate(() => (document.querySelector('[name=password]').value = 'page-'))
  await site.type('[name=password]', 'my-own')
})
check(onTop === null, `no update offered for typing on after what the page put there (${onTop})`)
const swapped = await updateOffer(() => site.type('[name=password]', 'd'), '/login-rewrite')
check(swapped === null, `no update offered when the page's listener swaps what the person types (${swapped})`)
const reversed = await updateOffer(() => site.type('[name=password]', 'mysecret1'), '/login-caret')
check(reversed === null, `no update offered when the page moves the caret so the typing lands back to front (${reversed})`)
const dropped = await updateOffer(() => site.type('[name=password]', 'mysecret1'), '/login-drop')
check(dropped === null, `no update offered when the page drops one of the person's keystrokes (${dropped})`)
const cleared = await updateOffer(async () => {
  await site.type('[name=password]', 'refused-old')
  await site.evaluate(() => (document.querySelector('[name=password]').value = ''))
  await site.type('[name=password]', 'my-new-pass-2')
})
check(/Update the saved password for new@example\.com/.test(cleared), `an update is offered for a password typed after the page emptied the field (${cleared})`)
const typed = await updateOffer(async () => {
  await site.type('[name=password]', 'typed-new-pass-1x')
  await site.keyboard.press('Backspace')
})
check(/Update the saved password for new@example\.com/.test(typed) && /New password: \u2068?t••••••1\u2069?, 16 characters/.test(typed), `an update is offered for a typed password, with its first and last characters and length (${typed})`)

// A password the page set is offered only as a new login: should a login for it be saved before the person clicks
// Save (another tab, a sync), the save is refused rather than put in its place (#1609).
{
  await site.goto(`${SITE}/login`)
  await site.bringToFront()
  await site.type('[name=email]', 'later@example.com')
  await site.evaluate(() => (document.querySelector('[name=password]').value = 'page-chosen-pw'))
  await site.click('button[type=submit]')
  await site.waitForSelector('#got')
  await sleep(1000)
  const q = await popup()
  await q.waitForSelector('.banner.offer', { timeout: 10000 })
  const asked = await q.$eval('.banner.offer', (e) => e.textContent)
  await setup.evaluate(async () => {
    const [v] = (await chrome.runtime.sendMessage({ action: 'vaults' })).ok.filter((v) => v.default)
    await chrome.runtime.sendMessage({ action: 'putItem', key: v.key, vault: v.id, fresh: true, item: { kind: 'login', title: 'later', username: 'later@example.com', password: 'my-real-pw', urls: ['http://localhost:8090'] } })
  })
  await q.click('.banner.offer button.primary')
  for (let t = 0; t < 100 && !(await q.$eval('#status', (e) => e.textContent).catch(() => '')); t++) await sleep(100)
  const said = await q.$eval('#status', (e) => e.textContent).catch(() => '')
  await q.close().catch(() => {})
  check(/^Save the login/.test(asked) && /was saved since/.test(said), `a planted password offered as new isn't saved over a login saved since (${asked} → ${said})`)

  // The login saved meanwhile came from no popup, as when one closes right after Save: the minute's alarm sends it.
  const due = () => worker.evaluate(async () => (await chrome.storage.session.get('pushDue')).pushDue?.length ?? 0)
  const waiting = await due()
  await worker.evaluate(() => chrome.alarms.onAlarm.dispatch({ name: 'autolock' }))
  for (let t = 0; t < 100 && (await due()); t++) await sleep(100)
  check(waiting === 1 && (await due()) === 0, `a Save whose popup closed at once is sent by the alarm (${waiting} waiting)`)
}

// Never fill a form that posts to another site, or a login framed by another site.
await site.goto(`${SITE}/offsite`)
p = await popup()
await p.waitForSelector('.row button.primary')
await p.click('.row button.primary')
await sleep(1000)
const offsite = await site.evaluate(() => document.querySelector('[name=password]').value)
const msg = await p.$eval('#status', (e) => e.textContent).catch(() => '')
check(offsite === '', `no fill into a form posting to another site (${msg})`)
await p.screenshot({ path: `${shots}/11-offsite-refused-${theme}.png` })
await p.close().catch(() => {})

for (const path of ['/formaction', '/outside', '/mailto', '/image']) {
  await site.goto(`${SITE}${path}`)
  p = await popup()
  await p.waitForSelector('.row button.primary')
  await p.click('.row button.primary')
  await sleep(1000)
  check((await site.evaluate(() => document.querySelector('[name=password]').value)) === '', `no fill when the form can go elsewhere (${path})`)
  await p.close().catch(() => {})
}

await site.goto(`${SITE}/scripted`)
p = await popup()
await p.waitForSelector('.row button.primary')
await p.click('.row button.primary')
await sleep(1000)
check((await site.evaluate(() => document.querySelector('[name=password]').value)) === 'hunter2-demo', 'fills a form its own script submits (javascript: action)')

await site.goto('http://127.0.0.1:8091/frame')
p = await popup()
await p.waitForSelector('.list')
await sleep(500)
const fillButtons = await p.$$('.row button.primary')
check(fillButtons.length === 0, 'no fill offered for a login framed by another site')
await p.close().catch(() => {})

// A login framed by a page of its own site fills into the frame; a sandboxed frame of the same address doesn't.
const inFrame = async (path) => {
  await site.goto(`${SITE}${path}`)
  await (await site.waitForFrame((f) => f !== site.mainFrame())).waitForSelector('[name=password]')
  await sleep(500)
  p = await popup()
  await p.waitForSelector('.row button.primary')
  await p.click('.row button.primary')
  await sleep(1200)
  const frame = site.frames().find((f) => f !== site.mainFrame())
  const got = await frame.evaluate(() => document.querySelector('[name=password]').value).catch(() => 'unreadable')
  const said = await p.$eval('#status', (e) => e.textContent).catch(() => '')
  await p.close().catch(() => {})
  return [got, said]
}
const [framedPw] = await inFrame('/framed')
check(framedPw === 'hunter2-demo', `fills a login framed by its own site (${framedPw})`)
const [sandboxPw, sandboxSaid] = await inFrame('/framed-sandbox')
check(sandboxPw === '', `no fill into a sandboxed frame (${sandboxSaid})`)
const [elsewherePw, elsewhereSaid] = await inFrame('/framed-elsewhere')
check(elsewherePw === '' && /comes from 127\.0\.0\.1/.test(elsewhereSaid), `no fill into another origin's frame, and it says whose (${elsewhereSaid})`)

// A page of the site served under a CSP sandbox (an opaque origin): no fill.
await site.goto(`${SITE}/csp-sandbox`)
p = await popup()
await p.waitForSelector('.row button.primary')
await p.click('.row button.primary')
await sleep(1200)
check((await site.evaluate(() => document.querySelector('[name=password]').value)) === '', `no fill into a CSP-sandboxed page (${await p.$eval('#status', (e) => e.textContent).catch(() => '')})`)
await p.close().catch(() => {})

// What a page's renderer could reach through the content script's world: not the extension's storage.
await site.goto(`${SITE}/login`)
{
  const cdp = await site.createCDPSession()
  const ctxs = []
  cdp.on('Runtime.executionContextCreated', (e) => ctxs.push(e.context))
  await cdp.send('Runtime.enable')
  await sleep(300)
  const cs = ctxs.find((c) => c.auxData?.type === 'isolated' && c.name === 'Plaintext')
  const read = async (area) => (await cdp.send('Runtime.evaluate', { contextId: cs.id, expression: `chrome.storage.${area}.get(null).then((x) => 'read ' + Object.keys(x).length, (e) => 'refused ' + e.message)`, awaitPromise: true, returnByValue: true })).result.value
  const [l, ss] = [await read('local'), await read('session')]
  check(/^refused/.test(l) && /^refused/.test(ss), `content scripts can't read storage (local: ${l}; session: ${ss})`)
  await cdp.detach()
}

// A card and an identity on a checkout page: offered there, filled from the popup, never into hidden fields. In a
// window tall enough to show the whole form, since only what's in view fills (out of view: /checkout-more below).
const shortView = site.viewport()
await site.setViewport({ width: 1200, height: 2400 })
await site.goto(`${SITE}/checkout`)
const inView = await site.evaluate(() => ['phone8', 'phone13', 'phone17', 'phone18', 'phone19', 'phone21', 'wphone', 'mobile'].every((n) => document.querySelector(`[name=${n}]`).getBoundingClientRect().bottom < innerHeight))
check(inView, 'the covered fields and floating labels are in view, where covers are checked')
p = await popup()
await p.waitForSelector('.row button.primary')
await sleep(300)
const offered = await p.$$eval('.row', (rows) => rows.filter((r) => r.querySelector('button.primary')).map((r) => r.querySelector('.title').textContent))
check(offered.includes('Demo Visa') && offered.includes('Alice at home') && !offered.includes('Google'), `checkout offers the card and the identity (${offered})`)
await p.screenshot({ path: `${shots}/11b-popup-checkout-${theme}.png` })
const fillRow = async (title) => {
  const rows = await p.$$('.row')
  for (const r of rows) if ((await r.$eval('.title', (e) => e.textContent)) === title) return (await r.$('button.primary')).click()
}
await fillRow('Alice at home')
await sleep(1000)
p = await popup()
await p.waitForSelector('.row button.primary')
await fillRow('Demo Visa')
await sleep(1000)
const form = await site.evaluate(() => Object.fromEntries([...document.querySelectorAll('input, select')].map((e) => [e.name, e.value])))
check(form.fn === 'Alice' && form.ln === 'Example' && form.em === 'alice@example.com' && form.street === '1 Main St' && form.town === 'Springfield' && form.zip === '62701' && form.country === 'DE', `identity filled (${JSON.stringify(form)})`)
check(['phone', 'phone2', 'phone3', 'phone4', 'phone5', 'phone6', 'phone7', 'phone8', 'phone9', 'phone10', 'phone11', 'phone12', 'phone13', 'phone14', 'phone15', 'phone16', 'phone17', 'phone18', 'phone19', 'phone20', 'phone21'].every((n) => !form[n]), `nothing into transparent, off-page, tiny, hidden, clipped, faded, covered, far-off, filtered, masked or see-through fields (${Object.keys(form).filter((n) => /^phone/.test(n) && form[n])})`)
check([form.tel, form.mobile, form.wphone].every((v) => v === '+1 555 0100'), `the visible phone fields filled, under a see-through or small floating label too (${[form.tel, form.mobile, form.wphone]})`)
check(form.cardnumber === '4111111111111111' && form.exp_month === '7' && form.exp_year === '2029' && form.cvc === '123', 'card filled')
check(form.cardpin === '' && !Object.values(form).includes('9876'), "the card's PIN goes nowhere, not even into the page's PIN field")
await site.screenshot({ path: `${shots}/11c-checkout-filled-${theme}.png` })
await p.close().catch(() => {})
// An identity as the Identity template keeps it: one Address field, on several lines.
await site.goto(`${SITE}/checkout`)
p = await popup()
await p.waitForSelector('.row button.primary')
await fillRow('Alice at work')
await sleep(2500) // the address after the country
const work = await site.evaluate(() => Object.fromEntries([...document.querySelectorAll('input, select')].map((e) => [e.name, e.value])))
check(work.street === '2 Work Rd' && work.town === 'Springfield' && work.zip === '62702' && work.country === 'DE', `a multi-line address fills street, town, postcode and country (${JSON.stringify(work)})`)
await p.close().catch(() => {})
await site.setViewport(shortView)

// Only what shows, in the form the person is in (#1609): with nothing focused, the identity isn't offered on a page
// with two forms for it, and the card only for the one form with card fields; in the focused form, the identity
// fills its visible fields, not text of no size, scaled down or the colour of its background (rgb or oklch), nor a
// field further down, out of view, nor the other form's.
await site.goto(`${SITE}/checkout-more`)
p = await popup()
await p.waitForSelector('.row button.primary')
await sleep(300)
let more = await p.$$eval('.row', (rows) => rows.filter((r) => r.querySelector('button.primary')).map((r) => r.querySelector('.title').textContent))
check(more.includes('Demo Visa') && !more.includes('Alice at home'), `with nothing focused, the card for its one form, no identity for two (${more})`)
await p.close().catch(() => {})
await site.focus('#go')
p = await popup()
await p.waitForSelector('.row button.primary')
await sleep(300)
more = await p.$$eval('.row', (rows) => rows.filter((r) => r.querySelector('button.primary')).map((r) => r.querySelector('.title').textContent))
check(more.includes('Demo Visa'), `a focused button doesn't choose the form (${more})`)
await p.close().catch(() => {})
await site.focus('[name=fn]')
p = await popup()
await p.waitForSelector('.row button.primary')
await sleep(300)
more = await p.$$eval('.row', (rows) => rows.filter((r) => r.querySelector('button.primary')).map((r) => r.querySelector('.title').textContent))
check(more.includes('Alice at home') && !more.includes('Demo Visa'), `in the name form, the identity and no card (${more})`)
await fillRow('Alice at home')
await sleep(1000)
const filledMore = await site.evaluate(() => Object.fromEntries([...document.querySelectorAll('input')].map((e) => [e.name, e.value])))
check(filledMore.fn === 'Alice' && filledMore.tel === '+1 555 0100' && filledMore.dark === '+1 555 0100', `the focused form's visible fields filled, white text over a dark backdrop too (${JSON.stringify(filledMore)})`)
check(['p1', 'p2', 'p3', 'p4', 'p5', 'p6', 'p7', 'p8', 'p9', 'p10', 'p11', 'street', 'em', 'cardnumber'].every((n) => !filledMore[n]), `nothing into unreadable or out-of-view fields, nor the other form (${Object.keys(filledMore).filter((n) => !['fn', 'ln', 'tel', 'dark'].includes(n) && filledMore[n])})`)
await p.close().catch(() => {})

// Card fields in frames: the page's own origin's frame gets the card; another origin's (a payment provider) doesn't,
// nor do frames of the page's own origin that it fades, clips, moves away, shrinks, scales down or covers, nor fields
// below a frame's view. Each gives the popup's status and each frame's [url, number, CVC, expiry month, expiry year].
const cardIntoFrames = async (path) => {
  await site.goto(`${SITE}${path}`)
  await sleep(800)
  p = await popup()
  await p.waitForSelector('.list')
  await sleep(300)
  // The fields are in frames, so the list doesn't offer the card first; its own view fills it.
  await p.type('#search', 'Visa')
  await sleep(400)
  await p.click('.row .row-text')
  await p.waitForSelector('.fields')
  await p.click('.bar button.primary')
  await sleep(1500)
  // A refusal says so once every frame has answered; a fill may close the popup.
  try {
    await p.waitForFunction(() => document.querySelector('#status')?.textContent, { timeout: 5000 })
  } catch {}
  const status = await p.$eval('#status', (e) => e.textContent).catch(() => '')
  await p.close().catch(() => {})
  const frames = site.frames().filter((f) => f !== site.mainFrame())
  const read = () => ['cardnumber', 'cvc', 'exp_month', 'exp_year'].map((n) => document.querySelector(`[name=${n}]`).value)
  return [status, await Promise.all(frames.map(async (f) => [f.url(), ...(await f.evaluate(read).catch(() => ['unreadable']))]))]
}
const [, paid] = await cardIntoFrames('/pay')
const [own, other] = [`${SITE}/card-only`, 'http://127.0.0.1:8091/card-only'].map((u) => paid.find(([url]) => url === u)?.[1])
check(own === '4111111111111111', `a card into a frame of the page's own origin (${own})`)
check(other === '', `no card into a frame from another origin (${other})`)
const [hiddenSaid, hidden] = await cardIntoFrames('/pay-hidden')
check(hidden.length === 7 && hidden.every(([, ...v]) => v.every((x) => x === '')) && /couldn.t find card fields/.test(hiddenSaid), `no card into faded, clipped, off-page, speck, scaled, mirrored or covered frames of the page's own origin (${hiddenSaid}; ${hidden.map(([, ...v]) => JSON.stringify(v))})`)
const [, [[, shortNumber, shortCvc, shortMonth] = []]] = await cardIntoFrames('/pay-short')
check(shortNumber === '4111111111111111' && shortCvc === '' && shortMonth === '', `a frame cut short: its number in view fills, the fields below its view don't (${shortNumber}, ${shortCvc}, ${shortMonth})`)

// Lock.
p = await popup()
await p.click('[aria-label="Lock"]')
await p.waitForSelector('#pw')
await p.screenshot({ path: `${shots}/12-popup-locked-${theme}.png` })
await p.type('#pw', 'wrong password')
await p.click('button[type=submit]')
await p.waitForFunction(() => document.querySelector('.error')?.textContent, { timeout: 30000 })
await p.screenshot({ path: `${shots}/13-popup-wrong-password-${theme}.png` })
check(/didn.t match/.test(await p.$eval('.error', (e) => e.textContent)), 'wrong password says so')
await p.$eval('#pw', (e) => (e.value = ''))
await p.type('#pw', password)
await p.click('button[type=submit]')
await p.waitForSelector('#search', { timeout: 30000 })
check(true, 'unlock with the password only')
await p.close().catch(() => {})

// A second account with another password: unlocked on its own from the list.
await setup.bringToFront()
await setup.$eval('#server', (e) => (e.value = ''))
await setup.type('#server', server)
await setup.type('#sk', process.env.BOB_SK)
await setup.type('#pw', "bob's own password")
await setup.click('#add-btn')
await setup.waitForFunction(() => /Signed in as bob/.test(document.querySelector('#add-msg').textContent), { timeout: 60000 }).catch(() => {})
p = await popup()
await p.click('[aria-label="Lock"]')
await p.waitForSelector('#pw')
await p.type('#pw', password)
await p.click('button[type=submit]')
await p.waitForSelector('.locked-account', { timeout: 30000 })
await sleep(300)
await p.screenshot({ path: `${shots}/14-popup-one-locked-${theme}.png` })
check(/bob on localhost:8080 is locked/.test(await p.$eval('.locked-account', (e) => e.textContent)), 'the account with another password stays locked and says so')
await p.click('.locked-account button.small:not(.primary)')
await p.type('.locked-account input[type=password]', "bob's own password")
await p.click('.locked-account button.primary')
await p.waitForFunction(() => !document.querySelector('.locked-account') && [...document.querySelectorAll('.row .title')].some((t) => t.textContent === "Bob's shop"), { timeout: 30000 }).catch(() => {})
check(!(await p.$('.locked-account')) && (await p.$$eval('.row .title', (e) => e.map((x) => x.textContent))).includes("Bob's shop"), 'unlock the second account with its own password')
await p.screenshot({ path: `${shots}/15-popup-both-unlocked-${theme}.png` })
await p.close().catch(() => {})

// One-time codes: alice's Demo shop has one, bob's shop on the same site doesn't.
/** Fill the login titled `title` from the popup: the first row's title, and what the popup said if it stayed open. */
async function popupFill(title) {
  const p = await popup()
  await p.waitForSelector('.row')
  const first = await p.$eval('.row .title', (e) => e.textContent)
  await p.evaluate((title) => [...document.querySelectorAll('.row')].find((r) => r.querySelector('.title').textContent === title)?.querySelector('button.primary')?.click(), title)
  // Done when the popup closes (filled) or says why not; a loaded machine can take a while.
  for (let t = 0; t < 150 && !p.isClosed() && !(await p.$eval('#status', (e) => e.textContent).catch(() => '')); t++) await sleep(100)
  const said = await p.$eval('#status', (e) => e.textContent).catch(() => '')
  await p.close().catch(() => {})
  return { first, said }
}
const field = (name) => site.evaluate((name) => document.querySelector(`[name=${name}]`).value, name)
await site.goto(`${SITE}/otp`)
await site.bringToFront()
await site.focus('[name=otp]')
await sleep(300)
check(await site.evaluate(() => Boolean(document.querySelector('plaintext-ui'))), 'the mark comes up in a one-time-code field')
let r = await popupFill('Demo shop')
check(r.first === 'Demo shop' && codes().includes(await field('otp')) && (await field('email')) === '', `fills the code of the login just filled on the code step, not a newsletter's email (${r.first}, ${await field('otp')})`)
await site.screenshot({ path: `${shots}/15a-site-code-filled-${theme}.png` })
await site.goto(`${SITE}/login`)
await popupFill("Bob's shop")
await site.goto(`${SITE}/otp`)
r = await popupFill("Bob's shop")
check(r.first === "Bob's shop" && (await field('otp')) === '' && /no one-time code/.test(r.said), `after bob's login, bob's comes first, and it has no code to fill (${r.first}: ${r.said})`)
await popupFill('Demo shop')
check(codes().includes(await field('otp')), 'then alice’s fills its code there')
await site.goto(`${SITE}/login-otp`)
await popupFill('Demo shop')
check((await field('password')) === 'hunter2-demo' && codes().includes(await field('totp')), 'fills the password and the code together on one form')
await site.goto(`${SITE}/otp-named`)
await popupFill('Demo shop')
check(codes().includes(await field('mfa_code')), 'fills a short numeric field named for a code')
await site.goto(`${SITE}/user-first`)
await popupFill('Demo shop')
check((await field('email')) === 'alice@example.com' && (await field('code')) === '', 'fills the username on a username-first page, not a code into its invite-code field')
await site.goto(`${SITE}/otp-switch`)
await popupFill('Demo shop')
check(codes().includes(await field('otp')) && (await field('email')) === '', 'fills the code on a code step, not the username into its switch-account form')
await site.goto(`${SITE}/otp-hidden`)
await popupFill('Demo shop')
check(codes().includes(await field('otp')) && !(await site.evaluate(() => window.typed)).includes('hunter2-demo'), 'fills a code box that is a password box with the code, never the password')
for (const [path, name] of [['/postcode', 'postcode'], ['/cvv', 'security_code'], ['/promo', 'code']]) {
  await site.goto(`${SITE}${path}`)
  await popupFill('Demo shop')
  check((await field('password')) === 'hunter2-demo' && (await field(name)) === '', `fills the login but never puts a code into ${name}`)
}
await site.goto(`${SITE}/split`)
r = await popupFill('Demo shop')
const six = (await Promise.all([1, 2, 3, 4, 5, 6].map((n) => field(`d${n}`)))).join('')
check(codes().includes(six), `fills a code split over one box per digit (${six}, ${r.said})`)
await site.goto(`${SITE}/otp-offsite`)
r = await popupFill('Demo shop')
check((await field('otp')) === '' && r.said, `no code into a form posting to another site (${r.said})`)
await site.goto('http://127.0.0.1:8091/otp')
const offsiteCode = await setup.evaluate(async () => {
  const [t] = await chrome.tabs.query({ url: 'http://127.0.0.1/*' })
  const { ok } = await chrome.runtime.sendMessage({ action: 'list', tabId: t.id })
  const r = ok.rows.find((x) => x.title === 'Demo shop')
  return chrome.runtime.sendMessage({ action: 'fill', tabId: t.id, key: r.account, vault: r.vault, id: r.id })
})
check(offsiteCode.error?.name === 'refused' && (await field('otp')) === '', `never fills a code into another site's page (${offsiteCode.error?.message})`)

// Unlocking with a security key (DESIGN "Security keys"): an emulated CTAP 2.1 key
// with a PIN and hmac-secret, in the settings tab, which every step here reuses
// (the emulated key belongs to the tab).
let confirmed = ''
setup.on('dialog', (d) => ((confirmed = d.message()), d.accept()))
await setup.bringToFront()
await setup.goto(`${base}/setup.html`)
const cdp = await setup.createCDPSession()
await cdp.send('WebAuthn.enable')
const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
  options: { protocol: 'ctap2', ctap2Version: 'ctap2_1', transport: 'usb', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, hasHmacSecret: true, automaticPresenceSimulation: true },
})
const alice = '.accounts li:first-child'
await setup.click(`${alice} .add-key`)
// Past maxlength's reach (64 characters, but 192 bytes): the server's 200-byte session name.
await setup.$eval('#key-name-0', (e) => (e.value = '鍵'.repeat(64)))
await setup.type('#key-pw-0', password)
await setup.click(`${alice} .key-add button.primary`)
await setup.waitForFunction((s) => document.querySelector(`${s} .keys > p`).className === 'error', { timeout: 30000 }, alice)
check(
  /too long/.test(await setup.$eval(`${alice} .keys > p`, (e) => e.textContent)) && (await cdp.send('WebAuthn.getCredentials', { authenticatorId })).credentials.length === 0,
  'a name too long for the server is refused before the key is asked',
)
await setup.$eval('#key-name-0', (e) => (e.value = ''))
await setup.$eval('#key-pw-0', (e) => (e.value = ''))
await setup.type('#key-name-0', 'Blue')
await setup.type('#key-pw-0', 'wrong password')
await setup.click(`${alice} .key-add button.primary`)
await setup.waitForFunction((s) => document.querySelector(`${s} .keys > p`).className === 'error', { timeout: 30000 }, alice)
check(/didn.t match/.test(await setup.$eval(`${alice} .keys > p`, (e) => e.textContent)), 'adding a key with a wrong password says so')
await setup.$eval('#key-pw-0', (e) => (e.value = ''))
await setup.type('#key-pw-0', password)
await setup.click(`${alice} .key-add button.primary`)
await setup.waitForFunction((s) => document.querySelector(`${s} .key`), { timeout: 30000 }, alice).catch(() => {})
check(/Blue/.test(await setup.$eval(alice, (e) => e.textContent)), 'add a security key (the password retried without asking the key again)')
await setup.screenshot({ path: `${shots}/16-settings-key-added-${theme}.png` })
check((await cdp.send('WebAuthn.getCredentials', { authenticatorId })).credentials.length === 1, 'the retried password made no second credential')

// Lock, then unlock with the key in the settings tab, twice: locking leaves the key's session alone.
async function keyUnlock(pw, hook, hash = '#unlock') {
  // WebAuthn answers only a focused page.
  await setup.bringToFront()
  await setup.goto(`${base}/setup.html${hash}`)
  await setup.reload()
  if (hook) await setup.evaluate(hook)
  await setup.click('#unlock-btn')
  await setup.waitForFunction(() => /Unlocked|error/.test(document.querySelector('#unlock-msg').textContent + document.querySelector('#unlock-msg').className), { timeout: 30000 })
  if (pw && (await setup.$eval('#unlock-pw', (e) => !e.hidden))) {
    await setup.type('#unlock-password', pw)
    await setup.click('#unlock-btn')
    await setup.waitForFunction(() => /Unlocked/.test(document.querySelector('#unlock-msg').textContent), { timeout: 30000 }).catch(() => {})
  }
  return setup.$eval('#unlock-msg', (e) => e.textContent)
}
const unlockedHere = async () => (await setup.evaluate(() => chrome.runtime.sendMessage({ action: 'status' }))).ok.accounts.filter((a) => a.unlocked).map((a) => a.username)
for (const round of [1, 2]) {
  p = await popup()
  await p.click('[aria-label="Lock"]')
  await p.waitForSelector('#pw')
  const button = await p.$$eval('button', (b) => b.map((x) => x.textContent))
  check(button.includes('Use my security key'), `the locked popup offers the security key (round ${round})`)
  if (round === 1) {
    await p.screenshot({ path: `${shots}/17-popup-locked-key-${theme}.png` })
    const handed = browser.waitForTarget((t) => t.type() !== 'tab' && t.url().endsWith('/setup.html#unlock'), { timeout: 10000 })
    await p.$$eval('button', (b) => b.find((x) => x.textContent === 'Use my security key').click())
    await (await (await handed).asPage()).close()
    check(true, 'the popup hands unlocking with the key to a settings tab')
  } else await p.close().catch(() => {})
  const said = await keyUnlock()
  check(/Unlocked alice/.test(said) && (await unlockedHere()).join() === 'alice', `unlock with the security key (round ${round}: ${said})`)
  if (round === 1) await setup.screenshot({ path: `${shots}/18-settings-unlocked-with-key-${theme}.png` })
}

// The key's session ended (30 days, or a password change): the password renews it once.
const endKeySession = () =>
  setup.evaluate(async () => {
    const key = 'alice@localhost:8080'
    const { token } = JSON.parse((await chrome.storage.session.get(`session:${key}`))[`session:${key}`])
    const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(token)))
    const id = Array.from(hash.slice(0, 8), (b) => b.toString(16).padStart(2, '0')).join('')
    await fetch(`http://localhost:8080/v1/sessions/${id}?keep_trust=1`, { method: 'DELETE', headers: { Authorization: `Bearer ${token}` } })
    await chrome.runtime.sendMessage({ action: 'lock' })
  })
await endKeySession()
let said = await keyUnlock()
check(/session for alice on localhost:8080 has ended/.test(said), `an ended key session asks for the password (${said})`)
await setup.screenshot({ path: `${shots}/19-settings-key-session-ended-${theme}.png` })
said = await keyUnlock(password)
check(/Unlocked alice/.test(said), `the password renews it (${said})`)

// A tab left asking for the password keeps the key's answer. Once another tab
// renews the session (the virtual key answers this page only, so the same answer
// is sent from here), the kept answer must not unlock after a lock without the PIN.
await endKeySession()
said = await keyUnlock(null, () => {
  const get = navigator.credentials.get.bind(navigator.credentials)
  const b64 = (buf) => btoa(String.fromCharCode(...new Uint8Array(buf)))
  navigator.credentials.get = async (o) => {
    const a = await get(o)
    window.keyAnswer = { cred: b64(a.rawId), output: b64(a.getClientExtensionResults().prf.results.first) }
    return a
  }
})
check(/has ended/.test(said), `the tab asks for the password again (${said})`)
await setup.evaluate(async (pw) => {
  await chrome.runtime.sendMessage({ action: 'unlockKey', ...window.keyAnswer, password: pw })
  await chrome.runtime.sendMessage({ action: 'lock' })
}, password)
await setup.click('#unlock-btn')
await setup.waitForFunction(() => /error/.test(document.querySelector('#unlock-msg').className), { timeout: 30000 }).catch(() => {})
said = await setup.$eval('#unlock-msg', (e) => e.textContent)
check(
  /renewed in another tab/.test(said) &&
    !(await unlockedHere()).includes('alice') &&
    (await setup.$eval('#unlock-pw', (e) => e.hidden)) &&
    (await setup.$eval('#unlock-btn', (e) => e.textContent)) === 'Use my security key',
  `a kept answer doesn't unlock once another tab renewed the session (${said})`,
)
// A different output (another key holding the same credential id, say) doesn't open the copy.
const wrong = await setup.evaluate(() => {
  const out = Uint8Array.from(atob(window.keyAnswer.output), (c) => c.charCodeAt(0))
  out[0] ^= 1
  return chrome.runtime.sendMessage({ action: 'unlockKey', cred: window.keyAnswer.cred, output: btoa(String.fromCharCode(...out)) })
})
check(/doesn’t open its copy/.test(wrong?.error?.message) && !(await unlockedHere()).includes('alice'), `a wrong key's output doesn't unlock (${wrong?.error?.message})`)
said = await keyUnlock()
check(/Unlocked alice/.test(said), `then the key alone unlocks again (${said})`)

// Nothing left to unlock hides the button; back on the tab after a lock, it returns.
const unlockButton = () => setup.$eval('#unlock-btn', (e) => !e.hidden)
const hiddenAfter = !(await unlockButton())
await setup.evaluate(async () => {
  await chrome.runtime.sendMessage({ action: 'lock' })
  window.dispatchEvent(new Event('focus'))
})
await setup.waitForFunction(() => !document.querySelector('#unlock-btn').hidden, { timeout: 10000 }).catch(() => {})
check(hiddenAfter && (await unlockButton()) && !(await setup.$eval('#unlock-msg', (e) => e.textContent)), 'the tab offers the key again after a later lock')

// With a key for bob too, a locked account's own key button unlocks that account only.
const [aliceKey, bobKey] = ['alice@localhost:8080', 'bob@localhost:8080'].map(encodeURIComponent)
const bob = '.accounts li:nth-child(2)'
await setup.evaluate(() => chrome.runtime.sendMessage({ action: 'unlock', password: "bob's own password", key: 'bob@localhost:8080' }))
await setup.goto(`${base}/setup.html`)
await setup.reload()
await setup.waitForSelector(`${bob} .add-key`)
await setup.click(`${bob} .add-key`)
await setup.type('#key-name-1', 'Green')
await setup.type('#key-pw-1', "bob's own password")
await setup.click(`${bob} .key-add button.primary`)
await setup.waitForFunction((s) => document.querySelector(`${s} .key`), { timeout: 30000 }, bob).catch(() => {})
check(/Green/.test(await setup.$eval(bob, (e) => e.textContent)), 'add a security key for bob too')
p = await popup()
await p.waitForSelector('.locked-account', { timeout: 30000 })
await p.click('.locked-account button.small:not(.primary)')
const handedOne = browser.waitForTarget((t) => t.type() !== 'tab' && t.url().endsWith(`/setup.html#unlock=${aliceKey}`), { timeout: 10000 })
await p.$$eval('.locked-account button', (b) => b.find((x) => x.textContent === 'Use my security key').click())
await (await (await handedOne).asPage()).close()
check(true, "a locked account's key button hands that account to the settings tab")
await setup.evaluate(() => chrome.runtime.sendMessage({ action: 'lock' }))
said = await keyUnlock(null, null, `#unlock=${bobKey}`)
check(/Unlocked bob.*You can close this tab/.test(said) && (await unlockedHere()).join() === 'bob', `the tab for bob unlocks bob only, with alice locked on the same key (${said})`)
said = await keyUnlock(null, null, `#unlock=${aliceKey}`)
check(/Unlocked alice/.test(said) && (await unlockedHere()).sort().join() === 'alice,bob', `the tab for alice unlocks alice (${said})`)

// Removing it while unlocked with it ends its session, which locks the account.
await setup.goto(`${base}/setup.html`)
await setup.waitForSelector(`${alice} .key button`)
await setup.click(`${alice} .key button`)
await setup.waitForFunction((s) => !document.querySelector(`${s} .key`), { timeout: 10000 }, alice).catch(() => {})
check(/removing it locks alice now/.test(confirmed), `removing it asks with a warning that it locks the account now (${confirmed})`)
check(!(await setup.$(`${alice} .key`)) && !(await unlockedHere()).includes('alice'), 'remove the key, which locks the account it had unlocked')
const devices = await setup.evaluate(async (pw) => {
  await chrome.runtime.sendMessage({ action: 'unlock', password: pw, key: 'alice@localhost:8080' })
  const key = 'alice@localhost:8080'
  const { token } = JSON.parse((await chrome.storage.session.get(`session:${key}`))[`session:${key}`])
  return (await (await fetch('http://localhost:8080/v1/sessions', { headers: { Authorization: `Bearer ${token}` } })).json()).map((s) => s.device)
}, password)
check(devices.length > 0 && !devices.some((d) => d.includes('security key')), `the server no longer has the key's session (${devices})`)

// Unlocked with the password, removing bob's key leaves bob unlocked, and the question says nothing of locking.
await setup.evaluate(async () => {
  await chrome.runtime.sendMessage({ action: 'lock' })
  await chrome.runtime.sendMessage({ action: 'unlock', password: "bob's own password", key: 'bob@localhost:8080' })
})
await setup.reload()
await setup.waitForSelector(`${bob} .key button`)
await setup.click(`${bob} .key button`)
await setup.waitForFunction((s) => !document.querySelector(`${s} .key`), { timeout: 10000 }, bob).catch(() => {})
check(/Green/.test(confirmed) && !/locks/.test(confirmed) && !(await setup.$(`${bob} .key`)) && (await unlockedHere()).includes('bob'), `removing a key bob isn't unlocked with doesn't warn or lock (${confirmed})`)

// Touch ID / Windows Hello (DESIGN "Security keys"): an emulated platform authenticator
// with PRF whose passkeys sync, as iCloud Keychain's and Google Password Manager's do.
// Not "Touch ID" on a Mac: one without a Touch ID keyboard asks for its password.
const platformName = await setup.evaluate(() => (/^Win/.test(navigator.platform) ? 'Windows Hello' : 'a passkey'))
// Without one, Settings don't offer it.
check(await setup.$eval(`${alice} .add-passkey`, (e) => e.hidden), 'no platform authenticator, no passkey button')
const platform = async (hasPrf) =>
  (
    await cdp.send('WebAuthn.addVirtualAuthenticator', {
      options: { protocol: 'ctap2', ctap2Version: 'ctap2_1', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, hasPrf, defaultBackupEligibility: true, defaultBackupState: true, automaticPresenceSimulation: true },
    })
  ).authenticatorId
const passkeys = (id) => cdp.send('WebAuthn.getCredentials', { authenticatorId: id }).then((r) => r.credentials)
let touchId = await platform(true)
// The emulated security key keeps the credentials it made above, stored on it or not.
const onKey = (await passkeys(authenticatorId)).length
await setup.evaluate(() => chrome.runtime.sendMessage({ action: 'unlock', password: 'correct horse battery staple', key: 'alice@localhost:8080' }))
// WebAuthn answers only a focused page.
await setup.bringToFront()
await setup.goto(`${base}/setup.html`)
await setup.reload()
await setup.waitForSelector(`${alice} .add-passkey:not([hidden])`)
check((await setup.$eval(`${alice} .add-passkey`, (e) => e.textContent)) === `Add ${platformName}`, `settings offer ${platformName} next to a security key`)
await setup.click(`${alice} .add-passkey`)
const intro = await setup.$eval(`${alice} .key-add p`, (e) => e.textContent)
check(/may sync to your other devices through your/.test(intro), `adding it says the passkey may sync (${intro})`)
await setup.screenshot({ path: `${shots}/20-settings-add-passkey-${theme}.png` })
// A wrong password keeps the passkey's answer for a retry; leaving the tab then asks the manager to delete the passkey.
await setup.type('#key-pw-0', 'wrong password')
await setup.click(`${alice} .key-add button.primary`)
await setup.waitForFunction((s) => document.querySelector(`${s} .keys > p`).className === 'error', { timeout: 30000 }, alice).catch(() => {})
const keptBefore = (await passkeys(touchId)).length
await setup.reload()
for (let t = 0; t < 50 && (await passkeys(touchId)).length; t++) await sleep(100)
check(keptBefore === 1 && (await passkeys(touchId)).length === 0, `a passkey kept for a retry goes when the tab is left (${keptBefore} before)`)
await setup.waitForSelector(`${alice} .add-passkey:not([hidden])`)
await setup.click(`${alice} .add-passkey`)
await setup.type('#key-pw-0', password)
await setup.click(`${alice} .key-add button.primary`)
await setup.waitForFunction((s) => document.querySelector(`${s} .key`) || document.querySelector(`${s} .keys > p`).className === 'error', { timeout: 30000 }, alice).catch(() => {})
const passkeyName = await setup.$eval(`${alice} .key .who`, (e) => e.firstChild.textContent).catch(async () => setup.$eval(`${alice} .keys > p`, (e) => e.textContent))
const made = await passkeys(touchId)
check(made.length === 1 && made[0].isResidentCredential && (await passkeys(authenticatorId)).length === onKey, `add ${platformName}: a passkey on the computer, not on the security key (${passkeyName})`)
await setup.screenshot({ path: `${shots}/21-settings-passkey-added-${theme}.png` })
const sessionsNow = () =>
  setup.evaluate(async () => {
    const key = 'alice@localhost:8080'
    const { token } = JSON.parse((await chrome.storage.session.get(`session:${key}`))[`session:${key}`])
    return (await (await fetch('http://localhost:8080/v1/sessions', { headers: { Authorization: `Bearer ${token}` } })).json()).map((s) => s.device)
  })
check((await sessionsNow()).some((d) => d.endsWith(`(passkey: ${passkeyName})`)), `the server lists the passkey's session as a passkey (${await sessionsNow()})`)
const storedKeys = () =>
  setup.evaluate(async () => (await chrome.storage.local.get('accounts')).accounts.find((a) => a.key === 'alice@localhost:8080').seckeys.keys.map((k) => ({ name: k.name, kind: k.kind, transports: k.transports })))
let stored = await storedKeys()
check(stored.length === 1 && stored[0].kind === 'passkey' && stored[0].transports?.includes('internal'), `the passkey is stored with its kind and transports (${JSON.stringify(stored)})`)
// What the tab asks the browser for when unlocking.
const asked = () => {
  const get = navigator.credentials.get.bind(navigator.credentials)
  navigator.credentials.get = (o) => {
    window.asked = { hints: o.publicKey.hints, transports: o.publicKey.allowCredentials.map((c) => c.transports) }
    return get(o)
  }
}
const askedFor = () => setup.evaluate(() => JSON.stringify(window.asked))

p = await popup()
await p.click('[aria-label="Lock"]')
await p.waitForSelector('#pw')
let labels = await p.$$eval('button', (b) => b.map((x) => x.textContent))
check(labels.includes(`Use ${platformName}`), `the locked popup offers ${platformName} (${labels})`)
await p.screenshot({ path: `${shots}/22-popup-locked-passkey-${theme}.png` })
await p.close().catch(() => {})
said = await keyUnlock(null, asked)
check(/Unlocked alice/.test(said) && (await unlockedHere()).includes('alice'), `unlock with ${platformName} (${said})`)
let request = await askedFor()
check(request === JSON.stringify({ hints: ['client-device'], transports: [['internal']] }), `unlocking asks for the passkey's authenticator (${request})`)
check((await setup.$eval('#unlock-h', (e) => e.textContent)) === `Unlock with ${platformName}`, 'the tab is headed for it')

// With a security key too, the popup offers both, and either unlocks.
await setup.bringToFront()
await setup.goto(`${base}/setup.html`)
await setup.waitForSelector(`${alice} .add-key`)
// bob's form keeps a passkey's answer after a wrong password: adding alice's key redraws the list, which drops it.
await setup.waitForSelector(`${bob} .add-passkey:not([hidden])`)
await setup.click(`${bob} .add-passkey`)
await setup.type('#key-pw-1', 'wrong password')
await setup.click(`${bob} .key-add button.primary`)
await setup.waitForFunction((s) => document.querySelector(`${s} .keys > p`).className === 'error', { timeout: 30000 }, bob).catch(() => {})
const bobKept = (await passkeys(touchId)).length
await setup.click(`${alice} .add-key`)
await setup.type('#key-name-0', 'Blue')
await setup.type('#key-pw-0', password)
await setup.click(`${alice} .key-add button.primary`)
await setup.waitForFunction((s) => document.querySelectorAll(`${s} .key`).length === 2, { timeout: 30000 }, alice).catch(() => {})
check((await setup.$$(`${alice} .key`)).length === 2 && (await passkeys(authenticatorId)).length === onKey + 1, 'add a security key next to the passkey')
for (let t = 0; t < 50 && (await passkeys(touchId)).length > 1; t++) await sleep(100)
check(bobKept === 2 && (await passkeys(touchId)).length === 1, `the redraw deletes bob's kept passkey and leaves alice's stored one (${bobKept} before)`)
stored = await storedKeys()
check(stored.length === 2 && stored[1].kind === undefined && JSON.stringify(stored[1].transports) === '["usb"]', `the security key is stored without a kind, with its transports (${JSON.stringify(stored)})`)
p = await popup()
await p.click('[aria-label="Lock"]')
await p.waitForSelector('#pw')
labels = await p.$$eval('button', (b) => b.map((x) => x.textContent))
check(labels.includes(`Use ${platformName} or my security key`), `the locked popup offers both (${labels})`)
await p.close().catch(() => {})
said = await keyUnlock(null, asked)
check(/Unlocked alice/.test(said), `either unlocks (${said})`)
request = await askedFor()
check(request === JSON.stringify({ hints: [], transports: [['internal'], ['usb']] }), `with both, the browser picks, told each one's transports (${request})`)

// Removing the passkey asks the password manager to delete it too.
await setup.bringToFront()
await setup.goto(`${base}/setup.html`)
await setup.waitForSelector(`${alice} .key button`)
await setup.click(`[aria-label="Remove passkey ${passkeyName}"]`)
await setup.waitForFunction((s) => document.querySelectorAll(`${s} .key`).length === 1, { timeout: 10000 }, alice).catch(() => {})
await sleep(500)
const left = await passkeys(touchId)
check((await setup.$$(`${alice} .key`)).length === 1 && left.length === 0, 'remove the passkey, which asks the password manager to delete it')

// The security key still unlocks on its own.
p = await popup()
await p.click('[aria-label="Lock"]')
await p.waitForSelector('#pw')
await p.close().catch(() => {})
said = await keyUnlock(null, asked)
check(/Unlocked alice/.test(said), `the security key unlocks alone after the passkey is removed (${said})`)
request = await askedFor()
check(request === JSON.stringify({ hints: ['security-key'], transports: [['usb']] }), `then it asks for the security key only (${request})`)

// A platform authenticator without PRF (Chrome's own on a Mac, reportedly) can't unlock: said, not stored.
await cdp.send('WebAuthn.removeVirtualAuthenticator', { authenticatorId: touchId })
touchId = await platform(false)
await setup.bringToFront()
await setup.reload()
await setup.waitForSelector(`${alice} .add-passkey:not([hidden])`)
await setup.click(`${alice} .add-passkey`)
await setup.type('#key-pw-0', password)
await setup.click(`${alice} .key-add button.primary`)
await setup.waitForFunction((s) => document.querySelector(`${s} .keys > p`).className === 'error', { timeout: 30000 }, alice).catch(() => {})
said = await setup.$eval(`${alice} .keys > p`, (e) => e.textContent)
await sleep(500)
check(/saved a passkey that can’t unlock Plaintext/.test(said) && (await setup.$$(`${alice} .key`)).length === 1 && (await passkeys(touchId)).length === 0, `a passkey without PRF is refused, and deleted (${said})`)

// ---------- Unlock with a PIN: turned on with the password, asked after a lock, in the popup and the full view ----------
const PIN = '902134'
const inStorage = (area, k) => setup.evaluate(async (area, k) => (await chrome.storage[area].get(k))[k] ?? null, area, k)
/** Locked from the popup, and back: what the lock screen asks for. */
const lockAsks = async () => {
  await p?.close().catch(() => {})
  await sleep(300)
  p = await popup()
  await p.waitForSelector('[aria-label="Lock"]')
  await p.click('[aria-label="Lock"]')
  await p.waitForSelector('#pin, #pw')
  return p.evaluate(() => document.querySelector('#pin, #pw').id)
}
const submit = async (page, field, value) => {
  await page.$eval(field, (e) => (e.value = ''))
  await page.type(field, value)
  await page.keyboard.press('Enter')
}
const pinReady = async () => {
  for (let t = 0; t < 100 && !(await inStorage('session', 'pin'))?.sealed; t++) await sleep(100)
  return Boolean((await inStorage('session', 'pin'))?.sealed)
}
await setup.bringToFront()
await setup.goto(`${base}/setup.html`)
await setup.waitForSelector(`${alice} .key`)
const setPin = async (pw, pin, again = pin) => {
  for (const [f, v] of [['#pin-pw', pw], ['#pin-new', pin], ['#pin-again', again]]) {
    await setup.$eval(f, (e) => (e.value = ''))
    await setup.type(f, v)
  }
  await setup.click('#pin-btn')
  await setup.waitForFunction(() => document.querySelector('#pin-msg').textContent || document.querySelector('#pin-form').hidden, { timeout: 30000 })
  return setup.$eval('#pin-msg', (e) => e.textContent)
}
await setup.click('#pin')
said = await setPin(password, PIN, '902135')
check(/don't match/.test(said), `two different PINs are refused (${said})`)
said = await setPin(password, '123456')
check(/too easy/.test(said), `and one that's easy to guess (${said})`)
said = await setPin('wrong password', PIN)
check(/not this account's password/.test(said) && !(await inStorage('local', 'pin')), `and without the password (${said})`)
await setup.screenshot({ path: `${shots}/30-settings-pin-${theme}.png` })
said = await setPin(password, PIN)
check(!said && (await setup.$eval('#pin', (e) => e.checked)) && Object.keys(await inStorage('local', 'pin')).length === 1, `the PIN is on (${said})`)
check((await lockAsks()) === 'pin', 'locked, the popup asks for the PIN')
await p.screenshot({ path: `${shots}/31-popup-pin-${theme}.png` })
check(!Object.keys(await setup.evaluate(() => chrome.storage.session.get(null))).some((k) => k.startsWith('session:')), 'locking still takes the sessions out of storage')
await submit(p, '#pin', '902135')
await p.waitForFunction(() => /4 tries left/.test(document.querySelector('.error').textContent), { timeout: 15000 }).catch(() => {})
check(/4 tries left/.test(await p.$eval('.error', (e) => e.textContent)), 'a wrong PIN says how many tries are left')
await submit(p, '#pin', PIN)
await p.waitForSelector('.row', { timeout: 30000 }).catch(() => {})
check(Boolean(await p.$('.row')), 'the PIN opens the vaults')

// The full view asks for it too, and five wrong ones leave the password.
check((await lockAsks()) === 'pin', 'and again after the next lock')
await p.close().catch(() => {})
const view = await browser.newPage()
await view.goto(`${base}/app.html`)
await view.waitForSelector('.unlock input[inputmode=numeric]', { timeout: 15000 })
await view.screenshot({ path: `${shots}/32-full-pin-${theme}.png` })
await submit(view, '.unlock input[inputmode=numeric]', PIN)
await view.waitForSelector('.shell, .sidebar', { timeout: 30000 }).catch(() => {})
check((await unlockedHere()).includes('alice'), 'the PIN opens the full view and the popup')
check((await lockAsks()) === 'pin', 'locked again')
for (let n = 1; n <= 5; n++) {
  await submit(p, '#pin', '111222')
  await p.waitForFunction((n) => (n < 5 ? new RegExp(`${5 - n} tr`).test(document.querySelector('.error').textContent) : document.querySelector('#pw')), { timeout: 15000 }, n).catch(() => {})
}
check(/Too many wrong PINs/.test(await p.$eval('.error', (e) => e.textContent)) && Boolean(await p.$('#pw')) && !(await inStorage('session', 'pin')).sealed, 'five wrong PINs drop what it opened and ask for the password')
await p.screenshot({ path: `${shots}/33-popup-pin-gone-${theme}.png` })
check((await setup.evaluate((pin) => chrome.runtime.sendMessage({ action: 'unlockPin', pin }), PIN)).error?.name === 'pin_gone', 'the right PIN opens nothing then')
await submit(p, '#pw', password)
await p.waitForSelector('.row', { timeout: 60000 })
check(await pinReady(), 'the password makes the PIN work again')
check((await lockAsks()) === 'pin', 'and the next lock asks for it')
// The browser closed: storage.session is gone.
await p.close().catch(() => {})
await setup.evaluate(() => chrome.storage.session.clear())
await sleep(1000)
p = await popup()
await p.waitForSelector('#pin, #pw')
check(Boolean(await p.$('#pw')), 'after the browser restarts, the password first')
await submit(p, '#pw', password)
await p.waitForSelector('.row', { timeout: 60000 })
await pinReady()
await setup.bringToFront()
await setup.reload()
await setup.waitForFunction(() => document.querySelector('#pin').checked)
await setup.click('#pin')
await sleep(500)
check(!(await inStorage('local', 'pin')) && !(await inStorage('session', 'pin')).sealed && (await lockAsks()) === 'pw', 'turned off, the password is asked again')

await browser.close()
log(failures ? `${failures} FAILED` : 'all passed')
process.exit(failures ? 1 : 0)

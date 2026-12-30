// Signing in by itself and the account picker (lib/auto.js, picker.html), end to end against a local server and
// site.mjs, in Chrome or Firefox: the picker on a login page and a pick that signs in; Sign in automatically with
// one login, and its loop guard on a password the page keeps refusing; a sign-in in steps (username, password,
// one-time code, each with a Next in no form) from one pick; a code step on its own modelled on Google's 2-Step
// Verification, by itself and from the popup's Fill; two accounts' logins for one site (the picker asks, every
// time); and "Sign in with Google" on another site, remembered and offered next time. With PAIRED=1
// (Chrome), the same through a stand-in for the desktop app (fake-app.mjs) over native messaging instead of the
// extension's own accounts, and a card from the app's vaults filled from the popup. Either way, the list of cards under
// a page's card field.
//   node autofill.mjs chrome|firefox <dist dir> <server> <secret key> <password> <shots dir>
// CHROME_PATH / FIREFOX_PATH: the browser; BOB_SK: bob's Secret Key (run.sh's seed); DARK=1 for dark screenshots.
import puppeteer from 'puppeteer-core'
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { providers } from './providers.mjs'
import { codes } from './totp.mjs'

const [name, dist, server, secretKey, password, shots] = process.argv.slice(2)
const FIREFOX = name === 'firefox'
const PAIRED = Boolean(process.env.PAIRED)
const SITE = 'http://localhost:8090'
const OTHER = 'http://127.0.0.1:8091'
const theme = process.env.DARK ? 'dark' : 'light'
const tag = `[${name}${PAIRED ? ' paired' : ''}]`
mkdirSync(shots, { recursive: true })
let failures = 0
const check = (ok, what) => (ok ? console.log(tag, 'ok  ', what) : (failures++, console.log(tag, 'FAIL', what)))
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

const tmp = mkdtempSync(join(tmpdir(), 'pt-autofill-'))
process.on('exit', () => rmSync(tmp, { recursive: true, force: true }))
process.env.MAC_CHROMIUM_TMPDIR = tmp // Chrome's own temp files go with it
const profile = join(tmp, 'profile')
const appLog = join(tmp, 'app.log')
writeFileSync(appLog, '')
const many = join(tmp, 'many')
const keys = join(tmp, 'keys')
const ways = join(tmp, 'ways')
if (PAIRED) {
  // The pairing's permission, which the settings page asks for, granted up front.
  const m = JSON.parse(readFileSync(join(dist, 'manifest.json'), 'utf8'))
  m.permissions.push('nativeMessaging')
  writeFileSync(join(dist, 'manifest.json'), JSON.stringify(m))
}
const browser = await puppeteer.launch({
  browser: FIREFOX ? 'firefox' : 'chrome',
  executablePath: FIREFOX ? process.env.FIREFOX_PATH : process.env.CHROME_PATH,
  headless: !process.env.HEADFUL,
  enableExtensions: true,
  pipe: !FIREFOX,
  userDataDir: FIREFOX ? undefined : profile,
  env: { ...process.env, FAKE_APP_LOG: appLog, FAKE_APP_MANY: many, FAKE_APP_KEYS: keys, FAKE_APP_WAYS: ways },
  args: FIREFOX ? [] : ['--window-size=1200,900', '--no-sandbox', `--proxy-server=https=127.0.0.1:${await providers()}`, '--ignore-certificate-errors', `--force-dark-mode=${theme === 'dark'}`],
  extraPrefsFirefox: {
    'extensions.webextensions.uuids': JSON.stringify({ 'plaintext@getplaintext.org': 'b7d3f0a2-1c4e-4f5a-9b8c-0d1e2f3a4b5c' }),
    'ui.systemUsesDarkTheme': theme === 'dark' ? 1 : 0,
    'layout.css.prefers-color-scheme.content-override': theme === 'dark' ? 0 : 1,
  },
})
const { id } = await browser.installExtension(dist) // an Extension since puppeteer 26
if (PAIRED) {
  const host = join(tmp, 'fake-app.sh')
  writeFileSync(host, `#!/bin/sh\nexec "${process.execPath}" "${join(import.meta.dirname, 'fake-app.mjs')}" "$@"\n`)
  chmodSync(host, 0o755)
  mkdirSync(join(profile, 'NativeMessagingHosts'), { recursive: true })
  writeFileSync(join(profile, 'NativeMessagingHosts', 'com.borodutch.plaintext.json'), JSON.stringify({ name: 'com.borodutch.plaintext', description: 'fake Plaintext app', path: host, type: 'stdio', allowed_origins: [`chrome-extension://${id}/`] }))
}
const setup = await (await browser.waitForTarget((t) => t.type() !== 'tab' && t.url().endsWith('/setup.html'), { timeout: 15000 })).asPage()
await setup.setViewport({ width: 800, height: 1000 })
await setup.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: theme }]).catch(() => {})
/** Run `fn` in the settings page, an extension page with the background's storage. */
const ext = (fn, ...args) => setup.evaluate(fn, ...args)
const ask = (msg) => ext((msg) => chrome.runtime.sendMessage(msg), msg)
const prefs = (v) => ext((v) => chrome.storage.local.set({ autofill: { ...v, v: 2 } }), v)
/** Every tab's sign-in forgotten: a new one in the same tab within 2 minutes would otherwise be taken for the page
 *  coming back to its form (the loop guard). */
const fresh = () => ext(async () => {
  const s = await chrome.storage.session.get(null)
  await chrome.storage.session.remove(Object.keys(s).filter((k) => /^(filled|picker|idp|out):/.test(k)))
})
/** That, and the sites' last-used logins, Not now, never here and Google. */
const forget = async () => {
  await ext(() => chrome.storage.local.remove(['used', 'quiet', 'never', 'google']))
  await fresh()
}

if (PAIRED) {
  await ext(() => chrome.storage.local.set({ app: { id: '0'.repeat(32), secret: '1'.repeat(64) } }))
  await sleep(500)
} else {
  const add = (sk, pw) => ask({ action: 'add', server, secretKey: sk, password: pw })
  const r = await add(secretKey, password)
  check(r?.ok?.username === 'alice', `alice signs in (${JSON.stringify(r?.error ?? r?.ok?.username)})`)
}

// The settings: both switches on by default.
await setup.reload()
await setup.waitForSelector('#auto')
check((await setup.$eval('#picker', (e) => e.checked)) && (await setup.$eval('#auto', (e) => e.checked)), 'the picker and Sign in automatically are on by default')
await (await setup.$('#fill-h')).scrollIntoView()
await setup.screenshot({ path: `${shots}/01-settings-${theme}.png` })

const site = await browser.newPage()
await site.setViewport({ width: 1000, height: 760 })
await site.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: theme }]).catch(() => {})
/** The picker's frame in the site's page, once it lists something, or null. */
async function picker(timeout = 8000) {
  for (const end = Date.now() + timeout; Date.now() < end; await sleep(200)) {
    // (Closed, it's kept out of sight for the next time.)
    // (In a frame of the page the box may be out of the page's own tree, so there the list itself says whether it shows.)
    const list = site.frames().find((f) => f.url().includes('/picker.html'))
    const inner = list && list.parentFrame() !== site.mainFrame()
    const f = (inner ? await list.evaluate(() => innerHeight).catch(() => 0) : (await ownBox((n) => attr(n, 'class') === 'picker'))?.h) > 1 && list
    // (A person doesn't click within a moment of the list showing, and Chrome says it's seen only after that.)
    if (f && (await f.$('.pick, .empty').catch(() => null))) return sleep(300).then(() => f)
  }
  return null
}
const titles = (f) => f.$$eval('.pick .title', (e) => e.map((x) => x.textContent))
const waitUrl = (re, timeout = 10000) => site.waitForFunction((re) => new RegExp(re).test(location.href), { timeout }, re.source).then(() => true, () => false)
const got = () => site.$eval('#got', (e) => e.textContent).catch(() => '')
const asked = (action) => readFileSync(appLog, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l)).filter((a) => a.action === action)
const codeOk = (text) => codes().some((c) => text.includes(c))
/** The box of Plaintext's own element in the page that `match` picks (it lives in a closed shadow root, which the
 *  DevTools protocol sees into), as { x, y, w, h }, or null. */
async function ownBox(match) {
  const c = await site.createCDPSession()
  try {
    const { root } = await c.send('DOM.getDocument', { depth: -1, pierce: true })
    const walk = (n) => {
      if (match(n)) return n
      for (const k of [...(n.shadowRoots ?? []), ...(n.children ?? [])]) {
        const f = walk(k)
        if (f) return f
      }
      return null
    }
    const n = walk(root)
    if (!n) return null
    const q = (await c.send('DOM.getBoxModel', { backendNodeId: n.backendNodeId }).catch(() => null))?.model?.border
    return q && { x: q[0], y: q[1], w: q[2] - q[0], h: q[5] - q[1] }
  } finally {
    await c.detach().catch(() => {})
  }
}
const attr = (n, name) => n.attributes?.[n.attributes.indexOf(name) + 1]
const ownButton = (text) => ownBox((n) => n.nodeName === 'BUTTON' && n.children?.some((t) => t.nodeValue === text))
async function pickRow(f, title) {
  const rows = await f.$$('.pick')
  for (const r of rows) if ((await r.$eval('.title', (e) => e.textContent)) === title) return r.click()
  throw new Error(`no row ${title}`)
}
/** What the list says and shows after a pick, for a failed check. */
const listSays = async (f) => f && f.evaluate(() => `${document.querySelector('#msg').textContent} [${document.querySelector('#rows').textContent}]`)
/** Pick a login and sign in with it: with Sign in automatically on, off till then so the page waits for the pick. */
async function signIn(f, title) {
  await prefs({ auto: true, picker: true })
  return pickRow(f, title)
}

// ---------- One login: the picker, then Sign in automatically ----------

await prefs({ auto: false, picker: true })
await site.goto(`${SITE}/login`)
let f = await picker()
// (The stand-in app has a second login for the site, Second shop.)
check(f && (await titles(f)).join() === (PAIRED ? 'Demo shop,Second shop' : 'Demo shop'), `the picker offers the site's logins (${f && (await titles(f))})`)
await sleep(400)
await site.screenshot({ path: `${shots}/02-picker-one-${theme}.png` })
// Sign in automatically off: a pick fills, and the person presses the page's button.
const says = f && (await f.$$eval('.pick', (e) => e[0].getAttribute('aria-label')))
if (f) await pickRow(f, 'Demo shop')
await sleep(1500)
const both = await site.evaluate(() => [...document.querySelectorAll('input')].map((e) => e.value).join())
check(site.url().endsWith('/login') && both === 'alice@example.com,hunter2-demo' && says === 'Fill Demo shop, alice@example.com', `Sign in automatically off: a pick only fills (${says}: ${both})`)
check(!(await picker(1500)), 'and the list stays closed')
await forget()
await site.goto(`${SITE}/login`)
f = await picker()
if (f) await signIn(f, 'Demo shop')
check((await waitUrl(/\/welcome/)) && (await got()) === 'alice@example.com', 'a pick fills and signs in')

// The same tab, moments later: the loop guard takes it for the form coming back, so the picker asks.
await prefs({ auto: true, picker: true })
await site.goto(`${SITE}/login`)
check((await picker()) && site.url().endsWith('/login'), 'the same step again within 2 minutes: no sign-in by itself, the picker asks')
await fresh()
await site.goto(`${SITE}/login`)
if (PAIRED) {
  // Several logins: asked every time, whichever was used last (#1955). (A pick, so that the page below is signed in.)
  f = await picker()
  check(f && site.url().endsWith('/login') && (await titles(f)).join() === 'Demo shop,Second shop', `Sign in automatically with two logins: the picker asks, the last used on top (${f && (await titles(f))})`)
  if (f) await pickRow(f, 'Demo shop')
  await waitUrl(/\/welcome/)
} else {
  check((await waitUrl(/\/welcome/)) && (await got()) === 'alice@example.com', 'Sign in automatically: one login, signed in as the page opens')
  // In a frame of the page's own too.
  await fresh()
  await site.goto(`${SITE}/framed-short`)
  const inside = () => site.evaluate(() => document.querySelector('iframe#in').contentWindow.location.pathname)
  for (let i = 0; i < 40 && (await inside()) !== '/welcome'; i++) await sleep(200)
  check((await inside()) === '/welcome' && site.url().endsWith('/framed-short'), `and in a frame of the page's own (${await inside()})`)
  await fresh()
  await site.goto(`${SITE}/login`)
  await waitUrl(/\/welcome/)
}
// Signing out: nothing signs in by itself on the site in this tab for a while.
await fresh()
await site.click('#out')
await waitUrl(/\/login/)
check((await picker()) && site.url().endsWith('/login'), 'after Sign out: no sign-in by itself, the picker asks')

// What it leaves alone, with Sign in automatically on: a password asked again before a deletion (its button deletes),
// a password field the page covers, a form that posts to another site. Nothing is sent, nothing goes into hidden fields.
for (const [path, what] of [['/reauth', 'a re-auth form whose button deletes the account'], ['/covered-login', 'a covered password field'], ['/offsite', 'a form posting to another site'], ['/news/login', "a newsletter's box on a page of ways to sign in"], ['/over/login', 'a sign-up over a Log in button'], ['/login/reset', 'a password being reset'], ['/login/new', 'a password for a new account'], ['/login/workspace', 'a box for a workspace, not a username']]) {
  await fresh()
  await site.goto(`${SITE}${path}`)
  await sleep(2500)
  const pw = await site.$eval('[name=password]', (e) => e.value).catch(() => '?')
  check(site.url().endsWith(path) && (path === '/reauth' || pw === ''), `nothing sent by itself: ${what} (${site.url()}, password ${pw ? 'filled' : 'empty'})`)
}

// A page that lays something see-through over the list and lets the click through doesn't get a pick (Chrome's
// IntersectionObserver v2), even when it takes the cover away right after.
await fresh()
await prefs({ auto: false, picker: true })
await site.goto(`${SITE}/login`)
f = await picker()
await site.evaluate(() => {
  const c = Object.assign(document.createElement('div'), { id: 'cover', popover: 'manual' })
  c.style.cssText = 'all: unset; position: fixed; inset: 0; background: #fff; opacity: 0.02; pointer-events: none'
  document.body.append(c)
  c.showPopover()
})
await sleep(400)
if (f) await pickRow(f, 'Demo shop')
await site.evaluate(() => document.getElementById('cover').remove())
await sleep(1500)
const warned = f ? await f.$eval('#msg', (e) => e.textContent).catch(() => '') : ''
check(site.url().endsWith('/login') && /over this list/.test(warned), `a covered list: no pick (${site.url()}, ${warned})`)

// The mark sits left of the page's own button drawn over the field's end (a show-password eye).
await prefs({ auto: false, picker: false })
await site.goto(`${SITE}/eye`)
await site.focus('[name=password]')
await sleep(400)
const eyeBox = await site.$eval('#eye', (e) => e.getBoundingClientRect().toJSON())
const markBox = await ownBox((n) => n.nodeName === 'BUTTON' && attr(n, 'class') === 'mark')
check(markBox && markBox.x + markBox.w <= eyeBox.left && markBox.x > eyeBox.left - 60, `the mark is left of the page's show-password button (${JSON.stringify(markBox)} vs ${eyeBox.left})`)
await site.screenshot({ path: `${shots}/02a-mark-eye-${theme}.png` })

// Locked: the picker stays closed and nothing signs in. The page shows "Sign in with Plaintext?" in its corner; the
// mark in the field opens the picker, offering to unlock; Unlock in the prompt signs in once Plaintext is open.
if (!PAIRED) {
  await fresh()
  await ask({ action: 'lock' })
  await prefs({ auto: true, picker: true })
  await site.goto(`${SITE}/login`)
  check(!(await picker(2500)) && site.url().endsWith('/login'), 'locked: the picker doesn\'t open by itself')
  const unlockBtn = await ownButton('Unlock')
  check(Boolean(unlockBtn), 'locked: the page shows Plaintext\'s prompt with Unlock')
  await site.screenshot({ path: `${shots}/02c-locked-prompt-${theme}.png` })
  const at = await site.$eval('input', (e) => {
    e.focus()
    const r = e.getBoundingClientRect()
    return { x: r.right - 17, y: r.top + r.height / 2 }
  })
  await sleep(500)
  await site.mouse.click(at.x, at.y)
  f = await picker()
  check(f && (await titles(f)).join() === 'Unlock Plaintext' && site.url().endsWith('/login'), `locked: the mark opens it, offering Unlock (${f && (await titles(f))})`)
  await sleep(300)
  await site.screenshot({ path: `${shots}/02b-picker-locked-${theme}.png` })
  // Unlock in the prompt (it opens the toolbar popup, where the password goes): unlocked, the page signs in by itself.
  const b = await ownButton('Unlock')
  if (b) await site.mouse.click(b.x + b.w / 2, b.y + b.h / 2)
  await sleep(800)
  const u = await ask({ action: 'unlock', password })
  check(u?.ok?.some?.((x) => x.ok), 'unlocked again')
  check((await waitUrl(/\/welcome/)) && (await got()) === 'alice@example.com', `Unlock in the prompt: once unlocked, the page signs in (${site.url()})`)
  for (const t of await browser.targets()) if (t.url().includes('/popup.html')) await (await t.asPage()).close().catch(() => {})
  await prefs({ auto: false, picker: true })
}

// A password the page keeps refusing: one try by itself, then the picker.
await forget()
await prefs({ auto: true, picker: true })
await site.goto(`${SITE}/steps/password?u=alice@example.com&fail=1`)
await sleep(4000)
const tries = await site.evaluate(() => Number(sessionStorage.tries ?? 0))
f = await picker(4000)
check(tries === 1 && f, `the loop guard: submitted once (${tries}), then the picker asks`)
await site.screenshot({ path: `${shots}/03-picker-after-loop-${theme}.png` })
await site.evaluate(() => sessionStorage.clear())

// ---------- Steps: one pick goes through username, password and code ----------

await forget()
await prefs({ auto: false, picker: true })
await site.goto(`${SITE}/steps/user`)
f = await picker()
check(f && (await titles(f)).includes('Demo shop'), 'the picker on a username-first page')
if (f) await signIn(f, 'Demo shop')
check((await waitUrl(/\/steps\/done/, 15000)) && codeOk(await got()) && (await got()).startsWith('alice@example.com'), `one pick: username, Next, password, Next, code, Next (${await got()})`)

// Sign-in pages as real sites make them (site.mjs): each offers the picker, and a pick signs in.
for (const [path, what] of [['/platform/login', "a username known only by its label (AWS's)"], ['/bank/login', 'the only field of a page that signs in'], ['/in-or-up', 'one step that signs in or up'], ['/Account/Login', "a login's password marked as a new one (confused.com's)"], ['/see-through', "a button drawn by the text under it (Amazon's)"], ['/x/login', "a see-through password box and a button that shows later (X's)"], ['/epic/login', "a password box off the page (Epic's)"], ['/icon/login', "a button that's just an icon (Ubiquiti's)"], ['/icon-eye/login', 'an icon that shows the password beside the real button'], ['/outside/login', "a button outside a form whose own is hidden (Orange's)"], ['/two-forms', 'a login beside a sign-up form'], ['/readonly/login', 'a password read-only until the focus'], ['/keyed/login', 'a button that wakes on a key'], ['/human/login', "a captcha's button before the real one"], ['/up-or-in', 'one button for signing up or in'], ['/hello', '"Username or email" on a page that says Welcome'], ['/danish/login', 'a Danish page, its password marked as a new one']]) {
  await forget()
  await prefs({ auto: false, picker: true })
  await site.goto(`${SITE}${path}`)
  f = await picker()
  if (f) await signIn(f, 'Demo shop')
  const done = f && (await waitUrl(/\/(welcome|steps\/done)/, 15000))
  check(done && (await got()).startsWith('alice@example.com'), `${what}: the picker, and a pick signs in (${f ? site.url() : 'no picker'})`)
}

// AWS's code step: a pick puts the code in the box that says "MFA code" only in its label, not the username.
await forget()
await prefs({ auto: false, picker: true })
await site.goto(`${SITE}/platform/code/login`)
f = await picker()
if (f) await signIn(f, 'Demo shop')
check(f && (await waitUrl(/\/steps\/done/)) && codeOk(await got()), `a code box known only by its label (AWS's): a pick fills the code (${f ? (await got()) || site.url() : 'no picker'})`)

// A page whose script hasn't taken the form over yet: the browser would send it itself, the password in the address.
for (const path of ['/hydrating', '/hydrating-stopped', '/hydrating-inside', '/hydrating-hidden', '/by-script']) {
  await forget()
  await prefs({ auto: false, picker: true })
  const asks = []
  const see = (r) => asks.push(r.url())
  await site.goto(`${SITE}${path}`)
  site.on('request', see)
  f = await picker()
  if (f) await signIn(f, 'Demo shop')
  await sleep(4500)
  site.off('request', see)
  if (path === '/hydrating') check((await got()) === 'sent ' && !asks.some((u) => /[?&]/.test(u)), `a form not taken over yet: held back, then sent once by the page (${await got()}, ${asks})`)
  else if (path === '/by-script') check((await got()) === 'pressed ', `a javascript: form is pressed once (${await got()})`)
  else check(f && !asks.some((u) => /hunter2/.test(u)) && !site.url().includes('hunter2'), `${path}: no password in the address (${site.url()})`)
}

// "Username or email" on a page that says nothing of signing in: the list, and nothing by itself.
if (!PAIRED) {
  await forget()
  await prefs({ auto: true, picker: true })
  await site.goto(`${SITE}/gift`)
  f = await picker()
  await sleep(1500)
  check(f && site.url().endsWith('/gift') && (await site.$eval('[name=email]', (e) => e.value)) === '', `a field for whom a gift goes to: nothing by itself (${site.url()})`)
}

// A company's sign-in in a frame from another of its addresses (providers.mjs: Plex's), and the same frame in a page that
// isn't the company's, which gets nothing.
if (PAIRED) {
  await forget()
  await site.goto('https://www.plex.tv/sign-in')
  f = await picker()
  if (f) await sleep(400)
  await site.screenshot({ path: `${shots}/03b-picker-frame-${theme}.png` })
  if (f) await signIn(f, 'Demo shop')
  await sleep(2500)
  const inFrame = async () => {
    const s = site.frames().find((x) => x.url().startsWith('https://app.plex.tv/'))
    return s ? s.evaluate(() => document.querySelector('#got')?.textContent ?? [...document.querySelectorAll('input')].map((i) => i.value).join()) : 'no frame'
  }
  check((await inFrame()) === 'signed in: alice@example.com', `a sign-in framed from the company's other address: the picker, and a pick signs in (${await inFrame()}, ${await listSays(f).catch(() => 'list gone')})`)
  await forget()
  await site.goto('https://plex.example/sign-in')
  check(!(await picker(3000)) && (await inFrame()) === ',', `the same frame in another company's page: nothing (${await inFrame()})`)
}

// A code step on its own (Google's 2-Step Verification): the login the page names by its email.
await forget()
await prefs({ auto: true, picker: true })
await site.goto(`${SITE}/steps/code?u=alice@example.com`)
check((await waitUrl(/\/steps\/done/)) && codeOk(await got()), `Google-style code step: the named login's code, and Next (${await got()})`)

// Google's list of ways to prove it's you: its Authenticator, by itself in a sign-in Plaintext runs, and never otherwise.
await forget()
await site.goto(`${SITE}/steps/password?u=alice@example.com&ways=1`)
check((await waitUrl(/\/steps\/done/, 15000)) && codeOk(await got()), `Google's list of ways: the Authenticator, then its code (${(await got()) || site.url()})`)
await site.goto(`${SITE}/steps/ways?u=alice@example.com`)
check(!(await waitUrl(/\/steps\/(code|done)/, 3000)), 'back on the list after the code: the person chooses')
await forget()
await site.goto(`${SITE}/steps/ways?u=alice@example.com`)
check(!(await waitUrl(/\/steps\/(code|done)/, 3000)), 'the list in a sign-in Plaintext has no part in: the person chooses')

// The code page from the popup's Fill (it once said "couldn't find a login form" there).
await forget()
await prefs({ auto: false, picker: false })
await site.goto(`${SITE}/steps/code?u=alice@example.com`)
// Sign in automatically on only now, so the page didn't sign in as it loaded: the popup's Fill then signs in too.
await sleep(1000)
await prefs({ auto: true, picker: false })
await site.bringToFront()
await ext(async () => {
  const [t] = await chrome.tabs.query({ url: ['http://localhost/*'] })
  await chrome.windows.create({ url: `popup.html?tab=${t.id}`, type: 'popup', width: 360, height: 600, focused: false })
})
const p = await (await browser.waitForTarget((t) => t.type() !== 'tab' && t.url().includes('/popup.html'), { timeout: 10000 })).asPage()
await p.waitForSelector('.row', { timeout: 15000 })
await p.evaluate(() => [...document.querySelectorAll('.row')].find((r) => r.querySelector('.title').textContent === 'Demo shop')?.querySelector('button.primary')?.click())
// The popup's Fill signs in too: it fills the code and presses Next, as a pick in the picker does.
const said = await p.$eval('#status', (e) => e.textContent).catch(() => '')
check((await waitUrl(/\/steps\/done/)) && codeOk(await got()), `the popup's Fill on the code step fills the code and presses Next (${(await got()) || said})`)
await p.close().catch(() => {})

// ---------- Two logins for the site ----------

if (PAIRED) {
  // fake-app.mjs holds two logins for the site (Demo shop and Second shop).
  await forget()
  await prefs({ auto: true, picker: true })
  await site.goto(`${SITE}/login`)
  f = await picker()
  check(f && (await titles(f)).length === 2, `two logins: the picker asks (${f && (await titles(f))})`)
  await sleep(400)
  await site.screenshot({ path: `${shots}/04-picker-two-${theme}.png` })
  if (f) await pickRow(f, 'Second shop')
  check((await waitUrl(/\/welcome/)) && (await got()) === 'second@example.com', 'a pick of the second login signs in with it')
  await fresh()
  await site.goto(`${SITE}/login`)
  f = await picker()
  check(f && site.url().endsWith('/login') && (await titles(f)).join() === 'Second shop,Demo shop', `then the picker asks again, the last used on top (${f && (await titles(f))})`)
  // Minutes after a sign-in in steps, its first page again in the same tab: another account may be meant, so it asks.
  await forget()
  await site.goto(`${SITE}/steps/user`)
  f = await picker()
  if (f) await pickRow(f, 'Demo shop')
  check((await waitUrl(/\/steps\/done/, 15000)) && (await got()).startsWith('alice@example.com'), `a sign-in in steps goes on with the login picked (${await got()})`)
  await ext(async () => {
    const s = await chrome.storage.session.get(null)
    for (const [k, v] of Object.entries(s)) if (k.startsWith('filled:')) await chrome.storage.session.set({ [k]: { ...v, steps: Object.fromEntries(Object.entries(v.steps ?? {}).map(([n, at]) => [n, at - 3 * 60_000])) } })
  })
  await site.goto(`${SITE}/steps/user`)
  f = await picker()
  check(f && site.url().endsWith('/steps/user'), `its first page again minutes later: the picker asks (${site.url()})`)
  if (f) await pickRow(f, 'Demo shop')
  check((await waitUrl(/\/steps\/done/, 15000)) && (await got()).startsWith('alice@example.com'), `and a pick of the same login goes through every step again (${await got()})`)

  // A card from the app's vaults, filled from the popup on a checkout page (in view: a tall page), never its PIN.
  await prefs({ auto: false, picker: false })
  const view = site.viewport()
  await site.setViewport({ width: 1200, height: 2400 })
  await site.goto(`${SITE}/checkout`)
  await site.bringToFront()
  await ext(async () => {
    const [t] = await chrome.tabs.query({ url: ['http://localhost/*'] })
    await chrome.windows.create({ url: `popup.html?tab=${t.id}`, type: 'popup', width: 360, height: 600, focused: false })
  })
  const p = await (await browser.waitForTarget((t) => t.type() !== 'tab' && t.url().includes('/popup.html'), { timeout: 10000 })).asPage()
  await p.waitForSelector('.row button.primary', { timeout: 15000 })
  await p.evaluate(() => [...document.querySelectorAll('.row')].find((r) => r.querySelector('.title').textContent === 'Demo Visa')?.querySelector('button.primary')?.click())
  for (let t = 0; t < 50 && (await site.$eval('[name=cardnumber]', (e) => e.value)) === ''; t++) await sleep(100)
  const form = await site.evaluate(() => Object.fromEntries([...document.querySelectorAll('input, select')].map((e) => [e.name, e.value])))
  check(form.cardnumber === '4111111111111111' && form.cvc === '123' && form.exp_year === '2029' && form.cardpin === '' && !Object.values(form).includes('9876'), `a card from the app fills, never its PIN (${form.cardnumber})`)
  await p.close().catch(() => {})
  await site.setViewport(view)

  // New login through the app, which makes its id: one it refused may be kept there all the same (the Windows app
  // out of storage), so Save turns off rather than add it twice.
  await ext(async () => {
    const [t] = await chrome.tabs.query({ url: ['http://localhost/*'] })
    await chrome.windows.create({ url: `popup.html?tab=${t.id}`, type: 'popup', width: 360, height: 600, focused: false })
  })
  const np = await (await browser.waitForTarget((t) => t.type() !== 'tab' && t.url().includes('/popup.html'), { timeout: 10000 })).asPage()
  await np.waitForSelector('[aria-label="New login"]', { timeout: 15000 })
  await np.click('[aria-label="New login"]')
  await np.waitForSelector('#e-title')
  await np.$eval('#e-title', (e) => (e.value = ''))
  await np.type('#e-title', 'Kept shop')
  await np.click('.editor button[type=submit]')
  await np.waitForFunction(() => document.querySelector('.editor .error')?.textContent, { timeout: 5000 }).catch(() => {})
  const kept = readFileSync(appLog, 'utf8').trim().split('\n').map((l) => JSON.parse(l)).filter((a) => a.action === 'addLogin' && a.title === 'Kept shop')
  check((await np.$eval('.editor .error', (e) => e.textContent)) === 'Your account is out of storage.' && (await np.$eval('.editor button[type=submit]', (b) => b.disabled)) && kept.length === 1 && kept[0].id == null, 'a New login the app refused turns Save off, so a second Save can’t add it twice')
  await np.close().catch(() => {})
} else if (process.env.BOB_SK) {
  const r = await ask({ action: 'add', server, secretKey: process.env.BOB_SK, password: "bob's own password" })
  check(r?.ok?.username === 'bob', 'bob signs in too')
  await forget()
  await prefs({ auto: true, picker: true })
  await site.goto(`${SITE}/login`)
  f = await picker()
  check(f && (await titles(f)).length === 2 && site.url().endsWith('/login'), `two logins: no sign-in by itself, the picker asks (${f && (await titles(f))})`)
  await sleep(400)
  await site.screenshot({ path: `${shots}/04-picker-two-${theme}.png` })
  // The keyboard: ↓ from the field into the list, ↓ again, Enter.
  await site.focus('[name=email]')
  await site.keyboard.press('ArrowDown')
  await sleep(300)
  await site.keyboard.press('ArrowDown')
  await sleep(200)
  await site.screenshot({ path: `${shots}/05-picker-keyboard-${theme}.png` })
  await site.keyboard.press('Enter')
  check((await waitUrl(/\/welcome/)) && (await got()) === 'bob@example.com', `keyboard pick of the second login (${await got()})`)
  await fresh()
  await site.goto(`${SITE}/login`)
  f = await picker()
  check(f && site.url().endsWith('/login') && (await f.$eval('.pick', (e) => e.textContent)).includes('bob@example.com'), 'then the picker asks again, the last used on top')
}

// ---------- A field the page focused itself, and a button that waits for it (Apple's sign-in) ----------

await forget()
await prefs({ auto: false, picker: true })
await site.goto(`${SITE}/steps/waiting`)
f = await picker()
const early = await ownBox((n) => n.nodeName === 'BUTTON' && attr(n, 'class') === 'mark')
const box = await site.$eval('#u', (e) => e.getBoundingClientRect().toJSON())
check(early && early.x > box.left && early.x + early.w <= box.right && Math.abs(early.y + early.h / 2 - (box.top + box.bottom) / 2) < 3, `the mark is in a field that had the focus before Plaintext looked (${JSON.stringify(early)})`)
if (f) await signIn(f, 'Demo shop')
check((await waitUrl(/\/steps\/done/)) && codeOk(await got()), `a pick fills it and presses the button that was disabled till then (${site.url()})`)

// ---------- Passkeys in the list ----------

const row = (f) => f.$$eval('.pick', (e) => e.map((x) => [...x.querySelectorAll('.title, .sub')].map((y) => y.textContent).join(' | ')))
if (PAIRED) {
  writeFileSync(keys, '')
  await ext(() => chrome.runtime.sendMessage({ action: 'status' }))
  await sleep(500)
  // The page waits for one: both of the login's are offered, over its password, even with Sign in automatically on.
  for (const [path, how] of [['/key', 'the page waits for a passkey'], ['/key-button', 'the page has a passkey button'], ['/key-late', "a passkey button that shows late (GitHub's)"], ['/key-later', 'one that comes later still']]) {
    await forget()
    await prefs({ auto: path !== '/key-later', picker: true })
    await site.goto(`${SITE}${path}`)
    f = await picker()
    if (path === '/key-later') await sleep(4000)
    const all = f && (await row(f))
    check(all?.join(' / ') === 'alice@example.com | Passkey · Demo shop / alice-at-work | Passkey · Demo shop / alice@example.com | Demo shop / Second shop | second@example.com' && site.url().endsWith(path), `${how}: a row for each (${all?.join(' / ')})`)
    await sleep(400)
    await site.screenshot({ path: `${shots}/14-passkeys${path.replace('/', '-')}-${theme}.png` })
    if (f) await pickRow(f, 'alice-at-work')
    await site.waitForFunction(() => document.querySelector('#got').textContent, { timeout: 8000 }).catch(() => {})
    const a = asked('passkeyGet').at(-1)
    check((await got()) === `passkey ${Buffer.from('demo-key-1').toString('base64url')} alice-at-work` && a?.pick?.credential === Buffer.from('demo-key-1').toString('base64url') && a.pick.seen === true && a.active === true, `${how}: a pick signs in with that one, whatever the page puts on it (${await got()}, ${JSON.stringify(a)})`)
    check(!(await picker(500)), `${how}: and the list closes`)
  }
  // A no in the app: the page goes on waiting, and another pick works.
  writeFileSync(keys, 'no')
  await forget()
  await site.goto(`${SITE}/key`)
  f = await picker()
  if (f) await pickRow(f, 'alice@example.com')
  await sleep(1500)
  check((await got()) === '' && (await picker(500)), `a no: the page goes on waiting, and the list stays (${await got()})`)
  writeFileSync(keys, '')
  if (f) await pickRow(f, 'alice@example.com')
  await site.waitForFunction(() => document.querySelector('#got').textContent, { timeout: 8000 }).catch(() => {})
  check((await got()).endsWith(' alice@example.com'), `then a yes (${await got()})`)
  // And its password, on the same page.
  await forget()
  await prefs({ auto: true, picker: true })
  await site.goto(`${SITE}/key`)
  f = await picker()
  if (f) await (await f.$$('.pick'))[2].click()
  check((await waitUrl(/\/welcome/)) && (await got()) === 'alice@example.com', `the password is there to pick too (${site.url()}, ${await listSays(f).catch(() => 'list gone')})`)
  // A page that names the passkeys it takes learns nothing of them: the browser's own suggestions, and only the passwords here.
  await forget()
  await site.goto(`${SITE}/login`)
  await site.evaluate((id) => void navigator.credentials.get({ mediation: 'conditional', publicKey: { challenge: new Uint8Array(16), rpId: 'localhost', allowCredentials: [{ type: 'public-key', id: Uint8Array.from(atob(id), (c) => c.charCodeAt(0)) }] } }).catch(() => {}), Buffer.from('demo-key-0').toString('base64'))
  await sleep(1000)
  f = await picker()
  check(f && (await titles(f)).join() === 'Demo shop,Second shop', `one that names the passkeys it takes: none in the list (${f && (await titles(f))})`)
  // Gone elsewhere: the next page has no passkey waiting.
  await site.goto(`${SITE}/key`)
  await picker()
  await forget()
  await site.goto(`${SITE}/login`)
  await sleep(500)
  check(!(await ext(async () => Object.keys(await chrome.storage.session.get(null)).some((k) => k.startsWith('passkey:')))), 'the page left: nothing waits any more')
  rmSync(keys)
}

// ---------- A login in a frame of the page's own ----------

{
  const short = (path = '/login') => site.frames().find((x) => x.url() === SITE + path)
  const typed = (x) => x.$$eval('input', (a) => a.map((i) => i.value).join())
  const box = () => ownBox((n) => attr(n, 'class') === 'picker')
  // The list is the page's, over it, under the field where the frame shows it.
  for (const path of ['/framed-short', '/framed-deep']) {
    await forget()
    await prefs({ auto: false, picker: true })
    await site.goto(`${SITE}${path}`)
    f = await picker()
    // (In the corner until the person is in the field.)
    await short().click('[name=email]')
    await sleep(400)
    check(f && f.parentFrame() === site.mainFrame() && (await titles(f))[0] === 'Demo shop', `${path}: the list, in the page (${f && (await titles(f))})`)
    const [b, e] = [await box(), await (await short().$('[name=email]')).boundingBox()]
    check(b && Math.abs(b.y + 8 - (e.y + e.height)) < 3 && Math.abs(b.x + 14 - e.x) < 3, `${path}: right under the field (${JSON.stringify([b, e])})`)
    await sleep(400)
    await site.screenshot({ path: `${shots}/15${path.replace('/', '-')}-${theme}.png` })
    if (path === '/framed-short') {
      await site.evaluate(() => scrollBy(0, 40))
      await sleep(400)
      const [c, g] = [await box(), await (await short().$('[name=email]')).boundingBox()]
      check(c && Math.abs(c.y + 8 - (g.y + g.height)) < 3 && Math.abs(c.y - b.y) > 20, `it goes along as the page scrolls (${JSON.stringify([c, g])})`)
      await site.mouse.click(5, 5)
      check(!(await picker(500)), 'a click in the page closes it')
      await short().click('[name=email]')
      f = await picker()
      check(f, 'a click into the field brings it back')
    }
    if (f) await signIn(f, 'Demo shop')
    await sleep(1500)
    const done = site.frames().find((x) => x.url() === `${SITE}/welcome`)
    check(site.url().endsWith(path) && done && (await done.$eval('#got', (e) => e.textContent)) === 'alice@example.com', `${path}: a pick signs in there (${site.frames().map((x) => x.url())}, ${await listSays(f).catch(() => 'list gone')})`)
  }
  // The frame taken away: so is the list.
  await forget()
  await prefs({ auto: false, picker: true })
  await site.goto(`${SITE}/framed-short`)
  await picker()
  await site.evaluate(() => document.querySelector('iframe#in').remove())
  await sleep(500)
  check(!(await box()) && !site.frames().some((x) => x.url().includes('/picker.html')), 'the frame gone, the list goes too')
  // One the page opens: nothing till then, the list once it shows, and gone as the page hides it again.
  await forget()
  await site.goto(`${SITE}/framed-later`)
  check(!(await picker(2500)), 'a frame out of sight: nothing')
  await site.click('#open')
  check(await picker(), 'the page shows it: the list')
  await site.evaluate(() => document.querySelector('#open').click())
  await sleep(1500)
  check(!(await picker(500)), 'the page hides it: the list goes')
  // The page's own login goes first, by itself or listed; the frame's once the person is in it, and only that one is filled.
  await forget()
  await prefs({ auto: false, picker: true })
  await site.goto(`${SITE}/framed-both`)
  await site.click('[name=email]')
  await sleep(400)
  f = await picker()
  const [mine, its] = [await box(), await (await site.$('[name=email]')).boundingBox()]
  check(f && mine && Math.abs(mine.y + 8 - (its.y + its.height)) < 3, `a login in the page and in a frame: the page's list (${JSON.stringify([mine, its])})`)
  await prefs({ auto: true, picker: true })
  await short().click('[name=password]')
  await sleep(1500)
  f = await picker()
  const [b, e] = [await box(), await (await short().$('[name=password]')).boundingBox()]
  check(f && b && (Math.abs(b.y + 8 - (e.y + e.height)) < 3 || Math.abs(b.y + b.h - 16 - e.y) < 3) && (await typed(short())) === ',', `then the frame's, with nothing filled by itself (${JSON.stringify([b, e])})`)
  if (f) await pickRow(f, 'Demo shop')
  await sleep(1500)
  check(site.url().endsWith('/framed-both') && (await typed(site)) === ',' && short('/welcome'), `and a pick goes into the frame alone (${site.url()}, ${await typed(site)}, ${site.frames().map((x) => x.url())}, ${await listSays(f).catch(() => 'list gone')})`)
  // A page that shows a login of its own after its frame's was listed, at an address it wrote itself.
  await forget()
  await prefs({ auto: false, picker: true })
  await site.goto(`${SITE}/framed-short`)
  await picker()
  await site.evaluate(() => {
    history.pushState(null, '', '/in')
    document.querySelector('h1').insertAdjacentHTML('afterend', '<form action="/welcome"><input name="email" type="email" autocomplete="username"><input name="password" type="password"><button>Sign in</button></form>')
  })
  await sleep(1500)
  await site.click('[name=email]')
  await sleep(800)
  f = await picker()
  const [c, d] = [await box(), await (await site.$('[name=email]')).boundingBox()]
  check(f && c && Math.abs(c.y + 8 - (d.y + d.height)) < 3, `a login the page shows later, at another address: its list (${JSON.stringify([c, d])})`)
  // Never in a sandboxed one, another origin's, or one of the page's own inside another site's page.
  await prefs({ auto: true, picker: true })
  for (const path of ['/framed-sandbox', '/framed-elsewhere', '/framed-through']) {
    await forget()
    await site.goto(`${SITE}${path}`)
    const x = site.frames().find((x) => x.url().endsWith('/login'))
    await x.click('[name=email]').catch(() => {})
    check(!(await picker(2500)) && (await typed(x).catch(() => ',')) === ',', `${path}: nothing`)
  }
  // Its passkeys, as the page's: the list has them, and the frame's call gets the one picked.
  if (PAIRED) {
    writeFileSync(keys, '')
    await ext(() => chrome.runtime.sendMessage({ action: 'status' }))
    await sleep(500)
    await forget()
    await site.goto(`${SITE}/framed-key`)
    f = await picker()
    if (f) await sleep(400)
    if (f) await pickRow(f, 'alice-at-work')
    await sleep(1500)
    const said = await short('/key').$eval('#got', (e) => e.textContent)
    check(said.endsWith(' alice-at-work'), `a passkey picked for a frame (${said}, ${await listSays(f).catch(() => 'list gone')})`)
    // In another site's page the app hears whose, and one from before that isn't asked.
    for (const [app, top] of [['', 'http://other.localhost:8091/frame-allowed'], ['old', undefined]]) {
      writeFileSync(keys, app)
      await ext(() => chrome.runtime.sendMessage({ action: 'status' }))
      await sleep(500)
      const before = asked('passkeyGet').length
      await site.goto('http://other.localhost:8091/frame-allowed')
      const x = short()
      await x.click('h1')
      await x.evaluate(() => void navigator.credentials.get({ publicKey: { challenge: new Uint8Array(16) } }).catch(() => {}))
      await sleep(1500)
      const now = asked('passkeyGet').slice(before)
      check(top ? now.length === 1 && now[0].top === top && now[0].page === `${SITE}/login` : !now.length, `a frame in another site's page, ${app || 'new'} app: ${JSON.stringify(now)}`)
    }
    rmSync(keys)
  }
  await prefs({ auto: false, picker: true })
}

// ---------- Never on this site ----------

{
  await forget()
  await site.goto(`${SITE}/login`)
  f = await picker()
  const never = async () => (await f.$('#never button')).click()
  const press = (text) => f.evaluate((text) => [...document.querySelectorAll('.never button')].find((b) => b.textContent === text).click(), text)
  await never()
  await sleep(400)
  await site.screenshot({ path: `${shots}/16-never-${theme}.png` })
  check((await f.$eval('.never', (e) => e.textContent)).startsWith('Never show Plaintext’s list on localhost?'), 'it asks first')
  await press('Cancel')
  check((await picker()) && (await titles(f))[0] === 'Demo shop', 'Cancel: the list again')
  await never()
  await press('Never show it')
  await sleep(500)
  check(!(await picker(500)), 'the list closes')
  for (const path of ['/login', '/login-card']) {
    await site.goto(`${SITE}${path}`)
    if (path === '/login-card') await site.click('[name=cardnumber]').catch(() => {})
    check(!(await picker(2000)), `never on the site: ${path}`)
  }
  await setup.bringToFront()
  check((await setup.$$eval('#never-sites .who', (a) => a.map((e) => e.textContent))).join() === 'localhost' && !(await setup.$eval('#never', (e) => e.hidden)), 'the settings name the site')
  await (await setup.$('#never')).scrollIntoView()
  await setup.screenshot({ path: `${shots}/17-never-settings-${theme}.png` })
  await setup.click('#never-sites button')
  await setup.waitForFunction(() => document.querySelector('#never').hidden, { timeout: 5000 }).catch(() => {})
  check(await setup.$eval('#never', (e) => e.hidden), 'Show again: gone from there')
  await site.bringToFront()
  await site.goto(`${SITE}/login`)
  f = await picker()
  check(f, 'and the list is back')
  await forget()
}

// ---------- The list and the field ----------

await forget()
await prefs({ auto: false, picker: true })
await site.goto(`${SITE}/slides/login`)
f = await picker()
check(f, 'a form that slides in: the picker, once it is there')
await site.goto(`${SITE}/login`)
f = await picker()
const every = f && (await titles(f)).length
const corner = await ownBox((n) => attr(n, 'class') === 'picker')
await site.click('[name=email]')
await sleep(300)
const email = await site.$eval('[name=email]', (e) => e.getBoundingClientRect().toJSON())
const below = await ownBox((n) => attr(n, 'class') === 'picker')
check(corner.y < 20 && below.y >= email.bottom - 12 && below.x < email.right, `a click in the field brings the list from the corner to under it (${JSON.stringify([corner, below])})`)
// Its see-through edge doesn't take the field's clicks, under it or, on a field low in the window, over it.
const clicksThrough = () => site.$eval('[name=email]', (e) => {
  const r = e.getBoundingClientRect()
  return [r.top + 2, r.top + r.height / 2, r.bottom - 2].map((y) => document.elementFromPoint(r.left + 20, y) === e).join()
})
check((await clicksThrough()) === 'true,true,true', `the list under the field leaves it its clicks (${await clicksThrough()})`)
await site.goto(`${SITE}/low`)
await picker()
await site.click('[name=email]')
await sleep(400)
{
  const [top, box] = [await site.$eval('[name=email]', (e) => e.getBoundingClientRect().top), await ownBox((n) => attr(n, 'class') === 'picker')]
  check(box?.y < top && (await clicksThrough()) === 'true,true,true', `and over it (${JSON.stringify([top, box])}, ${await clicksThrough()})`)
}
if (PAIRED) {
  f = await picker()
  await sleep(300)
  if (f) await pickRow(f, 'Demo shop')
  await sleep(1000)
  check((await site.$eval('[name=password]', (e) => e.value)) === 'hunter2-demo', `cut there, it still counts as seen (${await listSays(f).catch(() => 'list gone')})`)
}
await site.goto(`${SITE}/login`)
f = await picker()
await site.click('[name=email]')
await sleep(300)
// Typed: the list goes by it, gone while nothing fits and back when the field is empty again.
await site.keyboard.type('ali')
await sleep(400)
f = await picker(500)
check(f && (await titles(f)).join() === 'Demo shop', `typing narrows the list (${f && (await titles(f))})`)
await site.keyboard.type('zz')
await sleep(400)
check(!(await picker(500)), 'nothing fits what is typed: no list')
for (let i = 0; i < 5; i++) await site.keyboard.press('Backspace')
await sleep(400)
f = await picker(500)
check(f && (await titles(f)).length === every, `emptied, every login is back (${f && (await titles(f))})`)
await site.keyboard.press('Escape')
await sleep(300)
check(!(await picker(500)), 'Escape closes it')
await site.click('[name=email]')
await sleep(300)
check(await picker(500), 'and a click in the same field brings it back')
// A page's script writing in the field, which the browser reports as typing, doesn't narrow the list; nor does what was
// typed once the script has emptied the field.
await site.evaluate(() => document.execCommand('insertText', false, 'nobody'))
await sleep(400)
f = await picker(500)
check(f && (await titles(f)).length === every, `text the page puts in doesn't narrow it (${f && (await titles(f))})`)
await site.evaluate(() => (document.querySelector('[name=email]').value = ''))
await site.keyboard.type('zz')
await sleep(300)
await site.evaluate(() => (document.querySelector('[name=email]').value = ''))
await site.click('h1')
await site.click('[name=email]')
await sleep(500)
f = await picker(500)
check(f && (await titles(f)).length === every, `emptied by the page: every login again (${f && (await titles(f))})`)
// On the password after a username typed: that login's.
await site.keyboard.type('alice@example.com')
await site.keyboard.press('Tab')
f = await picker(1000)
check(f && (await titles(f)).join() === 'Demo shop', `on the password, the list goes by the username typed (${f && (await titles(f))})`)

// A new password, offered under a sign-up's field, which fills both boxes and presses nothing.
await forget()
await site.goto(`${SITE}/signup`)
await site.click('[name=pw1]')
f = await picker()
check(f && (await titles(f)).join() === 'Use a generated password', `a sign-up's password: one to use (${f && (await titles(f))})`)
await sleep(300)
await site.screenshot({ path: `${shots}/15-new-password-${theme}.png` })
if (f) await f.click('.pick')
await sleep(1500)
const fresh2 = await site.evaluate(() => [document.querySelector('[name=pw1]').value, document.querySelector('[name=pw2]').value])
check(fresh2[0].length >= 16 && fresh2[0] === fresh2[1] && site.url().endsWith('/signup'), `it goes into both boxes, and nothing is sent (${fresh2.map((x) => x.length)})`)
// Identities, under an address's field, and none under a newsletter's.
if (PAIRED) {
  await site.goto(`${SITE}/checkout-more`)
  await site.click('[name=fn]')
  f = await picker()
  check(f && (await titles(f)).join() === 'Alice at home', `an address form: the identities (${f && (await titles(f))})`)
  await sleep(300)
  await site.screenshot({ path: `${shots}/16-identities-${theme}.png` })
  if (f) await pickRow(f, 'Alice at home')
  await sleep(1500)
  check((await site.$eval('[name=ln]', (e) => e.value)) === 'Example', 'and a pick fills it')
}
// A login and a card on one page: each field its own list, and back.
await forget()
await site.goto(`${SITE}/login-card`)
await picker()
for (const [name, want] of [['cardnumber', 'Demo Visa'], ['email', 'Demo shop'], ['cardnumber', 'Demo Visa'], ['password', 'Demo shop']]) {
  // (The list covers the next field.)
  await site.keyboard.press('Escape')
  await sleep(300)
  await site.click(`[name=${name}]`)
  await sleep(900)
  f = await picker()
  check(f && (await titles(f))[0] === want, `a login and a card: a click into ${name} lists ${want} (${f && (await titles(f))})`)
}
await site.goto(`${SITE}/signup-after`)
await site.click('[name=email]')
check(!(await picker(1500)), 'an email address alone gets no identities')

// ---------- Fields inside web components (Reddit's login) ----------

await forget()
await prefs({ auto: false, picker: true })
await site.goto(`${SITE}/components`)
f = await picker()
check(f && (await titles(f)).includes('Demo shop'), `fields in shadow roots: the picker offers the logins (${f && (await titles(f))})`)
const inField = (name) => site.evaluateHandle((n) => document.querySelector(`x-field[name=${n}]`).shadowRoot.querySelector('input'), name)
await (await inField('password')).focus()
await sleep(400)
const inside = await (await inField('password')).evaluate((e) => e.getBoundingClientRect().toJSON())
const mark = await ownBox((n) => n.nodeName === 'BUTTON' && attr(n, 'class') === 'mark')
check(mark && mark.x > inside.left && mark.x + mark.w <= inside.right && Math.abs(mark.y + mark.h / 2 - (inside.top + inside.bottom) / 2) < 3, `fields in shadow roots: the mark is in the password field (${JSON.stringify(mark)})`)
await site.screenshot({ path: `${shots}/08-components-${theme}.png` })
f = await picker()
if (f) await signIn(f, 'Demo shop')
check((await waitUrl(/\/steps\/done/)) && (await got()) === 'alice@example.com right', `fields in shadow roots: a pick fills both and presses Log In (${await got()})`)
await fresh()
await prefs({ auto: false, picker: true })
await site.goto(`${SITE}/components-form`)
f = await picker()
if (f) await signIn(f, 'Demo shop')
check(await waitUrl(/\/welcome/), `components in a form: a pick fills and presses the component's button (${site.url()})`)
await fresh()
await prefs({ auto: false, picker: true })
await site.goto(`${SITE}/components-offsite`)
f = await picker()
if (f) await pickRow(f, 'Demo shop')
await sleep(1500)
check(site.url().endsWith('/components-offsite') && (await (await inField('password')).evaluate((e) => e.value)) === '', `components in a form that posts elsewhere: nothing fills (${site.url()})`)
// Typed by hand there, the login is still offered for saving.
await fresh()
await prefs({ auto: false, picker: false })
await site.goto(`${SITE}/components`)
await (await inField('username')).type('carol@example.com')
await (await inField('password')).type('typed-by-carol')
await site.click('#go')
await waitUrl(/\/steps\/done/)
await sleep(800)
const waiting = await ext(async () => Object.entries(await chrome.storage.session.get(null)).filter(([k]) => k.startsWith('pending:')).map(([, v]) => [v.username, v.password, v.typed]))
check(JSON.stringify(waiting) === '[["carol@example.com","typed-by-carol",true]]', `fields in shadow roots: a login typed by hand is offered for saving (${JSON.stringify(waiting)})`)
await ext(async () => chrome.storage.session.remove(Object.keys(await chrome.storage.session.get(null)).filter((k) => k.startsWith('pending:'))))

// ---------- The picker's search, and its bottom bar ----------

await prefs({ auto: false, picker: true })
if (PAIRED) {
  await fresh()
  await site.goto(`${SITE}/login`)
  f = await picker()
  check(f && (await f.$eval('#find', (e) => e.hidden)), 'two logins: no search')
  writeFileSync(many, '')
  await fresh()
  await site.goto(`${SITE}/login`)
  f = await picker()
  await f.click('.find input')
  await f.type('.find input', 'EXAMPLE shop 7')
  check((await titles(f)).join() === 'Shop 7', `nine logins: the search finds one (${await titles(f)})`)
  await sleep(300)
  await site.screenshot({ path: `${shots}/09-picker-search-${theme}.png` })
  // The first click on a row further down, which also gives the list the focus.
  await fresh()
  await site.goto(`${SITE}/login`)
  f = await picker()
  await f.$eval('.rows', (e) => (e.scrollTop = 1e4))
  await sleep(300)
  const lowest = (await titles(f)).at(-1)
  await (await f.$$('.pick')).at(-1).click()
  await sleep(1200)
  check((await site.$eval('[name=email]', (e) => e.value)) !== '', `one click on the last row of a scrolled list picks it (${lowest}, ${await site.$eval('[name=email]', (e) => e.value)}, ${await listSays(f).catch(() => 'list gone')})`)
  await fresh()
  await site.goto(`${SITE}/login`)
  f = await picker()
  await f.click('.find input')
  await f.$eval('.find input', (e) => ((e.value = 'nobody'), e.dispatchEvent(new Event('input'))))
  check((await f.$eval('.empty', (e) => e.textContent)) === 'No matches', 'nothing found says so')
  await site.keyboard.press('Escape')
  check((await titles(f)).length === 9, 'Escape clears the search')
  await f.type('.find input', 'user8')
  await prefs({ auto: true, picker: true })
  await site.keyboard.press('Enter')
  check((await waitUrl(/\/welcome/)) && (await got()) === 'user8@example.com', `Enter signs in with the first match (${await got()})`)
  rmSync(many)
  await prefs({ auto: false, picker: true })
}
for (const [label, there] of [['Generate a password', '.generated'], ['New login', '#e-title']]) {
  await fresh()
  await site.goto(`${SITE}/login`)
  await site.bringToFront()
  f = await picker()
  await sleep(400)
  if (label === 'New login') await site.screenshot({ path: `${shots}/10-picker-foot-${theme}.png` })
  await f.evaluate((l) => [...document.querySelectorAll('.foot button')].find((b) => b.textContent === l).click(), label)
  const t = await browser.waitForTarget((t) => t.type() !== 'tab' && t.url().includes('/popup.html'), { timeout: 5000 }).catch(() => null)
  const pop = await t?.asPage()
  check(pop && (await pop.waitForSelector(there, { timeout: 8000 }).then(() => true, () => false)), `${label} opens the popup there`)
  if (label === 'New login' && pop) check((await pop.$eval('.editor input[type=url], #e-url', (e) => e.value).catch(() => '')).startsWith(SITE), 'with the page\'s address')
  await pop?.close().catch(() => {})
}

// ---------- Cards, in the page's own card fields ----------

await forget()
await prefs({ auto: true, picker: true })
{
  const values = () => site.evaluate(() => Object.fromEntries([...document.querySelectorAll('input, select')].map((e) => [e.name, e.value])))
  const open = async (path = '/card-only') => {
    await fresh()
    await site.goto(path.startsWith('https:') ? path : `${SITE}${path}`)
    await sleep(500)
  }
  await open()
  await site.evaluate(() => document.querySelector('[name=cardnumber]').focus())
  check(!(await picker(2000)), 'cards: nothing opens by itself, nor when the page puts the focus in a card field')
  await site.click('[name=cardnumber]')
  f = await picker()
  const rows = f && (await f.$$eval('.pick', (e) => e.map((x) => x.innerText.replace(/\s+/g, ' '))))
  check(rows?.length === 1 && rows[0].includes('Demo Visa Visa •••• 1111') && (await f.$eval('#foot', (e) => e.hidden)), `a click into a card field lists the cards (${rows})`)
  const under = await ownBox((n) => n.nodeName === 'IFRAME')
  const number = await site.$eval('[name=cardnumber]', (e) => e.getBoundingClientRect().toJSON())
  check(under && Math.abs(under.y + 8 - number.bottom) < 2 && Math.abs(under.x + 14 - number.left) < 2, 'the list is under the field')
  await sleep(300)
  await site.screenshot({ path: `${shots}/11-picker-card-${theme}.png` })
  if (f) await pickRow(f, 'Demo Visa')
  await sleep(1200)
  let v = await values()
  check(v.cardnumber === '4111111111111111' && v.exp_month === '7' && v.exp_year === '2029' && v.cvc === '123' && v.cardpin === '' && site.url().endsWith('/card-only'), `a pick fills the card, never its PIN, and presses nothing (${JSON.stringify(v)})`)
  check(!(await picker(500)), 'and the list closes')
  await site.click('[name=cvc]')
  check(!(await picker(1500)), 'a field with something in it opens no list')

  // The keyboard: Tab into the field, down into the list, Enter.
  await open()
  await site.keyboard.press('Tab')
  f = await picker()
  check(f && (await titles(f)).join() === 'Demo Visa', 'Tab into the card field lists the cards too')
  await site.keyboard.press('ArrowDown')
  await sleep(300)
  await site.keyboard.press('Enter')
  await sleep(1200)
  check((await values()).cardnumber === '4111111111111111', 'and Enter in the list fills')
  await open()
  await site.click('[name=cardnumber]')
  await picker()
  await site.keyboard.type('4')
  check(!(await picker(500)), 'typing the number closes the list')

  // A page that lays something over the list (its own popover, clicks going through it) gets no card.
  await open()
  await site.click('[name=cardnumber]')
  f = await picker()
  await site.evaluate(() => {
    const o = document.createElement('div')
    o.popover = 'manual'
    o.style.cssText = 'position:fixed;inset:0;width:100%;height:100%;background:#fff;pointer-events:none;border:0'
    document.body.append(o)
    o.showPopover()
  })
  await sleep(500)
  if (f) await pickRow(f, 'Demo Visa').catch(() => {})
  await sleep(1000)
  check(Object.values(await values()).every((x) => !x) && /over this list/.test(f ? await f.$eval('#msg', (e) => e.textContent) : ''), 'a covered list fills no card')

  // Only the form with the field, and nothing in it that's out of view or unreadable.
  await open('/checkout-more')
  await site.click('[name=cardnumber]')
  f = await picker()
  if (f) await pickRow(f, 'Demo Visa')
  await sleep(1200)
  v = await values()
  check(v.cardnumber === '4111111111111111' && v.street === '1 Main St' && Object.entries(v).every(([k, x]) => ['cardnumber', 'street'].includes(k) || !x), `the card's own form only (${JSON.stringify(Object.entries(v).filter(([, x]) => x))})`)

  // Its holder's name and address go in around it: not into shipping's, and never over what the person typed.
  for (const typed of [false, true]) {
    await open('/card-billing')
    if (typed) await site.type('[name=city]', 'Shelbyville')
    await site.click('[name=cardnumber]')
    f = await picker()
    if (f) await pickRow(f, 'Demo Visa')
    await sleep(2500) // the address after the country
    v = await values()
    const got = [v.cardnumber, v.cvc, v.fn, v.ln, v.address1, v.address2, v.city, v.state, v.zip, v.country, v.ship, v.city2, v.em].join('|')
    const want = typed ? '4111111111111111|123|Alice|Example|||Shelbyville|||US|||' : '4111111111111111|123|Alice|Example|1 Main St|Apt 4|Springfield|IL|62701|DE|||'
    check(got === want, typed ? `an address begun by hand stays as it is (${got})` : `a pick fills the holder's name and billing address too (${got})`)
    if (!typed) await site.screenshot({ path: `${shots}/13-card-billing-${theme}.png` })
  }

  // From the address too.
  await open('/card-billing')
  await site.click('[name=address1]')
  f = await picker()
  if (f) await pickRow(f, 'Demo Visa')
  await sleep(2500)
  v = await values()
  check([v.cardnumber, v.address1, v.zip, v.ship].join('|') === '4111111111111111|1 Main St|62701|', `the list opens from the card's address too (${JSON.stringify(v)})`)
  await open('/card-billing')
  await site.click('[name=ship]')
  f = await picker(1500)
  check(!f || !(await titles(f)).includes('Demo Visa'), `but not from shipping's, which gets identities (${f && (await titles(f))})`)

  // A form drawn anew for the card's country, a moment after the fill, gets the address again, and so does a second pick;
  // not once the person has changed something.
  await open('/card-redraw')
  const address = async () => ((v = await values()), [v.cardnumber, v.country, v.address1, v.address2, v.city, v.zip, v.state].join('|'))
  for (const again of [false, true]) {
    if (again) await site.evaluate(() => ((document.querySelector('[name=cardnumber]').value = ''), document.activeElement.blur()))
    await site.click('[name=cardnumber]')
    f = await picker()
    if (f) await pickRow(f, 'Demo Visa')
    await sleep(3000)
    check((await address()) === '4111111111111111|Germany|1 Main St|Apt 4|Springfield|62701|IL', `an address form drawn anew for the country is filled again${again ? ', and a second pick leaves it be' : ''} (${await address()})`)
  }
  for (const how of ['edits the form', 'presses a button']) {
    await open('/card-redraw')
    await site.click('[name=cardnumber]')
    f = await picker()
    if (f) await pickRow(f, 'Demo Visa')
    await sleep(700)
    if (how === 'edits the form') await site.type('[name=address2]', '5')
    else await site.evaluate(() => document.querySelector('form').append(Object.assign(document.createElement('button'), { type: 'button', id: 'pay', textContent: 'Pay' }))).then(() => site.click('#pay'))
    await sleep(3000)
    check((await address()) === '|Germany|||||', `but not once the person ${how} (${await address()})`)
  }

  // Another card picked next: what the first had and it doesn't (a code, an apartment, a country, a state the menu has)
  // goes, but not what the person typed. The country goes back to the page's own.
  if (PAIRED) {
    writeFileSync(many, '')
    for (const [path, typed, want] of [
      ['/card-billing', '', '5555555555554444||Bob|Example|2 Work Rd||Shelbyville||46176|US'],
      ['/card-billing', '9', '5555555555554444||Bob|Example|1 Main St|Apt 49|Springfield|IL|62701|DE'],
      ['/card-redraw', '', '5555555555554444||||2 Work Rd||Shelbyville||46176|Canada'],
    ]) {
      await open(path)
      for (const card of ['Demo Visa', 'Work card']) {
        await site.click('[name=cardnumber]')
        f = await picker()
        if (f) await pickRow(f, card)
        await sleep(3500)
        if (card === 'Work card') break
        if (typed) await site.type('[name=address2]', typed)
        // By hand, or the first fill would put it in again.
        await site.focus('[name=cardnumber]')
        await site.evaluate(() => document.activeElement.select())
        await site.keyboard.press('Backspace')
        await site.evaluate(() => document.activeElement.blur())
      }
      v = await values()
      const got = ['cardnumber', 'cvc', 'fn', 'ln', 'address1', 'address2', 'city', 'state', 'zip', 'country'].map((k) => v[k] ?? '').join('|')
      check(got === want, `another card on ${path}: ${typed ? 'an address changed by hand stays whole' : 'nothing of the first is left'} (${got})`)
    }
    rmSync(many)
    await fresh()
  }

  // Where nothing is drawn anew, the address still goes in when the person types elsewhere or presses a button meanwhile.
  for (const how of ['typing an email', 'pressing a button']) {
    await open('/card-billing')
    await site.evaluate(() => document.querySelector('form').append(Object.assign(document.createElement('button'), { type: 'button', id: 'pay', textContent: 'Pay' })))
    await site.click('[name=cardnumber]')
    f = await picker()
    if (f) await pickRow(f, 'Demo Visa')
    await site.waitForFunction(() => document.querySelector('[name=country]').value === 'DE', { timeout: 5000 }).catch(() => {})
    const early = (await values()).address1
    if (how === 'typing an email') await site.type('[name=em]', 'a@b.c', { delay: 60 })
    else await site.click('#pay')
    if (how === 'typing an email') await sleep(2500)
    v = await values()
    check(early === '' && [v.address1, v.address2, v.city, v.state, v.zip, v.em].join('|') === `1 Main St|Apt 4|Springfield|IL|62701|${how === 'typing an email' ? 'a@b.c' : ''}`, `${how} right after a pick doesn't lose the address (${JSON.stringify([early, v.address1, v.city, v.zip, v.em])})`)
  }

  // One of the fill's own fields changed meanwhile is the person's from then on: the old number isn't put back.
  await open('/card-billing')
  await site.click('[name=cardnumber]')
  f = await picker()
  if (f) await pickRow(f, 'Demo Visa')
  await site.waitForFunction(() => document.querySelector('[name=country]').value === 'DE', { timeout: 5000 }).catch(() => {})
  await site.evaluate(() => (document.querySelector('[name=cardnumber]').focus(), document.querySelector('[name=cardnumber]').select()))
  await site.keyboard.press('Backspace')
  await sleep(2500)
  v = await values()
  check(v.cardnumber === '' && v.address1 === '', `a number cleared right after a pick stays cleared (${JSON.stringify([v.cardnumber, v.address1])})`)

  // A security code in a password box is the card's: no login goes there, though Sign in automatically is on.
  await open('/card-code')
  await sleep(1500)
  check(site.url().endsWith('/card-code') && (await values()).cvc === '' && !(await picker(500)), 'a security code in a password box is no sign-in')
  await site.click('[name=cvc]')
  f = await picker()
  if (f) await pickRow(f, 'Demo Visa')
  await sleep(1200)
  v = await values()
  check(v.cardnumber === '4111111111111111' && v.exp === '07/29' && v.cvc === '123' && site.url().endsWith('/card-code'), `and takes the card's (${JSON.stringify(v)})`)

  // Not now keeps it from opening on the site; the mark still does, and logins there aren't put off with it.
  await open()
  await site.click('[name=cardnumber]')
  f = await picker()
  if (f) await (await f.$('.head > button')).click()
  await sleep(500)
  await open()
  await site.click('[name=cardnumber]')
  check(!(await picker(1500)), 'Not now: the cards stay closed on the site')
  const m = await ownBox((n) => n.nodeName === 'BUTTON' && attr(n, 'class') === 'mark')
  if (m) await site.mouse.click(m.x + m.w / 2, m.y + m.h / 2)
  f = await picker()
  check(f && (await titles(f)).join() === 'Demo Visa', 'the mark still opens them')
  await prefs({ auto: false, picker: true })
  await open('/login')
  f = await picker()
  check(f && (await titles(f)).includes('Demo shop'), "and the site's logins still show")

  // In payment providers' frames: the list under the field, over the page, and one pick fills the frames of that provider
  // in that form, and the page's own name on the card, but nothing more of the card in the page.
  await forget()
  const framed = async () => Promise.all(site.frames().slice(1).map(async (x) => [new URL(x.url()).host, await x.evaluate(() => Object.fromEntries([...document.querySelectorAll('input, select')].map((e) => [e.name, e.value]))).catch(() => ({}))]))
  const inFrames = async (host) => Object.assign({}, ...(await framed()).filter(([h]) => h === host).map(([, v]) => v))
  /** Click into the box at `y` of the frame #number. */
  const clickFrame = async (y = 20) => {
    const r = await site.$eval('#number', (e) => e.getBoundingClientRect().toJSON())
    await site.mouse.click(r.left + 100, r.top + y)
    return r
  }
  const ADYEN = 'checkoutshopper-live.adyen.com'
  await open('/pay-split')
  await sleep(1000)
  check(!(await picker(1000)), "a provider's frame: nothing opens by itself")
  let at = await clickFrame()
  f = await picker()
  check(f && (await titles(f)).join() === 'Demo Visa', `a click into a provider's frame lists the cards (${f && (await titles(f))})`)
  await sleep(300)
  const listFrame = (n) => n.nodeName === 'IFRAME' && /^Plaintext/.test(attr(n, 'title'))
  const over = await ownBox(listFrame)
  check(over && Math.abs(over.y + 8 - (at.top + 40)) < 3 && Math.abs(over.x + 14 - at.left) < 3, `under its field (${JSON.stringify([over, at])})`)
  await site.screenshot({ path: `${shots}/12-picker-frame-${theme}.png` })
  if (f) await pickRow(f, 'Demo Visa')
  await sleep(1500)
  v = await inFrames(ADYEN)
  let mine = await values()
  check(v.number === '4111111111111111' && v.expiry === '07 / 29' && v.cvc === '123', `a pick fills the provider's frames (${JSON.stringify(v)})`)
  check(mine.holder === 'Alice Example' && mine.zip === '62701' && !mine.cvv && !mine.cardnumber, `and in the page only the holder's name and address (${JSON.stringify(mine)})`)
  check(!(await inFrames('js.stripe.com')).number && !(await inFrames('ads.example')).number, "not another form's frame, nor one of no provider's")
  check(!(await picker(500)), 'and the list closes')

  // The keyboard, typing, Escape, and leaving, as in the page's own fields.
  for (const way of ['keys', 'typing', 'Escape', 'elsewhere']) {
    await open('/pay-split')
    await sleep(1000)
    await clickFrame()
    f = await picker()
    if (way === 'keys') {
      await site.keyboard.press('ArrowDown')
      await sleep(400)
      await site.keyboard.press('Enter')
      await sleep(1500)
      check(f && (await inFrames(ADYEN)).number === '4111111111111111', "a provider's frame: down and Enter pick")
    } else {
      if (way === 'typing') await site.keyboard.type('4')
      if (way === 'Escape') await site.keyboard.press('Escape')
      if (way === 'elsewhere') await site.click('h1')
      await sleep(500)
      check(f && !(await picker(500)), `a provider's frame: ${way} closes the list`)
      if (way !== 'elsewhere') continue
      await clickFrame()
      check(await picker(), 'and a click back into it opens it again')
    }
  }

  // The whole card in one frame, its page showing through behind white text: the list under the field in it.
  await open('/pay-one')
  await sleep(1000)
  at = await clickFrame(60)
  f = await picker()
  await sleep(300)
  const inner = await ownBox(listFrame)
  check(inner && Math.abs(inner.y + 8 - (at.top + 80)) < 3, `one frame with the whole card: under the field (${JSON.stringify([inner, at])})`)
  await clickFrame(20)
  await sleep(700)
  const moved = await ownBox(listFrame)
  check(moved && Math.abs(moved.y + 8 - (at.top + 40)) < 3, 'and it goes along to the next field')
  f = await picker()
  if (f) await pickRow(f, 'Demo Visa')
  await sleep(1500)
  v = await inFrames('js.stripe.com')
  check(v.number === '4111111111111111' && v.expiry === '07 / 29' && v.cvc === '123', `and fills (${JSON.stringify(v)})`)

  // A provider's address form in a frame of its own (Stripe's, as Claude's checkout has it): the cards from there too, and
  // one pick fills both frames, with the boxes that show only once the street is in. Not where nothing takes a card.
  const clickAddress = async () => {
    const r = await site.$eval('#address', (e) => e.getBoundingClientRect().toJSON())
    const y = await site.frames().find((x) => x.url().endsWith('/address')).$eval('[name=line1]', (e) => e.getBoundingClientRect().top + 16)
    await site.mouse.click(r.left + 100, r.top + y)
  }
  await open('/pay-address')
  await sleep(1000)
  await clickAddress()
  f = await picker()
  check(f && (await titles(f)).join() === 'Demo Visa', "a provider's address form beside a card's: a click lists the cards")
  if (f) await pickRow(f, 'Demo Visa')
  await sleep(4000)
  v = await inFrames('js.stripe.com')
  check([v.name, v.country, v.line1, v.city, v.postal, v.number, v.cvc].join('|') === 'Alice Example|DE|1 Main St|Springfield|62701|4111111111111111|123', `and a pick fills both, and what shows after the street (${JSON.stringify(v)})`)
  await open('/only-address')
  await sleep(1000)
  await clickAddress()
  check(!(await picker(2000)), 'an address form with no card beside it: no list')
  check(!(await ownBox((n) => n.nodeName === 'BUTTON' && attr(n, 'class') === 'mark')), 'and no mark')

  // A provider's whole payment page (Barclaycard's, in HMRC's): labels and menus, nothing marked for autofill.
  await open('/pay-page')
  await sleep(1000)
  await clickFrame(140)
  f = await picker()
  if (f) await pickRow(f, 'Demo Visa')
  await sleep(1500)
  v = await inFrames('pp.ephapay.net')
  check(v.cardNumber === '4111111111111111' && v.expiryMonth === '07' && v.expiryYear === '2029' && v.csc === '123' && v.cardholderName, `a provider's own payment page fills whole (${JSON.stringify(v)})`)

  // From the mark.
  await open('/pay-one')
  await sleep(1000)
  at = await clickFrame(20)
  await picker()
  await site.keyboard.press('Escape')
  await sleep(500)
  await site.mouse.click(at.left + 360 - 17, at.top + 20)
  f = await picker()
  check(f && (await titles(f)).join() === 'Demo Visa', 'the mark in the frame opens the list')

  // Frames that don't show get nothing.
  await open('/pay-tricks')
  await sleep(1000)
  await clickFrame()
  f = await picker()
  if (f) await pickRow(f, 'Demo Visa')
  await sleep(1500)
  v = await inFrames(ADYEN)
  const nested = (await Promise.all(site.frames().filter((x) => x.parentFrame()?.url().endsWith('/pay-inner')).map((x) => x.$eval('input', (e) => e.value)))).join()
  const numbers = (await framed()).filter(([h]) => h === ADYEN).map(([, x]) => x.number).filter(Boolean)
  check(numbers.length === 1 && !v.cvc && !v.expiry && !v.name && nested === '', `faded, covered, clipped and nested frames get nothing (${JSON.stringify(await framed())})`)

  // A provider's frames within another frame, as Proton's are.
  const PROTON = 'https://account.proton.me/pay'
  const CHARGEBEE = 'js.chargebee.com'
  /** Click into the provider's frame `name`, in the frame #form. */
  const clickWithin = async (name = 'number', x = 100) => {
    const r = await site.$eval('#form', (e) => ({ x: e.getBoundingClientRect().left + e.clientLeft, y: e.getBoundingClientRect().top + e.clientTop }))
    const q = await site.frames().find((y) => /-api\.|pay-inner/.test(y.url()) && !y.url().endsWith('?2')).$eval(`#${name}`, (e) => e.getBoundingClientRect().toJSON())
    const at = { left: r.x + q.left, top: r.y + q.top }
    await site.mouse.click(at.left + x, at.top + 20)
    return at
  }
  await open(PROTON)
  await sleep(1000)
  at = await clickWithin()
  f = await picker()
  check(f && (await titles(f)).join() === 'Demo Visa', `frames within a frame: a click lists the cards (${f && (await titles(f))})`)
  await sleep(300)
  let deep = await ownBox(listFrame)
  check(deep && Math.abs(deep.y + 8 - (at.top + 40)) < 3 && Math.abs(deep.x + 14 - at.left) < 3, `under its field (${JSON.stringify([deep, at])})`)
  await site.screenshot({ path: `${shots}/13-picker-within-${theme}.png` })
  // (By Tab, held as a person does: the list is over the next field.)
  await site.keyboard.press('Tab', { delay: 80 })
  await sleep(1200)
  deep = await ownBox(listFrame)
  check(deep && Math.abs(deep.y + 8 - (at.top + 88)) < 3, `and it goes along to the next frame's field (${JSON.stringify([deep, at])})`)
  await site.keyboard.press('Escape')
  await sleep(500)
  check(!(await picker(500)), 'where Escape closes it')
  await clickWithin()
  f = await picker()
  if (f) await pickRow(f, 'Demo Visa')
  await sleep(1500)
  v = await inFrames(CHARGEBEE)
  check(v.number === '4111111111111111' && v.expiry === '07 / 29' && v.cvc === '123' && (await values()).holder === 'Alice Example', `a pick fills them all, and the page's name on the card (${JSON.stringify([v, await values()])})`)
  for (const way of ['keys', 'typing', 'Escape', 'its own button', 'elsewhere']) {
    await open(PROTON)
    await sleep(1000)
    at = await clickWithin()
    f = await picker()
    if (way === 'keys') {
      await site.keyboard.press('ArrowDown')
      await sleep(400)
      await site.keyboard.press('Enter')
      await sleep(1500)
      check(f && (await inFrames(CHARGEBEE)).number === '4111111111111111', 'frames within a frame: down and Enter pick')
      continue
    }
    if (way === 'typing') await site.keyboard.type('4')
    if (way === 'Escape') await site.keyboard.press('Escape')
    // (Under the list: clicked by its place would be a click in the list.)
    if (way === 'its own button') await site.frames().find((x) => /-api\./.test(x.url())).$eval('button', (e) => e.focus())
    if (way === 'elsewhere') await site.click('h1')
    await sleep(700)
    check(f && !(await picker(500)), `frames within a frame: ${way} closes the list`)
  }
  await open(PROTON)
  await sleep(1000)
  await clickWithin()
  await picker()
  await site.keyboard.press('Escape')
  await sleep(500)
  await clickWithin('number', 300 - 17)
  check(await picker(), 'and the mark opens it')

  // One the person can't see beside it gets nothing; nor do any in another site's frame, which has no mark either.
  await open('https://account.proton.me/faded')
  await sleep(1000)
  await clickWithin()
  f = await picker()
  if (f) await pickRow(f, 'Demo Visa')
  await sleep(1500)
  const numbersIn = async () => (await framed()).filter(([h]) => h === CHARGEBEE).map(([, x]) => x.number).filter(Boolean)
  check(f && (await numbersIn()).length === 1, `the same form faded out gets nothing (${JSON.stringify(await framed())})`)
  await open('https://shop.example/pay')
  await sleep(1000)
  await clickWithin()
  check(!(await picker(2000)), "in another site's frame: no list")
  const marked = await ownBox((n) => n.nodeName === 'BUTTON' && attr(n, 'class') === 'mark')
  check(!marked, 'and no mark')
  await open('/pay-nested')
  await sleep(1000)
  await clickWithin()
  f = await picker()
  if (f) await pickRow(f, 'Demo Visa')
  await sleep(1500)
  check((await inFrames(ADYEN)).number === '4111111111111111', "in a frame of the page's own: filled")

  // From the popup, with nothing picked in the page.
  const fromPopup = async (path) => {
    await open(path)
    await sleep(1000)
    const tabId = await ext(async (p) => (await chrome.tabs.query({ url: ['http://localhost/*', 'https://*/*'] })).find((t) => t.url.endsWith(p)).id, path)
    const list = await ask({ action: 'list', tabId, query: '' })
    const r = (list.ok?.rows ?? []).find((x) => x.kind === 'card')
    return [await ask({ action: 'formKinds', tabId }), r && (await ask({ action: 'fillForm', tabId, key: r.account, vault: r.vault, id: r.id }))]
  }
  let [kinds, got2] = await fromPopup('/pay-one')
  check(JSON.stringify(kinds).includes('card') && (await inFrames('js.stripe.com')).number === '4111111111111111', `the popup's Fill reaches the frame (${JSON.stringify([kinds, got2])})`)
  ;[kinds, got2] = await fromPopup(PROTON)
  check(JSON.stringify(kinds).includes('card') && (await inFrames(CHARGEBEE)).cvc === '123', `and frames within a frame (${JSON.stringify([kinds, got2])})`)
  ;[kinds, got2] = await fromPopup('https://shop.example/pay')
  check(!JSON.stringify(kinds).includes('card') && !(await numbersIn()).length, `but not in another site's (${JSON.stringify([kinds, got2])})`)
  ;[kinds, got2] = await fromPopup('/pay-split')
  check((await framed()).every(([, x]) => !x.number) && !(await values()).cvv && got2?.error?.name === 'no_form', `and with two providers' forms, neither until the person is in one (${JSON.stringify(got2)})`)

  await forget()
  await prefs({ auto: true, picker: false })
  await open()
  await site.click('[name=cardnumber]')
  check(!(await picker(1500)), 'with the setting off: no list')
  await prefs({ auto: true, picker: true })

  // Locked: Unlock, then the cards.
  if (!PAIRED) {
    await ask({ action: 'lock' })
    await open()
    await site.click('[name=cardnumber]')
    f = await picker()
    check(f && (await titles(f)).join() === 'Unlock Plaintext', `locked: the card field offers Unlock (${f && (await titles(f))})`)
    await ask({ action: 'unlock', password })
    await sleep(1000)
    check(f && (await titles(f)).join() === 'Demo Visa', 'and lists the cards once unlocked')
  }
}

// ---------- Sign in with Google, on another site ----------

await forget()
await prefs({ auto: false, picker: true })
await site.goto(`${OTHER}/gsite`)
check(!(await picker(2000)), 'no picker for a Google button never used here')
await site.click('#g')
await waitUrl(/\/steps\/chooser/)
await site.click('[data-identifier="alice@example.com"]')
await waitUrl(/\/steps\/password/)
f = await picker()
if (f) await signIn(f, 'Demo shop')
check((await waitUrl(/127\.0\.0\.1:8091\/steps\/done/, 15000)) && codeOk(await got()), `through Google's steps from a pick (${(await got()) || `${Boolean(f)} ${site.url()}`})`)
await fresh()
await prefs({ auto: false, picker: true })
await site.goto(`${OTHER}/gsite`)
f = await picker()
const offered = f && (await titles(f))
check(offered?.join() === 'Continue with Google', `next time: Continue with Google (${offered})`)
await sleep(400)
await site.screenshot({ path: `${shots}/06-picker-google-${theme}.png` })
if (f) await pickRow(f, 'Continue with Google')
check((await waitUrl(/127\.0\.0\.1:8091\/steps\/done/, 20000)) && codeOk(await got()), `Continue with Google: the button, the chooser, password and code by themselves (${(await got()) || site.url()})`)
await site.screenshot({ path: `${shots}/07-google-done-${theme}.png` })

// The same saved in the login (its *Sign in with*), in a browser that never went that way: a row of its own, and by
// itself once it was picked.
{
  if (PAIRED) writeFileSync(ways, '')
  else {
    const { ok: vs } = await ask({ action: 'vaults' })
    const id = { key: vs[0].key, vault: vs[0].id, id: (await ask({ action: 'newItemId' })).ok }
    const item = { kind: 'login', title: 'Other site', username: 'alice@example.com', urls: [OTHER], created: 0, updated: 0, sections: [{ title: '', fields: [{ label: 'Sign in with', type: 'sign_in', value: 'google' }] }] }
    const r = await ask({ action: 'putItem', ...id, fresh: true, item, was: null })
    check(!r?.error, `a login that signs in with Google (${JSON.stringify(r?.error ?? 'saved')})`)
  }
  await forget()
  await prefs({ auto: true, picker: true })
  await site.goto(`${OTHER}/gsite`)
  f = await picker()
  const row = f && (await f.$eval('.pick', (b) => [b.querySelector('.title').textContent, b.querySelector('.sub').textContent, b.getAttribute('aria-label')].join(' | ')))
  check(/^Other site \| Sign in with Google · alice@example\.com( · alice@\S+)? \| Sign in as alice@example\.com with Google$/.test(row), `the login says its way in (${row})`)
  await sleep(400)
  await site.screenshot({ path: `${shots}/08-picker-way-${theme}.png` })
  if (f) await pickRow(f, 'Other site')
  check((await waitUrl(/127\.0\.0\.1:8091\/steps\/done/, 20000)) && codeOk(await got()), `its pick: the button, the chooser, password and code by themselves (${(await got()) || site.url()})`)
  await fresh()
  await site.goto(`${OTHER}/gsite`)
  check((await waitUrl(/127\.0\.0\.1:8091\/steps\/done/, 20000)) && codeOk(await got()), `and next time by itself (${(await got()) || site.url()})`)
  if (PAIRED) rmSync(ways)
  await forget()
}

// Google's consent page links "Sign in with Google" to its help: not a way in, there or (as "Learn more…") on a site,
// even with Google remembered for it, as a click on that link used to do. Nor by itself on a page that isn't a sign-in,
// or whose button connects an account.
if (!FIREFOX) {
  await prefs({ auto: true, picker: true })
  for (const [host, key, says, opens, title = 'Sign in', out = '', within = ''] of [['accounts.google.com', 'google.com', 'Sign in with Google', 0], ['shop.example', 'shop.example', 'Learn more about Sign in with Google', 0], ['shop.example', 'shop.example', 'Sign in with Google', 1], ['shop.example', 'shop.example', 'Sign in with Google', 0, 'Settings'], ['shop.example', 'shop.example', 'Connect with Google', 0], ['shop.example', 'shop.example', 'Sign in with Google', 0, 'Login & security'], ['shop.example', 'shop.example', 'Sign in with Google', 1, 'Sign in | Shop Security'], ['shop.example', 'shop.example', 'Sign in with Google', 0, 'Sign in', 'Log out'], ['shop.example', 'shop.example', 'Sign in with Google', 1, 'Sign in', '', 'Welcome'], ['shop.example', 'shop.example', 'Sign in with Google', 0, 'Sign in', '', 'Login & security'], ['shop.example', 'shop.example', 'Disable Sign in with Google', 0]]) {
    await forget()
    await ext((key) => chrome.storage.local.set({ used: { [key]: { google: true } }, google: { [key]: { at: Date.now() } } }), key)
    const before = new Set(browser.targets())
    await site.goto(`https://${host}/consent?title=${encodeURIComponent(title)}&says=${encodeURIComponent(says)}&out=${out}&in=${encodeURIComponent(within)}`)
    await sleep(3000)
    const tabs = browser.targets().filter((t) => !before.has(t) && t.type() === 'page' && t.url().endsWith('/help'))
    check(tabs.length === opens, `"${says}" on ${host} (${title}${out && `, ${out}`}${within && `, in a frame under ${within}`}) is ${opens ? '' : 'not '}pressed (${tabs.length})`)
    for (const t of tabs) await (await t.page()).close()
  }
  await forget()
  await prefs({ auto: false, picker: true })
}

// Not now: gone from the site for a day; the mark in the field still opens it.
await site.goto(`${SITE}/login`)
f = await picker()
if (f) await (await f.$('.head > button')).click()
await sleep(500)
await site.goto(`${SITE}/login`)
check(!(await picker(2500)), 'Not now: the picker stays closed on the site')

if (PAIRED) console.log(tag, 'app asked:', [...new Set(readFileSync(appLog, 'utf8').trim().split('\n').map((l) => JSON.parse(l).action))].join(' '))
console.log(tag, failures ? `${failures} failed` : 'all passed')
await browser.close()
process.exit(failures ? 1 : 0)

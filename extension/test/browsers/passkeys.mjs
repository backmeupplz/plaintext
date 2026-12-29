// Passkeys answered by the packaged Chrome extension's own accounts, without the app (Settings → Save and use passkeys
// with Plaintext; DESIGN "Passkeys in the browser"), against a local server and site.mjs (see run.sh).
//   node passkeys.mjs <dist dir> <server> <secret key> <password> <shots dir>
// CHROME_PATH: a Chrome for Testing or Chromium binary. FILEKEY=1 also makes and uses a passkey on the real filekey.app.
import puppeteer from 'puppeteer-core'
import { mkdirSync } from 'node:fs'

const [dist, server, secretKey, password, shots] = process.argv.slice(2)
mkdirSync(shots, { recursive: true })
const SITE = 'http://localhost:8090/login'
const theme = process.env.DARK ? 'dark' : 'light'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
let failures = 0
const check = (ok, what) => (ok ? console.log('[passkeys] ok  ', what) : (failures++, console.log('[passkeys] FAIL', what)))
const browser = await puppeteer.launch({ executablePath: process.env.CHROME_PATH, headless: !process.env.HEADFUL, enableExtensions: true, pipe: true, args: ['--window-size=1200,900', '--no-sandbox'] })
try {
  const { id } = await browser.installExtension(dist)
  const setup = await (await browser.waitForTarget((t) => t.type() !== 'tab' && t.url().endsWith('/setup.html'), { timeout: 15000 })).asPage()
  await setup.setViewport({ width: 800, height: 900 })
  await setup.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: theme }])
  await setup.waitForSelector('#passkeys-row:not([hidden])')
  check(!(await setup.$eval('#passkeys', (e) => e.checked)), 'the setting is off to begin with')
  await setup.type('#server', server)
  await setup.type('#sk', secretKey)
  await setup.type('#pw', password)
  await setup.click('#add-btn')
  await setup.waitForFunction(() => /Signed in/.test(document.querySelector('#add-msg').textContent), { timeout: 60000 })

  const site = await browser.newPage()
  const cdp = await site.createCDPSession()
  await cdp.send('WebAuthn.enable')
  // The browser's own authenticator, which answers whenever Plaintext doesn't.
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true } })
  const theirs = async () => (await cdp.send('WebAuthn.getCredentials', { authenticatorId })).credentials.length
  const wrapped = () => site.evaluate(() => !/native code/.test(Function.prototype.toString.call(navigator.credentials.get)))
  const fresh = async () => {
    await site.goto(SITE)
    await site.bringToFront()
  }
  let asker = site // the page, or a frame in it
  /** Start a call on the page: its outcome waits in `window.out`. */
  const start = (op, o = {}) =>
    asker.evaluate(
      (op, { user = 'alice@example.com', ids = [], salt = 'one' }) => {
        window.out = null
        window.stop = new AbortController()
        const enc = (s) => new TextEncoder().encode(s)
        const from = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0))
        const b64 = (b) => btoa(String.fromCharCode(...new Uint8Array(b)))
        const list = ids.map((i) => ({ type: 'public-key', id: from(i) }))
        const common = { challenge: enc('challenge'), extensions: { prf: { eval: { first: enc(salt) } } } }
        const publicKey = op === 'create' ? { ...common, rp: { name: 'Test site' }, user: { id: enc(user), name: user, displayName: user }, pubKeyCredParams: [{ type: 'public-key', alg: -7 }], authenticatorSelection: { residentKey: 'required', userVerification: 'required' }, excludeCredentials: list } : { ...common, allowCredentials: list }
        navigator.credentials[op]({ publicKey, signal: window.stop.signal }).then(
          async (c) => {
            const r = c.response
            const prf = c.getClientExtensionResults().prf?.results?.first
            window.keys ??= {}
            const out = { id: b64(c.rawId), prf: prf && b64(prf), client: JSON.parse(new TextDecoder().decode(r.clientDataJSON)) }
            if (op === 'create') window.keys[out.id] = await crypto.subtle.importKey('spki', r.getPublicKey(), { name: 'ECDSA', namedCurve: 'P-256' }, false, ['verify'])
            else if (window.keys[out.id]) {
              // DER to r || s.
              const der = new Uint8Array(r.signature)
              const part = (at) => [...der.slice(at + 2, at + 2 + der[at + 1])]
              const pad = (a) => [...Array(32).fill(0), ...a].slice(-32)
              const sig = new Uint8Array([...pad(part(2)), ...pad(part(4 + der[3]))])
              const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', r.clientDataJSON))
              out.valid = await crypto.subtle.verify({ name: 'ECDSA', hash: 'SHA-256' }, window.keys[out.id], sig, new Uint8Array([...new Uint8Array(r.authenticatorData), ...hash]))
            }
            window.out = out
          },
          (e) => (window.out = { error: e.name }),
        )
      },
      op,
      o,
    )
  const outcome = () => asker.waitForFunction(() => window.out, { timeout: 15000 }).then((h) => h.jsonValue())
  const isPrompt = (t) => t.type() !== 'tab' && t.url().includes('popup.html?passkey=')
  const prompt = async () => {
    const p = await (await browser.waitForTarget(isPrompt, { timeout: 10000 })).asPage()
    await p.setViewport({ width: 380, height: 450 })
    await p.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: theme }])
    await p.waitForSelector('main form')
    if (await p.$('.passkey-places')) await p.setViewport({ width: 380, height: 610 })
    return p
  }
  const asks = (p) => p.$eval('.passkey-question', (e) => e.textContent)
  const allow = async (p) => {
    await p.waitForSelector('main form button.primary:not([disabled])')
    await p.click('main form button.primary')
  }
  /** The places a new passkey can go, as `*title|username · vault|shared with`, the picked one with the star. */
  const places = (p) => p.$$eval('.passkey-rows label', (a) => a.map((l) => (l.querySelector('input').checked ? '*' : '') + [l.querySelector('span').firstChild.textContent, ...[...l.querySelectorAll('span span')].map((s) => s.textContent)].join('|')))
  const warning = (p) => p.$eval('.passkey-places p', (e) => e.textContent)
  const button = (p, text) => p.evaluate((text) => [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === text).click(), text)
  /** The page's own call as it loads (puppeteer's calls count as the person's). */
  const onLoad = async (op) => {
    const { identifier } = await site.evaluateOnNewDocument((op) => {
      const b = new Uint8Array(8)
      const publicKey = op === 'get' ? { challenge: b } : { challenge: b, rp: { name: 'Test site' }, user: { id: b, name: 'load', displayName: 'load' }, pubKeyCredParams: [{ type: 'public-key', alg: -7 }] }
      addEventListener('load', () => navigator.credentials[op]({ publicKey }).then((c) => (window.out = { id: btoa(String.fromCharCode(...new Uint8Array(c.rawId))) }), (e) => (window.out = { error: e.name })))
    }, op)
    await fresh()
    const out = await outcome()
    await site.removeScriptToEvaluateOnNewDocument(identifier)
    return out
  }
  const noPrompt = async () => (await sleep(500), !browser.targets().some(isPrompt))

  // Off: the page isn't touched.
  await fresh()
  check(!(await wrapped()), 'off, the page keeps the browser’s own navigator.credentials')
  await start('create', { user: 'browser@example.com' })
  const own = await outcome()
  check(own.id && (await theirs()) === 1, 'off, the browser makes the passkey')

  await setup.bringToFront()
  await setup.click('#passkeys')
  await setup.waitForFunction(async () => (await chrome.storage.local.get('settings')).settings?.passkeys === true)
  await setup.$eval('#passkeys-row', (e) => e.scrollIntoView({ block: 'center' }))
  await setup.screenshot({ path: `${shots}/1-setting-${theme}.png` })
  await sleep(500)
  await fresh()
  check(await wrapped(), 'on, the page asks Plaintext')

  // Nothing here yet for the site: the browser answers, with no window of ours.
  await start('get')
  const browsers = await outcome()
  check(browsers.id === own.id && (await noPrompt()), `no passkey in Plaintext: the browser answers (${JSON.stringify(browsers)})`)

  // A new one.
  await start('create')
  let p = await prompt()
  check((await asks(p)) === 'Save a passkey for alice@example.com on localhost?', `it asks before saving ("${await asks(p)}")`)
  check(await p.$eval('main form button.primary', (e) => e.disabled), 'the button waits a moment, against a click meant for the page')
  await sleep(700)
  await p.screenshot({ path: `${shots}/2-save-${theme}.png` })
  let where = await places(p)
  check(where[0] === '*Demo shop|alice@example.com · Personal' && where.includes('New login|alice@example.com · Personal'), `it says where the passkey goes (${JSON.stringify(where)})`)
  await allow(p)
  const made = await outcome()
  check(made.id && made.prf && made.client.origin === 'http://localhost:8090' && made.client.type === 'webauthn.create', `the page gets the new passkey (${JSON.stringify(made)})`)
  check((await theirs()) === 1, 'and the browser made none')
  check(await noPrompt(), 'the window closes by itself')

  // Signed in with: the signature is good, and PRF gives the same output.
  await start('get')
  p = await prompt()
  check((await asks(p)) === 'Sign in to localhost as alice@example.com?', `it asks before signing in ("${await asks(p)}")`)
  await sleep(700)
  await p.screenshot({ path: `${shots}/3-sign-in-${theme}.png` })
  await allow(p)
  let got = await outcome()
  check(got.id === made.id && got.valid === true && got.prf === made.prf, `signed in, with the same PRF output (${JSON.stringify(got)})`)

  // Under a click meant for a window the page laid over it.
  await start('get')
  p = await prompt()
  await p.waitForSelector('main form button.primary:not([disabled])')
  check(await p.evaluate(() => (dispatchEvent(new Event('focus')), document.querySelector('main form button.primary').disabled)), 'the button waits again each time the window gets the focus')
  await allow(p)
  await outcome()

  // The site has it already.
  await start('create', { ids: [made.id] })
  p = await prompt()
  check(/^Plaintext already has a passkey for alice@example.com/.test(await asks(p)), 'a passkey the site has already')
  await allow(p)
  check((await outcome()).error === 'InvalidStateError', 'the page hears it exists')

  // Their login is in a vault someone else is in: listed, not picked, and picking it says who gets the passkey too.
  await start('create', { user: 'family@example.com' })
  p = await prompt()
  where = await places(p)
  check(where[0] === '*New login|family@example.com · Personal' && where[1] === 'Family forum|family@example.com · Family|Shared with bob', `a login in a shared vault isn't picked by itself (${JSON.stringify(where)})`)
  check((await warning(p)) === '', 'and nothing is said until it is')
  await p.click('.passkey-rows label:nth-child(2)')
  check((await warning(p)) === 'Everyone in Family will be able to use this passkey too: bob.', `picked, it says who will be able to use the passkey ("${await warning(p)}")`)
  await sleep(700)
  await p.screenshot({ path: `${shots}/2b-shared-${theme}.png` })
  // A search for a login that isn't for this site; the picked one stays in sight, and Enter saves nothing.
  await p.type('.passkey-places input[type=search]', 'github')
  await p.waitForFunction(() => [...document.querySelectorAll('.passkey-rows label')].some((l) => l.textContent.startsWith('GitHub')))
  await p.keyboard.press('Enter')
  where = await places(p)
  check(where[0].startsWith('*Family forum|') && where.some((w) => w.startsWith('GitHub|alice · Personal')) && !(await p.$eval('main form button.primary', (e) => e.disabled)), `a search finds any login (${JSON.stringify(where)})`)
  await p.screenshot({ path: `${shots}/2c-search-${theme}.png` })
  const found = async (title) => JSON.parse((await setup.evaluate(() => chrome.runtime.sendMessage({ action: 'list', query: '' }).then((r) => JSON.stringify(r.ok.rows))))).filter((r) => r.title === title)
  const before = (await found('Family forum')).length
  await allow(p)
  const family = await outcome()
  check(family.id && before === 1 && (await found('Family forum')).length === 1, `it goes into the login picked (${JSON.stringify(family)})`)
  await start('get', { ids: [family.id] })
  p = await prompt()
  check((await asks(p)) === 'Sign in to localhost as family@example.com?', 'and signs in from there')
  await allow(p)
  check((await outcome()).valid === true, 'with a good signature')

  /** Another device of alice's: a call of its own on the account of the login *Family forum*. */
  const elsewhere = async (call, args) => {
    const r = (await found('Family forum'))[0]
    await setup.evaluate(async (account, call, args) => {
      const { default: init, Account } = await import('./pkg/plaintext_wasm.js')
      const { send } = await import('./lib/net.js')
      await init()
      const { accounts, ...kept } = await chrome.storage.local.get(null)
      const { server } = accounts.find((a) => a.key === account)
      const other = Account.restore(send, server, (await chrome.storage.session.get(null))[`session:${account}`], kept[`local:${account}`])
      await other[call](...args)
    }, r.account, call, args(r))
  }

  // Another device adds their login while *New login* is picked for them: no second one is made, and it's picked next.
  await start('create', { user: 'away@example.com' })
  p = await prompt()
  check((await places(p))[0] === '*New login|away@example.com · Personal', 'no login of theirs here yet')
  await elsewhere('saveLogin', () => ['https://localhost/', 'away@example.com', 'away-demo'])
  await allow(p)
  await p.waitForFunction(() => document.querySelector('.error')?.textContent, { timeout: 15000 })
  const behind = await p.$eval('.error', (e) => e.textContent)
  where = await places(p)
  check(/^This device just got your login/.test(behind) && /^\*(?!New login).*\|away@example\.com · Personal$/.test(where[0]), `their login came from another device: it's picked now ("${behind}", ${JSON.stringify(where)})`)
  await p.screenshot({ path: `${shots}/2e-behind-${theme}.png` })
  await p.close()
  check((await outcome()).error === 'NotAllowedError', 'and nothing was saved')

  // Another device puts the login picked in Recently Deleted meanwhile: it says so, and saves nothing anywhere.
  await start('create', { user: 'late@example.com' })
  p = await prompt()
  await p.evaluate(() => [...document.querySelectorAll('.passkey-rows label')].find((l) => l.textContent.startsWith('Family forum')).click())
  await elsewhere('setTrashed', (r) => [r.vault, r.id, true])
  await allow(p)
  await p.waitForFunction(() => document.querySelector('.error')?.textContent, { timeout: 15000 })
  const lost = await p.$eval('.error', (e) => e.textContent)
  where = await places(p)
  check(/^That login was deleted/.test(lost) && where[0].startsWith('*New login') && !where.some((w) => w.startsWith('Family')), `the login picked is gone: it says so and asks again ("${lost}", ${JSON.stringify(where)})`)
  await p.screenshot({ path: `${shots}/2d-gone-${theme}.png` })
  await p.close()
  check((await outcome()).error === 'NotAllowedError' && (await found('localhost')).length === 1, 'and nothing is saved, but for the login added elsewhere above')

  // A second user: which one.
  await start('create', { user: 'work@example.com' })
  await allow(await prompt())
  const second = await outcome()
  await start('get')
  p = await prompt()
  const names = await p.$$eval('.passkey-rows label > span', (a) => a.map((e) => e.firstChild.textContent))
  check(names.length === 2, `it asks which of two (${names})`)
  await sleep(700)
  await p.screenshot({ path: `${shots}/4-choose-${theme}.png` })
  await p.click(`.passkey-rows label:nth-child(${names.indexOf('work@example.com') + 1})`)
  await allow(p)
  check((await outcome()).id === second.id, 'the one picked signs in')
  await start('get', { ids: [made.id] })
  p = await prompt()
  check(!(await p.$('.passkey-rows')), 'a site that names one gets that one')

  // No.
  await p.close()
  check((await outcome()).error === 'NotAllowedError', 'closing the window is a no')
  check((await onLoad('get')).id === own.id && (await noPrompt()), 'after a no, the page can’t bring the window up by itself')
  check((await onLoad('create')).id && (await noPrompt()), 'nor for a new passkey')
  await fresh()
  await start('get')
  await prompt()
  await site.evaluate(() => window.stop.abort())
  check((await outcome()).error === 'AbortError' && (await noPrompt()), 'the page giving up closes the window')
  await start('get')
  await button(await prompt(), 'Use the browser or a security key')
  got = await outcome()
  check(got.id === own.id, `the browser's own prompt instead (${JSON.stringify(got)})`)

  // The server is away: nothing is saved, and nothing goes out later.
  const worker = await (await browser.waitForTarget((t) => t.type() === 'service_worker' && t.url().includes(id))).createCDPSession()
  const network = (offline, latency = 0) => worker.send('Network.emulateNetworkConditions', { offline, latency, downloadThroughput: -1, uploadThroughput: -1 })
  const offline = (on) => network(on)
  await worker.send('Network.enable')
  await start('create', { user: 'offline@example.com' })
  p = await prompt()
  await offline(true)
  await allow(p)
  await p.waitForFunction(() => document.querySelector('.error')?.textContent, { timeout: 15000 })
  const why = await p.$eval('.error', (e) => e.textContent)
  check(/wasn't saved/.test(why), `offline, it says so ("${why}")`)
  await p.screenshot({ path: `${shots}/5-offline-${theme}.png` })
  await offline(false)
  await p.close()
  check((await outcome()).error === 'NotAllowedError', 'and the page gets a no')
  await setup.evaluate(() => chrome.runtime.sendMessage({ action: 'sync' }))
  await start('get')
  p = await prompt()
  check((await p.$$('.passkey-rows label')).length === 2, 'the unsaved passkey is nowhere')
  await p.close()
  await outcome()

  // A slow server: a yes stays a yes when the window closes, and other calls don't wait for it.
  await network(false, 1500)
  await start('create', { user: 'slow@example.com' })
  p = await prompt()
  await allow(p)
  await sleep(300)
  check(await p.$$eval('main form button', (a) => a.every((b) => b.disabled)), 'while it saves, nothing else to press')
  await p.close()
  const slow = await outcome()
  check(slow.id && slow.prf, `closed while saving, the page still gets the passkey (${JSON.stringify(slow)})`)
  await network(false, 8000)
  const syncing = setup.evaluate(() => chrome.runtime.sendMessage({ action: 'sync' }))
  await sleep(200)
  await start('get')
  got = await outcome()
  check(got.id === own.id && (await noPrompt()), `the core busy, the browser answers (${JSON.stringify(got)})`)
  await network(false)
  await syncing

  // In another site's page: only where that page lets the frame, and the prompt and what's signed name both.
  const framed = async (path) => {
    await site.goto(`http://other.localhost:8091${path}`)
    await site.bringToFront()
    asker = site.frames().find((x) => x.url() === SITE)
    await asker.click('h1')
  }
  await framed('/frame')
  await start('get')
  got = await outcome()
  check(got.error === 'NotAllowedError' && (await noPrompt()), `a frame its page gives no passkeys: none (${JSON.stringify(got)})`)
  await framed('/frame-allowed')
  await start('get')
  p = await prompt()
  const says = await p.$eval('main form', (e) => e.textContent)
  check(says.includes('localhost is asking from inside a page on other.localhost.'), `a frame it lets: the prompt names both (${says})`)
  await sleep(700)
  await p.screenshot({ path: `${shots}/5b-framed-${theme}.png` })
  await allow(p)
  got = await outcome()
  check(got.id && got.client.origin === 'http://localhost:8090' && got.client.crossOrigin === true && got.client.topOrigin === 'http://other.localhost:8091', `and so does what's signed (${JSON.stringify(got)})`)
  await start('create', { user: 'framed@example.com' })
  p = await prompt()
  check((await p.$eval('main form', (e) => e.textContent)).includes('from inside a page on other.localhost.'), 'a new passkey there too')
  await allow(p)
  const inside = await outcome()
  check(inside.id && inside.client.crossOrigin === true, `saved (${JSON.stringify(inside)})`)
  // Of the page's own origin: as the page itself.
  await site.goto(SITE.replace('/login', '/framed'))
  asker = site.frames().find((x) => x.url() === SITE)
  await asker.click('h1')
  await start('get')
  p = await prompt()
  check(!(await p.$eval('main form', (e) => e.textContent)).includes('from inside a page'), "a frame of the page's own: no other site to name")
  await allow(p)
  got = await outcome()
  check(got.id && got.client.crossOrigin === false && !('topOrigin' in got.client), `signed as the page's own (${JSON.stringify(got)})`)
  // In another site's frame within the page: the prompt couldn't name that site, so the browser answers.
  await site.goto(SITE.replace('/login', '/framed-through'))
  asker = site.frames().find((x) => x.url() === SITE)
  await asker.click('h1')
  await start('get')
  await outcome()
  check(await noPrompt(), "a frame of the page's own inside another site's: the browser's")
  asker = site
  await fresh()

  // Locked: only a page the person has used brings the window up, and it unlocks first.
  await setup.evaluate(() => chrome.runtime.sendMessage({ action: 'lock' }))
  check((await onLoad('get')).id === own.id && (await noPrompt()), 'locked, a page that calls as it loads gets the browser')
  await fresh()
  await site.click('body')
  await start('get')
  p = await prompt()
  check((await asks(p)) === 'Unlock Plaintext to use a passkey', 'locked, it asks to unlock')
  await p.screenshot({ path: `${shots}/6-locked-${theme}.png` })
  await p.type('#pw', password)
  await p.click('main form button.primary')
  await p.waitForSelector('.passkey-rows', { timeout: 30000 })
  await allow(p)
  check([made.id, second.id, slow.id, inside.id].includes((await outcome()).id), 'then signs in')

  if (process.env.FILEKEY) {
    await site.goto('https://filekey.app/web/')
    await sleep(2000)
    const press = (text) => site.evaluate((text) => [...document.querySelectorAll('button, a')].filter((b) => b.textContent.trim().startsWith(text)).at(-1).click(), text)
    await site.bringToFront()
    await press('Create')
    p = await prompt()
    await sleep(700)
    await p.screenshot({ path: `${shots}/7-filekey-save.png` })
    await allow(p)
    await site.waitForFunction(() => /Passkey created/.test(document.body.innerText), { timeout: 15000 })
    await press('Unlock')
    p = await prompt()
    await sleep(700)
    await p.screenshot({ path: `${shots}/8-filekey-sign-in.png` })
    await allow(p)
    const ok = await site.waitForFunction(() => /Unlocked\. Now drop files|supports PRF/.exec(document.body.innerText)?.[0], { timeout: 15000 }).then((h) => h.jsonValue())
    check(ok.startsWith('Unlocked'), `filekey.app unlocks (${ok})`)
    await site.screenshot({ path: `${shots}/9-filekey.png` })
  }

  // Off again.
  await setup.bringToFront()
  await setup.click('#passkeys')
  await sleep(500)
  await fresh()
  check(!(await wrapped()), 'off again, the page is left alone')
} catch (e) {
  failures++
  console.log('[passkeys] FAIL', e)
} finally {
  await browser.close()
}
console.log(failures ? `[passkeys] ${failures} failed` : '[passkeys] all passed')
process.exit(failures ? 1 : 0)

// The server's approval page for a security-key sign-in (server/src/key.js; DESIGN "Signing in with a security
// key") in Chrome, with an emulated security key. It's the only way the apps sign in to an account with keys, and
// the way the web app and the extension do where the browser won't ask the key for the server's own RP ID: here a
// copy of the web app on another origin, as getplaintext.org is to a vault server.
//   cargo build -p plaintext-server && npm ci --prefix tools/webapp && node tools/webapp/approval.mjs
// Uses ports $PORT (default 18090, the server, which serves the web app on its own address) and $PORT+1 (the copy).
import { chromium } from 'playwright-core'
import { spawn } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const port = +(process.env.PORT ?? 18090)
const [HOME, AWAY] = [`http://localhost:${port}`, `http://127.0.0.1:${port + 1}`]
const PASSWORD = 'correct horse battery staple'
// A security key over USB: the page asks it with user verification discouraged, as sign-in does.
const KEY = { protocol: 'ctap2', ctap2Version: 'ctap2_1', transport: 'usb', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true }

const tmp = mkdtempSync(join(tmpdir(), 'plaintext-approval-'))
const bin = fileURLToPath(new URL('../../target/debug/plaintext-server', import.meta.url))
const serve = (p, env = {}) =>
  spawn(bin, [], { env: { ...process.env, PLAINTEXT_WEB: '1', PLAINTEXT_ADDR: `127.0.0.1:${p}`, PLAINTEXT_DB: join(tmp, `${p}.db`), ...env }, stdio: ['ignore', 'ignore', 'inherit'] })
const servers = [serve(port, { PLAINTEXT_WEB_ORIGINS: AWAY }), serve(port + 1)]

let failures = 0
const check = (ok, what) => (ok ? console.log('ok  ', what) : (failures++, console.log('FAIL', what)))
let browser
const errors = []
const watch = (p) => (p.on('pageerror', (e) => errors.push(e.message)), p)
/** An emulated security key in `page` (they belong to a tab), holding `creds`. */
async function key(page, creds = []) {
  const cdp = await page.context().newCDPSession(page)
  await cdp.send('WebAuthn.enable')
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: KEY })
  for (const credential of creds) await cdp.send('WebAuthn.addCredential', { authenticatorId, credential })
  return async () => (await cdp.send('WebAuthn.getCredentials', { authenticatorId })).credentials
}
/** Sign in to kim's account from the copy on another origin, up to the step that waits for the key. */
async function signInAway() {
  const ctx = await browser.newContext()
  const p = watch(await ctx.newPage())
  await p.goto(`${AWAY}/app/`)
  await p.getByRole('button', { name: 'Sign in' }).click()
  await p.getByText('Another server').click()
  await p.getByLabel('Server address').fill(HOME)
  await p.getByRole('button', { name: 'Continue' }).click()
  await p.getByLabel('Secret Key').fill(secretKey)
  await p.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await p.getByRole('button', { name: 'Sign in' }).click()
  await p.getByText('needs your security key to sign in').waitFor()
  return p
}
/** The approval page the copy opens, in a tab of its own. */
async function openPage(p) {
  const [page] = await Promise.all([p.context().waitForEvent('page'), p.getByRole('button', { name: 'Approve on my server’s page instead' }).click()])
  await page.waitForLoadState()
  return watch(page)
}
const what = (page) => page.locator('#what').textContent()

let secretKey
try {
  for (const url of [HOME, AWAY]) {
    for (let i = 0; ; i++) {
      if (await fetch(`${url}/v1/info`).then((r) => r.ok, () => false)) break
      if (i === 100) throw new Error(`the server at ${url} didn't start`)
      await new Promise((r) => setTimeout(r, 100))
    }
  }
  browser = await chromium.launch({ channel: 'chrome', headless: !process.env.HEADFUL })
  // ---------- kim signs up on the server's own copy and adds a sign-in key there ----------
  const home = watch(await (await browser.newContext()).newPage())
  const held = await key(home)
  await home.goto(`${HOME}/app/`)
  await home.getByRole('button', { name: 'Create account' }).click()
  await home.getByRole('button', { name: 'Continue' }).click()
  await home.getByLabel('Username').fill('kim')
  await home.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await home.getByRole('button', { name: 'Create account' }).click()
  secretKey = (await home.locator('.secret-key').textContent()).trim()
  await home.getByRole('button', { name: 'Print or save as PDF' }).click()
  await home.getByRole('button', { name: 'I’ve saved it' }).click()
  await home.locator('.row').first().waitFor()
  await home.getByRole('button', { name: 'Settings' }).click()
  await home.getByRole('button', { name: /^kim on/ }).click()
  await home.locator('.signin-keys').getByRole('button', { name: 'Add a security key' }).click()
  await home.locator('dialog[open]').getByLabel('Name for this key').fill('Blue key')
  await home.locator('dialog[open]').getByLabel('Password for kim').fill(PASSWORD)
  await home.locator('dialog[open]').getByRole('button', { name: 'Add key' }).click()
  await home.getByRole('heading', { name: 'Recovery codes', exact: true }).waitFor()
  await home.getByRole('button', { name: 'Done' }).click()
  const creds = await held()
  check(creds.length === 1 && creds[0].rpId === 'localhost', `a sign-in key for the server's host (${creds.map((c) => c.rpId)})`)

  // ---------- The copy elsewhere can't ask the key for localhost, so it offers the page ----------
  const away = await signInAway()
  check(!(await away.getByRole('button', { name: 'Use my security key' }).count()), 'another origin doesn’t ask the key itself')
  const page = await openPage(away)
  check(page.url().startsWith(`${HOME}/v1/login/key#`), `the page is on the server's own address (${page.url()})`)
  const touched = await key(page, creds)
  await page.getByRole('button', { name: 'Use my security key' }).waitFor()
  const said = await what(page)
  check(/^kim started signing in at .* from the address 127\.0\.0\.1, on a device that calls itself “Web app in Chrome/.test(said), `the page says who signs in, from where and on what (${said})`)
  check(await page.locator('#warn').isHidden(), 'no warning when the sign-in started on the page’s own network')
  const before = (await touched())[0].signCount
  await page.getByRole('button', { name: 'Use my security key' }).click()
  await page.getByText('Approved. Go back to Plaintext').waitFor()
  check((await touched())[0].signCount > before, 'the page asked the key')
  check(await page.getByRole('button', { name: 'Use my security key' }).isHidden(), 'nothing more to do on the page')
  // The link works once.
  await page.reload()
  await page.getByText('this sign-in is finished or took too long').waitFor()
  check(true, 'an approved sign-in can’t be approved again')
  await away.getByRole('button', { name: 'Continue' }).click()
  await away.locator('.row').first().waitFor()
  check(true, 'the copy elsewhere finishes the sign-in the page approved')
  await away.context().close()

  // ---------- What the page says when it can't approve ----------
  const again = await signInAway()
  const link = (await openPage(again)).url()
  // At another of the server's addresses than the key was added for.
  const elsewhere = watch(await (await browser.newContext()).newPage())
  await elsewhere.goto(link.replace(HOME, `http://127.0.0.1:${port}`))
  await elsewhere.getByText("None of kim's security keys was added for 127.0.0.1").waitFor()
  check(await elsewhere.getByRole('button', { name: 'Use my security key' }).isHidden(), 'at another address it says no key was added there, and asks none')
  // The browser's refusal (no key, or the prompt cancelled) in plain words.
  const cancelled = watch(await (await browser.newContext()).newPage())
  await cancelled.addInitScript(() => (navigator.credentials.get = () => Promise.reject(new DOMException('The operation either timed out or was not allowed.', 'NotAllowedError'))))
  await cancelled.goto(link)
  await cancelled.getByRole('button', { name: 'Use my security key' }).click()
  await cancelled.getByText("Your security key didn't answer, or the request was cancelled.").waitFor()
  check(await cancelled.getByRole('button', { name: 'Use my security key' }).isVisible(), 'a cancelled prompt says so and lets you try again')
  // A key the account doesn't have: the server refuses its answer, and the page says why.
  const stranger = watch(await (await browser.newContext()).newPage())
  await key(stranger)
  await stranger.goto(link)
  await stranger.evaluate(() => {
    const c = navigator.credentials
    const get = c.get.bind(c)
    // An emulated key answers only for credentials it holds: make one, then answer with it.
    c.get = async (o) => {
      const made = await c.create({ publicKey: { rp: { id: location.hostname, name: 'x' }, user: { id: new Uint8Array(8), name: 'x', displayName: 'x' }, challenge: new Uint8Array(32), pubKeyCredParams: [{ type: 'public-key', alg: -7 }] } })
      return get({ publicKey: { ...o.publicKey, allowCredentials: [{ type: 'public-key', id: made.rawId }] } })
    }
  })
  await stranger.getByRole('button', { name: 'Use my security key' }).click()
  await stranger.getByText("that security key isn't set up for this account").waitFor()
  check(true, 'a key the account doesn’t have is refused by the server, in its words')
  // An account that refuses the page: it says so, and asks no key.
  await home.getByLabel('Refuse sign-ins approved on the server’s page').click()
  await home.locator('dialog[open]').getByLabel('Password for kim').fill(PASSWORD)
  await home.locator('dialog[open]').getByRole('button', { name: 'Continue' }).click()
  await home.getByText('Sign-ins approved on the server’s page are refused now.').waitFor()
  await cancelled.reload()
  await cancelled.getByText('this account takes a security key only when the device signing in asks it itself').waitFor()
  check(await cancelled.getByRole('button', { name: 'Use my security key' }).isHidden(), 'an account that refuses the page: the page says so and asks no key')
  // And a link without its challenge.
  await cancelled.goto(`${HOME}/v1/login/key`)
  await cancelled.getByText('This link is incomplete.').waitFor()
  check(true, 'a link without its challenge says it’s incomplete')
  check(!errors.length, `no errors in the pages (${errors.join(' | ')})`)
} catch (e) {
  failures++
  console.log('FAIL', e)
} finally {
  await browser?.close()
  for (const s of servers) s.kill()
  rmSync(tmp, { recursive: true, force: true })
}
console.log(failures ? `${failures} failed` : 'approval page: all passed')
process.exit(failures ? 1 : 0)

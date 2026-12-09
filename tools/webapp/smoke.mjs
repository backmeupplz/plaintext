// A smoke test of the web app as published (getplaintext.org/app/ with Plaintext Cloud), for a release: a throwaway
// account signs up, keeps an item, locks and unlocks, and deletes itself, which is checked by trying to sign in again.
// Only that account is ever touched, and it's deleted even when a step fails. Never opens the checkout.
//   node smoke.mjs [chrome|firefox|webkit] [app URL, default https://getplaintext.org/app/]
import { chromium, firefox, webkit } from 'playwright-core'
import { randomBytes } from 'node:crypto'

const [name = 'chrome', APP = 'https://getplaintext.org/app/'] = process.argv.slice(2)
const USER = `smoke${randomBytes(5).toString('hex')}`
const PASSWORD = `smoke ${randomBytes(12).toString('hex')} test`
const browser = name === 'webkit' ? await webkit.launch() : name === 'firefox' ? await firefox.launch() : await chromium.launch({ channel: 'chrome' })
const page = await browser.newPage({ viewport: { width: 1280, height: 820 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message))
// WebKit's screenshots and locators add a stylesheet of Playwright's own, which the CSP rightly refuses.
page.on('console', (m) => m.type() === 'error' && !(name === 'webkit' && m.text().startsWith('Refused to apply a stylesheet')) && errors.push(m.text()))
page.on('dialog', (d) => d.accept())
let failures = 0
const check = (cond, what) => (cond || failures++, console.log(`[smoke] ${cond ? 'ok  ' : 'FAIL'} ${what}`))
let created = false
let deleted = false
let secretKey = ''

async function deleteAccount() {
  await page.getByRole('button', { name: 'Settings' }).click()
  await page.getByRole('button', { name: new RegExp(`^${USER} on`) }).click()
  await page.getByRole('button', { name: 'Delete account' }).click()
  const del = page.locator('dialog[open]')
  await del.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await del.getByLabel(`Type ${USER} to confirm`).fill(USER)
  await del.getByRole('button', { name: 'Delete account' }).click()
  await page.getByText(`Deleted ${USER} on`).waitFor()
  deleted = true
}

try {
  await page.goto(APP)
  await page.getByRole('heading', { name: 'Welcome to Plaintext' }).waitFor()
  check(!(await page.evaluate(() => [...document.scripts].some((s) => s.src && new URL(s.src).origin !== location.origin))), 'no script from another origin on the page')
  await page.getByRole('button', { name: 'Create account' }).click()
  await page.getByRole('button', { name: 'Continue' }).click()
  await page.getByRole('heading', { name: 'Create your account' }).waitFor()
  await page.getByLabel('Username').fill(USER)
  await page.getByLabel('Password', { exact: true }).fill(PASSWORD)
  // From here the server may have the account, even if the page never says so: the cleanup must try.
  created = true
  await page.getByRole('button', { name: 'Create account' }).click()
  await page.getByRole('heading', { name: 'Save your Emergency Kit' }).waitFor()
  secretKey = (await page.locator('.secret-key').textContent()).trim()
  check(/^A1-/.test(secretKey), `${USER} signed up on Plaintext Cloud`)
  await page.evaluate(() => (window.print = () => {}))
  await page.getByRole('button', { name: 'Print or save as PDF' }).click()
  await page.getByRole('button', { name: 'I’ve saved it' }).click()
  await page.locator('.row').first().waitFor()

  await page.getByRole('button', { name: /New item/ }).first().click()
  const ed = page.locator('form.editor')
  await ed.getByLabel('Title').fill('Smoke test')
  await ed.getByLabel('One-time code').fill('GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ')
  await page.getByRole('button', { name: 'Save' }).click()
  await page.locator('.item h2', { hasText: 'Smoke test' }).waitFor()
  check(/^\d{3} \d{3}$/.test((await page.locator('.otp').textContent()).trim()), 'an item is saved, with its one-time code')
  await page.getByRole('button', { name: 'Lock', exact: true }).click()
  await page.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await page.getByRole('button', { name: 'Unlock' }).click()
  await page.locator('.row', { hasText: 'Smoke test' }).waitFor()
  check(true, 'locking and unlocking brings the item back from the server')
  await page.getByRole('button', { name: 'Settings' }).click()
  await page.locator('.settings[data-plans=shown]').waitFor()
  const plan = (await page.locator('[data-plan]:not([hidden])').first().textContent().catch(() => '')) ?? ''
  check(/^Plan: /.test(plan), `Settings shows the account’s plan (${plan.replace(/\s+/g, ' ').trim()}); the checkout is never opened`)
  check(!errors.length, `no errors in the console${errors.length ? `: ${errors.join(' | ')}` : ''}`)

  await deleteAccount()
  check(true, 'the account deletes itself')
  // Signing in again must fail: the server has nothing for it.
  await page.getByRole('button', { name: 'Sign in' }).click()
  await page.getByRole('button', { name: 'Continue' }).click()
  await page.getByLabel('Secret Key').fill(secretKey)
  await page.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await page.getByRole('button', { name: 'Sign in' }).click()
  await page.locator('.error:not(:empty)').first().waitFor()
  const refused = (await page.locator('.error:not(:empty)').first().textContent()).trim()
  check(/don.t match an account/.test(refused), `signing in again is refused as an unknown account: ${refused}`)
} catch (e) {
  failures++
  console.log('[smoke] FAIL', e.message)
} finally {
  if (created && !deleted) {
    // A step failed with the account still there: delete it from a fresh page.
    try {
      await page.goto(APP)
      await page.getByLabel('Password', { exact: true }).fill(PASSWORD)
      await page.getByRole('button', { name: 'Unlock' }).click()
      await page.locator('.row').first().waitFor()
      await deleteAccount()
      console.log(`[smoke] deleted ${USER} after the failure`)
    } catch (e) {
      // The signup may never have reached the server, but nobody can tell from here: say so either way.
      console.log(`[smoke] COULD NOT DELETE ${USER} (it may never have been made): check for it and delete it by hand (${e.message})`)
    }
  }
  await browser.close()
}
console.log(failures ? `[smoke] ${failures} failed` : '[smoke] all passed')
process.exit(failures ? 1 : 0)

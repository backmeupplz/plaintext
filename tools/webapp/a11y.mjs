// The web app's main screens checked with axe-core (WCAG 2.2 A and AA), in light and dark, on a desktop and a
// phone, against a fresh server (see run.sh), with every kind of item made from its template, edited and deleted.
// Chrome only: the rules don't depend on the engine.
//   node a11y.mjs <server> <shots dir>
import { chromium } from 'playwright-core'
import { mkdirSync, readFileSync } from 'node:fs'

const [server, shots] = process.argv.slice(2)
mkdirSync(shots, { recursive: true })
const AXE = readFileSync(new URL('./node_modules/axe-core/axe.min.js', import.meta.url), 'utf8')
const browser = await chromium.launch({ channel: 'chrome', headless: !process.env.HEADFUL })
// axe is a script from outside the app, which its CSP rightly refuses: only this context lets it in.
const ctx = await browser.newContext({ bypassCSP: true, viewport: { width: 1280, height: 820 } })
const page = await ctx.newPage()
let failures = 0
const log = (...a) => console.log('[a11y]', ...a)
const check = (cond, what) => (cond || failures++, log(cond ? 'ok  ' : 'FAIL', what))

/** Run axe on what's on screen, in both themes; a sheet open is checked on its own, as a screen reader sees it. */
async function audit(what) {
  for (const colorScheme of ['light', 'dark']) {
    await page.emulateMedia({ colorScheme })
    // Past any transition the switch started, so colors are measured as they settle.
    // Waited for itself: on a loaded runner one takes longer than any fixed pause.
    await page.waitForTimeout(400)
    await page.waitForFunction(() => document.getAnimations().every((a) => !(a instanceof CSSTransition)))
    await page.evaluate(AXE)
    const found = await page.evaluate(() =>
      axe
        .run(document.querySelector('dialog[open]') ?? document, { runOnly: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'] })
        .then((r) => r.violations.map((v) => `${v.id} (${v.impact}): ${v.help} at ${v.nodes.slice(0, 3).map((n) => `${n.target.join(' ')}${n.any[0]?.message ? ` [${n.any[0].message.split('. ')[0]}]` : ''}`).join(', ')}`)),
    )
    if (found.length) {
      failures += found.length
      log('FAIL', `${what}, ${colorScheme}:`)
      for (const f of found) log('    ', f)
      await page.screenshot({ path: `${shots}/a11y-${what.replace(/\W+/g, '-')}-${colorScheme}.png` })
    } else log('ok  ', `${what}, ${colorScheme}`)
  }
}

try {
  await page.goto(`${server}/app/`)
  await page.getByRole('heading', { name: 'Welcome to Plaintext' }).waitFor()
  await audit('welcome')
  await page.getByRole('button', { name: 'Create account' }).click()
  await page.getByRole('button', { name: 'Continue' }).click()
  await page.getByRole('heading', { name: 'Create your account' }).waitFor()
  await page.getByLabel('Username').fill('alice')
  await page.getByLabel('Password', { exact: true }).fill('short')
  await page.getByRole('button', { name: 'Create account' }).click()
  await page.getByText('too easy to guess').waitFor()
  await audit('create account, with an error')
  await page.getByRole('button', { name: 'Generate a password' }).click()
  await audit('the generator')
  await page.locator('dialog[open]').getByRole('button', { name: 'Cancel' }).click()
  await page.getByLabel('Password', { exact: true }).fill('correct horse battery staple')
  await page.getByRole('button', { name: 'Create account' }).click()
  await page.getByRole('heading', { name: 'Save your Emergency Kit' }).waitFor()
  await audit('the Emergency Kit')
  await page.evaluate(() => (window.print = () => {}))
  await page.getByRole('button', { name: 'Print or save as PDF' }).click()
  await page.getByRole('button', { name: 'I’ve saved it' }).click()
  await page.locator('.row').first().waitFor()
  // The server's notice (run.sh's PLAINTEXT_NOTICE): on the banner with its link until OK, then never again.
  const notice = page.locator('.notice')
  await notice.getByText('Our terms change on 1 January.').waitFor()
  check((await notice.getByRole('link', { name: 'Read more on getplaintext.org' }).getAttribute('href')) === 'https://getplaintext.org/terms/', 'the server’s notice shows, with its link')
  await audit('the list, with a notice')
  await notice.getByRole('button', { name: 'OK' }).click()
  await notice.waitFor({ state: 'detached' })
  await page.getByRole('button', { name: /New item/ }).first().click()
  const ed = page.locator('form.editor')
  await ed.getByLabel('Title').fill('GitHub')
  await ed.getByLabel('One-time code').fill('GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ')
  await audit('the editor')
  await page.getByRole('button', { name: 'Save' }).click()
  await page.locator('.item h2', { hasText: 'GitHub' }).waitFor()
  await audit('an item')
  // Its History, after an edit, and an earlier version open in its place.
  await page.getByRole('button', { name: 'Edit' }).click()
  await ed.getByLabel('Title').fill('GitHub work')
  await page.getByRole('button', { name: 'Save' }).click()
  await page.locator('.item h2', { hasText: 'GitHub work' }).waitFor()
  await audit('an item with its History')
  await page.locator('.history-row').first().click()
  await page.getByText(/^Version from /).waitFor()
  await audit('an earlier version')
  await page.keyboard.press('Escape')
  await page.locator('.item h2', { hasText: 'GitHub work' }).waitFor()
  // Every kind of item: made from its template (axe checks each one's fields), edited, then deleted.
  let kinds = null
  for (let i = 0; !kinds || i < kinds.length; i++) {
    await page.getByRole('button', { name: /New item/ }).first().click()
    kinds ??= await ed.locator('select').first().evaluate((s) => [...s.options].map((o) => ({ value: o.value, label: o.textContent })))
    const { value, label } = kinds[i]
    await ed.locator('select').first().selectOption(value)
    await ed.getByLabel('Title').fill(`New ${label}`)
    await audit(`the editor for a ${label}`)
    await page.getByRole('button', { name: 'Save' }).click()
    await page.locator('.item h2', { hasText: `New ${label}` }).waitFor()
    await page.getByRole('button', { name: 'Edit', exact: true }).click()
    await ed.getByLabel('Title').fill(`Changed ${label}`)
    await page.getByRole('button', { name: 'Save' }).click()
    await page.locator('.item h2', { hasText: `Changed ${label}` }).waitFor()
    await page.getByRole('button', { name: 'Delete', exact: true }).click()
    await page.locator('.row', { hasText: `Changed ${label}` }).waitFor({ state: 'detached' })
  }
  await page.getByRole('button', { name: 'Recently Deleted' }).click()
  await page.waitForFunction((n) => document.querySelectorAll('.row').length === n, kinds.length)
  log('ok  ', `every kind of item (${kinds.length}) is made, edited and deleted`)
  await audit('Recently Deleted')
  await page.getByRole('button', { name: 'Watchtower' }).click()
  await audit('Watchtower')
  // A two-factor suggestion dismissed: the Dismissed group, with Show again.
  await page.locator('.watch-group', { hasText: 'Two-factor available' }).getByRole('button', { name: /^Dismiss / }).first().click()
  await page.locator('.watch-group', { hasText: 'Dismissed' }).waitFor()
  await audit('Watchtower, with Dismissed')
  await page.getByRole('button', { name: 'Settings' }).click()
  await audit('Settings')
  await page.getByRole('button', { name: /^alice on/ }).click()
  await audit('the account')
  await page.locator('.side').getByRole('button', { name: 'People', exact: true }).click()
  await page.getByText('Nobody here yet.').waitFor()
  await audit('People')
  await page.getByRole('button', { name: 'Add people' }).click()
  await audit('adding people')
  await page.locator('dialog[open]').getByText('With a link').click()
  await audit('adding people with a link')
  await page.locator('dialog[open]').getByRole('button', { name: 'Cancel' }).click()
  await page.getByRole('button', { name: 'Settings' }).click()
  await page.getByRole('button', { name: /^alice on/ }).click()
  await page.getByRole('button', { name: 'Scan a code on the new device' }).click()
  await audit('the scanner')
  await page.locator('dialog[open]').getByRole('button', { name: 'Cancel' }).click()
  await page.setViewportSize({ width: 390, height: 844 })
  await page.getByRole('button', { name: 'Back to Settings' }).click()
  await audit('Settings on a phone')
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Vaults', exact: true }).click()
  await page.getByRole('button', { name: 'Lock' }).click()
  await page.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor()
  await audit('unlocking, on a phone')
  await page.getByLabel('Password', { exact: true }).fill('correct horse battery staple')
  await page.getByRole('button', { name: 'Unlock' }).click()
  await page.locator('.row').first().waitFor()
  check(!(await page.locator('.notice').count()), 'a notice seen once stays gone after unlocking')
} catch (e) {
  failures++
  log('FAIL', e.message)
  await page.screenshot({ path: `${shots}/a11y-failure.png` }).catch(() => {})
}
await browser.close()
log(failures ? `${failures} failed` : 'all passed')
process.exit(failures ? 1 : 0)

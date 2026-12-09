// The extension's full view (app.html, the web app inside the extension) in Chrome, with Playwright, against a
// fresh local server (see run.sh): signing up there, every screen, and the session it shares with the popup and
// filling (DESIGN "The extension's full view"). The web app's own flows run in tools/webapp.
//   node full.mjs <dist dir> <server> <test site> <shots dir>
// CHROME_PATH: a Chrome for Testing binary (branded Chrome can't load unpacked extensions from automation).
import { chromium } from 'playwright-core'
import { mkdirSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const [dist, server, SITE, shots] = process.argv.slice(2)
mkdirSync(shots, { recursive: true })
const PASSWORD = 'correct horse battery staple'
const SITE_HOST = new URL(SITE).host
let failures = 0
const log = (...a) => console.log('[full]', ...a)
function check(cond, what) {
  if (cond) log('ok  ', what)
  else {
    failures++
    log('FAIL', what)
  }
}
const profile = mkdtempSync(join(tmpdir(), 'pt-full-'))
const ctx = await chromium.launchPersistentContext(profile, {
  executablePath: process.env.CHROME_PATH,
  headless: !process.env.HEADFUL,
  viewport: { width: 1280, height: 820 },
  args: [`--disable-extensions-except=${dist}`, `--load-extension=${dist}`],
})
const errors = []
const watch = (p) => {
  p.on('console', (m) => m.type() === 'error' && errors.push(`${p.url()}: ${m.text()}`))
  p.on('pageerror', (e) => errors.push(`${p.url()}: ${e.message}`))
  p.on('dialog', (d) => d.accept())
  return p
}
const shot = (p, file) => p.screenshot({ path: `${shots}/${file}.png` })
const sw = ctx.serviceWorkers()[0] ?? (await ctx.waitForEvent('serviceworker'))
const EXT = `chrome-extension://${new URL(sw.url()).host}`

try {
  // The settings tab that opens on install isn't needed: the full view signs up.
  // Waited for first: opening late, it can take over the blank tab the test site is loading in.
  for (let i = 0; i < 100 && !ctx.pages().some((p) => p.url().includes('/setup.html')); i++) await new Promise((r) => setTimeout(r, 100))
  for (const p of ctx.pages()) if (p.url().includes('/setup.html')) await p.close()
  const site = watch(await ctx.newPage())
  await site.goto(`${SITE}/login`)
  const siteTab = await sw.evaluate(async (host) => (await chrome.tabs.query({})).find((t) => t.url?.includes(host)).id, SITE_HOST)
  /** The popup, as a tab of its own over the test site (only the extension can open its pages). */
  const popup = async () => {
    const p = watch(await ctx.newPage())
    await p.setViewportSize({ width: 360, height: 560 })
    await p.goto(`${EXT}/popup.html?tab=${siteTab}`)
    await p.locator('main > *').first().waitFor()
    return p
  }

  // ---------- Signing up in the full view ----------
  const app = watch(await ctx.newPage())
  await app.goto(`${EXT}/app.html`)
  await app.getByRole('heading', { name: 'Welcome to Plaintext' }).waitFor()
  await shot(app, '01-welcome')
  await app.getByRole('button', { name: 'Create account' }).click()
  check(await app.getByText('Plaintext Cloud').isVisible(), 'the extension offers Plaintext Cloud, as getplaintext.org does')
  await app.getByText('My own server').click()
  await app.getByLabel('Server address').fill(server)
  await app.getByRole('button', { name: 'Continue' }).click()
  await app.getByRole('heading', { name: 'Create your account' }).waitFor()
  await app.getByLabel('Username').fill('alice')
  await app.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await app.getByRole('button', { name: 'Create account' }).click()
  await app.getByRole('heading', { name: 'Save your Emergency Kit' }).waitFor()
  const secretKey = (await app.locator('.secret-key').textContent()).trim()
  check(/^A1-/.test(secretKey), 'signing up shows the Emergency Kit')
  await shot(app, '02-kit')
  await app.evaluate(() => (window.print = () => {}))
  await app.getByRole('button', { name: 'Print or save as PDF' }).click()
  await app.getByRole('button', { name: 'I’ve saved it' }).click()
  await app.locator('.row').first().waitFor()
  check(await app.locator('.row', { hasText: 'Plaintext' }).first().isVisible(), 'the account’s own login is in its vault')
  const stored = await sw.evaluate(async () => ({ accounts: (await chrome.storage.local.get('accounts')).accounts, session: Object.keys(await chrome.storage.session.get(null)) }))
  check(stored.accounts?.length === 1 && stored.accounts[0].key === `alice@${new URL(server).host}`, `the account is the extension's, keyed as its background keys them (${stored.accounts?.[0]?.key})`)
  check(stored.session.includes(`session:${stored.accounts[0].key}`) && stored.session.includes('lockAt'), 'its session is the extension’s, with the idle time running')
  check(!(await sw.evaluate(() => indexedDB.databases())).length, 'the full view keeps nothing of its own (no IndexedDB)')

  // ---------- One unlock: the popup has it ----------
  let p = await popup()
  await p.locator('.row').first().waitFor()
  check(!(await p.locator('#pw').count()), 'the popup is unlocked by the full view’s sign-up')
  await shot(p, '03-popup-shared')

  // ---------- Popup: add a login for the page ----------
  await p.getByRole('button', { name: 'New login' }).click()
  await p.getByRole('heading', { name: 'New login' }).waitFor()
  check((await p.getByLabel('Website').inputValue()) === new URL(SITE).origin && (await p.getByLabel('Title').inputValue()) === 'localhost', 'a new login starts with the page’s address and name')
  check((await p.getByLabel('Password', { exact: true }).inputValue()).length >= 16, 'and a generated password')
  await p.getByLabel('Title').fill('Demo site')
  await p.getByLabel('Username').fill('alice@example.com')
  await p.getByLabel('Password', { exact: true }).fill('site-pass-1')
  await shot(p, '04-popup-new-login')
  await p.getByRole('button', { name: 'Save' }).click()
  await p.locator('.row', { hasText: 'Demo site' }).first().waitFor()
  check(await p.locator('.list h2', { hasText: `On ${SITE_HOST}` }).isVisible(), 'the new login is listed first, for this page')

  // ---------- The full view picks the popup's change up; reloading doesn't lock ----------
  await app.reload()
  await app.locator('.row', { hasText: 'Demo site' }).waitFor()
  check(!(await app.getByRole('heading', { name: 'Unlock Plaintext' }).count()), 'reloading the full view doesn’t lock')
  check(true, 'the full view has the login the popup added')

  // ---------- Popup: edit; the full view: edit back ----------
  await p.locator('.row', { hasText: 'Demo site' }).first().locator('.row-text').click()
  await p.getByRole('button', { name: 'Edit' }).click()
  await p.getByLabel('Password', { exact: true }).fill('site-pass-2')
  await p.getByLabel('Notes').fill('from the popup')
  await p.getByRole('button', { name: 'Save' }).click()
  await p.locator('.list').waitFor()
  await app.reload()
  await app.locator('.row', { hasText: 'Demo site' }).click()
  await app.locator('.item').getByText('from the popup').waitFor()
  check(true, 'an edit in the popup shows in the full view')
  await app.getByRole('button', { name: 'Edit' }).click()
  await app.locator('form.editor').getByLabel('Title').fill('Local site')
  await app.getByRole('button', { name: 'Save' }).click()
  await app.locator('.item h2', { hasText: 'Local site' }).waitFor()
  await p.close()
  p = await popup()
  await p.locator('.row', { hasText: 'Local site' }).waitFor()
  check(true, 'an edit in the full view shows in the popup')
  await p.locator('.row', { hasText: 'Local site' }).locator('.row-text').click()
  await p.getByRole('button', { name: 'Show password' }).click()
  check(await p.getByText('site-pass-2').isVisible(), 'the popup’s own edit kept its password through the full view’s edit')
  await p.close()

  // ---------- Fill ----------
  await site.bringToFront()
  p = await popup()
  await p.locator('.row', { hasText: 'Local site' }).getByRole('button', { name: 'Fill' }).click()
  await site.waitForFunction(() => document.querySelector('[name=password]').value !== '', null, { timeout: 10000 }).catch(() => {})
  const filled = await site.evaluate(() => [document.querySelector('[name=email]').value, document.querySelector('[name=password]').value])
  check(filled[0] === 'alice@example.com' && filled[1] === 'site-pass-2', `the popup fills the login made and edited there (${filled})`)
  await p.close().catch(() => {})

  // ---------- Locking anywhere locks everywhere ----------
  p = await popup()
  await p.getByRole('button', { name: 'Lock' }).click()
  await p.locator('#pw').waitFor()
  await app.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor({ timeout: 10000 })
  check(true, 'locking in the popup locks the full view at once')
  await shot(app, '05-locked-by-popup')
  await app.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await app.getByRole('button', { name: 'Unlock' }).click()
  await app.locator('.row', { hasText: 'Local site' }).waitFor()
  await p.close()
  p = await popup()
  await p.locator('.row').first().waitFor()
  check(!(await p.locator('#pw').count()), 'unlocking in the full view unlocks the popup')
  // Watched from the click on: the vault must never come back, not even for a moment.
  await app.evaluate(() => {
    window.reopened = false
    new MutationObserver(() => document.querySelector('#app .row') && document.querySelector('h1')?.textContent !== 'Unlock Plaintext' && (window.reopened = true)).observe(document.body, { subtree: true, childList: true })
  })
  await app.getByRole('button', { name: 'Lock', exact: true }).click()
  await app.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor()
  await app.waitForTimeout(1500)
  check((await app.getByRole('heading', { name: 'Unlock Plaintext' }).isVisible()) && !(await app.evaluate(() => window.reopened)), 'the full view stays locked: its next call doesn’t open the sessions again before the background has ended them')
  await p.close()
  p = await popup()
  check(await p.locator('#pw').isVisible(), 'locking in the full view locks the popup')
  check(!(await sw.evaluate(async () => Object.keys(await chrome.storage.session.get(null)).filter((k) => k.startsWith('session:')))).length, 'and no session is left in the extension’s storage')
  await p.locator('#pw').fill(PASSWORD)
  await p.getByRole('button', { name: 'Unlock' }).click()
  await p.locator('.row').first().waitFor()
  await app.locator('.row', { hasText: 'Local site' }).waitFor({ timeout: 10000 })
  check(true, 'unlocking in the popup opens the full view at once')
  await p.close()

  // Closing the full view leaves the extension unlocked.
  await app.close()
  const view = watch(await ctx.newPage())
  await view.goto(`${EXT}/app.html`)
  await view.locator('.row', { hasText: 'Local site' }).waitFor()
  check(!(await view.getByRole('heading', { name: 'Unlock Plaintext' }).count()), 'closing and opening the full view again doesn’t lock')

  // Two full views at once: a change in one reaches the other's next call, and neither is told to step back.
  const other = watch(await ctx.newPage())
  await other.goto(`${EXT}/app.html`)
  await other.locator('.row').first().waitFor()
  check(!(await other.getByRole('heading', { name: 'Plaintext is open in another tab' }).count()), 'a second full view works beside the first')
  await other.close()

  // ---------- Every screen ----------
  const screens = view
  const toScreen = async (name, heading, file) => {
    await screens.getByRole('button', { name, exact: true }).first().click()
    if (heading) await screens.getByRole('heading', { name: heading }).first().waitFor()
    await shot(screens, file)
    check(true, `${name} opens`)
  }
  // An item to delete, archive and restore.
  await screens.getByRole('button', { name: /New item/ }).first().click()
  await screens.locator('form.editor').getByLabel('Title').fill('Old forum')
  await screens.getByRole('button', { name: 'Save' }).click()
  await screens.locator('.item h2', { hasText: 'Old forum' }).waitFor()
  await screens.locator('.item').getByRole('button', { name: 'Archive', exact: true }).click()
  await toScreen('Archive', null, '06-archive')
  await screens.locator('.row', { hasText: 'Old forum' }).click()
  await screens.locator('.item').getByRole('button', { name: 'Delete', exact: true }).click()
  await toScreen('Recently Deleted', null, '07-recently-deleted')
  await screens.locator('.row', { hasText: 'Old forum' }).waitFor()
  check(true, 'a deleted item is in Recently Deleted')
  await toScreen('All items', null, '08-all-items')
  await toScreen('Watchtower', 'Watchtower', '09-watchtower')
  await toScreen('Inbox', 'Inbox', '10-inbox')
  await toScreen('Settings', null, '11-settings')
  await screens.getByRole('button', { name: 'Open Agents' }).click()
  await screens.getByRole('heading', { name: 'Agents' }).first().waitFor()
  await shot(screens, '12-agents')
  check(true, 'Agents opens')
  await screens.getByRole('button', { name: 'Settings' }).first().click()
  await screens.getByRole('button', { name: /^alice on/ }).click()
  await screens.getByRole('button', { name: 'Show the code' }).waitFor()
  check(await screens.getByRole('button', { name: 'Change password' }).isVisible() && (await screens.getByRole('button', { name: 'Delete account' }).isVisible()), 'the account page: add a device, the kit, the password, devices, deleting')
  check(await screens.getByRole('heading', { name: 'Unlock with a passkey or security key' }).isVisible(), 'the account page offers unlocking with a key')
  await screens.locator('.signin-keys').getByText('needs only the password and Secret Key').waitFor()
  check(await screens.locator('.signin-keys').getByRole('button', { name: 'Add a security key' }).isVisible(), 'the extension offers to add a sign-in key for any server')
  await shot(screens, '13-account')
  await screens.getByRole('button', { name: 'Show the code' }).click()
  await screens.getByLabel('Password for alice').last().fill(PASSWORD)
  await screens.getByRole('button', { name: 'Continue' }).click()
  await screens.locator('.device-code svg.qr').waitFor()
  await shot(screens, '14-add-a-device')
  check(true, 'Add a device shows its code')
  await screens.keyboard.press('Escape')
  await screens.getByRole('button', { name: 'Settings' }).first().click()
  await screens.getByRole('button', { name: 'Import…' }).click()
  await screens.locator('dialog[open]').waitFor()
  await shot(screens, '15-import')
  await screens.locator('dialog[open]').getByRole('button', { name: 'Cancel' }).click()
  await screens.getByRole('button', { name: 'Export…' }).click()
  await screens.locator('dialog[open]').waitFor()
  await shot(screens, '16-export')
  await screens.locator('dialog[open]').getByRole('button', { name: 'Cancel' }).click()
  check(true, 'import and export open')
  await screens.getByRole('button', { name: 'New vault' }).first().click()
  await screens.locator('dialog[open]').getByRole('textbox').first().fill('Family')
  await screens.locator('dialog[open]').getByRole('button', { name: 'Create' }).click()
  await screens.getByRole('button', { name: 'Family' }).first().waitFor()
  await screens.getByRole('button', { name: 'Family' }).first().click()
  await shot(screens, '17-vault')
  check(true, 'a new vault opens')
  await screens.getByRole('button', { name: 'Share' }).first().click()
  await screens.locator('dialog[open]').waitFor()
  await shot(screens, '18-share')
  await screens.locator('dialog[open]').getByRole('button', { name: 'Cancel' }).click()
  await screens.getByRole('button', { name: 'Members' }).first().click()
  await screens.locator('dialog[open]').waitFor()
  await shot(screens, '19-members')
  await screens.keyboard.press('Escape')
  await screens.locator('dialog[open]').waitFor({ state: 'detached' }).catch(() => {})
  if (await screens.locator('dialog[open]').count()) await screens.locator('dialog[open]').getByRole('button').last().click()
  check(true, 'sharing and members open')

  // ---------- A security key added in Settings unlocks the full view, and survives a lock ----------
  // Emulated keys belong to a tab (a copied one loses its hmac-secret): Settings opens in the full view's tab.
  const KEY = { protocol: 'ctap2', ctap2Version: 'ctap2_1', transport: 'usb', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, hasHmacSecret: true, automaticPresenceSimulation: true }
  const vcdp = await ctx.newCDPSession(screens)
  await vcdp.send('WebAuthn.enable')
  await vcdp.send('WebAuthn.addVirtualAuthenticator', { options: KEY })
  await screens.goto(`${EXT}/setup.html`)
  await screens.locator('.accounts li:first-child .add-key').click()
  await screens.locator('#key-name-0').fill('Blue')
  await screens.locator('#key-pw-0').fill(PASSWORD)
  await screens.locator('.accounts li:first-child .key-add button.primary').click()
  await screens.locator('.accounts li:first-child .key').waitFor({ timeout: 30000 })
  await screens.goto(`${EXT}/app.html`)
  await screens.locator('.row').first().waitFor()
  for (const round of [1, 2]) {
    if (round === 1) await screens.getByRole('button', { name: 'Lock', exact: true }).click()
    else {
      // Locked from the popup this time: the key's own session must outlive that lock too.
      p = await popup()
      await p.getByRole('button', { name: 'Lock' }).click()
      await p.locator('#pw').waitFor()
      await p.close()
    }
    await screens.bringToFront()
    await screens.getByRole('button', { name: 'Use my security key' }).click()
    await screens.locator('.row').first().waitFor({ timeout: 30000 })
    check(true, round === 1 ? 'a security key added in Settings unlocks the full view' : 'and again after a lock from the popup: locking left the key’s session alone')
  }
  p = await popup()
  await p.locator('.row').first().waitFor()
  check(!(await p.locator('#pw').count()), 'the key’s unlock in the full view unlocks the popup')
  await p.close()

  // ---------- Deleting the account in the full view signs the popup out too ----------
  await screens.getByRole('button', { name: 'Settings' }).first().click()
  await screens.getByRole('button', { name: /^alice on/ }).click()
  await screens.getByRole('button', { name: 'Delete account' }).click()
  const del = screens.locator('dialog[open]')
  await del.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await del.getByLabel('Type alice to confirm').fill('alice')
  await shot(screens, '20-delete')
  await del.getByRole('button', { name: 'Delete account' }).click()
  await screens.getByRole('heading', { name: 'Welcome to Plaintext' }).waitFor({ timeout: 20000 })
  p = await popup()
  await p.getByRole('button', { name: 'Create an account' }).waitFor()
  check(true, 'deleting the account in the full view leaves the popup with none')
  await shot(p, '21-popup-welcome')
} catch (e) {
  failures++
  log('FAIL', e.stack ?? e)
  for (const p of ctx.pages()) await p.screenshot({ path: `${shots}/zz-failed-${ctx.pages().indexOf(p)}.png` }).catch(() => {})
}
// What a page reported as broken; the server refusing a wrong password and the like are said in the page.
const real = errors.filter((e) => !/status of 40[0-9]|net::ERR/.test(e))
check(!real.length, `no errors in the pages${real.length ? `: ${real.join(' | ')}` : ''}`)
await ctx.close()
rmSync(profile, { recursive: true, force: true })
log(failures ? `${failures} failed` : 'all passed')
process.exit(failures ? 1 : 0)
